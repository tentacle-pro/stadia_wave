//! Native macOS & Windows global transparent click-through laser dot & highlight box overlay.
//!
//! - On macOS: floats borderless `NSPanel`s at `CGShieldingWindowLevel() + 1/+2`
//!   above fullscreen Keynote/PowerPoint without stealing focus, hiding the
//!   system cursor while aiming.
//! - On Windows: runs a dedicated Win32 message-loop thread with two
//!   `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`
//!   windows updated via `UpdateLayeredWindow` with premultiplied BGRA buffers,
//!   following `GetCursorPos()` across multi-monitor DPI setups without altering
//!   the user's global system cursor.
//!
//! To avoid fullscreen compositor stutter, show/front transitions happen ONLY
//! once when transitioning from hidden to shown.

use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static BOX_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(all(any(target_os = "macos", target_os = "windows"), not(test)))]
static UPDATE_PENDING: AtomicBool = AtomicBool::new(false);

#[allow(dead_code)]
const LASER_SIZE: usize = 48;
const BOX_PAD: f32 = 8.0;
#[allow(dead_code)]
const BOX_MIN_DIM: f32 = 12.0;

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn blend_premul_bgra(dst: &mut [u8], r: f32, g: f32, b: f32, a: f32) {
    let a = a.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let inv = 1.0 - a;
    let out_b = (b * a * 255.0) + (dst[0] as f32) * inv;
    let out_g = (g * a * 255.0) + (dst[1] as f32) * inv;
    let out_r = (r * a * 255.0) + (dst[2] as f32) * inv;
    let out_a = (a * 255.0) + (dst[3] as f32) * inv;
    dst[0] = out_b.round().clamp(0.0, 255.0) as u8;
    dst[1] = out_g.round().clamp(0.0, 255.0) as u8;
    dst[2] = out_r.round().clamp(0.0, 255.0) as u8;
    dst[3] = out_a.round().clamp(0.0, 255.0) as u8;
}

/// Software rasterizer for the 3-layer glowing red laser dot in premultiplied BGRA.
#[allow(dead_code)]
fn render_laser_dot_bgra(size: usize) -> Vec<u8> {
    let mut buf = vec![0u8; size * size * 4];
    let center = (size as f32) * 0.5;
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 + 0.5) - center;
            let dy = (y as f32 + 0.5) - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let px = &mut buf[(y * size + x) * 4..(y * size + x + 1) * 4];

            // Outer soft red halo (r=22, alpha=0.22)
            let halo_cov = 1.0 - smoothstep(21.0, 22.5, dist);
            blend_premul_bgra(px, 1.0, 0.16, 0.16, 0.22 * halo_cov);

            // Crisp glowing red core (r=10.5, alpha=0.95)
            let core_cov = 1.0 - smoothstep(9.8, 11.0, dist);
            blend_premul_bgra(px, 1.0, 0.12, 0.12, 0.95 * core_cov);

            // Inner white-pink specular highlight (r=4.0, alpha=0.88)
            let spec_cov = 1.0 - smoothstep(3.3, 4.5, dist);
            blend_premul_bgra(px, 1.0, 0.88, 0.88, 0.88 * spec_cov);
        }
    }
    buf
}

