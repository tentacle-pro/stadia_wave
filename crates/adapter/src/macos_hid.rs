//! Non-exclusive macOS IOKit HID Feature Report (`0xF0`) helper for Gamepad (DS4) mode.
//!
//! Unlike `hidapi::HidApi::open_device`, this opens `IOHIDDeviceRef` with
//! `kIOHIDOptionsTypeNone` and NEVER schedules input-report callbacks on any
//! `CFRunLoop`. That guarantees:
//!   1. Games and browsers (`hardwaretester.com/gamepad`) keep full DS4 input.
//!   2. Zero `CFRunLoop` / Mach-port teardown races (`SIGSEGV`).

use std::ffi::{CStr, c_char, c_void};
use std::ptr;

use anyhow::{Result, bail};

type CFTypeRef = *const c_void;
type CFAllocatorRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFSetRef = *const c_void;
type CFNumberRef = *const c_void;
type IOHIDManagerRef = *mut c_void;
type IOHIDDeviceRef = *mut c_void;
type IOReturn = i32;
type CFIndex = isize;

const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_CF_NUMBER_SINT32_TYPE: i32 = 3;
const K_IO_HID_OPTIONS_TYPE_NONE: u32 = 0;
const K_IO_HID_REPORT_TYPE_FEATURE: i32 = 2;
const K_IO_RETURN_SUCCESS: IOReturn = 0;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDManagerCreate(allocator: CFAllocatorRef, options: u32) -> IOHIDManagerRef;
    fn IOHIDManagerSetDeviceMatching(manager: IOHIDManagerRef, matching: CFDictionaryRef);
    fn IOHIDManagerCopyDevices(manager: IOHIDManagerRef) -> CFSetRef;

    fn IOHIDDeviceGetProperty(device: IOHIDDeviceRef, key: CFStringRef) -> CFTypeRef;
    fn IOHIDDeviceOpen(device: IOHIDDeviceRef, options: u32) -> IOReturn;
    fn IOHIDDeviceClose(device: IOHIDDeviceRef, options: u32) -> IOReturn;
    fn IOHIDDeviceGetReport(
        device: IOHIDDeviceRef,
        report_type: i32,
        report_id: CFIndex,
        report: *mut u8,
        report_length: *mut CFIndex,
    ) -> IOReturn;
    fn IOHIDDeviceSetReport(
        device: IOHIDDeviceRef,
        report_type: i32,
        report_id: CFIndex,
        report: *const u8,
        report_length: CFIndex,
    ) -> IOReturn;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;

    fn CFRelease(cf: CFTypeRef);
    fn CFSetGetCount(the_set: CFSetRef) -> CFIndex;
    fn CFSetGetValues(the_set: CFSetRef, values: *mut *const c_void);
    fn CFStringCreateWithCString(
        alloc: CFAllocatorRef,
        c_str: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: u32,
    ) -> bool;
    fn CFNumberCreate(
        allocator: CFAllocatorRef,
        the_type: i32,
        value_ptr: *const c_void,
    ) -> CFNumberRef;
    fn CFDictionaryCreate(
        allocator: CFAllocatorRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        num_values: CFIndex,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFDictionaryRef;
}

unsafe fn cf_str(s: &CStr) -> CFStringRef {
    unsafe { CFStringCreateWithCString(ptr::null(), s.as_ptr(), K_CF_STRING_ENCODING_UTF8) }
}

unsafe fn get_str_prop(dev: IOHIDDeviceRef, key: &CStr) -> Option<String> {
    unsafe {
        let k = cf_str(key);
        if k.is_null() {
            return None;
        }
        let val = IOHIDDeviceGetProperty(dev, k);
        CFRelease(k);
        if val.is_null() {
            return None;
        }
        let mut buf = [0u8; 256];
        if CFStringGetCString(
            val,
            buf.as_mut_ptr() as *mut c_char,
            buf.len() as CFIndex,
            K_CF_STRING_ENCODING_UTF8,
        ) {
            let cstr = CStr::from_ptr(buf.as_ptr() as *const c_char);
            Some(cstr.to_string_lossy().into_owned())
        } else {
            None
        }
    }
}

