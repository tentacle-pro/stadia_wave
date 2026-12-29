//! Native macOS global transparent click-through laser dot & highlight box overlay.
//!
//! Floats above fullscreen Keynote and PowerPoint slideshows without stealing
//! focus or requiring Keynote's "show pointer when using the mouse or trackpad"
//! preference.
//! - Red laser dot panel sits at `CGShieldingWindowLevel() + 2`.
//! - Translucent glowing rounded highlight box sits at `CGShieldingWindowLevel() + 1`
//!   (anchored where the dot was when `L1 + Left Stick + X` box mode began,
//!   cleared on release).
//! - Attempts to hide the macOS system cursor from the background via
//!   `SetsCursorInBackground` + paired `CGDisplayHideCursor` / `CGDisplayShowCursor`
//!   so only the crisp glowing red dot is visible while aiming.
//!
//! To avoid fullscreen compositor stutter, `orderFrontRegardless()` is called
//! ONLY once when transitioning from hidden to shown.

use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);
static BOX_ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(all(target_os = "macos", not(test)))]
static UPDATE_PENDING: AtomicBool = AtomicBool::new(false);

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

pub fn sync_position() {
    #[cfg(all(target_os = "macos", not(test)))]
    if ACTIVE.load(Ordering::Acquire) || BOX_ACTIVE.load(Ordering::Acquire) {
        macos::schedule_sync(false);
    }
}

pub fn set_active(active: bool) {
    let prev = ACTIVE.swap(active, Ordering::AcqRel);
    #[cfg(all(target_os = "macos", not(test)))]
    {
        if active && !prev {
            macos::schedule_sync(true);
            std::thread::spawn(|| {
                while ACTIVE.load(Ordering::Acquire) || BOX_ACTIVE.load(Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(16));
                    if !ACTIVE.load(Ordering::Acquire) && !BOX_ACTIVE.load(Ordering::Acquire) {
                        break;
                    }
                    macos::schedule_sync(false);
                }
            });
        } else if !active && prev {
            BOX_ACTIVE.store(false, Ordering::Release);
            macos::hide();
        }
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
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
    #[cfg(not(all(target_os = "macos", not(test))))]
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