/// Signed distance to an axis-aligned rounded rectangle centered at `(cx, cy)`.
#[allow(dead_code)]
#[inline]
fn rounded_rect_sdf(px: f32, py: f32, cx: f32, cy: f32, half_w: f32, half_h: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (half_w - r);
    let qy = (py - cy).abs() - (half_h - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Software rasterizer for the translucent glowing rounded red highlight box (premultiplied BGRA).
#[allow(dead_code)]
fn render_highlight_box_bgra(width: usize, height: usize) -> Vec<u8> {
    let mut buf = vec![0u8; width * height * 4];
    let w = width as f32;
    let h = height as f32;
    let inner_w = (w - BOX_PAD * 2.0).max(2.0);
    let inner_h = (h - BOX_PAD * 2.0).max(2.0);
    let half_w = inner_w * 0.5;
    let half_h = inner_h * 0.5;
    let cx = w * 0.5;
    let cy = h * 0.5;
    let radius = 10.0_f32.min(inner_w * 0.35).min(inner_h * 0.35);

    for y in 0..height {
        for x in 0..width {
            let d = rounded_rect_sdf(
                x as f32 + 0.5,
                y as f32 + 0.5,
                cx,
                cy,
                half_w,
                half_h,
                radius,
            );
            let px = &mut buf[(y * width + x) * 4..(y * width + x + 1) * 4];

            // Subtle translucent fill inside the box.
            if d < 0.8 {
                let fill_cov = 1.0 - smoothstep(-0.5, 0.8, d);
                blend_premul_bgra(px, 1.0, 0.14, 0.14, 0.08 * fill_cov);
            }
            // Soft outer glow stroke around the perimeter.
            let abs_d = d.abs();
            if abs_d <= 3.5 {
                let glow_cov = 1.0 - smoothstep(0.5, 3.5, abs_d);
                blend_premul_bgra(px, 1.0, 0.16, 0.16, 0.24 * glow_cov);
            }
            // Crisp primary red border stroke.
            if abs_d <= 2.2 {
                let border_cov = 1.0 - smoothstep(1.0, 2.0, abs_d);
                blend_premul_bgra(px, 1.0, 0.14, 0.14, 0.95 * border_cov);
            }
        }
    }
    buf
}

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

pub fn sync_position() {
    #[cfg(all(target_os = "macos", not(test)))]
    if ACTIVE.load(Ordering::Acquire) || BOX_ACTIVE.load(Ordering::Acquire) {
        macos::schedule_sync(false);
    }
    #[cfg(all(target_os = "windows", not(test)))]
    if ACTIVE.load(Ordering::Acquire) || BOX_ACTIVE.load(Ordering::Acquire) {
        windows::schedule_sync(false);
    }
}

pub fn set_active(active: bool) {
    let prev = ACTIVE.swap(active, Ordering::AcqRel);
    #[cfg(all(any(target_os = "macos", target_os = "windows"), not(test)))]
    {
        if active && !prev {
            #[cfg(target_os = "macos")]
            macos::schedule_sync(true);
            #[cfg(target_os = "windows")]
            windows::schedule_sync(true);
            std::thread::spawn(|| {
                while ACTIVE.load(Ordering::Acquire) || BOX_ACTIVE.load(Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(16));
                    if !ACTIVE.load(Ordering::Acquire) && !BOX_ACTIVE.load(Ordering::Acquire) {
                        break;
                    }
                    #[cfg(target_os = "macos")]
                    macos::schedule_sync(false);
                    #[cfg(target_os = "windows")]
                    windows::schedule_sync(false);
                }
            });
        } else if !active && prev {
            BOX_ACTIVE.store(false, Ordering::Release);
            #[cfg(target_os = "macos")]
            macos::hide();
            #[cfg(target_os = "windows")]
            windows::hide();
        }
    }
    #[cfg(not(all(any(target_os = "macos", target_os = "windows"), not(test))))]
    {
        if !active {
            BOX_ACTIVE.store(false, Ordering::Release);
        }
        let _ = prev;
    }
}

pub fn set_box_active(active: bool) {
    let prev = BOX_ACTIVE.swap(active, Ordering::AcqRel);
    #[cfg(all(target_os = "macos", not(test)))]
    {
        if active && !prev {
            macos::show_box();
        } else if !active && prev {
            macos::hide_box();
        }
    }
    #[cfg(all(target_os = "windows", not(test)))]
    {
        if active && !prev {
            windows::show_box();
        } else if !active && prev {
            windows::hide_box();
        }
    }
    #[cfg(not(all(any(target_os = "macos", target_os = "windows"), not(test))))]
    let _ = prev;
}

#[cfg(all(target_os = "macos", not(test)))]
mod macos {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::Once;
    use std::sync::atomic::{AtomicBool, Ordering};

    use dispatch2::DispatchQueue;
    use objc2::rc::Retained;
    use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSBackingStoreType, NSBezierPath, NSColor, NSEvent, NSImage, NSImageView, NSPanel,
        NSWindowCollectionBehavior, NSWindowStyleMask,
    };
    use objc2_core_foundation::CFString;
    use objc2_core_graphics::CGShieldingWindowLevel;
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    use super::{ACTIVE, BOX_ACTIVE, UPDATE_PENDING};

    const PANEL_SIZE: f64 = 48.0;
    const HALF_SIZE: f64 = PANEL_SIZE * 0.5;
    const BOX_PAD: f64 = 8.0;
    const BOX_MIN_DIM: f64 = 12.0;

    static CURSOR_HIDDEN: AtomicBool = AtomicBool::new(false);
    static BG_CURSOR_INIT: Once = Once::new();

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const c_void;
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn _CGSDefaultConnection() -> i32;
        fn CGSSetConnectionProperty(
            cid: i32,
            target_cid: i32,
            key: *const c_void,
            value: *const c_void,
        ) -> i32;
        fn CGMainDisplayID() -> u32;
        fn CGDisplayHideCursor(display: u32) -> i32;
        fn CGDisplayShowCursor(display: u32) -> i32;
    }

    fn hide_system_cursor() {
        if CURSOR_HIDDEN
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        unsafe {
            BG_CURSOR_INIT.call_once(|| {
                let key = CFString::from_static_str("SetsCursorInBackground");
                let key_ptr: *const c_void = (&*key as *const CFString).cast();
                let cid = _CGSDefaultConnection();
                let _ = CGSSetConnectionProperty(cid, cid, key_ptr, kCFBooleanTrue);
            });
            let _ = CGDisplayHideCursor(CGMainDisplayID());
        }
    }

    fn show_system_cursor() {
        if CURSOR_HIDDEN
            .compare_exchange(true, false, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        unsafe {
            let _ = CGDisplayShowCursor(CGMainDisplayID());
        }
    }

    thread_local! {
        static LASER_PANEL: RefCell<Option<Retained<NSPanel>>> = const { RefCell::new(None) };
        static LAST_POS: RefCell<Option<(i32, i32)>> = const { RefCell::new(None) };
        static BOX_PANEL: RefCell<Option<Retained<NSPanel>>> = const { RefCell::new(None) };
        static BOX_IMAGE_VIEW: RefCell<Option<Retained<NSImageView>>> = const { RefCell::new(None) };
        static BOX_ANCHOR: RefCell<Option<NSPoint>> = const { RefCell::new(None) };
        static BOX_LAST_RECT: RefCell<Option<(i32, i32, i32, i32)>> = const { RefCell::new(None) };
    }

    #[allow(deprecated)]
    fn build_laser_image() -> Retained<NSImage> {
        let size = NSSize::new(PANEL_SIZE, PANEL_SIZE);
        let img = NSImage::initWithSize(NSImage::alloc(), size);
        img.lockFocus();

        let layers: &[(f64, f64, f64, f64, f64)] = &[
            (22.0, 1.0, 0.14, 0.14, 0.18),
            (13.5, 1.0, 0.16, 0.16, 0.40),
            (7.0, 1.0, 0.12, 0.12, 0.95),
            (2.8, 1.0, 0.90, 0.88, 0.95),
        ];
        for &(radius, r, g, b, a) in layers {
            let color = NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a);
            color.setFill();
            let rect = NSRect::new(
                NSPoint::new(HALF_SIZE - radius, HALF_SIZE - radius),
                NSSize::new(radius * 2.0, radius * 2.0),
            );
            let oval = NSBezierPath::bezierPathWithOvalInRect(rect);
            oval.fill();
        }

        img.unlockFocus();
        img
    }

    #[allow(deprecated)]
    fn build_box_image(total_w: f64, total_h: f64) -> Retained<NSImage> {
        let size = NSSize::new(total_w, total_h);
        let img = NSImage::initWithSize(NSImage::alloc(), size);
        img.lockFocus();

        let inner = NSRect::new(
            NSPoint::new(BOX_PAD, BOX_PAD),
            NSSize::new(
                (total_w - BOX_PAD * 2.0).max(2.0),
                (total_h - BOX_PAD * 2.0).max(2.0),
            ),
        );
        let radius = 10.0_f64
            .min(inner.size.width * 0.35)
            .min(inner.size.height * 0.35);
        let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(inner, radius, radius);

        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.14, 0.14, 0.08).setFill();
        path.fill();

        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.16, 0.16, 0.24).setStroke();
        path.setLineWidth(6.0);
        path.stroke();

        NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 0.14, 0.14, 0.95).setStroke();
        path.setLineWidth(2.8);
        path.stroke();

        img.unlockFocus();
        img
    }

    fn make_overlay_panel(
        mtm: MainThreadMarker,
        rect: NSRect,
        level_offset: isize,
    ) -> Retained<NSPanel> {
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            rect,
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        // Sit above Keynote/PowerPoint fullscreen shielding layers.
        panel.setLevel((CGShieldingWindowLevel() as isize) + level_offset);
        panel.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setIgnoresMouseEvents(true);
        panel.setHidesOnDeactivate(false);
        unsafe {
            panel.setReleasedWhenClosed(false);
        }
        panel
    }

    fn ensure_laser_panel(mtm: MainThreadMarker) -> Retained<NSPanel> {
        LASER_PANEL.with(|slot| {
            if let Some(existing) = slot.borrow().as_ref() {
                return existing.clone();
            }
            let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(PANEL_SIZE, PANEL_SIZE));
            let panel = make_overlay_panel(mtm, rect, 2);
            let image = build_laser_image();
            let image_view = NSImageView::imageViewWithImage(&image, mtm);
            panel.setContentView(Some(&image_view));
            *slot.borrow_mut() = Some(panel.clone());
            panel
        })
    }

    fn ensure_box_panel(mtm: MainThreadMarker) -> (Retained<NSPanel>, Retained<NSImageView>) {
        let existing = BOX_PANEL.with(|p| p.borrow().clone());
        let existing_view = BOX_IMAGE_VIEW.with(|v| v.borrow().clone());
        if let (Some(p), Some(v)) = (existing, existing_view) {
            return (p, v);
        }
        let init_size = BOX_MIN_DIM + BOX_PAD * 2.0;
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(init_size, init_size));
        let panel = make_overlay_panel(mtm, rect, 1);
        let image = build_box_image(init_size, init_size);
        let image_view = NSImageView::imageViewWithImage(&image, mtm);
        panel.setContentView(Some(&image_view));
        BOX_PANEL.with(|p| *p.borrow_mut() = Some(panel.clone()));
        BOX_IMAGE_VIEW.with(|v| *v.borrow_mut() = Some(image_view.clone()));
        (panel, image_view)
    }

    fn update_box_geometry(mtm: MainThreadMarker, mouse: NSPoint, force_show: bool) {
        let Some(anchor) = BOX_ANCHOR.with(|a| *a.borrow()) else {
            return;
        };
        let min_x = anchor.x.min(mouse.x);
        let min_y = anchor.y.min(mouse.y);
        let w = (anchor.x - mouse.x).abs().max(BOX_MIN_DIM);
        let h = (anchor.y - mouse.y).abs().max(BOX_MIN_DIM);
        let frame_x = min_x - BOX_PAD;
        let frame_y = min_y - BOX_PAD;
        let frame_w = w + BOX_PAD * 2.0;
        let frame_h = h + BOX_PAD * 2.0;
        let key = (
            frame_x.round() as i32,
            frame_y.round() as i32,
            frame_w.round() as i32,
            frame_h.round() as i32,
        );
        let changed = BOX_LAST_RECT.with(|r| {
            let mut cur = r.borrow_mut();
            if *cur != Some(key) {
                *cur = Some(key);
                true
            } else {
                false
            }
        });
        let (panel, image_view) = ensure_box_panel(mtm);
        if changed || force_show {
            let img = build_box_image(frame_w, frame_h);
            image_view.setImage(Some(&img));
            image_view.setFrame(NSRect::new(
                NSPoint::new(0.0, 0.0),
                NSSize::new(frame_w, frame_h),
            ));
            panel.setFrame_display(
                NSRect::new(
                    NSPoint::new(frame_x, frame_y),
                    NSSize::new(frame_w, frame_h),
                ),
                true,
            );
        }
        if force_show {
            panel.orderFrontRegardless();
        }
    }

    pub fn show_box() {
        DispatchQueue::main().exec_async(|| {
            if !BOX_ACTIVE.load(Ordering::Acquire) {
                return;
            }
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let mouse = NSEvent::mouseLocation();
            BOX_ANCHOR.with(|a| *a.borrow_mut() = Some(mouse));
            BOX_LAST_RECT.with(|r| *r.borrow_mut() = None);
            update_box_geometry(mtm, mouse, true);
        });
    }

    pub fn hide_box() {
        DispatchQueue::main().exec_async(|| {
            BOX_ANCHOR.with(|a| *a.borrow_mut() = None);
            BOX_LAST_RECT.with(|r| *r.borrow_mut() = None);
            BOX_PANEL.with(|slot| {
                if let Some(panel) = slot.borrow().as_ref() {
                    panel.orderOut(None);
                }
            });
        });
    }

    pub fn schedule_sync(force_show: bool) {
        if !force_show
            && UPDATE_PENDING
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return;
        }
        DispatchQueue::main().exec_async(move || {
            if !force_show {
                UPDATE_PENDING.store(false, Ordering::Release);
            }
            let laser_on = ACTIVE.load(Ordering::Acquire);
            let box_on = BOX_ACTIVE.load(Ordering::Acquire);
            if !laser_on && !box_on {
                return;
            }
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let mouse = NSEvent::mouseLocation();
            if laser_on {
                if force_show {
                    hide_system_cursor();
                }
                let panel = ensure_laser_panel(mtm);
                let key = (mouse.x.round() as i32, mouse.y.round() as i32);
                let moved = LAST_POS.with(|p| {
                    let mut cur = p.borrow_mut();
                    if *cur != Some(key) {
                        *cur = Some(key);
                        true
                    } else {
                        false
                    }
                });
                if moved || force_show {
                    panel.setFrameOrigin(NSPoint::new(mouse.x - HALF_SIZE, mouse.y - HALF_SIZE));
                }
                if force_show {
                    panel.orderFrontRegardless();
                }
            }
            if box_on {
                update_box_geometry(mtm, mouse, false);
            }
        });
    }

    pub fn hide() {
        DispatchQueue::main().exec_async(|| {
            show_system_cursor();
            LAST_POS.with(|p| *p.borrow_mut() = None);
            BOX_ANCHOR.with(|a| *a.borrow_mut() = None);
            BOX_LAST_RECT.with(|r| *r.borrow_mut() = None);
            LASER_PANEL.with(|slot| {
                if let Some(panel) = slot.borrow().as_ref() {
                    panel.orderOut(None);
                }
            });
            BOX_PANEL.with(|slot| {
                if let Some(panel) = slot.borrow().as_ref() {
                    panel.orderOut(None);
                }
            });
        });
    }
}

