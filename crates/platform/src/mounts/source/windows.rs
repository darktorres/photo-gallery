//! The Windows source's system side: the `CM_*` notifications, the power resume, and the link-to-volume mapping. It is the
//! [`Registrar`] of the watch engine (`windows_watch.rs`); the rules it applies to what the system says are in
//! `windows_facts.rs`.
//!
//! Each link gets two things: a device-handle notification on the link itself (the only place that reports letter and
//! folder-mount changes), and the whole source gets one interface notification on the volume class (arrivals and removals)
//! and one resume notification. The callbacks only set bits or wake the helper; they return success always (a non-zero
//! answer to a query-remove would veto a user's eject).

#![expect(unsafe_code, reason = "FFI: the CM notifications, the power notification, and the device property reads")]

use std::ffi::c_void;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_List_SizeW,
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_PropertyW, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW,
    CM_MapCrToWin32Err, CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICECUSTOMEVENT, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
    CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
    CM_NOTIFY_FILTER_TYPE_DEVICEHANDLE, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification,
    CM_Unregister_Notification, CR_BUFFER_SMALL, CR_SUCCESS, HCMNOTIFICATION,
};
use windows_sys::Win32::Devices::Properties::{DEVPKEY_Device_InstanceId, DEVPKEY_Device_PDOName};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FindFirstVolumeW, FindNextVolumeW, FindVolumeClose, OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::GUID_DEVINTERFACE_VOLUME;
use windows_sys::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY, RegisterSuspendResumeNotification,
    UnregisterSuspendResumeNotification,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_CALLBACK, GUID_IO_VOLUME_CHANGE, GUID_IO_VOLUME_DISMOUNT, GUID_IO_VOLUME_FVE_STATUS_CHANGE,
    GUID_IO_VOLUME_MOUNT, GUID_IO_VOLUME_NAME_CHANGE, PBT_APMRESUMEAUTOMATIC,
};
use windows_sys::core::GUID;

use crate::backoff::Backoff;
use crate::native;

use super::windows_facts as facts;
use super::windows_watch::{self, DISMOUNT, FVE, Hit, MOUNT, NAME_CHANGE, Registrar, Wake};
use super::{MountSource, ReadKey, Sink, Watching};

/// `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`: the link is opened without taking a share against anyone.
const SHARE_ALL: u32 = 7;
/// `ERROR_SUCCESS`: what every callback returns, whatever the event.
const SUCCESS: u32 = 0;

/// The per-link context the device-handle callback reads: its key (the engine's) and its hit. Leaked by `register` and
/// freed by `unregister` once the system has confirmed no callback is in flight.
struct LinkCtx {
    key: String,
    hit: Hit,
}

/// The context of the arrival and resume callbacks: the wake.
struct WakeCtx {
    wake: Wake,
}

/// One link's registration: the system's handle, and the context it was given.
pub(super) struct Registration {
    notify: HCMNOTIFICATION,
    ctx: *mut LinkCtx,
}

// SAFETY: the handle and the context are used only by the helper thread (to register) and the stopping thread (to undo a
// registration, after which it is never used again); the callbacks read the context through a shared reference only.
unsafe impl Send for Registration {}

/// The arrival and resume notifications of the source, held until the watch stops.
pub(super) struct Arrivals {
    interface: HCMNOTIFICATION,
    power: HPOWERNOTIFY,
    params: *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS,
    ctx: *mut WakeCtx,
}

// SAFETY: as for `Registration`: the raw pointers are the system's handles and our own boxes, used from one place at a time.
unsafe impl Send for Arrivals {}

/// The system's registrar.
pub(super) struct Cm;

/// The wide, NUL-terminated form of `text`.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The OS error of a configuration-manager code, or a plain error when it has none.
fn cm_error(code: u32) -> io::Error {
    // SAFETY: a plain function of its two integer arguments.
    let os = unsafe { CM_MapCrToWin32Err(code, 0) };
    if os == 0 {
        io::Error::other(format!("the configuration manager returned {code}"))
    } else {
        io::Error::from_raw_os_error(i32::try_from(os).unwrap_or(i32::MAX))
    }
}

