//! The C interface of `libsane` (SANE standard 1.06, chapter 4), loaded at run time.
//!
//! The library is not made for several threads: everything goes through one lock, held as long
//! as a device is open.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;
use std::sync::{Mutex, MutexGuard};

use crate::device::{Constraint, Device, Failure, Format, Kind, Opt, Parameters, Unit, Value};
use crate::{Found, label, wanted};

type Handle = *mut c_void;

#[repr(C)]
struct CDevice {
    name: *const c_char,
    vendor: *const c_char,
    model: *const c_char,
    kind: *const c_char,
}

#[repr(C)]
struct CRange {
    min: c_int,
    max: c_int,
    quant: c_int,
}

#[repr(C)]
union CConstraint {
    strings: *const *const c_char,
    words: *const c_int,
    range: *const CRange,
}

#[repr(C)]
struct COption {
    name: *const c_char,
    title: *const c_char,
    desc: *const c_char,
    kind: c_int,
    unit: c_int,
    size: c_int,
    cap: c_int,
    constraint_type: c_int,
    constraint: CConstraint,
}

#[repr(C)]
#[derive(Default)]
struct CParameters {
    format: c_int,
    last_frame: c_int,
    bytes_per_line: c_int,
    pixels_per_line: c_int,
    lines: c_int,
    depth: c_int,
}

const CAP_SOFT_SELECT: c_int = 1;
const CAP_INACTIVE: c_int = 32;
const ACTION_GET: c_int = 0;
const ACTION_SET: c_int = 1;
/// Fixed-point numbers have 16 bits after the point.
const FIXED_ONE: f64 = 65536.0;
/// No device has more settings; one that says so is broken.
const MAX_OPTIONS: c_int = 1000;
/// Nor longer lists of values.
const MAX_LIST: usize = 10_000;

/// The functions used, from a library that stays loaded.
struct Api {
    get_devices: unsafe extern "C" fn(*mut *const *const CDevice, c_int) -> c_int,
    open: unsafe extern "C" fn(*const c_char, *mut Handle) -> c_int,
    close: unsafe extern "C" fn(Handle),
    descriptor: unsafe extern "C" fn(Handle, c_int) -> *const COption,
    control: unsafe extern "C" fn(Handle, c_int, c_int, *mut c_void, *mut c_int) -> c_int,
    parameters: unsafe extern "C" fn(Handle, *mut CParameters) -> c_int,
    start: unsafe extern "C" fn(Handle) -> c_int,
    read: unsafe extern "C" fn(Handle, *mut u8, c_int, *mut c_int) -> c_int,
    cancel: unsafe extern "C" fn(Handle),
}

static API: Mutex<Option<Api>> = Mutex::new(None);

fn ok(status: c_int) -> Result<(), Failure> {
    match status {
        0 => Ok(()),
        n => Err(Failure::of(n)),
    }
}

/// Loads and starts `libsane`.
fn load() -> Result<Api, Failure> {
    // SAFETY: libsane.so.1 is the system's own library; loading it runs its initialisers only.
    let lib =
        unsafe { libloading::Library::new("libsane.so.1") }.map_err(|_| Failure::NotInstalled)?;
    // never unloaded: some of its drivers leave threads behind
    let lib: &'static libloading::Library = Box::leak(Box::new(lib));
    macro_rules! function {
        ($name:literal) => {
            // SAFETY: the types of the fields above are those of the SANE standard.
            *unsafe { lib.get($name) }.map_err(|_| Failure::NotInstalled)?
        };
    }
    let init: unsafe extern "C" fn(*mut c_int, *const c_void) -> c_int = function!(b"sane_init\0");
    let api = Api {
        get_devices: function!(b"sane_get_devices\0"),
        open: function!(b"sane_open\0"),
        close: function!(b"sane_close\0"),
        descriptor: function!(b"sane_get_option_descriptor\0"),
        control: function!(b"sane_control_option\0"),
        parameters: function!(b"sane_get_parameters\0"),
        start: function!(b"sane_start\0"),
        read: function!(b"sane_read\0"),
        cancel: function!(b"sane_cancel\0"),
    };
    // SAFETY: called once, before anything else; both arguments may be null.
    ok(unsafe { init(ptr::null_mut(), ptr::null()) })?;
    Ok(api)
}

