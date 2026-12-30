#[cfg(any(target_os = "macos", target_os = "windows"))]
use anyhow::Context;
use anyhow::{Result, bail, ensure};
#[cfg(target_os = "macos")]
use objc2::{MainThreadMarker, rc::autoreleasepool};
#[cfg(target_os = "macos")]
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSApplicationActivationPolicy, NSPasteboard,
    NSPasteboardTypeString, NSRunningApplication, NSWorkspace,
};
#[cfg(target_os = "macos")]
use objc2_core_graphics::{CGEvent, CGEventFlags};
#[cfg(target_os = "macos")]
use objc2_foundation::NSString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use tokio::sync::mpsc;

use crate::network::Command;

static HW_HID_TX: OnceLock<mpsc::UnboundedSender<Command>> = OnceLock::new();
static HW_HID_ACTIVE: AtomicBool = AtomicBool::new(false);
static HW_MOUSE_BUTTONS: AtomicU8 = AtomicU8::new(0);
static HW_MOUSE_REM: Mutex<(f64, f64)> = Mutex::new((0.0, 0.0));
static HW_SCROLL_REM: Mutex<(f64, f64)> = Mutex::new((0.0, 0.0));
#[cfg(not(test))]
static HW_LAST_SCROLL_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);
#[cfg(not(test))]
const HW_SCROLL_PIXELS_PER_DETENT: f64 = 40.0;
#[cfg(not(test))]
const HW_SCROLL_MIN_INTERVAL_MS: u128 = 22;

pub fn set_hardware_hid_sender(tx: mpsc::UnboundedSender<Command>) {
    let _ = HW_HID_TX.set(tx);
}

pub fn set_hardware_hid_active(active: bool) {
    HW_HID_ACTIVE.store(active, Ordering::Relaxed);
    if !active {
        HW_MOUSE_BUTTONS.store(0, Ordering::Relaxed);
        if let Ok(mut rem) = HW_MOUSE_REM.lock() {
            *rem = (0.0, 0.0);
        }
        if let Ok(mut rem) = HW_SCROLL_REM.lock() {
            *rem = (0.0, 0.0);
        }
    }
}

pub fn hardware_hid_active() -> bool {
    HW_HID_ACTIVE.load(Ordering::Relaxed)
}

pub fn requeue_command(cmd: Command) -> Result<(), Command> {
    if let Some(tx) = HW_HID_TX.get() {
        tx.send(cmd).map_err(|e| e.0)
    } else {
        Err(cmd)
    }
}

fn send_hw_keyboard(modifiers: u8, keys: [u8; 6]) -> bool {
    if !hardware_hid_active() {
        return false;
    }
    HW_HID_TX
        .get()
        .is_some_and(|tx| tx.send(Command::HidKeyboard { modifiers, keys }).is_ok())
}

#[cfg(not(test))]
fn send_hw_mouse(buttons: u8, dx: i8, dy: i8, wheel: i8, pan: i8) -> bool {
    if !hardware_hid_active() {
        return false;
    }
    HW_HID_TX.get().is_some_and(|tx| {
        tx.send(Command::HidMouse {
            buttons,
            dx,
            dy,
            wheel,
            pan,
        })
        .is_ok()
    })
}

#[cfg(not(test))]
fn mac_keycode_to_hid_modifier(code: u16) -> u8 {
    match code {
        59 => 0x01, // Left Control
        56 => 0x02, // Left Shift
        58 => 0x04, // Left Option/Alt
        55 => 0x08, // Left Command/GUI
        62 => 0x10, // Right Control
        60 => 0x20, // Right Shift
        61 => 0x40, // Right Option/Alt
        54 => 0x80, // Right Command/GUI
        _ => 0,
    }
}