/// The class and data of a device-handle event, mapped to the bit it means. `None` for a change that is not one of the
/// volume's (the system sends a few more).
fn bit_of(guid: &[u8]) -> Option<u8> {
    let data1 = u32::from_le_bytes(guid.get(0..4)?.try_into().ok()?);
    let data2 = u16::from_le_bytes(guid.get(4..6)?.try_into().ok()?);
    let data3 = u16::from_le_bytes(guid.get(6..8)?.try_into().ok()?);
    let mut data4 = [0u8; 8];
    data4.copy_from_slice(guid.get(8..16)?);
    let guid = GUID { data1, data2, data3, data4 };
    let is = |want: GUID| same_guid(&guid, &want);
    if is(GUID_IO_VOLUME_MOUNT) {
        Some(MOUNT)
    } else if is(GUID_IO_VOLUME_DISMOUNT) {
        Some(DISMOUNT)
    } else if is(GUID_IO_VOLUME_NAME_CHANGE) || is(GUID_IO_VOLUME_CHANGE) {
        Some(NAME_CHANGE)
    } else if is(GUID_IO_VOLUME_FVE_STATUS_CHANGE) {
        Some(FVE)
    } else {
        None
    }
}

/// Whether two GUIDs are the same (the vendored type has no `PartialEq`).
fn same_guid(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

/// The device-handle callback of one link. Never unwinds, never allocates, returns success.
///
/// # Safety
/// `context` is a live `LinkCtx` of its registration (the system calls it only while the registration lives), and `data`
/// is the system's event of `size` bytes.
unsafe extern "system" fn on_link(
    _notify: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    data: *const CM_NOTIFY_EVENT_DATA,
    size: u32,
) -> u32 {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if context.is_null() || data.is_null() || action != CM_NOTIFY_ACTION_DEVICECUSTOMEVENT {
            return;
        }
        // SAFETY: the system's event buffer holds `size` bytes for the call; the context is live (see the function's safety).
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), usize::try_from(size).unwrap_or(0)) };
        // SAFETY: see the function's safety: the context is its live `LinkCtx`.
        let ctx = unsafe { &*context.cast::<LinkCtx>() };
        if let Some((guid, _)) = facts::custom_event(bytes, size)
            && let Some(bit) = bit_of(guid)
        {
            (ctx.hit)(&ctx.key, bit);
        }
    }));
    SUCCESS
}

/// The interface callback: an arrival or a removal of a volume asks for a relist (the link is read then, not here).
///
/// # Safety
/// `context` is the live `WakeCtx` of the arrivals (the system calls it only while they live).
unsafe extern "system" fn on_interface(
    _notify: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    _data: *const CM_NOTIFY_EVENT_DATA,
    _size: u32,
) -> u32 {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if context.is_null()
            || !matches!(action, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL | CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL)
        {
            return;
        }
        // SAFETY: see the function's safety: the context is the live wake.
        let ctx = unsafe { &*context.cast::<WakeCtx>() };
        (ctx.wake)();
    }));
    SUCCESS
}

/// The resume callback: a resume may have changed any volume, so the next pass relists. Only the automatic resume is
/// acted on (the user's resume is followed by an automatic one).
///
/// # Safety
/// `context` is the live `WakeCtx` of the arrivals.
unsafe extern "system" fn on_power(context: *const c_void, kind: u32, _setting: *const c_void) -> u32 {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if context.is_null() || kind != PBT_APMRESUMEAUTOMATIC {
            return;
        }
        // SAFETY: see the function's safety: the context is the live wake.
        let ctx = unsafe { &*context.cast::<WakeCtx>() };
        (ctx.wake)();
    }));
    SUCCESS
}