/// The library, loaded once; waits while another thread uses it.
fn api() -> Result<MutexGuard<'static, Option<Api>>, Failure> {
    let mut api = API.lock().unwrap_or_else(|p| p.into_inner());
    if api.is_none() {
        *api = Some(load()?);
    }
    Ok(api)
}

/// The text at `p`, empty for null.
///
/// # Safety
/// `p` is null or points to a NUL-terminated text.
unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: as the caller promises.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

pub fn devices() -> Result<Vec<Found>, Failure> {
    let guard = api()?;
    let api = guard.as_ref().ok_or(Failure::NotInstalled)?;
    let mut list: *const *const CDevice = ptr::null();
    // SAFETY: `list` takes a pointer to a null-terminated list that stays valid until the next
    // call; the lock keeps others from calling.
    ok(unsafe { (api.get_devices)(&mut list, 0) })?;
    let mut found = Vec::new();
    if list.is_null() {
        return Ok(found);
    }
    for i in 0..MAX_LIST {
        // SAFETY: not past the list's null, where the loop ends.
        let d = unsafe { *list.add(i) };
        if d.is_null() {
            break;
        }
        // SAFETY: an entry of the list, with texts as the standard demands.
        let (name, vendor, model) =
            unsafe { (text((*d).name), text((*d).vendor), text((*d).model)) };
        let label = label(&vendor, &model);
        if wanted(&name, &label) {
            found.push(Found { name, label });
        }
    }
    Ok(found)
}

/// An open device; closed when dropped.
pub struct Open {
    api: MutexGuard<'static, Option<Api>>,
    handle: Handle,
}

impl Open {
    pub fn new(name: &str) -> Result<Open, Failure> {
        let guard = api()?;
        let c = CString::new(name).map_err(|_| Failure::Invalid)?;
        let mut handle: Handle = ptr::null_mut();
        let api = guard.as_ref().ok_or(Failure::NotInstalled)?;
        // SAFETY: a NUL-terminated name, and room for the handle.
        ok(unsafe { (api.open)(c.as_ptr(), &mut handle) })?;
        Ok(Open { api: guard, handle })
    }

    fn api(&self) -> &Api {
        self.api.as_ref().expect("loaded before a device is opened")
    }

    fn descriptor(&self, index: c_int) -> Option<Opt> {
        // SAFETY: an open handle; the answer is null or a descriptor that stays valid until the
        // device is closed or its options change, and is copied here.
        let o = unsafe { (self.api().descriptor)(self.handle, index).as_ref() }?;
        let number = |w: c_int| match o.kind {
            2 => f64::from(w) / FIXED_ONE,
            _ => f64::from(w),
        };
        let constraint = match o.constraint_type {
            // SAFETY: the type says which field of the union is meant; the pointer is valid.
            1 => unsafe { o.constraint.range.as_ref() }.map_or(Constraint::None, |r| {
                Constraint::Range {
                    min: number(r.min),
                    max: number(r.max),
                    step: number(r.quant),
                }
            }),
            2 => {
                // SAFETY: as above; the first word is the number of the words after it.
                let words = unsafe { o.constraint.words };
                if words.is_null() {
                    Constraint::None
                } else {
                    // SAFETY: as above.
                    let n = unsafe { *words }.max(0) as usize;
                    Constraint::Numbers(
                        (1..=n.min(MAX_LIST))
                            // SAFETY: within the list.
                            .map(|i| number(unsafe { *words.add(i) }))
                            .collect(),
                    )
                }
            }
            3 => {
                let mut texts = Vec::new();
                // SAFETY: as above; the list ends with null.
                let list = unsafe { o.constraint.strings };
                if !list.is_null() {
                    for i in 0..MAX_LIST {
                        // SAFETY: not past the list's null, where the loop ends.
                        let p = unsafe { *list.add(i) };
                        if p.is_null() {
                            break;
                        }
                        // SAFETY: a text of the list.
                        texts.push(unsafe { text(p) });
                    }
                }
                Constraint::Texts(texts)
            }
            _ => Constraint::None,
        };
        Some(Opt {
            index,
            // SAFETY: the descriptor's own text.
            name: unsafe { text(o.name) },
            kind: match o.kind {
                0 => Kind::Bool,
                1 => Kind::Int,
                2 => Kind::Fixed,
                3 => Kind::Text,
                _ => Kind::Other,
            },
            unit: match o.unit {
                0 => Unit::None,
                1 => Unit::Pixel,
                3 => Unit::Mm,
                4 => Unit::Dpi,
                _ => Unit::Other,
            },
            size: o.size.max(0) as usize,
            usable: o.cap & CAP_SOFT_SELECT != 0 && o.cap & CAP_INACTIVE == 0,
            constraint,
        })
    }

