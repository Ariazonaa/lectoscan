//! A scanner that Windows gave to its own driver for scanners (`usbscan.sys`), as the driver
//! packages of scanner makers do: reads and writes on the device file go to the bulk endpoints.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use lectoscan_proto::classic::{UsbModel, usb_model};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
    CM_Get_Device_Interface_ListW, CR_SUCCESS,
};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE,
    HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
    WriteFile,
};
use windows_sys::Win32::System::IO::{
    CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED,
};
use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, WaitForSingleObject};
use windows_sys::core::{GUID, w};

use crate::wire::Pipe;

/// The interface class of still image devices.
const IMAGE: GUID = GUID::from_u128(0x6bdd1fc6_810f_11d0_bec7_08002be2092f);

/// The bulk packets of USB 3 are the largest ones; whole packets have to be asked for. For a scanner
/// whose own size is not known: with a larger one than its own, more can come than is meant.
const PACKET: usize = 1024;

/// A known scanner with that driver.
#[derive(Debug, Clone)]
pub struct DriverFound {
    /// Which one.
    pub model: &'static UsbModel,
    /// Its device file, ending in 0.
    path: Vec<u16>,
}

/// The known scanners that have that driver now.
pub fn find_with_driver() -> io::Result<Vec<DriverFound>> {
    let mut len = 0;
    // SAFETY: `len` is valid for the call; no device ID is a filter for all
    let r = unsafe {
        CM_Get_Device_Interface_List_SizeW(
            &mut len,
            &IMAGE,
            std::ptr::null(),
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if r != CR_SUCCESS {
        return Err(io::Error::other(format!("device list: code {r}")));
    }
    let mut names = vec![0u16; len as usize];
    // SAFETY: `names` holds `len` characters
    let r = unsafe {
        CM_Get_Device_Interface_ListW(
            &IMAGE,
            std::ptr::null(),
            names.as_mut_ptr(),
            len,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
        )
    };
    if r != CR_SUCCESS {
        return Err(io::Error::other(format!("device list: code {r}")));
    }
    Ok(names
        .split(|&c| c == 0)
        .filter(|n| !n.is_empty())
        .filter_map(|n| {
            let (vendor, product) = ids(&String::from_utf16_lossy(n))?;
            Some(DriverFound {
                model: usb_model(vendor, product)?,
                path: n.iter().copied().chain([0]).collect(),
            })
        })
        .collect())
}

/// Vendor and product in the name of a USB device file (`…usb#vid_04c5&pid_1632#…`).
fn ids(path: &str) -> Option<(u16, u16)> {
    let path = path.to_ascii_lowercase();
    let after = |key: &str| {
        let i = path.find(key)? + key.len();
        u16::from_str_radix(path.get(i..i + 4)?, 16).ok()
    };
    Some((after("vid_")?, after("pid_")?))
}

/// The connection to a scanner through that driver.
pub struct DriverPipe {
    file: OwnedHandle,
    done: OwnedHandle,
    _only: Option<OwnedHandle>,
    /// The driver did not give a transfer back: nothing more is sent.
    stuck: bool,
    /// The size of a full packet from the scanner.
    packet: usize,
}

/// Which way a transfer goes, as `PIPE_TYPE` in Microsoft's `usbscan.h` numbers it.
#[derive(Debug, Clone, Copy)]
enum Way {
    In = 1,
    Out = 2,
}

/// `usbscan.h`: ends what runs on an endpoint.
const IOCTL_CANCEL_IO: u32 = 0x8000 << 16 | 0x801 << 2;

/// `usbscan.h`: sets how long the driver itself waits, `USBSCAN_TIMEOUT` (read, write, event) in
/// seconds. By default that is 120, and it may not give a transfer back before (issue #13).
const IOCTL_SET_TIMEOUT: u32 = 0x8000 << 16 | 0x80b << 2;
/// `usbscan.h`: the packet sizes, `CHANNEL_INFO` (event, read, write).
const IOCTL_GET_CHANNEL_ALIGN_RQST: u32 = 0x8000 << 16 | 0x805 << 2;
/// A little more than a command waits, so that the program notices first.
const DRIVER_WAITS: u32 = 35;

/// How long the driver may take to give back a cancelled transfer.
const GIVE_BACK: Duration = Duration::from_secs(2);

/// Makes this the only Lectoscan at the scanner while the handle lives: the driver lets several
/// programs in, and their commands would mix.
fn only_one() -> io::Result<OwnedHandle> {
    // it counts that the name exists, not who owns the mutex: calls come from changing threads
    // SAFETY: the name ends in 0; no other pointers
    let made = owned(unsafe { CreateMutexW(std::ptr::null(), 0, w!("Global\\Lectoscan-USB")) });
    let code = io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
    match made {
        Ok(_) if code == ERROR_ALREADY_EXISTS => Err(io::ErrorKind::ResourceBusy.into()),
        // made by another user
        Err(_) if code == ERROR_ACCESS_DENIED => Err(io::ErrorKind::ResourceBusy.into()),
        made => made,
    }
}

/// How long the driver may take to open the device file.
const OPENS: Duration = Duration::from_secs(10);

/// Runs `f`, which cannot be cancelled, on a thread of its own and waits at most `limit`. As long
/// as an earlier one `hangs`, no further one is started.
fn in_time<T: Send + 'static>(
    hangs: &'static AtomicBool,
    limit: Duration,
    f: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    if hangs.swap(true, Ordering::SeqCst) {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let (tx, rx) = mpsc::channel();
    let started = std::thread::Builder::new().spawn(move || {
        let r = f();
        hangs.store(false, Ordering::SeqCst);
        // nobody waits any more: what it opened is closed again
        let _ = tx.send(r);
    });
    if let Err(e) = started {
        hangs.store(false, Ordering::SeqCst);
        return Err(e);
    }
    rx.recv_timeout(limit)
        .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}

/// Takes over a handle Windows has just made.
fn owned(h: HANDLE) -> io::Result<OwnedHandle> {
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid handle that nobody else closes
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

impl DriverPipe {
    /// Opens the device file; busy while another Lectoscan has it. Other programs are not
    /// noticed: the driver does not tell.
    pub fn open(found: &DriverFound) -> io::Result<DriverPipe> {
        static HANGS: AtomicBool = AtomicBool::new(false);
        let only = only_one()?;
        let path = found.path.clone();
        let file = in_time(&HANGS, OPENS, move || {
            // SAFETY: the path ends in 0; no other pointers
            owned(unsafe {
                CreateFileW(
                    path.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            })
        })?;
        // SAFETY: an unnamed event, reset by hand
        let done = owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })?;
        let mut pipe = DriverPipe {
            file,
            done,
            _only: Some(only),
            stuck: false,
            packet: PACKET,
        };
        // refused, it is as before
        pipe.tell(IOCTL_SET_TIMEOUT, [DRIVER_WAITS; 3]);
        if let Some([_, read, _]) = pipe.ask(IOCTL_GET_CHANNEL_ALIGN_RQST, []) {
            pipe.packet = packet(read);
        }
        Ok(pipe)
    }

    /// Moves `data` in or out, at most for `limit`; returns it with the number of bytes moved.
    fn transfer(
        &mut self,
        mut data: Vec<u8>,
        way: Way,
        limit: Duration,
    ) -> io::Result<(Vec<u8>, usize)> {
        if self.stuck {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let file = self.file.as_raw_handle();
        // on the heap: a driver that never gives the transfer back keeps both
        let mut o = Box::new(OVERLAPPED {
            hEvent: self.done.as_raw_handle(),
            ..Default::default()
        });
        let len = u32::try_from(data.len()).map_err(io::Error::other)?;
        // SAFETY: `data` holds `len` bytes; it and `o` live until the transfer has ended, or for
        // ever (below)
        let started = unsafe {
            match way {
                Way::In => ReadFile(file, data.as_mut_ptr(), len, std::ptr::null_mut(), &mut *o),
                Way::Out => WriteFile(file, data.as_ptr(), len, std::ptr::null_mut(), &mut *o),
            }
        };
        if started == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(e);
            }
        }
        let late = !self.over(limit);
        if late {
            // SAFETY: the transfer started above on this handle
            unsafe { CancelIoEx(file, &*o) };
            if !self.over(GIVE_BACK) {
                self.cancel_pipe(way);
                if !self.over(GIVE_BACK) {
                    // Windows may still write into both. Waiting on would hang the program for
                    // good, also when it is to end (issue #13)
                    self.stuck = true;
                    std::mem::forget((data, o));
                    return Err(io::ErrorKind::TimedOut.into());
                }
            }
        }
        let mut moved = 0;
        // SAFETY: the same handle and structure the transfer was started with, which has ended
        let ok = unsafe { GetOverlappedResult(file, &*o, &mut moved, 0) };
        if ok == 0 {
            let e = io::Error::last_os_error();
            return Err(if late {
                io::ErrorKind::TimedOut.into()
            } else {
                e
            });
        }
        Ok((data, moved as usize))
    }

    /// Waits until the transfer has ended, at most `limit`.
    fn over(&self, limit: Duration) -> bool {
        let ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: the event lives as long as `self`
        unsafe { WaitForSingleObject(self.done.as_raw_handle(), ms) == WAIT_OBJECT_0 }
    }

    /// Asks the driver itself to end what runs on this endpoint.
    fn cancel_pipe(&self, way: Way) {
        self.tell(IOCTL_CANCEL_IO, [way as u32]);
    }

    /// Tells the driver something; whether it took it.
    fn tell<const N: usize>(&self, code: u32, what: [u32; N]) -> bool {
        self.ask::<N, 0>(code, what).is_some()
    }

    /// Asks the driver something; `None` when it does not answer or with less than asked for.
    fn ask<const N: usize, const M: usize>(&self, code: u32, what: [u32; N]) -> Option<[u32; M]> {
        // SAFETY: an unnamed event, reset by hand
        let asked = owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) });
        let asked = asked.ok()?;
        let file = self.file.as_raw_handle();
        // on the heap: a driver that does not answer keeps all of it
        let what = Box::new(what);
        let mut answer = Box::new([0u32; M]);
        let mut o = Box::new(OVERLAPPED {
            hEvent: asked.as_raw_handle(),
            ..Default::default()
        });
        // SAFETY: input and output of the sizes given; all live until it is done or for ever
        let done = unsafe {
            DeviceIoControl(
                file,
                code,
                std::ptr::from_ref(&*what).cast(),
                size_of::<[u32; N]>() as u32,
                std::ptr::from_mut(&mut *answer).cast(),
                size_of::<[u32; M]>() as u32,
                std::ptr::null_mut(),
                &mut *o,
            )
        };
        if done == 0 {
            if io::Error::last_os_error().raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return None;
            }
            // SAFETY: the event is open
            let ended = unsafe {
                WaitForSingleObject(asked.as_raw_handle(), GIVE_BACK.as_millis() as u32)
                    == WAIT_OBJECT_0
            };
            if !ended {
                std::mem::forget((what, answer, o));
                return None;
            }
        }
        let mut moved = 0;
        // SAFETY: the same handle and structure, and it has ended
        let ok = unsafe { GetOverlappedResult(file, &*o, &mut moved, 0) != 0 };
        (ok && moved as usize == size_of::<[u32; M]>()).then_some(*answer)
    }
}