/// A device property read as a string: its UTF-16 text up to the first NUL. Grows its buffer once when the system asks.
fn device_string(read: impl Fn(*mut u8, *mut u32) -> u32) -> Option<String> {
    let mut buf = vec![0u8; 512];
    for _ in 0..2 {
        let mut size = u32::try_from(buf.len()).ok()?;
        let cr = read(buf.as_mut_ptr(), &mut size);
        if cr == CR_BUFFER_SMALL {
            buf.resize(usize::try_from(size).ok()?, 0);
            continue;
        }
        if cr != CR_SUCCESS {
            return None;
        }
        let bytes = buf.get(..usize::try_from(size).ok()?.min(buf.len())).unwrap_or_default();
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .take_while(|&unit| unit != 0)
            .collect();
        return String::from_utf16(&units).ok();
    }
    None
}

/// The volume GUID paths and their device targets, read now: `(\\?\Volume{GUID}\, \Device\HarddiskVolumeN)`.
fn dos_names() -> io::Result<Vec<(String, String)>> {
    let mut name = vec![0u16; 64];
    let len = u32::try_from(name.len()).map_err(io::Error::other)?;
    // SAFETY: `name` is writable for its length.
    let find = unsafe { FindFirstVolumeW(name.as_mut_ptr(), len) };
    if find == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let mut out = Vec::new();
    let result = loop {
        let guid_units: Vec<u16> = name.iter().copied().take_while(|&unit| unit != 0).collect();
        let guid = String::from_utf16_lossy(&guid_units);
        // QueryDosDevice takes the name `Volume{GUID}`: the volume path without its `\\?\` prefix and trailing backslash.
        let dos = native::volume_name_of(&guid);
        match dos_target(dos) {
            Ok(target) => out.push((guid, target)),
            Err(error) => break Err(error),
        }
        // SAFETY: `find` is the open search; `name` is writable for its length.
        if unsafe { FindNextVolumeW(find, name.as_mut_ptr(), len) } == 0 {
            let error = io::Error::last_os_error();
            break if error.raw_os_error() == i32::try_from(ERROR_NO_MORE_FILES).ok() { Ok(out) } else { Err(error) };
        }
    };
    // SAFETY: `find` came from FindFirstVolumeW and is closed only here.
    unsafe { FindVolumeClose(find) };
    result
}

/// The first target string of a DOS name (`Volume{GUID}`), grown until it fits.
fn dos_target(dos: &str) -> io::Result<String> {
    let name = wide(dos);
    let mut buf = vec![0u16; 512];
    loop {
        let len = u32::try_from(buf.len()).map_err(io::Error::other)?;
        // SAFETY: `name` is NUL-terminated and `buf` is writable for `len` units.
        let written = unsafe { QueryDosDeviceW(name.as_ptr(), buf.as_mut_ptr(), len) };
        if written == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() == i32::try_from(ERROR_INSUFFICIENT_BUFFER).ok() {
                buf.resize(buf.len() * 2, 0);
                continue;
            }
            return Err(error);
        }
        let first: Vec<u16> = buf.iter().copied().take_while(|&unit| unit != 0).collect();
        return Ok(String::from_utf16_lossy(&first));
    }
}

impl Registrar for Cm {
    type Link = Registration;
    type Arrivals = Arrivals;

