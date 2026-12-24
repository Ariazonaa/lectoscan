//! A scanner that Windows gave to its own driver for scanners (`usbscan.sys`), as the driver
//! packages of scanner makers do: reads and writes on the device file go to the bulk endpoints.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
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
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, WaitForSingleObject};
use windows_sys::core::{GUID, w};

use crate::wire::Pipe;

/// The interface class of still image devices.
const IMAGE: GUID = GUID::from_u128(0x6bdd1fc6_810f_11d0_bec7_08002be2092f);

/// The bulk packets of USB 3 are the largest ones; whole packets have to be asked for.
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
    _only: OwnedHandle,
}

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
        let only = only_one()?;
        // SAFETY: the path ends in 0; no other pointers
        let file = owned(unsafe {
            CreateFileW(
                found.path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        })?;
        // SAFETY: an unnamed event, reset by hand
        let done = owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) })?;
        Ok(DriverPipe {
            file,
            done,
            _only: only,
        })
    }

    /// Starts a transfer with `start` and waits for its end, at most `limit`; the bytes moved.
    /// The buffer behind `start` has to live until this returns.
    fn transfer(
        &mut self,
        limit: Duration,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
    ) -> io::Result<usize> {
        let file = self.file.as_raw_handle();
        let mut o = OVERLAPPED {
            hEvent: self.done.as_raw_handle(),
            ..Default::default()
        };
        if start(file, &mut o) == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(e);
            }
        }
        let ms = u32::try_from(limit.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: the event lives as long as `self`
        let late = unsafe { WaitForSingleObject(o.hEvent, ms) } != WAIT_OBJECT_0;
        if late {
            // SAFETY: the transfer started above on this handle
            unsafe { CancelIoEx(file, &o) };
        }
        let mut moved = 0;
        // also after a cancel: Windows uses `o` and the buffer until the transfer has ended
        // SAFETY: the same handle and structure the transfer was started with
        let ok = unsafe { GetOverlappedResult(file, &o, &mut moved, 1) };
        if ok == 0 {
            let e = io::Error::last_os_error();
            return Err(if late {
                io::ErrorKind::TimedOut.into()
            } else {
                e
            });
        }
        Ok(moved as usize)
    }
}

impl Pipe for DriverPipe {
    fn write(&mut self, data: &[u8], limit: Duration) -> io::Result<()> {
        let len = u32::try_from(data.len()).map_err(io::Error::other)?;
        // SAFETY: `data` outlives the transfer, which has ended when `transfer` returns
        let moved = self.transfer(limit, |file, o| unsafe {
            WriteFile(file, data.as_ptr(), len, std::ptr::null_mut(), o)
        })?;
        if moved != data.len() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(())
    }

    fn read(&mut self, len: usize, limit: Duration) -> io::Result<Vec<u8>> {
        let mut data = vec![0; len.next_multiple_of(PACKET)];
        let whole = u32::try_from(data.len()).map_err(io::Error::other)?;
        let to = data.as_mut_ptr();
        // SAFETY: `data` outlives the transfer, which has ended when `transfer` returns
        let moved = self.transfer(limit, |file, o| unsafe {
            ReadFile(file, to, whole, std::ptr::null_mut(), o)
        })?;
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

    #[test]
    fn asks_windows_for_scanners() {
        find_with_driver().unwrap();
    }
}