fn mac_keycode_to_hid_usage(code: u16) -> Option<u8> {
    let usage = match code {
        0 => 0x04,   // A
        11 => 0x05,  // B
        8 => 0x06,   // C
        2 => 0x07,   // D
        14 => 0x08,  // E
        3 => 0x09,   // F
        5 => 0x0A,   // G
        4 => 0x0B,   // H
        34 => 0x0C,  // I
        38 => 0x0D,  // J
        40 => 0x0E,  // K
        37 => 0x0F,  // L
        46 => 0x10,  // M
        45 => 0x11,  // N
        31 => 0x12,  // O
        35 => 0x13,  // P
        12 => 0x14,  // Q
        15 => 0x15,  // R
        1 => 0x16,   // S
        17 => 0x17,  // T
        32 => 0x18,  // U
        9 => 0x19,   // V
        13 => 0x1A,  // W
        7 => 0x1B,   // X
        16 => 0x1C,  // Y
        6 => 0x1D,   // Z
        18 => 0x1E,  // 1
        19 => 0x1F,  // 2
        20 => 0x20,  // 3
        21 => 0x21,  // 4
        23 => 0x22,  // 5
        22 => 0x23,  // 6
        26 => 0x24,  // 7
        28 => 0x25,  // 8
        25 => 0x26,  // 9
        29 => 0x27,  // 0
        36 => 0x28,  // Return
        53 => 0x29,  // Escape
        51 => 0x2A,  // Backspace
        48 => 0x2B,  // Tab
        49 => 0x2C,  // Space
        27 => 0x2D,  // -
        24 => 0x2E,  // =
        33 => 0x2F,  // [
        30 => 0x30,  // ]
        42 => 0x31,  // \
        41 => 0x33,  // ;
        39 => 0x34,  // '
        50 => 0x35,  // `
        43 => 0x36,  // ,
        47 => 0x37,  // .
        44 => 0x38,  // /
        57 => 0x39,  // CapsLock
        122 => 0x3A, // F1
        120 => 0x3B, // F2
        99 => 0x3C,  // F3
        118 => 0x3D, // F4
        96 => 0x3E,  // F5
        97 => 0x3F,  // F6
        98 => 0x40,  // F7
        100 => 0x41, // F8
        101 => 0x42, // F9
        109 => 0x43, // F10
        103 => 0x44, // F11
        111 => 0x45, // F12
        115 => 0x4A, // Home
        116 => 0x4B, // PageUp
        117 => 0x4C, // ForwardDelete
        119 => 0x4D, // End
        121 => 0x4E, // PageDown
        124 => 0x4F, // RightArrow
        123 => 0x50, // LeftArrow
        125 => 0x51, // DownArrow
        126 => 0x52, // UpArrow
        _ => return None,
    };
    Some(usage)
}

/// Resolve the display of the foreground window without activating Companion.
pub fn focused_display(
    displays: &[nsh_core::desktop::Display],
) -> Option<&nsh_core::desktop::Display> {
    #[cfg(target_os = "macos")]
    {
        let rect = focused_window_bounds()?;
        displays
            .iter()
            .filter_map(|display| {
                let bounds = display.bounds;
                let left = f64::from(bounds.origin.x.0);
                let top = f64::from(bounds.origin.y.0);
                let right = left + f64::from(bounds.size.width.0);
                let bottom = top + f64::from(bounds.size.height.0);
                let width = right.min(rect.origin.x + rect.size.width) - left.max(rect.origin.x);
                let height = bottom.min(rect.origin.y + rect.size.height) - top.max(rect.origin.y);
                (width > 0.0 && height > 0.0).then_some((display, width * height))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(display, _)| display)
    }
    #[cfg(target_os = "windows")]
    {
        use nsh_core::desktop::DisplayId;
        use windows_sys::Win32::Graphics::Gdi::{
            DISPLAY_DEVICEW, EnumDisplayDevicesW, GetMonitorInfoW, MONITOR_DEFAULTTONULL,
            MONITORINFOEXW, MonitorFromWindow,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EDD_GET_DEVICE_INTERFACE_NAME, GetForegroundWindow,
        };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of_val(&info) as u32;
        let mut device = DISPLAY_DEVICEW {
            cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        // SAFETY: Windows initializes the monitor and device structures whose sizes are set above.
        let name = unsafe {
            let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONULL);
            if monitor.is_null() || GetMonitorInfoW(monitor, &mut info.monitorInfo) == 0 {
                return None;
            }
            if EnumDisplayDevicesW(
                info.szDevice.as_ptr(),
                0,
                &mut device,
                EDD_GET_DEVICE_INTERFACE_NAME,
            ) != 0
                && device.DeviceID[0] != 0
            {
                &device.DeviceID[..]
            } else {
                &info.szDevice[..]
            }
        };
        let id = DisplayId::from_name(
            String::from_utf16_lossy(name.split(|c| *c == 0).next()?).as_bytes(),
        );
        displays.iter().find(|display| display.id == id)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = displays;
        None
    }
}

#[cfg(target_os = "macos")]
fn focused_window_bounds() -> Option<objc2_core_foundation::CGRect> {
    use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFString, CFType, CGRect};
    use objc2_core_graphics::{
        CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption,
        kCGWindowBounds, kCGWindowLayer, kCGWindowOwnerPID,
    };
    let pid = autoreleasepool(|_| {
        NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map(|app| app.processIdentifier())
            .filter(|pid| *pid > 0)
    })?;
    if let Some(bounds) = ax_focused_window_bounds(pid) {
        return Some(bounds);
    }
    let windows = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        0,
    )?;
    // SAFETY: Window Server returns an array of dictionaries with CFString keys and CFType values.
    let windows = unsafe { windows.cast_unchecked::<CFDictionary<CFString, CFType>>() };
    CFArray::iter(windows).find_map(|window| {
        let number = |key: &CFString| {
            CFDictionary::get(&window, key)?
                .downcast::<CFNumber>()
                .ok()?
                .as_i32()
        };
        // SAFETY: These Window Server keys are immutable framework constants.
        if number(unsafe { kCGWindowOwnerPID })? != pid || number(unsafe { kCGWindowLayer })? != 0 {
            return None;
        }
        let bounds = CFDictionary::get(&window, unsafe { kCGWindowBounds })?
            .downcast::<CFDictionary>()
            .ok()?;
        let mut rect = CGRect::default();
        // SAFETY: The dictionary is the Window Server's bounds dictionary and rect is writable.
        unsafe { CGRectMakeWithDictionaryRepresentation(Some(&bounds), &mut rect) }.then_some(rect)
    })
}