    fn arrivals(&self, wake: Wake) -> io::Result<Arrivals> {
        let ctx = Box::into_raw(Box::new(WakeCtx { wake }));
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: u32::try_from(std::mem::size_of::<CM_NOTIFY_FILTER>()).unwrap_or(0),
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            ..Default::default()
        };
        // The interface arm of the union is the one this filter type reads.
        filter.u.DeviceInterface.ClassGuid = GUID_DEVINTERFACE_VOLUME;
        let mut interface: HCMNOTIFICATION = std::ptr::null_mut();
        // SAFETY: the filter is a valid value; `ctx` lives until `end_arrivals` (after the unregister); `interface` is writable.
        let cr = unsafe { CM_Register_Notification(&filter, ctx.cast(), Some(on_interface), &mut interface) };
        if cr != CR_SUCCESS {
            // SAFETY: `ctx` came from `Box::into_raw` above and no callback can have it: nothing was registered.
            drop(unsafe { Box::from_raw(ctx) });
            return Err(cm_error(cr));
        }
        let params = Box::into_raw(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(on_power),
            Context: ctx.cast(),
        }));
        // SAFETY: `params` lives until `end_arrivals`; the power call copies or reads it during the call.
        // A failed resume registration is not fatal: arrivals and removals still come, and a resume is then only seen on the
        // next relist (`power` stays 0, and nothing is unregistered for it).
        let power = unsafe { RegisterSuspendResumeNotification(params.cast::<c_void>(), DEVICE_NOTIFY_CALLBACK) };
        Ok(Arrivals { interface, power, params, ctx })
    }

    fn end_arrivals(&self, arrivals: Arrivals) {
        // SAFETY: each handle was returned by the matching call and is unregistered once; the boxes are freed after the
        // system has stopped calling (the unregisters wait for calls in flight), unless an unregister failed, in which case
        // they are leaked: a callback could still reach them.
        let mut freed = true;
        if arrivals.power != 0 {
            // SAFETY: `power` is the handle the resume registration returned, and it is unregistered only here.
            freed &= unsafe { UnregisterSuspendResumeNotification(arrivals.power) } != 0;
        }
        // SAFETY: `interface` is the handle the arrivals registration returned, and it is unregistered only here.
        freed &= unsafe { CM_Unregister_Notification(arrivals.interface) } == CR_SUCCESS;
        if freed {
            // SAFETY: both calls returned, so no callback holds the context or the parameters.
            drop(unsafe { Box::from_raw(arrivals.ctx) });
            // SAFETY: as for the context above: no callback holds the parameters any more.
            drop(unsafe { Box::from_raw(arrivals.params) });
        }
    }

    fn present(&self) -> io::Result<Vec<String>> {
        loop {
            let mut len = 0u32;
            // SAFETY: `len` is a valid out-pointer; the interface GUID is a constant; a null device ID means all devices.
            let cr = unsafe {
                CM_Get_Device_Interface_List_SizeW(
                    &mut len,
                    &GUID_DEVINTERFACE_VOLUME,
                    std::ptr::null(),
                    CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
                )
            };
            if cr != CR_SUCCESS {
                return Err(cm_error(cr));
            }
            let mut buf = vec![0u16; usize::try_from(len).unwrap_or(0).max(1)];
            // SAFETY: `buf` is writable for `len` units.
            let cr = unsafe {
                CM_Get_Device_Interface_ListW(
                    &GUID_DEVINTERFACE_VOLUME,
                    std::ptr::null(),
                    buf.as_mut_ptr(),
                    len,
                    CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
                )
            };
            if cr == CR_BUFFER_SMALL {
                continue;
            }
            if cr != CR_SUCCESS {
                return Err(cm_error(cr));
            }
            // A multi-string: each link NUL-terminated, the list ended by an empty one.
            return Ok(buf
                .split(|&unit| unit == 0)
                .filter(|link| !link.is_empty())
                .map(String::from_utf16_lossy)
                .collect());
        }
    }

    fn register(&self, link: &str, hit: Hit) -> io::Result<Registration> {
        // Opened without access, so no file system is mounted and no prompt is raised; closed once the notification is made.
        let path = wide(link.trim_end_matches('\\'));
        // SAFETY: `path` is NUL-terminated; the other arguments are the documented plain values for an access-0 open.
        let handle = unsafe {
            CreateFileW(path.as_ptr(), 0, SHARE_ALL, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut())
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let ctx = Box::into_raw(Box::new(LinkCtx { key: facts::link_key(link), hit }));
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: u32::try_from(std::mem::size_of::<CM_NOTIFY_FILTER>()).unwrap_or(0),
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEHANDLE,
            ..Default::default()
        };
        // SAFETY: the handle arm is the one this filter type reads.
        filter.u.DeviceHandle.hTarget = handle;
        let mut notify: HCMNOTIFICATION = std::ptr::null_mut();
        // SAFETY: the filter names the open handle; `ctx` lives until `unregister` frees it; `notify` is writable.
        let cr = unsafe { CM_Register_Notification(&filter, ctx.cast(), Some(on_link), &mut notify) };
        // SAFETY: the notification (if made) no longer needs the handle, and the handle is ours to close.
        unsafe { CloseHandle(handle) };
        if cr != CR_SUCCESS {
            // SAFETY: nothing was registered with `ctx`, so no callback can hold it.
            drop(unsafe { Box::from_raw(ctx) });
            return Err(cm_error(cr));
        }
        Ok(Registration { notify, ctx })
    }

    fn unregister(&self, link: Registration) {
        // SAFETY: the notification came from `register`, is undone once, and waits for callbacks in flight. The context
        // is freed only after that, and only if the system confirms the undo; otherwise it is leaked.
        if unsafe { CM_Unregister_Notification(link.notify) } == CR_SUCCESS {
            // SAFETY: as above: no callback can hold the context once the undo has returned.
            drop(unsafe { Box::from_raw(link.ctx) });
        }
    }

    fn key_of(&self, link: &str) -> Option<ReadKey> {
        let link_w = wide(link);
        // The device's instance ID, then its node, then its physical name (`\Device\HarddiskVolumeN`).
        let instance = device_string(|buf, size| {
            let mut kind = 0u32;
            // SAFETY: `link_w` is NUL-terminated; the buffer and size are the caller's (see `device_string`).
            unsafe {
                CM_Get_Device_Interface_PropertyW(link_w.as_ptr(), &DEVPKEY_Device_InstanceId, &mut kind, buf, size, 0)
            }
        })?;
        let instance_w = wide(&instance);
        let mut node = 0u32;
        // SAFETY: `node` is a valid out-pointer; `instance_w` is NUL-terminated.
        if unsafe { CM_Locate_DevNodeW(&mut node, instance_w.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS {
            return None;
        }
        let pdo = device_string(|buf, size| {
            let mut kind = 0u32;
            // SAFETY: the node was located above; the buffer and size are the caller's.
            unsafe { CM_Get_DevNode_PropertyW(node, &DEVPKEY_Device_PDOName, &mut kind, buf, size, 0) }
        })?;
        let guid = facts::volume_of(&pdo, &dos_names().ok()?)?;
        Some(ReadKey::volume_guid(&guid))
    }
}

/// The Windows source of volume events.
pub(super) struct Source;

impl MountSource for Source {
    fn watch(&self, sink: Sink) -> io::Result<Box<dyn Watching>> {
        windows_watch::start(Cm, sink, Backoff::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_events_map_to_their_bits() {
        let bytes = |g: GUID| {
            let mut out = Vec::new();
            out.extend_from_slice(&g.data1.to_le_bytes());
            out.extend_from_slice(&g.data2.to_le_bytes());
            out.extend_from_slice(&g.data3.to_le_bytes());
            out.extend_from_slice(&g.data4);
            out
        };
        assert_eq!(bit_of(&bytes(GUID_IO_VOLUME_MOUNT)), Some(MOUNT));
        assert_eq!(bit_of(&bytes(GUID_IO_VOLUME_DISMOUNT)), Some(DISMOUNT));
        assert_eq!(bit_of(&bytes(GUID_IO_VOLUME_NAME_CHANGE)), Some(NAME_CHANGE));
        assert_eq!(bit_of(&bytes(GUID_IO_VOLUME_FVE_STATUS_CHANGE)), Some(FVE));
        assert_eq!(bit_of(&bytes(GUID_DEVINTERFACE_VOLUME)), None, "not a volume change");
        assert_eq!(bit_of(&[0u8; 4]), None, "too short to be a GUID");
    }

    /// The real system, unelevated: the source starts (its arrivals and resume registrations are made), reads the present
    /// links, and stops, undoing everything it made. No device is changed.
    #[test]
    fn the_system_source_starts_lists_and_stops_unelevated() {
        let listed = Cm.present().expect("the volume interface list is readable unelevated");
        assert!(listed.iter().all(|link| !link.is_empty()), "no empty link in the list");
        let (sink, _events): (Sink, _) = {
            let out = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let sink_out = std::sync::Arc::clone(&out);
            (std::sync::Arc::new(move |event| sink_out.lock().unwrap().push(event)), out)
        };
        let mut watch = Source.watch(sink).expect("the arrivals start unelevated");
        assert!(watch.stop());
        assert!(!watch.stop());
    }
}