    /// Reads or sets a value of `words.len()` words.
    fn control(&self, index: i32, action: c_int, words: &mut [c_int]) -> Result<(), Failure> {
        // SAFETY: the callers pass at least the bytes the option's descriptor asks for.
        ok(unsafe {
            (self.api().control)(
                self.handle,
                index,
                action,
                words.as_mut_ptr().cast(),
                ptr::null_mut(),
            )
        })
    }
}

impl Device for Open {
    fn options(&mut self) -> Vec<Opt> {
        // option 0 is the number of options
        let mut n = [0];
        if self.control(0, ACTION_GET, &mut n).is_err() {
            return Vec::new();
        }
        (1..n[0].min(MAX_OPTIONS))
            .filter_map(|i| self.descriptor(i))
            .collect()
    }

    fn set(&mut self, o: &Opt, value: &Value) -> Result<(), Failure> {
        // room for the option's whole value, in words so that it is aligned
        let mut words = vec![0; o.size.div_ceil(size_of::<c_int>()).max(1)];
        match (value, o.kind) {
            (Value::Bool(b), Kind::Bool) => words[0] = c_int::from(*b),
            (Value::Number(n), Kind::Int) => words.fill(n.round() as c_int),
            (Value::Number(n), Kind::Fixed) => words.fill((n * FIXED_ONE).round() as c_int),
            (Value::Text(t), Kind::Text) => {
                // with its NUL
                if t.len() >= o.size {
                    return Err(Failure::Invalid);
                }
                for (w, bytes) in words
                    .iter_mut()
                    .zip(t.as_bytes().chunks(size_of::<c_int>()))
                {
                    let mut b = [0; size_of::<c_int>()];
                    b[..bytes.len()].copy_from_slice(bytes);
                    *w = c_int::from_ne_bytes(b);
                }
            }
            _ => return Err(Failure::Invalid),
        }
        self.control(o.index, ACTION_SET, &mut words)
    }

    fn number(&mut self, o: &Opt) -> Option<f64> {
        let mut words = vec![0; o.size.div_ceil(size_of::<c_int>()).max(1)];
        self.control(o.index, ACTION_GET, &mut words).ok()?;
        match o.kind {
            Kind::Int => Some(f64::from(words[0])),
            Kind::Fixed => Some(f64::from(words[0]) / FIXED_ONE),
            _ => None,
        }
    }

    fn start(&mut self) -> Result<(), Failure> {
        // SAFETY: an open handle.
        ok(unsafe { (self.api().start)(self.handle) })
    }

    fn parameters(&mut self) -> Result<Parameters, Failure> {
        let mut p = CParameters::default();
        // SAFETY: an open handle, and room for the answer.
        ok(unsafe { (self.api().parameters)(self.handle, &mut p) })?;
        Ok(Parameters {
            format: match p.format {
                0 => Format::Gray,
                1 => Format::Rgb,
                n @ 2..=4 => Format::Plane(n as usize - 2),
                _ => return Err(Failure::Unsupported),
            },
            last_frame: p.last_frame != 0,
            bytes_per_line: p.bytes_per_line.max(0) as usize,
            pixels_per_line: p.pixels_per_line.max(0) as usize,
            lines: usize::try_from(p.lines).ok(),
            depth: p.depth.max(0) as u32,
        })
    }

    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Failure> {
        let mut n = 0;
        let room = c_int::try_from(buf.len()).unwrap_or(c_int::MAX);
        // SAFETY: an open handle, and a buffer of at least `room` bytes.
        ok(unsafe { (self.api().read)(self.handle, buf.as_mut_ptr(), room, &mut n) })?;
        Ok((n.max(0) as usize).min(buf.len()))
    }

    fn cancel(&mut self) {
        // SAFETY: an open handle.
        unsafe { (self.api().cancel)(self.handle) }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: the handle is open and not used after this.
        unsafe { (self.api().close)(self.handle) }
    }
}