#[cfg(target_os = "macos")]
fn ax_focused_window_bounds(pid: i32) -> Option<objc2_core_foundation::CGRect> {
    use objc2_core_foundation::{CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};
    use std::ptr::NonNull;

    // SAFETY: Accessibility returns owned CF objects from the create and copy functions.
    unsafe {
        if !AXIsProcessTrusted() {
            return None;
        }
        let app = CFRetained::from_raw(NonNull::new(AXUIElementCreateApplication(pid))?);
        let attribute = |element: &CFType, name: &str| {
            let name = CFString::from_str(name);
            let mut value = std::ptr::null_mut();
            (AXUIElementCopyAttributeValue(element, &name, &mut value) == 0)
                .then(|| NonNull::new(value).map(|value| CFRetained::from_raw(value)))
                .flatten()
        };
        let window = attribute(&app, "AXFocusedWindow")?;
        let position = attribute(&window, "AXPosition")?;
        let size = attribute(&window, "AXSize")?;
        let mut origin = CGPoint::default();
        let mut dimensions = CGSize::default();
        // AXValueType 1 is CGPoint and 2 is CGSize.
        if !AXValueGetValue(&position, 1, (&mut origin as *mut CGPoint).cast())
            || !AXValueGetValue(&size, 2, (&mut dimensions as *mut CGSize).cast())
        {
            return None;
        }
        Some(CGRect {
            origin,
            size: dimensions,
        })
    }
}

#[cfg(target_os = "macos")]
#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> *mut objc2_core_foundation::CFType;
    fn AXUIElementCopyAttributeValue(
        element: &objc2_core_foundation::CFType,
        attribute: &objc2_core_foundation::CFString,
        value: *mut *mut objc2_core_foundation::CFType,
    ) -> i32;
    fn AXValueGetValue(
        value: &objc2_core_foundation::CFType,
        value_type: u32,
        output: *mut std::ffi::c_void,
    ) -> bool;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    #[allow(dead_code)]
    pid: i32,
    #[allow(dead_code)]
    launched: f64,
    pub name: String,
}

static COMPOSER_FOCUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_composer_focused(focused: bool) {
    COMPOSER_FOCUSED.store(focused, std::sync::atomic::Ordering::Release);
}

#[cfg(target_os = "macos")]
pub fn frontmost_target() -> Option<Target> {
    autoreleasepool(|_| {
        let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        let pid = app.processIdentifier();
        if pid <= 0
            || (pid as u32 == std::process::id()
                && !COMPOSER_FOCUSED.load(std::sync::atomic::Ordering::Acquire))
        {
            return None;
        }
        Some(Target {
            pid,
            launched: app.launchDate()?.timeIntervalSinceReferenceDate(),
            name: app.localizedName()?.to_string(),
        })
    })
}