#[cfg(all(target_os = "windows", not(test)))]
mod windows {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;
    use std::sync::atomic::Ordering;

    use windows_sys::Win32::Foundation::{HWND, POINT, SIZE};
    use windows_sys::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SelectObject,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, HWND_TOPMOST,
        MSG, PostMessageW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, TranslateMessage,
        ULW_ALPHA, UpdateLayeredWindow, WM_APP, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    use super::{
        ACTIVE, BOX_ACTIVE, BOX_MIN_DIM, BOX_PAD, LASER_SIZE, UPDATE_PENDING,
        render_highlight_box_bgra, render_laser_dot_bgra,
    };

    const WM_SYNC_LASER: u32 = WM_APP + 1;
    const WM_HIDE_ALL: u32 = WM_APP + 2;
    const WM_SHOW_BOX: u32 = WM_APP + 3;
    const WM_HIDE_BOX: u32 = WM_APP + 4;
    const MAX_BOX_W: i32 = 3840;
    const MAX_BOX_H: i32 = 2160;
    const HALF_LASER: i32 = (LASER_SIZE as i32) / 2;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn worker_hwnd() -> Option<HWND> {
        static CTRL: OnceLock<Option<isize>> = OnceLock::new();
        let raw = *CTRL.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::sync_channel::<Option<isize>>(1);
            let spawned = std::thread::Builder::new()
                .name("stadiawave-laser-win32".into())
                .spawn(move || unsafe {
                    run_worker(tx);
                });
            if spawned.is_err() {
                return None;
            }
            rx.recv().ok().flatten()
        });
        raw.map(|v| v as HWND)
    }

    unsafe fn paint_layered_bgra(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, bgra: &[u8]) {
        if w <= 0 || h <= 0 || bgra.len() < (w as usize) * (h as usize) * 4 {
            return;
        }
        let screen_dc = unsafe { GetDC(null_mut()) };
        if screen_dc.is_null() {
            return;
        }
        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        if mem_dc.is_null() {
            unsafe { ReleaseDC(null_mut(), screen_dc) };
            return;
        }
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // Negative height = top-down DIB matching row-major buffer layout.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        };
        let mut bits: *mut c_void = null_mut();
        let hbmp =
            unsafe { CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if !hbmp.is_null() && !bits.is_null() {
            let byte_len = (w as usize) * (h as usize) * 4;
            unsafe {
                std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, byte_len);
                let old = SelectObject(mem_dc, hbmp);
                let dst = POINT { x, y };
                let size = SIZE { cx: w, cy: h };
                let src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd, screen_dc, &dst, &size, mem_dc, &src, 0, &blend, ULW_ALPHA,
                );
                let _ = SelectObject(mem_dc, old);
                let _ = DeleteObject(hbmp);
            }
        }
        unsafe {
            DeleteDC(mem_dc);
            ReleaseDC(null_mut(), screen_dc);
        }
    }

    unsafe fn run_worker(ready_tx: std::sync::mpsc::SyncSender<Option<isize>>) {
        let class_name = wide("StadiaWaveLaserOverlay");
        let hinst = unsafe { GetModuleHandleW(null()) };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: hinst,
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassExW(&wc);
        }
        let ex_style =
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let laser_hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_POPUP,
                0,
                0,
                LASER_SIZE as i32,
                LASER_SIZE as i32,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            )
        };
        let box_hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_POPUP,
                0,
                0,
                32,
                32,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            )
        };
        if laser_hwnd.is_null() || box_hwnd.is_null() {
            let _ = ready_tx.send(None);
            return;
        }
        let laser_bgra = render_laser_dot_bgra(LASER_SIZE);
        unsafe {
            paint_layered_bgra(
                laser_hwnd,
                0,
                0,
                LASER_SIZE as i32,
                LASER_SIZE as i32,
                &laser_bgra,
            );
        }
        let _ = ready_tx.send(Some(laser_hwnd as isize));

        let mut last_laser_pos: Option<(i32, i32)> = None;
        let mut box_anchor: Option<POINT> = None;
        let mut last_box_rect: Option<(i32, i32, i32, i32)> = None;
        let mut msg = MSG::default();

        while unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } > 0 {
            match msg.message {
                WM_SYNC_LASER => {
                    let force_show = msg.wParam != 0;
                    if !force_show {
                        UPDATE_PENDING.store(false, Ordering::Release);
                    }
                    let laser_on = ACTIVE.load(Ordering::Acquire);
                    let box_on = BOX_ACTIVE.load(Ordering::Acquire);
                    if !laser_on && !box_on {
                        continue;
                    }
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) } == 0 {
                        continue;
                    }
                    if box_on && let Some(anchor) = box_anchor {
                        update_box(box_hwnd, anchor, pt, force_show, &mut last_box_rect);
                    }
                    if laser_on {
                        let key = (pt.x, pt.y);
                        if last_laser_pos != Some(key) || force_show {
                            last_laser_pos = Some(key);
                            unsafe {
                                let _ = SetWindowPos(
                                    laser_hwnd,
                                    HWND_TOPMOST,
                                    pt.x - HALF_LASER,
                                    pt.y - HALF_LASER,
                                    0,
                                    0,
                                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                                );
                                if force_show {
                                    let _ = ShowWindow(laser_hwnd, SW_SHOWNOACTIVATE);
                                }
                            }
                        }
                    }
                }
                WM_SHOW_BOX => {
                    if !BOX_ACTIVE.load(Ordering::Acquire) {
                        continue;
                    }
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) } != 0 {
                        box_anchor = Some(pt);
                        last_box_rect = None;
                        update_box(box_hwnd, pt, pt, true, &mut last_box_rect);
                        if ACTIVE.load(Ordering::Acquire) {
                            unsafe {
                                let _ = SetWindowPos(
                                    laser_hwnd,
                                    HWND_TOPMOST,
                                    0,
                                    0,
                                    0,
                                    0,
                                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                                );
                            }
                        }
                    }
                }
                WM_HIDE_BOX => {
                    box_anchor = None;
                    last_box_rect = None;
                    unsafe {
                        let _ = ShowWindow(box_hwnd, SW_HIDE);
                    }
                }
                WM_HIDE_ALL => {
                    last_laser_pos = None;
                    box_anchor = None;
                    last_box_rect = None;
                    unsafe {
                        let _ = ShowWindow(box_hwnd, SW_HIDE);
                        let _ = ShowWindow(laser_hwnd, SW_HIDE);
                    }
                }
                _ => unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                },
            }
        }
    }

    fn update_box(
        box_hwnd: HWND,
        anchor: POINT,
        pt: POINT,
        force_show: bool,
        last_rect: &mut Option<(i32, i32, i32, i32)>,
    ) {
        let pad = BOX_PAD.round() as i32;
        let min_dim = BOX_MIN_DIM.round() as i32;
        let min_x = anchor.x.min(pt.x);
        let min_y = anchor.y.min(pt.y);
        let w = (anchor.x - pt.x).abs().max(min_dim);
        let h = (anchor.y - pt.y).abs().max(min_dim);
        let frame_x = min_x - pad;
        let frame_y = min_y - pad;
        let frame_w = (w + pad * 2).min(MAX_BOX_W);
        let frame_h = (h + pad * 2).min(MAX_BOX_H);
        let key = (frame_x, frame_y, frame_w, frame_h);
        if *last_rect != Some(key) || force_show {
            *last_rect = Some(key);
            let bgra = render_highlight_box_bgra(frame_w as usize, frame_h as usize);
            unsafe {
                paint_layered_bgra(box_hwnd, frame_x, frame_y, frame_w, frame_h, &bgra);
                if force_show {
                    let _ = SetWindowPos(
                        box_hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
            }
        }
    }

    pub fn schedule_sync(force_show: bool) {
        if !force_show
            && UPDATE_PENDING
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return;
        }
        if let Some(hwnd) = worker_hwnd() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_SYNC_LASER, usize::from(force_show), 0);
            }
        } else if !force_show {
            UPDATE_PENDING.store(false, Ordering::Release);
        }
    }

    pub fn show_box() {
        if let Some(hwnd) = worker_hwnd() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_SHOW_BOX, 0, 0);
            }
        }
    }

    pub fn hide_box() {
        if let Some(hwnd) = worker_hwnd() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_HIDE_BOX, 0, 0);
            }
        }
    }

    pub fn hide() {
        if let Some(hwnd) = worker_hwnd() {
            unsafe {
                let _ = PostMessageW(hwnd, WM_HIDE_ALL, 0, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laser_dot_bgra_has_opaque_red_center_and_premultiplied_alpha() {
        let buf = render_laser_dot_bgra(LASER_SIZE);
        assert_eq!(buf.len(), LASER_SIZE * LASER_SIZE * 4);
        // Corner pixel must be fully transparent.
        assert_eq!(&buf[0..4], &[0, 0, 0, 0]);
        // Center pixel must have high red and high alpha.
        let mid = ((LASER_SIZE / 2) * LASER_SIZE + (LASER_SIZE / 2)) * 4;
        assert!(buf[mid + 3] > 230, "center alpha={}", buf[mid + 3]);
        assert!(buf[mid + 2] > 230, "center red={}", buf[mid + 2]);
        // Every pixel must satisfy premultiplied alpha invariants.
        for chunk in buf.chunks_exact(4) {
            assert!(chunk[0] <= chunk[3] && chunk[1] <= chunk[3] && chunk[2] <= chunk[3]);
        }
    }

    #[test]
    fn highlight_box_bgra_draws_border_and_keeps_outer_corners_clear() {
        let w = 120usize;
        let h = 80usize;
        let buf = render_highlight_box_bgra(w, h);
        assert_eq!(buf.len(), w * h * 4);
        // Outer corner must be transparent.
        assert_eq!(&buf[0..4], &[0, 0, 0, 0]);
        // Top border center pixel (y = BOX_PAD, x = w/2) must be red and visible.
        let border_idx = ((BOX_PAD as usize) * w + (w / 2)) * 4;
        assert!(
            buf[border_idx + 3] > 200,
            "border alpha={}",
            buf[border_idx + 3]
        );
        assert!(
            buf[border_idx + 2] > 200,
            "border red={}",
            buf[border_idx + 2]
        );
        // Interior pixel must be subtle translucent fill (alpha << border alpha).
        let inner_idx = ((h / 2) * w + (w / 2)) * 4;
        assert!(buf[inner_idx + 3] > 0 && buf[inner_idx + 3] < 40);
    }
}