fn with_stadiawave_ds4<T>(
    vid: u16,
    pid: u16,
    f: impl FnOnce(IOHIDDeviceRef) -> Result<T>,
) -> Result<T> {
    unsafe {
        let mgr = IOHIDManagerCreate(ptr::null(), K_IO_HID_OPTIONS_TYPE_NONE);
        if mgr.is_null() {
            bail!("IOHIDManagerCreate failed");
        }

        // Match ONLY the target VID/PID (never pass NULL, which matches keyboards and triggers
        // macOS TCC kIOReturnNotPermitted 0xe00002e2 when Input Monitoring/Accessibility is off).
        let k_vid = cf_str(c"VendorID");
        let k_pid = cf_str(c"ProductID");
        let v_vid_val = vid as i32;
        let v_pid_val = pid as i32;
        let v_vid = CFNumberCreate(
            ptr::null(),
            K_CF_NUMBER_SINT32_TYPE,
            &v_vid_val as *const i32 as *const c_void,
        );
        let v_pid = CFNumberCreate(
            ptr::null(),
            K_CF_NUMBER_SINT32_TYPE,
            &v_pid_val as *const i32 as *const c_void,
        );
        let keys = [k_vid, k_pid];
        let vals = [v_vid as CFTypeRef, v_pid as CFTypeRef];
        let matching = CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            vals.as_ptr(),
            2,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        IOHIDManagerSetDeviceMatching(mgr, matching);
        if !matching.is_null() {
            CFRelease(matching);
        }
        if !k_vid.is_null() {
            CFRelease(k_vid);
        }
        if !k_pid.is_null() {
            CFRelease(k_pid);
        }
        if !v_vid.is_null() {
            CFRelease(v_vid);
        }
        if !v_pid.is_null() {
            CFRelease(v_pid);
        }

        let set = IOHIDManagerCopyDevices(mgr);
        let mut matched: Option<IOHIDDeviceRef> = None;
        if !set.is_null() {
            let count = CFSetGetCount(set) as usize;
            let mut vals = vec![ptr::null::<c_void>(); count];
            if count > 0 {
                CFSetGetValues(set, vals.as_mut_ptr());
            }
            for raw in vals {
                let dev = raw as IOHIDDeviceRef;
                let prod = get_str_prop(dev, c"Product").unwrap_or_default();
                let mfg = get_str_prop(dev, c"Manufacturer").unwrap_or_default();
                if prod.contains("StadiaWave") || mfg.contains("StadiaWave") {
                    matched = Some(dev);
                    break;
                }
            }
        }

        let result = match matched {
            Some(dev) => {
                let open_rc = IOHIDDeviceOpen(dev, K_IO_HID_OPTIONS_TYPE_NONE);
                if open_rc != K_IO_RETURN_SUCCESS {
                    Err(anyhow::anyhow!("IOHIDDeviceOpen failed: 0x{:08x}", open_rc))
                } else {
                    let res = f(dev);
                    IOHIDDeviceClose(dev, K_IO_HID_OPTIONS_TYPE_NONE);
                    res
                }
            }
            None => Err(anyhow::anyhow!("未找到 StadiaWave DS4 适配器")),
        };

        if !set.is_null() {
            CFRelease(set);
        }
        CFRelease(mgr);
        result
    }
}

/// Read Feature Report `report_id` (64 bytes, report_id at byte 0) non-exclusively.
pub fn get_feature_report(vid: u16, pid: u16, report_id: u8) -> Result<Vec<u8>> {
    with_stadiawave_ds4(vid, pid, |dev| unsafe {
        let mut buf = [0u8; 64];
        buf[0] = report_id;
        let mut len = buf.len() as CFIndex;
        let rc = IOHIDDeviceGetReport(
            dev,
            K_IO_HID_REPORT_TYPE_FEATURE,
            report_id as CFIndex,
            buf.as_mut_ptr(),
            &mut len,
        );
        if rc != K_IO_RETURN_SUCCESS {
            bail!(
                "IOHIDDeviceGetReport(0x{:02X}) failed: 0x{:08x}",
                report_id,
                rc
            );
        }
        let n = (len as usize).min(buf.len());
        Ok(buf[..n].to_vec())
    })
}

/// Write Feature Report `report_id` (data[0] == report_id) non-exclusively.
pub fn set_feature_report(vid: u16, pid: u16, report_id: u8, data: &[u8]) -> Result<()> {
    with_stadiawave_ds4(vid, pid, |dev| unsafe {
        let rc = IOHIDDeviceSetReport(
            dev,
            K_IO_HID_REPORT_TYPE_FEATURE,
            report_id as CFIndex,
            data.as_ptr(),
            data.len() as CFIndex,
        );
        if rc != K_IO_RETURN_SUCCESS {
            bail!(
                "IOHIDDeviceSetReport(0x{:02X}) failed: 0x{:08x}",
                report_id,
                rc
            );
        }
        Ok(())
    })
}

/// Write then immediately read Feature Report `report_id` within a single non-exclusive open/close.
pub fn exchange_feature_report(vid: u16, pid: u16, report_id: u8, req: &[u8]) -> Result<Vec<u8>> {
    with_stadiawave_ds4(vid, pid, |dev| unsafe {
        let rc = IOHIDDeviceSetReport(
            dev,
            K_IO_HID_REPORT_TYPE_FEATURE,
            report_id as CFIndex,
            req.as_ptr(),
            req.len() as CFIndex,
        );
        if rc != K_IO_RETURN_SUCCESS {
            bail!(
                "IOHIDDeviceSetReport(0x{:02X}) failed: 0x{:08x}",
                report_id,
                rc
            );
        }
        let mut buf = [0u8; 64];
        buf[0] = report_id;
        let mut len = buf.len() as CFIndex;
        let rc = IOHIDDeviceGetReport(
            dev,
            K_IO_HID_REPORT_TYPE_FEATURE,
            report_id as CFIndex,
            buf.as_mut_ptr(),
            &mut len,
        );
        if rc != K_IO_RETURN_SUCCESS {
            bail!(
                "IOHIDDeviceGetReport(0x{:02X}) failed: 0x{:08x}",
                report_id,
                rc
            );
        }
        let n = (len as usize).min(buf.len());
        Ok(buf[..n].to_vec())
    })
}