#[cfg(target_os = "windows")]
pub fn frontmost_target() -> Option<Target> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    // SAFETY: Win32 window and process query APIs are called with initialized buffers and handles are closed.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0
            || (pid == std::process::id()
                && !COMPOSER_FOCUSED.load(std::sync::atomic::Ordering::Acquire))
        {
            return None;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        let name = std::path::Path::new(&full)
            .file_name()
            .and_then(|s| s.to_str())?;
        Some(Target {
            pid: pid as i32,
            launched: 0.0,
            name: name.to_string(),
        })
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn frontmost_target() -> Option<Target> {
    None
}

#[cfg(target_os = "macos")]
pub fn set_dock_visible(visible: bool) {
    dispatch2::DispatchQueue::main().exec_async(move || {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        let policy = if visible {
            NSApplicationActivationPolicy::Regular
        } else {
            NSApplicationActivationPolicy::Accessory
        };
        if app.activationPolicy() != policy && !app.setActivationPolicy(policy) {
            log::warn!("AppKit refused to change the Dock visibility");
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn set_dock_visible(_visible: bool) {}

pub fn authorized() -> bool {
    #[cfg(target_os = "macos")]
    {
        hardware_hid_active() || unsafe { AXIsProcessTrusted() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        hardware_hid_active()
    }
}

#[cfg(target_os = "macos")]
pub fn copy(text: &str) -> Result<()> {
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    ensure!(
        pasteboard.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString }),
        crate::i18n::t("desktop.err_clipboard")
    );
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn copy(text: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut child = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "[Console]::InputEncoding = [System.Text.Encoding]::UTF8; $input | Set-Clipboard",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| crate::i18n::t("desktop.err_clipboard_tool").to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        let status = child.wait()?;
        ensure!(
            status.success(),
            "{}",
            crate::i18n::t("desktop.err_clipboard")
        );
        return Ok(());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = text;
        bail!("{}", crate::i18n::t("desktop.err_clipboard_unsupported"))
    }
}

impl Target {
    #[cfg(test)]
    pub(crate) fn companion_test_target() -> Self {
        Self {
            pid: std::process::id() as i32,
            launched: 0.0,
            name: "Stadia Wave Companion".into(),
        }
    }

    pub fn is_companion(&self) -> bool {
        self.pid as u32 == std::process::id()
    }

    pub fn prepare(&self) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            ensure!(authorized(), "{}", crate::i18n::t("desktop.err_ax_hint"));
            let app = NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)
                .with_context(|| crate::i18n::t("desktop.err_app_closed").to_string())?;
            ensure!(
                app.launchDate()
                    .is_some_and(|date| date.timeIntervalSinceReferenceDate() == self.launched),
                "{}",
                crate::i18n::t("desktop.err_app_restarted")
            );
            let front = NSWorkspace::sharedWorkspace()
                .frontmostApplication()
                .with_context(|| crate::i18n::t("desktop.err_frontmost").to_string())?
                .processIdentifier();
            if front == self.pid {
                return Ok(());
            }
            if front as u32 != std::process::id() {
                bail!(
                    "{}",
                    crate::i18n::tf("desktop.err_switch_before_paste", &[("app", &self.name)])
                );
            }
            ensure!(
                app.activateWithOptions(NSApplicationActivationOptions::empty()),
                "{}",
                crate::i18n::tf("desktop.err_switch_manual", &[("app", &self.name)])
            );
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(())
        }
    }

    pub fn paste_if_frontmost(&self, text: &str) -> Result<bool> {
        #[cfg(target_os = "macos")]
        {
            if frontmost_target().as_ref() != Some(self) {
                return Ok(false);
            }
            if hardware_hid_active() {
                copy(text)?;
                // Send physical USB HID Cmd+V (Left GUI 0x08 + Usage 'V' 0x19) then release
                let _ = send_hw_keyboard(0x08, [0x19, 0, 0, 0, 0, 0]);
                let _ = send_hw_keyboard(0x00, [0; 6]);
                return Ok(true);
            }
            ensure!(
                unsafe { AXIsProcessTrusted() },
                "{}",
                crate::i18n::t("desktop.err_ax_untrusted")
            );
            let mut events = Vec::with_capacity(2);
            for down in [true, false] {
                let event = CGEvent::new_keyboard_event(None, 9, down)
                    .with_context(|| crate::i18n::t("desktop.err_cgevent").to_string())?;
                CGEvent::set_flags(Some(&event), CGEventFlags::MaskCommand);
                events.push(event);
            }
            copy(text)?;
            for event in &events {
                CGEvent::post_to_pid(self.pid, Some(event));
            }
            Ok(true)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = text;
            Ok(false)
        }
    }
}

// Mapping events share one output-key state so held modifiers accompany mouse
// movement and repeated keyboard events consistently.
#[cfg(not(test))]
pub fn mapping_key(code: u16, down: bool, held: &std::collections::BTreeSet<u16>) {
    if hardware_hid_active() {
        let mut modifiers = 0u8;
        let mut keys = [0u8; 6];
        let mut count = 0usize;

        let mut push_code = |c: u16| {
            let m = mac_keycode_to_hid_modifier(c);
            if m != 0 {
                modifiers |= m;
            } else if let Some(u) = mac_keycode_to_hid_usage(c)
                && count < keys.len()
                && !keys[..count].contains(&u)
            {
                keys[count] = u;
                count += 1;
            }
        };

        for &c in held {
            if c == code && !down {
                continue;
            }
            push_code(c);
        }
        if down {
            push_code(code);
        }
        let _ = send_hw_keyboard(modifiers, keys);
        return;
    }

    #[cfg(target_os = "macos")]
    {
        use objc2_core_graphics::CGEventTapLocation;
        if let Some(event) = CGEvent::new_keyboard_event(None, code, down) {
            let mut flags = CGEventFlags::empty();
            // AppKit identifies arrow/navigation keys with the secondary Fn flag.
            // System symbolic shortcuts include that flag when matching arrows.
            if matches!(code, 115 | 116 | 119 | 121 | 123..=126) {
                flags |= CGEventFlags::MaskSecondaryFn;
            }
            for (key, flag) in [
                (55, CGEventFlags::MaskCommand),
                (56, CGEventFlags::MaskShift),
                (58, CGEventFlags::MaskAlternate),
                (59, CGEventFlags::MaskControl),
            ] {
                if (held.contains(&key) && (key != code || down)) || (key == code && down) {
                    flags |= flag;
                }
            }
            CGEvent::set_flags(Some(&event), flags);
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        }
    }
}
#[cfg(not(test))]
pub fn mapping_mouse_button(button: usize, down: bool) {
    if hardware_hid_active() {
        let bit = if button == 0 { 0x01 } else { 0x02 };
        let prev = HW_MOUSE_BUTTONS.load(Ordering::Relaxed);
        let next = if down { prev | bit } else { prev & !bit };
        HW_MOUSE_BUTTONS.store(next, Ordering::Relaxed);
        let _ = send_hw_mouse(next, 0, 0, 0, 0);
        return;
    }

    #[cfg(target_os = "macos")]
    {
        use objc2_core_graphics::{CGEventTapLocation, CGEventType, CGMouseButton};
        if let Some(current) = CGEvent::new(None)
            && let Some(event) = CGEvent::new_mouse_event(
                None,
                match (button, down) {
                    (0, true) => CGEventType::LeftMouseDown,
                    (0, false) => CGEventType::LeftMouseUp,
                    (_, true) => CGEventType::RightMouseDown,
                    (_, false) => CGEventType::RightMouseUp,
                },
                CGEvent::location(Some(&current)),
                if button == 0 {
                    CGMouseButton::Left
                } else {
                    CGMouseButton::Right
                },
            )
        {
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        }
    }
}
#[cfg(not(test))]
pub fn mapping_move(dx: f64, dy: f64, buttons: [bool; 2]) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    if hardware_hid_active() {
        let btns = (if buttons[0] { 0x01 } else { 0 }) | (if buttons[1] { 0x02 } else { 0 });
        HW_MOUSE_BUTTONS.store(btns, Ordering::Relaxed);
        let (ix, iy) = if let Ok(mut rem) = HW_MOUSE_REM.lock() {
            let tx = rem.0 + dx;
            let ty = rem.1 + dy;
            let ix = tx.trunc().clamp(-127.0, 127.0) as i8;
            let iy = ty.trunc().clamp(-127.0, 127.0) as i8;
            rem.0 = tx - f64::from(ix);
            rem.1 = ty - f64::from(iy);
            (ix, iy)
        } else {
            (
                dx.round().clamp(-127.0, 127.0) as i8,
                dy.round().clamp(-127.0, 127.0) as i8,
            )
        };
        if ix != 0 || iy != 0 {
            let _ = send_hw_mouse(btns, ix, iy, 0, 0);
        }
        return;
    }

    #[cfg(target_os = "macos")]
    {
        use objc2_core_graphics::{CGEventTapLocation, CGEventType, CGMouseButton};
        if let Some(current) = CGEvent::new(None) {
            let mut point = CGEvent::location(Some(&current));
            point.x += dx;
            point.y += dy;
            if let Some(event) = CGEvent::new_mouse_event(
                None,
                if buttons[0] {
                    CGEventType::LeftMouseDragged
                } else if buttons[1] {
                    CGEventType::RightMouseDragged
                } else {
                    CGEventType::MouseMoved
                },
                point,
                if buttons[1] && !buttons[0] {
                    CGMouseButton::Right
                } else {
                    CGMouseButton::Left
                },
            ) {
                CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
            }
        }
    }
}
#[cfg(not(test))]
pub fn mapping_scroll(dx: i32, dy: i32) {
    if dx == 0 && dy == 0 {
        return;
    }
    if hardware_hid_active() {
        // Dominant-axis lock: prevent slight thumb horizontal drift from firing sudden pan jumps
        // while scrolling vertically (and vice versa).
        let (eff_dx, eff_dy) = if dy.abs() >= dx.abs().saturating_mul(2) {
            (0, dy)
        } else if dx.abs() >= dy.abs().saturating_mul(2) {
            (dx, 0)
        } else {
            (dx, dy)
        };

        let (pan, wheel) = if let Ok(mut rem) = HW_SCROLL_REM.lock() {
            let step_x = f64::from(-eff_dx) / HW_SCROLL_PIXELS_PER_DETENT;
            let step_y = f64::from(eff_dy) / HW_SCROLL_PIXELS_PER_DETENT;

            // Reset stale remainder when direction reverses or axis goes idle
            if step_x == 0.0 || (rem.0 != 0.0 && rem.0.signum() != step_x.signum()) {
                rem.0 = 0.0;
            }
            if step_y == 0.0 || (rem.1 != 0.0 && rem.1.signum() != step_y.signum()) {
                rem.1 = 0.0;
            }

            let tx = rem.0 + step_x;
            let ty = rem.1 + step_y;

            // Rate-limit individual HID scroll packets so two detents never bunch up and trigger
            // macOS non-linear scroll acceleration lurches.
            let now = std::time::Instant::now();
            let ready = HW_LAST_SCROLL_AT
                .lock()
                .ok()
                .and_then(|g| *g)
                .is_none_or(|t| now.duration_since(t).as_millis() >= HW_SCROLL_MIN_INTERVAL_MS);

            if ready && (tx.abs() >= 1.0 || ty.abs() >= 1.0) {
                let ix = if tx.abs() >= 1.0 {
                    tx.signum() as i8
                } else {
                    0
                };
                let iy = if ty.abs() >= 1.0 {
                    ty.signum() as i8
                } else {
                    0
                };
                rem.0 = (tx - f64::from(ix)).clamp(-0.99, 0.99);
                rem.1 = (ty - f64::from(iy)).clamp(-0.99, 0.99);
                if let Ok(mut last) = HW_LAST_SCROLL_AT.lock() {
                    *last = Some(now);
                }
                (ix, iy)
            } else {
                rem.0 = tx.clamp(-1.99, 1.99);
                rem.1 = ty.clamp(-1.99, 1.99);
                (0, 0)
            }
        } else {
            (0, 0)
        };
        if pan != 0 || wheel != 0 {
            let btns = HW_MOUSE_BUTTONS.load(Ordering::Relaxed);
            let _ = send_hw_mouse(btns, 0, 0, wheel, pan);
        }
        return;
    }

    #[cfg(target_os = "macos")]
    {
        use objc2_core_graphics::{CGEventTapLocation, CGScrollEventUnit};
        if let Some(event) =
            CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, dy, dx, 0)
        {
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        }
    }
}