/// The size of a full packet as the driver tells it, if that can be one.
fn packet(told: u32) -> usize {
    match told {
        64 | 512 | 1024 => told as usize,
        _ => PACKET,
    }
}

impl Pipe for DriverPipe {
    fn write(&mut self, data: &[u8], limit: Duration) -> io::Result<()> {
        let (data, moved) = self.transfer(data.to_vec(), Way::Out, limit)?;
        if moved != data.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }

    fn read(&mut self, len: usize, limit: Duration) -> io::Result<Vec<u8>> {
        let room = vec![0; len.next_multiple_of(self.packet)];
        let (mut data, moved) = self.transfer(room, Way::In, limit)?;
        data.truncate(moved);
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ids_of_a_device_file() {
        let p = r"\\?\USB#VID_04C5&PID_1632#5&1&0&2#{6bdd1fc6-810f-11d0-bec7-08002be2092f}";
        assert_eq!(ids(p), Some((0x04c5, 0x1632)));
        assert_eq!(ids(r"\\?\root#image#0000#{x}"), None);
        assert_eq!(ids("usb#vid_04"), None);
    }

    #[test]
    fn a_second_one_finds_it_busy() {
        // a scanner in use by a Lectoscan on this computer holds the name already
        let Ok(first) = only_one() else { return };
        assert_eq!(only_one().unwrap_err().kind(), io::ErrorKind::ResourceBusy);
        drop(first);
        assert!(only_one().is_ok());
    }

    /// Two ends of a pipe in memory, the first as if it were the scanner's device file.
    fn pair() -> (DriverPipe, std::fs::File) {
        use std::os::windows::ffi::OsStrExt as _;
        use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows_sys::Win32::System::Pipes::CreateNamedPipeW;
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let name = format!(r"\\.\pipe\lectoscan-usb-test-{}-{n}", std::process::id());
        let wide: Vec<u16> = std::ffi::OsStr::new(&name)
            .encode_wide()
            .chain([0])
            .collect();
        // SAFETY: the name ends in 0; no other pointers
        let ours = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                0,
                1,
                4096,
                4096,
                0,
                std::ptr::null(),
            )
        };
        let theirs = std::fs::File::options()
            .read(true)
            .write(true)
            .open(&name)
            .unwrap();
        let pipe = DriverPipe {
            file: owned(ours).unwrap(),
            // SAFETY: an unnamed event, reset by hand
            done: owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) }).unwrap(),
            _only: None,
            stuck: false,
            packet: PACKET,
        };
        (pipe, theirs)
    }

    #[test]
    fn a_transfer_ends_in_time_and_the_next_one_works() {
        use std::io::{Read as _, Write as _};
        let (mut pipe, mut scanner) = pair();
        let began = std::time::Instant::now();
        let quiet = pipe.read(13, Duration::from_millis(50)).unwrap_err();
        assert_eq!(quiet.kind(), io::ErrorKind::TimedOut);
        assert!(began.elapsed() < Duration::from_secs(1));
        assert!(!pipe.stuck, "it was given back");
        scanner.write_all(b"status").unwrap();
        assert_eq!(pipe.read(13, Duration::from_secs(5)).unwrap(), b"status");
        pipe.write(b"command", Duration::from_secs(5)).unwrap();
        let mut got = [0; 7];
        scanner.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"command");
        // the driver itself is asked: a pipe in memory does not know the question
        assert!(!pipe.tell(IOCTL_CANCEL_IO, [Way::In as u32]));
        // pulled out
        drop(scanner);
        assert!(pipe.read(13, Duration::from_secs(5)).is_err());
        // nothing is sent once the driver kept a transfer
        pipe.stuck = true;
        assert!(pipe.write(b"x", Duration::ZERO).is_err());
    }

    #[test]
    fn a_driver_that_does_not_come_back_is_not_waited_for() {
        static HANGS: AtomicBool = AtomicBool::new(false);
        let short = Duration::from_millis(50);
        let long = Duration::from_secs(5);
        assert_eq!(in_time(&HANGS, long, || Ok(1)).unwrap(), 1);
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let e = in_time(&HANGS, short, move || {
            let _ = wait.recv();
            Ok(2)
        });
        assert_eq!(e.unwrap_err().kind(), io::ErrorKind::TimedOut);
        // the first one still hangs: no second one behind it
        let e = in_time(&HANGS, long, || -> io::Result<i32> {
            panic!("asked again")
        });
        assert_eq!(e.unwrap_err().kind(), io::ErrorKind::TimedOut);
        // it came back after all
        drop(go);
        while HANGS.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(in_time(&HANGS, long, || Ok(3)).unwrap(), 3);
    }

    #[test]
    fn microsofts_numbers() {
        assert_eq!(IOCTL_CANCEL_IO, 0x8000_2004);
        assert_eq!(IOCTL_SET_TIMEOUT, 0x8000_202c);
        assert_eq!(IOCTL_GET_CHANNEL_ALIGN_RQST, 0x8000_2014);
        assert_eq!([packet(512), packet(1024), packet(64)], [512, 1024, 64]);
        assert_eq!([packet(0), packet(7), packet(u32::MAX)], [PACKET; 3]);
    }

    #[test]
    fn asks_windows_for_scanners() {
        find_with_driver().unwrap();
    }
}
