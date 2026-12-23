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

use super::types::{MountSource, ReadKey, Sink, Watching};
use super::windows_facts as facts;
use super::windows_watch::{self, DISMOUNT, FVE, Hit, MOUNT, NAME_CHANGE, Registrar, Wake};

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

/// What a callback's catch found. A callback that panicked is counted: the panic must not unwind into the system, and the
/// failure is the one thing it leaves to report. (This runs only on a panic, which is not the callbacks' normal path.)
fn callback_outcome(outcome: std::thread::Result<()>) {
    if outcome.is_err() {
        crate::diag::failure("mount_callback_panicked", "a device notification callback panicked");
    }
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
    callback_outcome(catch_unwind(AssertUnwindSafe(|| {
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
    })));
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
    callback_outcome(catch_unwind(AssertUnwindSafe(|| {
        if context.is_null()
            || !matches!(action, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL | CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL)
        {
            return;
        }
        // SAFETY: see the function's safety: the context is the live wake.
        let ctx = unsafe { &*context.cast::<WakeCtx>() };
        (ctx.wake)();
    })));
    SUCCESS
}

/// The resume callback: a resume may have changed any volume, so the next pass relists. Only the automatic resume is
/// acted on (the user's resume is followed by an automatic one).
///
/// # Safety
/// `context` is the live `WakeCtx` of the arrivals.
unsafe extern "system" fn on_power(context: *const c_void, kind: u32, _setting: *const c_void) -> u32 {
    callback_outcome(catch_unwind(AssertUnwindSafe(|| {
        if context.is_null() || kind != PBT_APMRESUMEAUTOMATIC {
            return;
        }
        // SAFETY: see the function's safety: the context is the live wake.
        let ctx = unsafe { &*context.cast::<WakeCtx>() };
        (ctx.wake)();
    })));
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
    if unsafe { FindVolumeClose(find) } == 0 {
        crate::diag::failure("find_volume_close", &io::Error::last_os_error().to_string());
    }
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
        // Each handle was returned by the matching call and is unregistered once; the boxes are freed after the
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
        // The handle arm is the one this filter type reads.
        filter.u.DeviceHandle.hTarget = handle;
        let mut notify: HCMNOTIFICATION = std::ptr::null_mut();
        // SAFETY: the filter names the open handle; `ctx` lives until `unregister` frees it; `notify` is writable.
        let cr = unsafe { CM_Register_Notification(&filter, ctx.cast(), Some(on_link), &mut notify) };
        // SAFETY: the notification (if made) no longer needs the handle, and the handle is ours to close.
        if unsafe { CloseHandle(handle) } == 0 {
            crate::diag::failure("close_link_handle", &io::Error::last_os_error().to_string());
        }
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
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
    use std::time::{Duration, Instant};

    use pg_model::meter::Counter;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PBT_APMRESUMESUSPEND, PBT_APMSUSPEND};

    use super::super::types::{Event, EventKind};
    use super::*;
    use crate::testing::{self, windows};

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
        watch.stop().expect("the watch stops");
        watch.stop().expect("a second stop does nothing and is not an error");
    }

    /// How long a system-driven step may take: a volume's key is read after a few retries with the backoff.
    const SYSTEM_WAIT: Duration = Duration::from_secs(120);

    /// The elevated tests take this in turn. Each one's new volume is found by a diff of the system's volume list, which
    /// another test's attach would change.
    static ELEVATED: Mutex<()> = Mutex::new(());

    /// The events a real watch reports, and the sink that records them.
    fn recorder() -> (Sink, Arc<Mutex<Vec<Event>>>) {
        let out = Arc::new(Mutex::new(Vec::new()));
        let sink_out = Arc::clone(&out);
        (Arc::new(move |event| sink_out.lock().unwrap_or_else(PoisonError::into_inner).push(event)), out)
    }

    /// Polls `poll` until it answers, for at most [`SYSTEM_WAIT`]. A test that never sees its answer fails with `what`.
    fn wait_for<T>(what: &str, mut poll: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + SYSTEM_WAIT;
        loop {
            if let Some(found) = poll() {
                return found;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Waits until an event at or after index `from` satisfies `want`.
    fn event_after(out: &Mutex<Vec<Event>>, from: usize, what: &str, want: impl Fn(&Event) -> bool) {
        wait_for(what, || {
            let events = out.lock().unwrap_or_else(PoisonError::into_inner);
            events.iter().skip(from).any(&want).then_some(())
        });
    }

    /// How many events the recorder holds now.
    fn count(out: &Mutex<Vec<Event>>) -> usize {
        out.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    /// The `\\?\Volume{GUID}\` names the system lists now, as the watch's keys spell them.
    fn volume_guids() -> BTreeSet<String> {
        dos_names().expect("the volume names are listed").into_iter().map(|(guid, _)| guid).collect()
    }

    /// The `Volume{GUID}` link of the Windows folder's volume: `SystemRoot` names it on every Windows install.
    fn windows_volume() -> String {
        let root = std::env::var_os("SystemRoot").expect("SystemRoot is set on Windows");
        windows::volume_name_of_path(Path::new(&root)).expect("the Windows folder's volume")
    }

    /// `key_of` is the link-to-volume map: each device link the system lists maps to a volume the system lists, the same
    /// way twice. The Windows folder's volume is among them (found by its path, not a drive letter). The links are the
    /// system's own list, read unelevated.
    #[test]
    fn key_of_maps_each_listed_link_to_a_listed_volume() {
        let listed: Vec<ReadKey> = volume_guids().iter().map(|guid| ReadKey::volume_guid(guid)).collect();
        let links = Cm.present().expect("the volume links are listed unelevated");
        let mapped: Vec<Option<ReadKey>> = links.iter().map(|link| Cm.key_of(link)).collect();
        for (link, key) in links.iter().zip(&mapped) {
            assert_eq!(&Cm.key_of(link), key, "{link} maps to the same volume twice");
            if let Some(key) = key {
                assert!(listed.contains(key), "{link} maps to a volume the system does not list");
            }
        }
        let windows = ReadKey::volume_guid(&windows_volume());
        assert!(mapped.contains(&Some(windows)), "the Windows folder's volume is mapped");
    }

    /// The system's power callback: a resume is acted on only when it is the automatic one, and then it wakes the helper to
    /// relist. The helper's identity reads are not part of the callback, so the callback makes none.
    #[test]
    fn an_automatic_resume_relists_and_reads_no_identity() {
        let counting = Arc::new(Counting::default());
        let (sink, out) = recorder();
        let mut watch = windows_watch::start(Arc::clone(&counting), sink, quick()).expect("the fake arrivals start");
        wait_for("the start's listing and arrival", || (count(&out) == 1).then_some(()));
        let listings = counting.listings.get();
        let identities = counting.identities.get();
        let wake =
            counting.wake.lock().unwrap_or_else(PoisonError::into_inner).clone().expect("the arrivals were started");
        let ctx = WakeCtx { wake };
        // SAFETY: `ctx` lives for the call, and the callback reads its context as a `WakeCtx` and nothing else.
        let answer =
            unsafe { on_power(std::ptr::from_ref(&ctx).cast::<c_void>(), PBT_APMRESUMEAUTOMATIC, std::ptr::null()) };
        assert_eq!(answer, SUCCESS);
        wait_for("the resume's relist", || (counting.listings.get() > listings).then_some(()));
        assert_eq!(counting.identities.get(), identities, "the resume reads no identity");
        watch.stop().expect("the watch stops");
    }

    /// The suspend and the user's resume are not acted on: they do not wake the helper, so nothing is relisted.
    #[test]
    fn only_the_automatic_resume_wakes_the_helper() {
        let counting = Arc::new(Counting::default());
        let (sink, out) = recorder();
        let mut watch = windows_watch::start(Arc::clone(&counting), sink, quick()).expect("the fake arrivals start");
        wait_for("the start's listing and arrival", || (count(&out) == 1).then_some(()));
        let wake =
            counting.wake.lock().unwrap_or_else(PoisonError::into_inner).clone().expect("the arrivals were started");
        let ctx = WakeCtx { wake };
        let listings = counting.listings.get();
        for kind in [PBT_APMSUSPEND, PBT_APMRESUMESUSPEND] {
            // SAFETY: as in the test above: `ctx` lives for the call and is read as a `WakeCtx`.
            let answer = unsafe { on_power(std::ptr::from_ref(&ctx).cast::<c_void>(), kind, std::ptr::null()) };
            assert_eq!(answer, SUCCESS);
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(counting.listings.get(), listings, "neither the suspend nor the user's resume relists");
        watch.stop().expect("the watch stops");
    }

    /// Takes the elevated lock. A poisoned lock (an earlier elevated test failed) is still a lock.
    fn serial() -> MutexGuard<'static, ()> {
        ELEVATED.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The volume an attach made: the one listed now that was not listed before it. Waits for the system to list it.
    fn new_volume(before: &BTreeSet<String>) -> String {
        wait_for("the attached disk's volume to be listed", || volume_guids().difference(before).next().cloned())
    }

    /// Attaching a virtual disk is reported by the real source: the volume the attach made arrives with its own key (the
    /// arrival that reads the key, or a mount event on it), and detaching it is a removal.
    ///
    /// Elevated only, so it is `#[ignore]`d. Run from an elevated shell with
    /// `cargo test -p pg-platform -- --ignored elevated`; it compiles everywhere `cargo test -p pg-platform --no-run` does.
    #[test]
    #[ignore = "elevated shell: cargo test -p pg-platform -- --ignored elevated"]
    fn elevated_attach_is_reported_by_the_source_windows() {
        let _serial = serial();
        let dir = testing::run_folder("scratch_platform", "vhd-attach").expect("a scratch folder");
        let vhd_path = dir.join("attach.vhd");
        let (sink, out) = recorder();
        let mut watch = Source.watch(sink).expect("the real source starts on an elevated shell");
        let before = volume_guids();
        windows::diskpart(&dir, "attach", &windows::make_script(&vhd_path)).expect("the disk is made and attached");
        let attached = windows::Attached::new(&dir, &vhd_path);
        let key = ReadKey::volume_guid(&new_volume(&before));
        event_after(&out, 0, "the attached volume's arrival or mount, with its key", |event| {
            event.key.as_ref() == Some(&key) && matches!(event.kind, EventKind::Arrival | EventKind::Mount)
        });
        let from = count(&out);
        drop(attached);
        event_after(&out, from, "the detached volume's removal", |event| event.kind == EventKind::Removal);
        watch.stop().expect("the watch stops");
        crate::testing::remove_tree(&dir);
    }

    /// A drive letter assigned to an attached volume, and removed again, is each reported as a name change under the
    /// volume's key. The letter is the first free one, so no drive in use is touched.
    ///
    /// Elevated only: `cargo test -p pg-platform -- --ignored elevated` from an elevated shell.
    #[test]
    #[ignore = "elevated shell: cargo test -p pg-platform -- --ignored elevated"]
    fn elevated_drive_letter_assign_and_remove_are_reported_windows() {
        let _serial = serial();
        let dir = testing::run_folder("scratch_platform", "vhd-letter").expect("a scratch folder");
        let vhd_path = dir.join("letter.vhd");
        let (sink, out) = recorder();
        let mut watch = Source.watch(sink).expect("the real source starts on an elevated shell");
        let before = volume_guids();
        windows::diskpart(&dir, "letter-make", &windows::make_script(&vhd_path))
            .expect("the disk is made and attached");
        let attached = windows::Attached::new(&dir, &vhd_path);
        let guid = new_volume(&before);
        let key = ReadKey::volume_guid(&guid);
        // The volume's link is registered once its arrival is reported, so the letter's changes are heard after that.
        event_after(&out, 0, "the volume's arrival, with its key", |event| {
            event.key.as_ref() == Some(&key) && matches!(event.kind, EventKind::Arrival | EventKind::Mount)
        });
        let letter = windows::free_letter().expect("a free drive letter");
        let root = PathBuf::from(format!("{letter}:\\"));

        let from = count(&out);
        windows::diskpart(&dir, "letter-assign", &windows::on_partition(&vhd_path, &format!("assign letter={letter}")))
            .expect("the letter is assigned");
        event_after(&out, from, "the letter's name change, under the volume's key", |event| {
            event.kind == EventKind::NameChange && event.key.as_ref() == Some(&key)
        });
        assert!(
            windows::volume_name_of_path(&root).is_ok_and(|name| name.eq_ignore_ascii_case(&guid)),
            "the letter is on the attached volume"
        );

        let from = count(&out);
        windows::diskpart(&dir, "letter-remove", &windows::on_partition(&vhd_path, &format!("remove letter={letter}")))
            .expect("the letter is removed");
        event_after(&out, from, "the letter's removal as a name change, under the volume's key", |event| {
            event.kind == EventKind::NameChange && event.key.as_ref() == Some(&key)
        });
        assert!(
            windows::volume_name_of_path(&root).map_or(true, |name| !name.eq_ignore_ascii_case(&guid)),
            "the letter no longer names the attached volume"
        );

        drop(attached);
        watch.stop().expect("the watch stops");
        crate::testing::remove_tree(&dir);
    }

    /// A folder mount assigned to an attached volume, and removed again, is each reported as a name change under the
    /// volume's key. The mount folder is made here, empty, and it is the only thing the test touches on the host.
    ///
    /// Elevated only: `cargo test -p pg-platform -- --ignored elevated` from an elevated shell.
    #[test]
    #[ignore = "elevated shell: cargo test -p pg-platform -- --ignored elevated"]
    fn elevated_folder_mount_assign_and_remove_are_reported_windows() {
        let _serial = serial();
        let dir = testing::run_folder("scratch_platform", "vhd-mount").expect("a scratch folder");
        let vhd_path = dir.join("mount.vhd");
        let mount = dir.join("mnt");
        std::fs::create_dir_all(&mount).expect("the mount folder");
        let (sink, out) = recorder();
        let mut watch = Source.watch(sink).expect("the real source starts on an elevated shell");
        let before = volume_guids();
        windows::diskpart(&dir, "mount-make", &windows::make_script(&vhd_path)).expect("the disk is made and attached");
        let attached = windows::Attached::new(&dir, &vhd_path);
        let guid = new_volume(&before);
        let key = ReadKey::volume_guid(&guid);
        event_after(&out, 0, "the volume's arrival, with its key", |event| {
            event.key.as_ref() == Some(&key) && matches!(event.kind, EventKind::Arrival | EventKind::Mount)
        });

        let from = count(&out);
        let assign = windows::on_partition(&vhd_path, &format!("assign mount=\"{}\"", mount.display()));
        windows::diskpart(&dir, "mount-assign", &assign).expect("the folder mount is assigned");
        event_after(&out, from, "the folder mount's name change, under the volume's key", |event| {
            event.kind == EventKind::NameChange && event.key.as_ref() == Some(&key)
        });
        assert!(
            windows::volume_name_of_path(&mount).is_ok_and(|name| name.eq_ignore_ascii_case(&guid)),
            "the folder shows the attached volume"
        );

        let from = count(&out);
        let remove = windows::on_partition(&vhd_path, &format!("remove mount=\"{}\"", mount.display()));
        windows::diskpart(&dir, "mount-remove", &remove).expect("the folder mount is removed");
        event_after(&out, from, "the folder mount's removal as a name change, under the volume's key", |event| {
            event.kind == EventKind::NameChange && event.key.as_ref() == Some(&key)
        });

        drop(attached);
        watch.stop().expect("the watch stops");
        crate::testing::remove_tree(&dir);
    }

    /// A fake registrar that counts what the engine asks of the system, and keeps the wake its arrivals were given.
    #[derive(Default)]
    struct Counting {
        wake: Mutex<Option<Wake>>,
        listings: Counter,
        identities: Counter,
    }

    impl Registrar for Arc<Counting> {
        type Link = ();
        type Arrivals = ();

        fn arrivals(&self, wake: Wake) -> io::Result<()> {
            *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
            Ok(())
        }

        fn end_arrivals(&self, _: ()) {}

        fn present(&self) -> io::Result<Vec<String>> {
            self.listings.add(1);
            Ok(vec![r"\\?\STORAGE#Volume#1".to_string()])
        }

        fn register(&self, _: &str, _: Hit) -> io::Result<()> {
            Ok(())
        }

        fn unregister(&self, _: ()) {}

        fn key_of(&self, _: &str) -> Option<ReadKey> {
            self.identities.add(1);
            Some(ReadKey::volume_guid(r"\\?\Volume{1}\"))
        }
    }

    /// A short backoff for the fake, so a retry (none is needed here) would not wait long.
    fn quick() -> Backoff {
        Backoff::new(Duration::from_millis(1), Duration::from_millis(2))
    }
}