/// What macOS sees this process as. Privacy permissions (local network, accessibility)
/// are granted to the app that launched the process tree, not to a helper it spawns,
/// so the interface names that app instead of leaving the user guessing.
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct Identity {
    /// Name of the running bundle, or "Wave Companion" outside a bundle.
    pub name: String,
    /// The bundle path, or the executable path outside a bundle.
    pub path: String,
    /// The app macOS attributes the permission to.
    pub launcher: String,
}

#[allow(dead_code)]
pub fn identity() -> Identity {
    static IDENTITY: std::sync::OnceLock<Identity> = std::sync::OnceLock::new();
    IDENTITY.get_or_init(compute_identity).clone()
}

#[allow(dead_code)]
fn compute_identity() -> Identity {
    let executable = std::env::current_exe().ok();
    let bundle = executable.as_deref().and_then(app_bundle);
    let path = bundle
        .clone()
        .or(executable)
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let name = bundle
        .as_deref()
        .map_or_else(|| "Wave Companion".to_string(), bundle_name);
    Identity {
        name,
        path,
        launcher: launcher_name(std::process::id() as i32),
    }
}

fn app_bundle(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|ancestor| {
            ancestor
                .extension()
                .is_some_and(|extension| extension == "app")
        })
        .map(Path::to_path_buf)
}

fn bundle_name(bundle: &Path) -> String {
    bundle
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| bundle.display().to_string())
}

/// Walks up the parent chain to the first ancestor that is an app bundle. A shell in
/// between says the app came from a terminal, whose own app then holds the permission.
fn launcher_name(pid: i32) -> String {
    let mut parent = parent_of(pid);
    let mut through_shell = false;
    while let Some(current) = parent {
        if current <= 1 {
            break;
        }
        if let Some(executable) = executable_of(current) {
            if let Some(bundle) = app_bundle(&executable) {
                let name = bundle_name(&bundle);
                return if through_shell {
                    crate::i18n::tf("desktop.app_via_terminal", &[("name", &name)])
                } else {
                    name
                };
            }
            through_shell |= is_shell(&executable);
        }
        parent = parent_of(current);
    }
    crate::i18n::t("desktop.app_system").to_string()
}

fn is_shell(executable: &Path) -> bool {
    matches!(
        executable.file_name().and_then(|name| name.to_str()),
        Some("zsh" | "bash" | "sh" | "dash" | "fish" | "nu" | "tcsh" | "ksh")
    )
}

#[cfg(target_os = "macos")]
fn parent_of(pid: i32) -> Option<i32> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    Some(unsafe { info.assume_init() }.pbi_ppid as i32)
}

#[cfg(not(target_os = "macos"))]
fn parent_of(_pid: i32) -> Option<i32> {
    None
}

#[cfg(target_os = "macos")]
fn executable_of(pid: i32) -> Option<PathBuf> {
    let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let size = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if size <= 0 {
        return None;
    }
    let path = String::from_utf8_lossy(&buffer[..size as usize]);
    Some(PathBuf::from(path.into_owned()))
}

#[cfg(not(target_os = "macos"))]
fn executable_of(_pid: i32) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn usb_keyboard_distinguishes_forward_delete_from_backspace() {
        assert_eq!(super::mac_keycode_to_hid_usage(117), Some(0x4c));
        assert_eq!(super::mac_keycode_to_hid_usage(51), Some(0x2a));
    }

    use super::*;

    #[test]
    fn finds_the_bundle_around_an_executable() {
        let executable =
            Path::new("/Applications/Wave Companion.app/Contents/MacOS/wave-companion");
        let bundle = app_bundle(executable).expect("bundle");
        assert_eq!(bundle, Path::new("/Applications/Wave Companion.app"));
        assert_eq!(bundle_name(&bundle), "Wave Companion");
    }

    #[test]
    fn plain_binaries_have_no_bundle() {
        assert!(app_bundle(Path::new("/Users/me/target/debug/wave-companion")).is_none());
    }

    #[test]
    fn recognises_shells_between_an_app_and_this_process() {
        assert!(is_shell(Path::new("/bin/zsh")));
        assert!(is_shell(Path::new("/opt/homebrew/bin/fish")));
        assert!(!is_shell(Path::new(
            "/Applications/Zed.app/Contents/MacOS/zed"
        )));
    }
}
