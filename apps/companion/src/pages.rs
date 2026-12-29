use crate::{
    asr,
    dictation::Dictation,
    i18n::{self, Locale},
    network::{Command, ViewState},
};
use base64::Engine;
use nsh_base::{SelectEntry, SelectItem, button, dialog, select, tooltip};
use nsh_core::element::{ImageSrc, Painter, canvas, image, input, video};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn controller_image() -> nsh_core::element::Image {
    static CONTROLLER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let uri = CONTROLLER.get_or_init(|| {
        let data = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../assets/controller.webp"));
        format!("data:image/webp;base64,{data}")
    });
    image(ImageSrc::from(uri.as_str()))
}

fn controller_top_image() -> nsh_core::element::Image {
    static CONTROLLER_TOP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let uri = CONTROLLER_TOP.get_or_init(|| {
        let data = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../assets/controller-top.webp"));
        format!("data:image/webp;base64,{data}")
    });
    image(ImageSrc::from(uri.as_str()))
}

fn adapter_image() -> nsh_core::element::Image {
    static ADAPTER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let uri = ADAPTER.get_or_init(|| {
        let data = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../assets/adapter.png"));
        format!("data:image/png;base64,{data}")
    });
    image(ImageSrc::from(uri.as_str()))
}

fn macbook_image() -> nsh_core::element::Image {
    static MACBOOK: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let uri = MACBOOK.get_or_init(|| {
        let data = base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../assets/macbook.png"));
        format!("data:image/png;base64,{data}")
    });
    image(ImageSrc::from(uri.as_str()))
}

fn ble_guide_image() -> nsh_core::element::Image {
    static BLE_GUIDE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let uri = BLE_GUIDE.get_or_init(|| {
        let data =
            base64::engine::general_purpose::STANDARD.encode(include_bytes!("../assets/BLE.webp"));
        format!("data:image/webp;base64,{data}")
    });
    image(ImageSrc::from(uri.as_str()))
}

fn ready_controller_count(s: &ViewState) -> usize {
    let slot_cnt = s.slots.iter().filter(|slot| slot.ready).count();
    if slot_cnt > 0 {
        slot_cnt
    } else {
        usize::from(s.hardware.controllers.iter().any(|c| c.ready))
    }
}

fn draw_ble_confetti(frame: u32) -> Painter {
    let mut p = Painter::new();
    if frame == 0 {
        return p;
    }
    let t = (frame as f32) / 30.0;
    let alpha = if frame < 60 {
        1.0
    } else {
        ((95.0 - frame as f32) / 35.0).clamp(0.0, 1.0)
    };
    if alpha <= 0.01 {
        return p;
    }
    let palette: [u32; 8] = [
        0x126b58, 0x14b8a6, 0xf59e0b, 0xef4444, 0x3b82f6, 0xec4899, 0x8b5cf6, 0x10b981,
    ];
    p = p.global_alpha(alpha);
    for i in 0..28u32 {
        let fi = i as f32;
        let angle = -std::f32::consts::PI * 0.92 + (fi / 27.0) * (std::f32::consts::PI * 0.84);
        let speed = 110.0 + ((i * 37) % 100) as f32 * 1.45;
        let vx = angle.cos() * speed;
        let vy = angle.sin() * speed - 45.0;
        let gravity = 190.0;
        let x = 220.0 + vx * t + (t * 2.8 + fi * 1.3).sin() * 6.0;
        let y = 128.0 + vy * t + 0.5 * gravity * t * t;
        if x < -12.0 || x > 452.0 || y < -12.0 || y > 188.0 {
            continue;
        }
        let color = palette[(i as usize) % palette.len()];
        let spin = t * (4.0 + (i % 5) as f32 * 1.3) + fi * 0.7;
        let w = if i.is_multiple_of(3) { 6.0 } else { 8.0 };
        let h = if i.is_multiple_of(3) { 6.0 } else { 3.5 };
        p = p
            .save()
            .translate(x, y)
            .rotate(Radians(spin))
            .fill_style(rgb(color))
            .begin_path()
            .round_rect(
                bounds(point(px(-w * 0.5), px(-h * 0.5)), size(px(w), px(h))),
                px(if i.is_multiple_of(3) { 3.0 } else { 1.0 }),
            )
            .fill()
            .restore();
    }
    p
}

fn controller(width: f32) -> impl IntoElement {
    controller_image().w(px(width)).h(px(width / 2.0))
}

fn adapter_photo(width: f32) -> impl IntoElement {
    adapter_image().w(px(width)).h(px(width * 396.0 / 760.0))
}

fn macbook_photo(width: f32) -> impl IntoElement {
    macbook_image().w(px(width)).h(px(width * 246.0 / 380.0))
}

fn info_hint(locale: Signal<Locale>, key: &'static str) -> impl IntoElement {
    view()
        .w(px(16.0))
        .h(px(16.0))
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .tooltip(
            tooltip().delay(180.0).child(
                view()
                    .px_2()
                    .py_1()
                    .max_w(px(260.0))
                    .rounded_md()
                    .bg(rgb(0x1f2d2a))
                    .text_color(rgb(0xf4f8f7))
                    .text_size(px(11.5))
                    .child(text(move || i18n::tr(locale, key))),
            ),
        )
        .child(text("ⓘ").text_size(px(12.0)).text_color(rgb(MUTED)))
}

fn edition_medal_icon(official: bool) -> impl IntoElement {
    const MEDAL_PATH: &str = "M216,96A88,88,0,1,0,72,163.83V240a8,8,0,0,0,11.58,7.16L128,225l44.43,22.21A8.07,8.07,0,0,0,176,248a8,8,0,0,0,8-8V163.83A87.85,87.85,0,0,0,216,96ZM56,96a72,72,0,1,1,72,72A72.08,72.08,0,0,1,56,96ZM168,227.06l-36.43-18.21a8,8,0,0,0-7.16,0L88,227.06V174.37a87.89,87.89,0,0,0,80,0ZM128,152A56,56,0,1,0,72,96,56.06,56.06,0,0,0,128,152Zm0-96A40,40,0,1,1,88,96,40,40,0,0,1,128,56Z";
    const GOLD_BADGE: u32 = 0xd4a017;
    const SILVER_BADGE: u32 = 0x9aa5b1;
    let color = if official { GOLD_BADGE } else { SILVER_BADGE };
    let scale = 16.0 / 256.0;
    let drawing = Painter::new()
        .scale(scale, scale)
        .fill_style(rgb(color))
        .fill_svg(MEDAL_PATH);
    canvas(drawing).w(px(16.0)).h(px(16.0)).flex_none()
}

fn adapter_edition_badge(locale: Signal<Locale>, model: Signal<ViewState>) -> impl IntoElement {
    view()
        .w(px(16.0))
        .h(px(16.0))
        .flex_none()
        .items_center()
        .justify_center()
        .tooltip(
            tooltip().delay(180.0).child(
                view()
                    .px_2()
                    .py_1()
                    .max_w(px(260.0))
                    .rounded_md()
                    .bg(rgb(0x1f2d2a))
                    .text_color(rgb(0xf4f8f7))
                    .text_size(px(11.5))
                    .child(text(move || {
                        let m = model.get();
                        if !m.official_adapter_verified {
                            return i18n::tr(locale, "overview.adapter_community_tip");
                        }
                        let mut parts = Vec::new();
                        if let Some(bid) = m.official_adapter_batch_id.as_deref() {
                            parts.push(bid.to_string());
                        }
                        if let Some(mac) = m.official_adapter_mac.as_deref() {
                            parts.push(mac.to_string());
                        }
                        if parts.is_empty() {
                            i18n::tr(locale, "overview.adapter_verified_tip")
                        } else {
                            let detail = parts.join(" · ");
                            i18n::tfr(
                                locale,
                                "overview.adapter_verified_tip_detail",
                                &[("detail", &detail)],
                            )
                        }
                    })),
            ),
        )
        .child(dynamic(move || {
            edition_medal_icon(model.get().official_adapter_verified)
        }))
}

fn compact_row(locale: Signal<Locale>, key: &'static str, value: String) -> impl IntoElement {
    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .py_1()
                .child(
                    text(move || i18n::tr(locale, key))
                        .text_size(px(12.0))
                        .text_color(rgb(MUTED)),
                )
                .child(text(value).text_size(px(12.0)).text_color(rgb(INK))),
        )
        .child(rule())
}

pub(crate) const INK: u32 = 0x172321;
pub(crate) const MUTED: u32 = 0x4c605b;
pub(crate) const MINT: u32 = 0x126b58;
pub(crate) const RULE: u32 = 0xd2ddda;
pub(crate) const SURFACE: u32 = 0xf8faf9;

fn heading(label: &'static str, size: f32) -> impl IntoElement {
    text(label)
        .text_size(px(size))
        .font_weight(FontWeight::SEMIBOLD)
}

fn heading_tr(locale: Signal<Locale>, key: &'static str, size: f32) -> impl IntoElement {
    text(move || i18n::tr(locale, key))
        .text_size(px(size))
        .font_weight(FontWeight::SEMIBOLD)
}

pub(crate) fn rule() -> impl IntoElement {
    view().h(px(1.0)).flex_none().bg(rgb(RULE))
}

pub(crate) fn control() -> nsh_core::element::View {
    view()
        .py_1()
        .px_3()
        .rounded_md()
        .border(px(1.0))
        .border_color(rgb(0xb9cbc5))
        .bg(rgb(SURFACE))
}

pub fn about(
    locale: Signal<Locale>,
    mark: ImageSrc,
    update_notice: Signal<String>,
) -> impl IntoElement {
    let licenses = std::env::current_exe().ok().and_then(|executable| {
        let contents = executable.parent()?.parent()?;
        let directory = contents.join("Resources/Licenses");
        directory.is_dir().then_some(directory)
    });
    let project_license = licenses
        .as_ref()
        .map(|directory| directory.join("Stadia-Wave-LICENSE.txt"))
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../LICENSE"));
    let notice_feedback = signal(String::new());
    let open_licenses = |key: &'static str, path: PathBuf| {
        button()
            .on_press(move || {
                if std::process::Command::new("/usr/bin/open")
                    .arg(&path)
                    .status()
                    .is_ok_and(|status| status.success())
                {
                    notice_feedback.set(String::new());
                } else {
                    notice_feedback.set(i18n::t("about.err_open_license").into());
                }
            })
            .child(control().child(text(move || i18n::tr(locale, key)).text_size(px(12.0))))
    };

    view()
        .gap_4()
        .text_color(rgb(INK))
        .text_size(px(12.5))
        .child(heading_tr(locale, "about.title", 19.0))
        .child(rule())
        .child(
            view()
                .flex_row()
                .gap_3()
                .items_center()
                .p_4()
                .rounded_lg()
                .bg(rgb(0xe8f3f0))
                .border_1()
                .border_color(rgb(0xcbe2db))
                .child(
                    view()
                        .w(px(48.0))
                        .h(px(48.0))
                        .flex_none()
                        .rounded_lg()
                        .bg(rgb(SURFACE))
                        .items_center()
                        .justify_center()
                        .child(image(mark).w(px(30.0)).h(px(30.0))),
                )
                .child(
                    view()
                        .flex_1()
                        .gap_1()
                        .child(heading("Stadia Wave", 16.0))
                        .child(
                            text(concat!("Wave Companion · v", env!("CARGO_PKG_VERSION")))
                                .text_size(px(12.0))
                                .text_color(rgb(MUTED)),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            button()
                                .on_press(move || {
                                    spawn(async move {
                                        let _ = open_url("https://github.com/tentacle-pro/stadia_wave")
                                            .await;
                                    });
                                })
                                .child(
                                    view()
                                        .w(px(34.0))
                                        .h(px(34.0))
                                        .rounded_md()
                                        .border_1()
                                        .border_color(rgb(0xb9cbc5))
                                        .bg(rgb(SURFACE))
                                        .items_center()
                                        .justify_center()
                                        .tooltip(
                                            tooltip().delay(180.0).child(
                                                view()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_md()
                                                    .bg(rgb(0x1f2d2a))
                                                    .text_color(rgb(0xf4f8f7))
                                                    .text_size(px(11.5))
                                                    .child(text("GitHub")),
                                            ),
                                        )
                                        .child(github_icon()),
                                ),
                        )
                        .child(
                            button()
                                .on_press(move || {
                                    spawn(async move {
                                        let _ = open_url("https://x.com/GANDAOfoo").await;
                                    });
                                })
                                .child(
                                    view()
                                        .w(px(34.0))
                                        .h(px(34.0))
                                        .rounded_md()
                                        .border_1()
                                        .border_color(rgb(0xb9cbc5))
                                        .bg(rgb(SURFACE))
                                        .items_center()
                                        .justify_center()
                                        .tooltip(
                                            tooltip().delay(180.0).child(
                                                view()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_md()
                                                    .bg(rgb(0x1f2d2a))
                                                    .text_color(rgb(0xf4f8f7))
                                                    .text_size(px(11.5))
                                                    .child(text("Twitter / X")),
                                            ),
                                        )
                                        .child(twitter_bird_icon()),
                                ),
                        ),
                ),
        )
        .child(
            text(move || i18n::tr(locale, "about.tagline"))
            .text_size(px(12.5))
            .text_color(rgb(MUTED)),
        )
        .child(when(
            move || !update_notice.get().is_empty(),
            move || {
                text(move || update_notice.get())
                    .text_size(px(12.0))
                    .text_color(rgb(MUTED))
            },
        ))
        .child(
            view()
                .gap_2()
                .child(heading_tr(locale, "about.acknowledgements", 14.0))
                .child(rule())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .py_1()
                        .child(
                            view()
                                .gap_1()
                                .flex_1()
                                .child(heading("Stadiacast", 13.0))
                                .child(
                                    text(move || i18n::tr(locale, "about.stadiacast_ack"))
                                        .text_size(px(12.0))
                                        .text_color(rgb(MUTED)),
                                ),
                        )
                        .child(
                            button()
                                .on_press(move || {
                                    spawn(async move {
                                        let _ = open_url("https://github.com/jkfran/stadiacast")
                                            .await;
                                    });
                                })
                                .child(
                                    text(move || i18n::tr(locale, "about.project_homepage"))
                                        .text_size(px(12.0))
                                        .text_color(rgb(MINT)),
                                ),
                        ),
                )
                .child(rule())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .py_1()
                        .child(
                            view()
                                .gap_1()
                                .flex_1()
                                .child(heading("VoxtMini", 13.0))
                                .child(
                                    text(move || i18n::tr(locale, "about.voxtmini_ack"))
                                        .text_size(px(12.0))
                                        .text_color(rgb(MUTED)),
                                ),
                        )
                        .child(
                            button()
                                .on_press(move || {
                                    spawn(async move {
                                        let _ = open_url("https://github.com/hehehai/VoxtMini")
                                            .await;
                                    });
                                })
                                .child(
                                    text(move || i18n::tr(locale, "about.project_homepage"))
                                        .text_size(px(12.0))
                                        .text_color(rgb(MINT)),
                                ),
                        ),
                ),
        )
        .child(
            view()
                .gap_2()
                .child(heading_tr(locale, "about.open_source_licenses", 14.0))
                .child(rule())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .py_1()
                        .child(
                            view()
                                .gap_1()
                                .child(heading("Stadia Wave", 13.0))
                                .child(
                                    text("Apache License 2.0")
                                        .text_size(px(12.0))
                                        .text_color(rgb(MUTED)),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(
                                    button()
                                        .on_press(move || {
                                            spawn(async move {
                                                let _ = open_url(
                                                    "https://github.com/tentacle-pro/stadia_wave",
                                                )
                                                .await;
                                            });
                                        })
                                        .child(
                                            text(move || i18n::tr(locale, "about.source_code"))
                                                .text_size(px(12.0))
                                                .text_color(rgb(MINT)),
                                        ),
                                )
                                .child(if cfg!(target_os = "macos") && project_license.is_file() {
                                    open_licenses("about.view_license", project_license).into_element()
                                } else {
                                    button()
                                        .on_press(move || {
                                            spawn(async move {
                                                let _ = open_url(
                                                    "https://www.apache.org/licenses/LICENSE-2.0",
                                                )
                                                .await;
                                            });
                                        })
                                        .child(
                                            text(move || i18n::tr(locale, "about.view_license_arrow"))
                                                .text_size(px(12.0))
                                                .text_color(rgb(MINT)),
                                        )
                                        .into_element()
                                }),
                        ),
                )
                .child(rule())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .py_1()
                        .child(
                            view()
                                .gap_1()
                                .child(heading_tr(locale, "about.third_party", 13.0))
                                .child(
                                    text(move || i18n::tr(locale, "about.third_party_desc"))
                                        .text_size(px(12.0))
                                        .text_color(rgb(MUTED)),
                                ),
                        )
                        .child(if let Some(directory) = licenses {
                            open_licenses("about.open_licenses_dir", directory).into_element()
                        } else {
                            button()
                                .on_press(move || {
                                    spawn(async move {
                                        let _ = open_url(
                                            "https://github.com/tentacle-pro/stadia_wave/blob/main/Cargo.lock",
                                        )
                                        .await;
                                    });
                                })
                                .child(
                                    text(move || i18n::tr(locale, "about.view_dependencies"))
                                        .text_size(px(12.0))
                                        .text_color(rgb(MINT)),
                                )
                                .into_element()
                        }),
                )
                .child(rule())
                .child(when(
                    move || !notice_feedback.get().is_empty(),
                    move || {
                        text(move || notice_feedback.get())
                            .text_size(px(12.0))
                            .text_color(rgb(MUTED))
                    },
                )),
        )
        .child(
            view()
                .pt_1()
                .child(
                    text(move || i18n::tr(locale, "about.trademark"))
                    .text_size(px(11.0))
                    .text_color(rgb(MUTED)),
                ),
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuideLabelMode {
    Stadia,
    Ds4,
    Xbox,
}

impl GuideLabelMode {
    const ALL: &'static [Self] = &[Self::Stadia, Self::Ds4, Self::Xbox];

    pub(crate) const fn from_adapter_mode(mode: wave_adapter::AdapterMode) -> Self {
        match mode {
            wave_adapter::AdapterMode::GamepadDs4 => Self::Ds4,
            wave_adapter::AdapterMode::GamepadXInput => Self::Xbox,
            _ => Self::Stadia,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Stadia => "Stadia",
            Self::Ds4 => "DualShock 4",
            Self::Xbox => "Xbox 360",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GuideChipTone {
    Normal,
    Amber,
    Accent,
    Muted,
}

fn guide_label_chip_dyn(
    label: impl Fn() -> String + 'static,
    tone: impl Fn() -> GuideChipTone + 'static,
) -> impl IntoElement {
    dynamic(move || {
        let cur_tone = tone();
        let (border_hex, bg_hex, fg_hex, weight) = match cur_tone {
            GuideChipTone::Normal => (0xb8d4cc, 0xffffff, INK, FontWeight::MEDIUM),
            GuideChipTone::Amber => (0xf59e0b, 0xfff7ed, 0xb45309, FontWeight::SEMIBOLD),
            GuideChipTone::Accent => (MINT, 0xedf7f4, MINT, FontWeight::SEMIBOLD),
            GuideChipTone::Muted => (0xdce5e2, 0xf7faf9, MUTED, FontWeight::NORMAL),
        };
        view()
            .px(px(7.0))
            .py(px(2.0))
            .rounded_full()
            .border_1()
            .border_color(rgb(border_hex))
            .bg(rgb(bg_hex))
            .child(
                text(label())
                    .whitespace_nowrap()
                    .text_size(px(10.0))
                    .font_weight(weight)
                    .text_color(rgb(fg_hex)),
            )
    })
}

fn draw_guide_ring(mut p: Painter, cx: f32, cy: f32, r: f32, color_hex: u32) -> Painter {
    p = p
        .stroke_style(rgb(color_hex))
        .line_width(1.6)
        .line_dash(&[])
        .begin_path()
        .round_rect(
            bounds(
                point(px(cx - r), px(cy - r)),
                size(px(r * 2.0), px(r * 2.0)),
            ),
            px(r),
        )
        .stroke();
    p
}

fn draw_guide_dot(mut p: Painter, cx: f32, cy: f32, r: f32, color_hex: u32) -> Painter {
    p = p
        .fill_style(rgb(color_hex))
        .stroke_style(rgb(0xffffff))
        .line_width(1.2)
        .begin_path()
        .round_rect(
            bounds(
                point(px(cx - r), px(cy - r)),
                size(px(r * 2.0), px(r * 2.0)),
            ),
            px(r),
        )
        .fill()
        .stroke();
    p
}

pub(crate) fn controller_quick_guide(
    locale: Signal<Locale>,
    default_mode: GuideLabelMode,
) -> impl IntoElement {
    let label_mode = signal(default_mode);

    // Top shoulder edge view (controller-top.webp is 500x172 drawn at 250x86 centered).
    const CANVAS_W: f32 = 488.0;
    const CANVAS_H: f32 = 328.0;
    const TOP_X: f32 = 119.0;
    const TOP_Y: f32 = 20.0;
    const TOP_W: f32 = 250.0;
    const TOP_H: f32 = 86.0;

    // Exact top-edge feature coordinates measured from controller-top.webp
    const L2_X: f32 = TOP_X + 0.199 * TOP_W;
    const L2_Y: f32 = TOP_Y + 0.236 * TOP_H;
    const L1_X: f32 = TOP_X + 0.196 * TOP_W;
    const L1_Y: f32 = TOP_Y + 0.545 * TOP_H;
    const R2_X: f32 = TOP_X + 0.800 * TOP_W;
    const R2_Y: f32 = TOP_Y + 0.236 * TOP_H;
    const R1_X: f32 = TOP_X + 0.803 * TOP_W;
    const R1_Y: f32 = TOP_Y + 0.545 * TOP_H;
    const USBC_X: f32 = TOP_X + 0.499 * TOP_W;
    const USBC_Y: f32 = TOP_Y + 0.504 * TOP_H;

    // Front view (controller.webp is 470x235 drawn at 280x140 centered).
    const IMG_X: f32 = 104.0;
    const IMG_Y: f32 = 152.0;
    const IMG_W: f32 = 280.0;
    const IMG_H: f32 = 140.0;
    const SCALE: f32 = IMG_W / 470.0;

    const OPT_X: f32 = IMG_X + 191.0 * SCALE;
    const OPT_Y: f32 = IMG_Y + 43.0 * SCALE;
    const MENU_X: f32 = IMG_X + 277.0 * SCALE;
    const MENU_Y: f32 = IMG_Y + 43.0 * SCALE;
    const ASST_X: f32 = IMG_X + 207.0 * SCALE;
    const ASST_Y: f32 = IMG_Y + 69.0 * SCALE;
    const CAP_X: f32 = IMG_X + 261.0 * SCALE;
    const CAP_Y: f32 = IMG_Y + 69.0 * SCALE;
    const STADIA_X: f32 = IMG_X + 235.0 * SCALE;
    const STADIA_Y: f32 = IMG_Y + 116.0 * SCALE;
    const DPAD_X: f32 = IMG_X + 131.0 * SCALE;
    const DPAD_Y: f32 = IMG_Y + 68.0 * SCALE;
    const ABXY_X: f32 = IMG_X + 339.0 * SCALE;
    const ABXY_Y: f32 = IMG_Y + 68.0 * SCALE;
    const LS_X: f32 = IMG_X + 178.0 * SCALE;
    const LS_Y: f32 = IMG_Y + 116.0 * SCALE;
    const RS_X: f32 = IMG_X + 292.0 * SCALE;
    const RS_Y: f32 = IMG_Y + 116.0 * SCALE;

    view()
        .gap_2()
        // 3-way label mode switcher: Stadia | DualShock 4 | Xbox 360
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    text(move || i18n::tr(locale, "guide.mode_label"))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(MUTED)),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .p(px(2.0))
                        .rounded_full()
                        .bg(rgb(0xe4f1ee))
                        .children(GuideLabelMode::ALL.iter().copied().map(|mode| {
                            button().on_press(move || label_mode.set(mode)).child(dynamic(
                                move || {
                                    let active = label_mode.get() == mode;
                                    view()
                                        .px_3()
                                        .py(px(3.0))
                                        .rounded_full()
                                        .bg(rgb(if active { 0xffffff } else { 0xe4f1ee }))
                                        .child(
                                            text(mode.label())
                                                .whitespace_nowrap()
                                                .text_size(px(10.5))
                                                .font_weight(if active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(rgb(if active { MINT } else { MUTED })),
                                        )
                                },
                            ))
                        })),
                ),
        )
        // Unified Dual-View Diagram: Top Shoulder Edge + Front Face View
        .child(
            view()
                .w_full()
                .items_center()
                .rounded_lg()
                .bg(rgb(0xf4f9f7))
                .border_1()
                .border_color(rgb(0xdce8e4))
                .py_1()
                .child(
                    view()
                        .relative()
                        .w(px(CANVAS_W))
                        .h(px(CANVAS_H))
                        // Top shoulder edge render
                        .child(
                            controller_top_image()
                                .absolute()
                                .left(px(TOP_X))
                                .top(px(TOP_Y))
                                .w(px(TOP_W))
                                .h(px(TOP_H)),
                        )
                        // Front face render
                        .child(
                            controller_image()
                                .absolute()
                                .left(px(IMG_X))
                                .top(px(IMG_Y))
                                .w(px(IMG_W))
                                .h(px(IMG_H)),
                        )
                        // Vector leader lines & indicator rings (reactive to label mode)
                        .child(dynamic(move || {
                            let mode = label_mode.get();
                            let remote_only_muted = mode != GuideLabelMode::Stadia;
                            let shoulder_hex = if mode == GuideLabelMode::Xbox {
                                MINT
                            } else {
                                0x0f766e
                            };
                            let asst_hex = if remote_only_muted {
                                0x94a3b8
                            } else {
                                0x2563eb
                            };
                            let cap_hex = if remote_only_muted {
                                0x94a3b8
                            } else {
                                0x64748b
                            };
                            canvas(move || {
                                let mut p = Painter::new()
                                    .line_cap(nsh_core::canvas::LineCap::Round)
                                    .line_dash(&[])
                                    .line_width(1.3);

                                // Soft dashed divider between Top and Front views
                                p = p
                                    .stroke_style(rgba(0xb8d4ccaa))
                                    .line_width(1.0)
                                    .line_dash(&[px(4.0), px(4.0)])
                                    .begin_path()
                                    .move_to(16.0, 110.0)
                                    .line_to(CANVAS_W - 16.0, 110.0)
                                    .stroke()
                                    .line_dash(&[])
                                    .line_width(1.3);

                                // Top view: L2/R2 triggers & L1/R1 bumpers
                                p = p
                                    .stroke_style(rgb(shoulder_hex))
                                    .begin_path()
                                    .move_to(L2_X, L2_Y)
                                    .line_to(86.0, L2_Y)
                                    .move_to(L1_X, L1_Y)
                                    .line_to(86.0, L1_Y)
                                    .move_to(R2_X, R2_Y)
                                    .line_to(CANVAS_W - 86.0, R2_Y)
                                    .move_to(R1_X, R1_Y)
                                    .line_to(CANVAS_W - 86.0, R1_Y)
                                    .stroke();
                                p = draw_guide_dot(p, L2_X, L2_Y, 3.6, shoulder_hex);
                                p = draw_guide_dot(p, L1_X, L1_Y, 3.6, shoulder_hex);
                                p = draw_guide_dot(p, R2_X, R2_Y, 3.6, shoulder_hex);
                                p = draw_guide_dot(p, R1_X, R1_Y, 3.6, shoulder_hex);

                                // Top view: USB-C port centered above
                                p = p
                                    .stroke_style(rgb(0x64748b))
                                    .line_width(1.2)
                                    .begin_path()
                                    .move_to(USBC_X, USBC_Y - 5.5)
                                    .line_to(USBC_X, 24.0)
                                    .stroke();
                                p = draw_guide_ring(p, USBC_X, USBC_Y, 5.5, 0x64748b);

                                // Front view: Assistant (outer upper-left, never crosses Options)
                                p = p
                                    .stroke_style(rgb(asst_hex))
                                    .line_width(1.2)
                                    .begin_path()
                                    .move_to(ASST_X, ASST_Y - 5.0)
                                    .line_to(ASST_X, 125.0)
                                    .line_to(146.0, 125.0)
                                    .stroke();
                                p = draw_guide_ring(p, ASST_X, ASST_Y, 5.0, asst_hex);

                                // Front view: Capture (outer upper-right, never crosses Menu)
                                p = p
                                    .stroke_style(rgb(cap_hex))
                                    .line_width(1.2)
                                    .begin_path()
                                    .move_to(CAP_X, CAP_Y - 5.0)
                                    .line_to(CAP_X, 125.0)
                                    .line_to(CANVAS_W - 146.0, 125.0)
                                    .stroke();
                                p = draw_guide_ring(p, CAP_X, CAP_Y, 5.0, cap_hex);

                                // Front view: Options (⋯) & Menu (≡) (lower lane, zero crossing)
                                p = p
                                    .stroke_style(rgb(MINT))
                                    .line_width(1.3)
                                    .begin_path()
                                    .move_to(OPT_X, OPT_Y - 5.5)
                                    .line_to(OPT_X, 151.0)
                                    .line_to(96.0, 151.0)
                                    .move_to(MENU_X, MENU_Y - 5.5)
                                    .line_to(MENU_X, 151.0)
                                    .line_to(CANVAS_W - 96.0, 151.0)
                                    .stroke();
                                p = draw_guide_ring(p, OPT_X, OPT_Y, 5.5, MINT);
                                p = draw_guide_ring(p, MENU_X, MENU_Y, 5.5, MINT);

                                // Front view: D-Pad (left) & ABXY (right)
                                p = p
                                    .stroke_style(rgb(MINT))
                                    .line_width(1.3)
                                    .begin_path()
                                    .move_to(DPAD_X - 16.5, DPAD_Y)
                                    .line_to(66.0, DPAD_Y)
                                    .move_to(ABXY_X + 16.5, ABXY_Y)
                                    .line_to(CANVAS_W - 88.0, ABXY_Y)
                                    .stroke();
                                p = draw_guide_ring(p, DPAD_X, DPAD_Y, 16.5, MINT);
                                p = draw_guide_ring(p, ABXY_X, ABXY_Y, 16.5, MINT);

                                // Front view: Left Stick & Right Stick
                                p = p
                                    .stroke_style(rgb(MINT))
                                    .line_width(1.3)
                                    .begin_path()
                                    .move_to(LS_X - 10.0, LS_Y + 10.0)
                                    .line_to(144.0, 276.0)
                                    .line_to(98.0, 276.0)
                                    .move_to(RS_X + 10.0, RS_Y + 10.0)
                                    .line_to(CANVAS_W - 144.0, 276.0)
                                    .line_to(CANVAS_W - 98.0, 276.0)
                                    .stroke();
                                p = draw_guide_ring(p, LS_X, LS_Y, 13.0, MINT);
                                p = draw_guide_ring(p, RS_X, RS_Y, 13.0, MINT);

                                // Front view: Center Stadia / PS / Xbox button (amber highlight)
                                p = p
                                    .stroke_style(rgb(0xd97706))
                                    .line_width(1.5)
                                    .begin_path()
                                    .move_to(STADIA_X, STADIA_Y + 8.0)
                                    .line_to(STADIA_X, 297.0)
                                    .stroke();
                                draw_guide_ring(p, STADIA_X, STADIA_Y, 8.0, 0xd97706)
                            })
                            .absolute()
                            .left(px(0.0))
                            .top(px(0.0))
                            .w(px(CANVAS_W))
                            .h(px(CANVAS_H))
                        }))
                        // Subtle section tags
                        .child(
                            text(move || i18n::tr(locale, "guide.top_view_tag"))
                                .absolute()
                                .left(px(12.0))
                                .top(px(7.0))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(0x6e8780)),
                        )
                        .child(
                            text(move || i18n::tr(locale, "guide.front_view_tag"))
                                .absolute()
                                .left(px(12.0))
                                .top(px(116.0))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(0x6e8780)),
                        )
                        // Top view: USB-C
                        .child(
                            view()
                                .absolute()
                                .left(px(208.0))
                                .top(px(4.0))
                                .w(px(72.0))
                                .items_center()
                                .child(guide_label_chip_dyn(
                                    || "USB-C".to_string(),
                                    || GuideChipTone::Muted,
                                )),
                        )
                        // Top view: L2 / LT & L1 / LB
                        .child(
                            view()
                                .absolute()
                                .left(px(10.0))
                                .top(px(L2_Y - 10.0))
                                .child(guide_label_chip_dyn(
                                    move || {
                                        i18n::tr(
                                            locale,
                                            if label_mode.get() == GuideLabelMode::Xbox {
                                                "guide.lt_trigger"
                                            } else {
                                                "guide.l2_trigger"
                                            },
                                        )
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Xbox {
                                            GuideChipTone::Accent
                                        } else {
                                            GuideChipTone::Normal
                                        }
                                    },
                                )),
                        )
                        .child(
                            view()
                                .absolute()
                                .left(px(10.0))
                                .top(px(L1_Y - 10.0))
                                .child(guide_label_chip_dyn(
                                    move || {
                                        i18n::tr(
                                            locale,
                                            if label_mode.get() == GuideLabelMode::Xbox {
                                                "guide.lb_bumper"
                                            } else {
                                                "guide.l1_bumper"
                                            },
                                        )
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Xbox {
                                            GuideChipTone::Accent
                                        } else {
                                            GuideChipTone::Normal
                                        }
                                    },
                                )),
                        )
                        // Top view: R2 / RT & R1 / RB
                        .child(
                            view()
                                .absolute()
                                .right(px(10.0))
                                .top(px(R2_Y - 10.0))
                                .child(guide_label_chip_dyn(
                                    move || {
                                        i18n::tr(
                                            locale,
                                            if label_mode.get() == GuideLabelMode::Xbox {
                                                "guide.rt_trigger"
                                            } else {
                                                "guide.r2_trigger"
                                            },
                                        )
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Xbox {
                                            GuideChipTone::Accent
                                        } else {
                                            GuideChipTone::Normal
                                        }
                                    },
                                )),
                        )
                        .child(
                            view()
                                .absolute()
                                .right(px(10.0))
                                .top(px(R1_Y - 10.0))
                                .child(guide_label_chip_dyn(
                                    move || {
                                        i18n::tr(
                                            locale,
                                            if label_mode.get() == GuideLabelMode::Xbox {
                                                "guide.rb_bumper"
                                            } else {
                                                "guide.r1_bumper"
                                            },
                                        )
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Xbox {
                                            GuideChipTone::Accent
                                        } else {
                                            GuideChipTone::Normal
                                        }
                                    },
                                )),
                        )
                        // Front view: Assistant / Capture (upper lane)
                        .child(
                            view()
                                .absolute()
                                .left(px(10.0))
                                .top(px(115.0))
                                .w(px(134.0))
                                .items_end()
                                .child(guide_label_chip_dyn(
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Stadia {
                                            "Assistant".to_string()
                                        } else {
                                            format!(
                                                "Assistant{}",
                                                i18n::tr(locale, "guide.remote_only_suffix")
                                            )
                                        }
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Stadia {
                                            GuideChipTone::Normal
                                        } else {
                                            GuideChipTone::Muted
                                        }
                                    },
                                )),
                        )
                        .child(
                            view()
                                .absolute()
                                .right(px(10.0))
                                .top(px(115.0))
                                .w(px(134.0))
                                .items_start()
                                .child(guide_label_chip_dyn(
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Stadia {
                                            "Capture".to_string()
                                        } else {
                                            format!(
                                                "Capture{}",
                                                i18n::tr(locale, "guide.remote_only_suffix")
                                            )
                                        }
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Stadia {
                                            GuideChipTone::Normal
                                        } else {
                                            GuideChipTone::Muted
                                        }
                                    },
                                )),
                        )
                        // Front view: Options (⋯) -> Share / Back, Menu (≡) -> Options / Start
                        .child(
                            view()
                                .absolute()
                                .left(px(10.0))
                                .top(px(141.0))
                                .w(px(84.0))
                                .items_end()
                                .child(guide_label_chip_dyn(
                                    move || match label_mode.get() {
                                        GuideLabelMode::Stadia => "Options (⋯)".to_string(),
                                        GuideLabelMode::Ds4 => "Share (⋯)".to_string(),
                                        GuideLabelMode::Xbox => "Back (⋯)".to_string(),
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Stadia {
                                            GuideChipTone::Normal
                                        } else {
                                            GuideChipTone::Accent
                                        }
                                    },
                                )),
                        )
                        .child(
                            view()
                                .absolute()
                                .right(px(10.0))
                                .top(px(141.0))
                                .w(px(84.0))
                                .items_start()
                                .child(guide_label_chip_dyn(
                                    move || match label_mode.get() {
                                        GuideLabelMode::Stadia => "Menu (≡)".to_string(),
                                        GuideLabelMode::Ds4 => "Options (≡)".to_string(),
                                        GuideLabelMode::Xbox => "Start (≡)".to_string(),
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Stadia {
                                            GuideChipTone::Normal
                                        } else {
                                            GuideChipTone::Accent
                                        }
                                    },
                                )),
                        )
                        // Front view: D-Pad / ABXY
                        .child(
                            view()
                                .absolute()
                                .left(px(10.0))
                                .top(px(DPAD_Y - 10.0))
                                .child(guide_label_chip_dyn(
                                    move || i18n::tr(locale, "guide.dpad"),
                                    || GuideChipTone::Normal,
                                )),
                        )
                        .child(
                            view()
                                .absolute()
                                .right(px(10.0))
                                .top(px(ABXY_Y - 10.0))
                                .items_end()
                                .gap(px(3.0))
                                .child(guide_label_chip_dyn(
                                    move || match label_mode.get() {
                                        GuideLabelMode::Ds4 => "× · ○ · □ · △".to_string(),
                                        GuideLabelMode::Stadia | GuideLabelMode::Xbox => {
                                            "A / B / X / Y".to_string()
                                        }
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Ds4 {
                                            GuideChipTone::Accent
                                        } else {
                                            GuideChipTone::Normal
                                        }
                                    },
                                ))
                                .child(when(
                                    move || label_mode.get() == GuideLabelMode::Ds4,
                                    move || {
                                        view()
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(rgba(0xffffffdd))
                                            .border_1()
                                            .border_color(rgb(0xdce8e4))
                                            .items_end()
                                            .child(
                                                text("Y=△  B=○")
                                                    .text_size(px(9.0))
                                                    .text_color(rgb(MUTED)),
                                            )
                                            .child(
                                                text("X=□  A=×")
                                                    .text_size(px(9.0))
                                                    .text_color(rgb(MUTED)),
                                            )
                                    },
                                )),
                        )
                        // Front view: Left Stick / Right Stick
                        .child(
                            view()
                                .absolute()
                                .left(px(10.0))
                                .top(px(266.0))
                                .child(guide_label_chip_dyn(
                                    move || {
                                        i18n::tr(
                                            locale,
                                            if label_mode.get() == GuideLabelMode::Xbox {
                                                "guide.l_stick_xbox"
                                            } else {
                                                "guide.l_stick"
                                            },
                                        )
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Xbox {
                                            GuideChipTone::Accent
                                        } else {
                                            GuideChipTone::Normal
                                        }
                                    },
                                )),
                        )
                        .child(
                            view()
                                .absolute()
                                .right(px(10.0))
                                .top(px(266.0))
                                .child(guide_label_chip_dyn(
                                    move || {
                                        i18n::tr(
                                            locale,
                                            if label_mode.get() == GuideLabelMode::Xbox {
                                                "guide.r_stick_xbox"
                                            } else {
                                                "guide.r_stick"
                                            },
                                        )
                                    },
                                    move || {
                                        if label_mode.get() == GuideLabelMode::Xbox {
                                            GuideChipTone::Accent
                                        } else {
                                            GuideChipTone::Normal
                                        }
                                    },
                                )),
                        )
                        // Front view: Stadia / PS / Xbox bottom-center
                        .child(
                            view()
                                .absolute()
                                .left(px(164.0))
                                .top(px(297.0))
                                .w(px(160.0))
                                .items_center()
                                .child(guide_label_chip_dyn(
                                    move || match label_mode.get() {
                                        GuideLabelMode::Stadia => "Stadia (S)".to_string(),
                                        GuideLabelMode::Ds4 => "PS · Stadia".to_string(),
                                        GuideLabelMode::Xbox => "Xbox · Stadia".to_string(),
                                    },
                                    || GuideChipTone::Amber,
                                )),
                        ),
                ),
        )
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded_md()
                        .bg(rgb(0xf6faf8))
                        .border_1()
                        .border_color(rgb(0xe2ede9))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .child(kbd_chip("Stadia"))
                                .child(
                                    text("1s")
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(MUTED)),
                                ),
                        )
                        .child(
                            text(move || i18n::tr(locale, "guide.power_on"))
                                .text_size(px(11.0))
                                .text_color(rgb(INK)),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded_md()
                        .bg(rgb(0xf6faf8))
                        .border_1()
                        .border_color(rgb(0xe2ede9))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .child(kbd_chip("Stadia"))
                                .child(
                                    text("4s")
                                        .text_size(px(10.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(MUTED)),
                                ),
                        )
                        .child(
                            text(move || i18n::tr(locale, "guide.power_off"))
                                .text_size(px(11.0))
                                .text_color(rgb(INK)),
                        ),
                ),
        )
        .child(
            text(move || i18n::tr(locale, "guide.extra_tips"))
                .text_size(px(10.5))
                .text_color(rgb(MUTED)),
        )
}

fn kbd_chip(label: &'static str) -> impl IntoElement {
    view()
        .px(px(5.0))
        .py(px(1.0))
        .rounded_sm()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(0xc8d8d3))
        .child(
            text(label)
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(INK)),
        )
}

fn shortcut_row(
    keys: &[&'static str],
    hold_suffix: Option<&'static str>,
    desc: impl Fn() -> String + 'static,
) -> impl IntoElement {
    let mut left = view().flex_row().items_center().gap(px(3.0));
    for (idx, k) in keys.iter().enumerate() {
        if idx > 0 {
            left = left.child(text("+").text_size(px(10.0)).text_color(rgb(0x7a908a)));
        }
        left = left.child(kbd_chip(k));
    }
    if let Some(sfx) = hold_suffix {
        left = left.child(
            text(sfx)
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(MUTED))
                .pl(px(2.0)),
        );
    }
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .child(left)
        .child(text(desc).text_size(px(10.5)).text_color(rgb(MUTED)))
}

fn status_badge(label: String, bg_hex: u32, border_hex: u32, text_hex: u32) -> impl IntoElement {
    view()
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(rgb(border_hex))
        .bg(rgb(bg_hex))
        .child(
            text(label)
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(text_hex)),
        )
}

fn compact_badge_row(
    locale: Signal<Locale>,
    key: &'static str,
    val_key: &'static str,
    active: bool,
) -> impl IntoElement {
    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .py_1()
                .child(
                    text(move || i18n::tr(locale, key))
                        .text_size(px(12.0))
                        .text_color(rgb(MUTED)),
                )
                .child(
                    view()
                        .px_2()
                        .py(px(1.5))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(if active { 0xa9d4c7 } else { RULE }))
                        .bg(rgb(if active { 0xedf7f4 } else { 0xf4f6f5 }))
                        .child(
                            text(move || i18n::tr(locale, val_key))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(if active { MINT } else { MUTED })),
                        ),
                ),
        )
        .child(rule())
}

fn draw_wifi_arcs(mut p: Painter, cx: f32, cy: f32, pointing_right: bool) -> Painter {
    let dir = if pointing_right { 1.0_f32 } else { -1.0_f32 };
    for (r, dy) in [(7.0_f32, 6.0_f32), (12.0_f32, 10.5_f32)] {
        p = p
            .begin_path()
            .move_to(cx + dir * (r * 0.55), cy - dy)
            .quadratic_curve_to(
                point(px(cx + dir * (r * 1.15)), px(cy)),
                point(px(cx + dir * (r * 0.55)), px(cy + dy)),
            )
            .stroke();
    }
    p
}

fn draw_usb_cap(mut p: Painter, x: f32, y: f32, color_hex: u32, filled: bool) -> Painter {
    if filled {
        p = p
            .fill_style(rgb(color_hex))
            .begin_path()
            .round_rect(
                bounds(point(px(x - 4.5), px(y - 4.5)), size(px(9.0), px(9.0))),
                px(4.5),
            )
            .fill()
            .fill_style(rgb(0xffffff))
            .begin_path()
            .round_rect(
                bounds(point(px(x - 2.0), px(y - 2.0)), size(px(4.0), px(4.0))),
                px(2.0),
            )
            .fill();
    } else {
        p = p
            .fill_style(rgb(0xf4f9f7))
            .stroke_style(rgb(color_hex))
            .line_width(1.6)
            .line_dash(&[])
            .begin_path()
            .round_rect(
                bounds(point(px(x - 4.0), px(y - 4.0)), size(px(8.0), px(8.0))),
                px(4.0),
            )
            .fill()
            .stroke();
    }
    p
}

fn micro_action_btn_view(label: String) -> nsh_core::element::View {
    view()
        .px(px(10.0))
        .py(px(2.5))
        .rounded_full()
        .border_1()
        .border_color(rgb(0xc3d6d0))
        .bg(rgb(0xffffff))
        .hover(|s| s.bg(rgb(0xeaf5f2)).border_color(rgb(0x8bc0b1)))
        .child(
            text(label)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(MINT)),
        )
}

fn input_device_options(selected: &str) -> Vec<String> {
    let mut names = wave_adapter::audio::list_input_device_names();
    if !names
        .iter()
        .any(|n| n.to_ascii_lowercase().contains("stadiawave"))
    {
        names.insert(0, crate::voxtmini::DEFAULT_MIC_QUERY.to_owned());
    }
    let trimmed = selected.trim();
    if !trimmed.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(trimmed)) {
        names.push(trimmed.to_owned());
    }
    names
}

#[allow(clippy::too_many_arguments)]
pub fn overview(
    locale: Signal<Locale>,
    model: Signal<ViewState>,
    provider: Signal<String>,
    endpoint: Signal<String>,
    page: Signal<usize>,
    commands: tokio::sync::mpsc::UnboundedSender<Command>,
    fw_update: Signal<crate::adapter_updater::AdapterUpdateState>,
    fw_update_shared: std::sync::Arc<std::sync::Mutex<crate::adapter_updater::AdapterUpdateState>>,
    flash_wizard: Signal<bool>,
) -> impl IntoElement {
    let stats = signal(crate::statistics::read());
    let default_output = signal(wave_adapter::audio::default_output_device_name());
    let selected_mic = signal(crate::voxtmini::selected_mic());
    let input_devices = signal(input_device_options(&selected_mic.get()));
    let ble_wizard = signal(false);
    let ble_countdown = signal(Option::<u8>::None);
    let ble_was_open = signal(false);
    let ble_baseline_count = signal(0usize);
    let ble_paired_success = signal(false);
    let ble_confetti_frame = signal(0u32);
    let adapter_update_open = signal(false);
    let gamepad_profile_open = signal(false);
    let controller_guide_open = signal(false);
    let direct_usb = signal(wave_flasher::detect_usb_state());
    effect(move || {
        let open = ble_wizard.get();
        let cur_cnt = ready_controller_count(&model.get());
        if open && !ble_was_open.get() {
            ble_was_open.set(true);
            ble_baseline_count.set(cur_cnt);
            ble_paired_success.set(false);
            ble_confetti_frame.set(0);
        } else if !open && ble_was_open.get() {
            ble_was_open.set(false);
            ble_paired_success.set(false);
            ble_confetti_frame.set(0);
        } else if open && !ble_paired_success.get() && cur_cnt > ble_baseline_count.get() {
            ble_paired_success.set(true);
            ble_countdown.set(None);
            ble_confetti_frame.set(1);
        }
    });
    set_interval(std::time::Duration::from_millis(33), move || {
        if ble_wizard.get() && ble_paired_success.get() {
            let f = ble_confetti_frame.get();
            if f > 0 && f < 95 {
                ble_confetti_frame.set(f + 1);
            }
        }
    });
    set_interval(std::time::Duration::from_secs(1), move || {
        if let Some(secs) = ble_countdown.get() {
            if !ble_wizard.get() || ble_paired_success.get() {
                ble_countdown.set(None);
            } else if secs > 0 {
                ble_countdown.set(Some(secs - 1));
            }
        }
        let next_usb = wave_flasher::detect_usb_state();
        if next_usb != direct_usb.get() {
            direct_usb.set(next_usb);
        }
    });
    set_interval(std::time::Duration::from_millis(750), move || {
        let next = crate::statistics::read();
        if next != stats.get() {
            stats.set(next);
        }
        let next_out = wave_adapter::audio::default_output_device_name();
        if next_out != default_output.get() {
            default_output.set(next_out);
        }
        let next_inputs = input_device_options(&selected_mic.get());
        if next_inputs != input_devices.get() {
            input_devices.set(next_inputs);
        }
    });
    let controller_ready = move || {
        model
            .get()
            .hardware
            .controllers
            .iter()
            .any(|controller| controller.ready)
    };
    let adapter_present = move || model.get().adapter_mode.is_connected();
    let is_remote = move || model.get().adapter_mode.is_remote();
    let cmd_rumble = commands.clone();
    let cmd_pulse = commands.clone();
    let cmd_swap = commands.clone();
    let cmd_remote_slot = commands.clone();
    let cmd_tandem = commands.clone();
    let cmd_to_gamepad = commands.clone();
    let cmd_to_remote = commands.clone();
    let cmd_fw_flash = commands.clone();
    let cmd_profile = commands.clone();
    let cmd_profile_modal = commands.clone();
    let cmd_ble = commands;
    view()
        .flex_1()
        .p_5()
        .gap_3()
        .text_color(rgb(INK))
        .text_size(px(12.5))
        .child(
            // Top bar: compact 19px title + info tooltip on left, status pill on right (draggable)
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .window_drag(true)
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(heading_tr(locale, "overview.title", 19.0))
                        .child(info_hint(locale, "overview.subtitle")),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(move || {
                            rgb(if is_remote() && controller_ready() {
                                0xdcf0ea
                            } else if adapter_present() {
                                0xeaf2ef
                            } else {
                                0xedf0ef
                            })
                        })
                        .child(
                            view()
                                .w(px(7.0))
                                .h(px(7.0))
                                .rounded_full()
                                .bg(move || {
                                    rgb(if adapter_present() { MINT } else { 0x94a49e })
                                }),
                        )
                        .child(
                            text(move || {
                                let s = model.get();
                                if s.switching_mode {
                                    i18n::tr(locale, "overview.mode_switching")
                                } else if s.adapter_mode.is_remote() && controller_ready() {
                                    i18n::tr(locale, "overview.mode_remote_ready")
                                } else if s.adapter_mode.is_remote() {
                                    i18n::tr(locale, "overview.mode_remote_waiting")
                                } else {
                                    match s.adapter_mode {
                                        wave_adapter::AdapterMode::Disconnected => {
                                            i18n::tr(locale, "overview.disconnected")
                                        }
                                        wave_adapter::AdapterMode::GamepadDs4 => {
                                            if locale.get() == Locale::ZhHans {
                                                "手柄模式 (DS4)".into()
                                            } else {
                                                "Gamepad Mode (DS4)".into()
                                            }
                                        }
                                        wave_adapter::AdapterMode::GamepadXInput => {
                                            if locale.get() == Locale::ZhHans {
                                                "手柄模式 (Xbox 360)".into()
                                            } else {
                                                "Gamepad Mode (Xbox 360)".into()
                                            }
                                        }
                                        wave_adapter::AdapterMode::Remote => {
                                            i18n::tr(locale, "overview.mode_remote_waiting")
                                        }
                                    }
                                }
                            })
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || {
                                rgb(if adapter_present() { MINT } else { MUTED })
                            }),
                        ),
                ),
        )
        .child(rule())
        .child(
            // Triangle Hardware Topology Stage:
            //   Top-Center: MacBook / Wave Companion (with inline ASR link)
            //   Bottom-Left: Stadia Wave Adapter
            //   Bottom-Right: Stadia Controller(s)
            view()
                .w_full()
                .items_center()
                .rounded_xl()
                .bg(rgb(0xf4f9f7))
                .border_1()
                .border_color(rgb(0xdce8e4))
                .py_1()
                .child(
                    view()
                        .relative()
                        .w(px(780.0))
                        .h(px(184.0))
                        // Layer 1: Vector link canvas
                        .child(
                            canvas(move || {
                                let s = model.get();
                                let adapter_ok = s.adapter_mode.is_connected();
                                let p1_ready = s.slots[0].ready;
                                let p2_ready = s.slots[1].ready;
                                let any_ready = p1_ready
                                    || p2_ready
                                    || s.hardware.controllers.iter().any(|c| c.ready);
                                let dual_ready = p1_ready && p2_ready;
                                let tandem = s.tandem_mode;
                                let ble_active =
                                    ble_wizard.get() || ble_countdown.get().is_some();
                                let direct_usb_active = direct_usb.get()
                                    != wave_flasher::UsbDeviceState::Disconnected
                                    || flash_wizard.get();

                                let mut p = Painter::new()
                                    .line_cap(nsh_core::canvas::LineCap::Round);

                                // Edge 1 — Top-Left Diagonal: PC <-> Adapter (USB-C wired)
                                if adapter_ok {
                                    p = p
                                        .line_dash(&[])
                                        .stroke_style(rgb(MINT))
                                        .line_width(2.5)
                                        .begin_path()
                                        .move_to(306.0, 48.0)
                                        .quadratic_curve_to(
                                            point(px(202.0), px(62.0)),
                                            point(px(156.0), px(110.0)),
                                        )
                                        .stroke();
                                    p = draw_usb_cap(p, 306.0, 48.0, MINT, true);
                                    p = draw_usb_cap(p, 156.0, 110.0, MINT, true);
                                } else {
                                    p = p
                                        .line_dash(&[px(5.0), px(5.0)])
                                        .stroke_style(rgb(0xb2c2bc))
                                        .line_width(1.6)
                                        .begin_path()
                                        .move_to(306.0, 48.0)
                                        .quadratic_curve_to(
                                            point(px(202.0), px(62.0)),
                                            point(px(156.0), px(110.0)),
                                        )
                                        .stroke();
                                    p = draw_usb_cap(p, 306.0, 48.0, 0x9cb0a9, false);
                                    p = draw_usb_cap(p, 156.0, 110.0, 0x9cb0a9, false);
                                }

                                // Edge 2 — Top-Right Diagonal: PC <-> Controller (Direct USB for FW flash)
                                if direct_usb_active {
                                    p = p
                                        .line_dash(&[])
                                        .stroke_style(rgb(0xd97706))
                                        .line_width(2.5)
                                        .begin_path()
                                        .move_to(474.0, 48.0)
                                        .quadratic_curve_to(
                                            point(px(578.0), px(62.0)),
                                            point(px(640.0), px(110.0)),
                                        )
                                        .stroke();
                                    p = draw_usb_cap(p, 474.0, 48.0, 0xd97706, true);
                                    p = draw_usb_cap(p, 640.0, 110.0, 0xd97706, true);
                                } else {
                                    p = p
                                        .line_dash(&[px(4.0), px(5.0)])
                                        .stroke_style(rgb(0xcbd8d3))
                                        .line_width(1.2)
                                        .begin_path()
                                        .move_to(474.0, 48.0)
                                        .quadratic_curve_to(
                                            point(px(578.0), px(62.0)),
                                            point(px(640.0), px(110.0)),
                                        )
                                        .stroke();
                                }

                                // Edge 3 — Bottom Horizontal: Adapter <-> Controller (Wi-Fi 2.4G / BLE pairing)
                                if ble_active {
                                    p = p
                                        .line_dash(&[px(6.0), px(4.0)])
                                        .stroke_style(rgb(0x2563eb))
                                        .line_width(1.8)
                                        .begin_path()
                                        .move_to(186.0, 136.0)
                                        .line_to(608.0, 136.0)
                                        .move_to(186.0, 144.0)
                                        .line_to(608.0, 144.0)
                                        .stroke()
                                        .line_dash(&[])
                                        .line_width(1.6);
                                    p = draw_wifi_arcs(p, 188.0, 140.0, true);
                                    p = draw_wifi_arcs(p, 606.0, 140.0, false);
                                } else if dual_ready && tandem {
                                    p = p
                                        .line_dash(&[])
                                        .stroke_style(rgb(0x14967f))
                                        .line_width(1.8)
                                        .begin_path()
                                        .move_to(608.0, 128.0)
                                        .bezier_curve_to(
                                            point(px(480.0), px(128.0)),
                                            point(px(390.0), px(140.0)),
                                            point(px(330.0), px(140.0)),
                                        )
                                        .stroke()
                                        .begin_path()
                                        .move_to(608.0, 152.0)
                                        .bezier_curve_to(
                                            point(px(480.0), px(152.0)),
                                            point(px(390.0), px(140.0)),
                                            point(px(330.0), px(140.0)),
                                        )
                                        .stroke()
                                        .line_width(2.6)
                                        .begin_path()
                                        .move_to(330.0, 140.0)
                                        .line_to(186.0, 140.0)
                                        .stroke()
                                        .fill_style(rgb(0x14967f))
                                        .begin_path()
                                        .round_rect(
                                            bounds(point(px(326.5), px(136.5)), size(px(7.0), px(7.0))),
                                            px(3.5),
                                        )
                                        .fill()
                                        .line_width(1.6);
                                    p = draw_wifi_arcs(p, 188.0, 140.0, true);
                                } else if dual_ready {
                                    p = p
                                        .line_dash(&[])
                                        .stroke_style(rgb(0x14967f))
                                        .line_width(1.9)
                                        .begin_path()
                                        .move_to(186.0, 134.0)
                                        .quadratic_curve_to(
                                            point(px(397.0), px(122.0)),
                                            point(px(608.0), px(134.0)),
                                        )
                                        .move_to(186.0, 146.0)
                                        .quadratic_curve_to(
                                            point(px(397.0), px(158.0)),
                                            point(px(608.0), px(146.0)),
                                        )
                                        .stroke()
                                        .line_width(1.5);
                                    p = draw_wifi_arcs(p, 188.0, 140.0, true);
                                    p = draw_wifi_arcs(p, 606.0, 140.0, false);
                                } else if any_ready {
                                    p = p
                                        .line_dash(&[])
                                        .stroke_style(rgb(0x14967f))
                                        .line_width(2.0)
                                        .begin_path()
                                        .move_to(186.0, 140.0)
                                        .line_to(608.0, 140.0)
                                        .stroke()
                                        .line_width(1.6);
                                    p = draw_wifi_arcs(p, 188.0, 140.0, true);
                                    p = draw_wifi_arcs(p, 606.0, 140.0, false);
                                } else {
                                    p = p
                                        .line_dash(&[px(3.0), px(4.0)])
                                        .stroke_style(rgb(0xc6d4cf))
                                        .line_width(1.4)
                                        .begin_path()
                                        .move_to(186.0, 140.0)
                                        .line_to(608.0, 140.0)
                                        .stroke();
                                }
                                p
                            })
                            .absolute()
                            .left(px(0.0))
                            .top(px(0.0))
                            .w(px(780.0))
                            .h(px(184.0)),
                        )
                        // Layer 2 — Top-Center Vertex: MacBook / Wave Companion
                        .child(
                            view()
                                .absolute()
                                .left(px(235.0))
                                .top(px(8.0))
                                .w(px(310.0))
                                .items_center()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .px_3()
                                        .py_1()
                                        .rounded_lg()
                                        .bg(rgb(0xffffff))
                                        .border_1()
                                        .border_color(rgb(0xdce8e4))
                                        .child(macbook_photo(54.0))
                                        .child(
                                            view()
                                                .gap(px(1.0))
                                                .child(
                                                    text("Wave Companion")
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(INK)),
                                                )
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            text(move || {
                                                                i18n::tr(locale, "overview.asr_title")
                                                            })
                                                            .text_size(px(10.5))
                                                            .text_color(rgb(MUTED)),
                                                        )
                                                        .child(
                                                            button()
                                                                .on_press(move || page.set(2))
                                                                .child(
                                                                    text(move || {
                                                                        let p = asr::provider_by_id(
                                                                            &provider.get(),
                                                                        );
                                                                        if p.id == asr::VOXTMINI_ID
                                                                        {
                                                                            "VoxtMini ↗".to_string()
                                                                        } else if !endpoint
                                                                            .get()
                                                                            .trim()
                                                                            .is_empty()
                                                                        {
                                                                            format!(
                                                                                "{} ↗",
                                                                                p.localized_label(
                                                                                    locale.get()
                                                                                )
                                                                            )
                                                                        } else {
                                                                            i18n::tr(
                                                                                locale,
                                                                                "overview.configure",
                                                                            )
                                                                        }
                                                                    })
                                                                    .text_size(px(10.5))
                                                                    .text_color(rgb(MINT))
                                                                    .hover(|s| s.underline()),
                                                                ),
                                                        ),
                                                ),
                                        ),
                                ),
                        )
                        // Layer 2 — Bottom-Left Vertex: Stadia Wave Adapter
                        .child(
                            view()
                                .absolute()
                                .left(px(46.0))
                                .top(px(104.0))
                                .child(adapter_photo(128.0)),
                        )
                        // Layer 2 — Bottom-Right Vertex: Stadia Controller(s)
                        .child(
                            view()
                                .absolute()
                                .left(px(616.0))
                                .top(px(112.0))
                                .child(
                                    view()
                                        .relative()
                                        .child(controller(108.0))
                                        .child(when(
                                            move || {
                                                let s = model.get();
                                                s.slots[0].ready && s.slots[1].ready
                                            },
                                            move || {
                                                view()
                                                    .absolute()
                                                    .top(px(-8.0))
                                                    .right(px(-4.0))
                                                    .px(px(6.0))
                                                    .py(px(1.0))
                                                    .rounded_full()
                                                    .bg(rgb(MINT))
                                                    .child(
                                                        text(move || {
                                                            if model.get().tandem_mode {
                                                                "Tandem"
                                                            } else {
                                                                "×2"
                                                            }
                                                        })
                                                        .text_size(px(9.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(0xffffff)),
                                                    )
                                            },
                                        )),
                                ),
                        )
                        // Layer 3 — Top-Left Edge Midpoint: USB status badge
                        .child(
                            view()
                                .absolute()
                                .left(px(136.0))
                                .top(px(58.0))
                                .w(px(124.0))
                                .items_center()
                                .child(dynamic(move || {
                                    let active = adapter_present();
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(rgb(0xf4f9f7))
                                        .child(
                                            view()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(rgb(if active { MINT } else { 0x94a49e })),
                                        )
                                        .child(
                                            text(i18n::tr(
                                                locale,
                                                if active {
                                                    "overview.usb_connected"
                                                } else {
                                                    "overview.usb_unplugged"
                                                },
                                            ))
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(if active { MINT } else { MUTED })),
                                        )
                                })),
                        )
                        // Layer 3 — Top-Right Edge Midpoint: Flash FW button + info tooltip + live USB status
                        .child(
                            view()
                                .absolute()
                                .left(px(476.0))
                                .top(px(50.0))
                                .w(px(222.0))
                                .items_center()
                                .gap_1()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            button()
                                                .on_press(move || flash_wizard.set(true))
                                                .child(dynamic(move || {
                                                    let highlighted = direct_usb.get()
                                                        != wave_flasher::UsbDeviceState::Disconnected
                                                        || flash_wizard.get();
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_1()
                                                        .px(px(9.0))
                                                        .py(px(3.0))
                                                        .rounded_full()
                                                        .border_1()
                                                        .border_color(rgb(if highlighted {
                                                            0xf59e0b
                                                        } else {
                                                            0xc8d8d3
                                                        }))
                                                        .bg(rgb(if highlighted {
                                                            0xfff7ed
                                                        } else {
                                                            0xffffff
                                                        }))
                                                        .hover(move |s| {
                                                            if highlighted {
                                                                s.bg(rgb(0xffedd5))
                                                                    .border_color(rgb(0xd97706))
                                                            } else {
                                                                s.bg(rgb(0xedf7f4))
                                                                    .border_color(rgb(0x7fb8a8))
                                                            }
                                                        })
                                                        .child(
                                                            text(format!(
                                                                "↻ {}",
                                                                i18n::tr(
                                                                    locale,
                                                                    "overview.direct_usb_btn"
                                                                )
                                                            ))
                                                            .text_size(px(10.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(if highlighted {
                                                                0xb45309
                                                            } else {
                                                                0x3a524c
                                                            })),
                                                        )
                                                })),
                                        )
                                        .child(info_hint(locale, "overview.direct_usb_hint")),
                                )
                                .child(when(
                                    move || {
                                        direct_usb.get()
                                            != wave_flasher::UsbDeviceState::Disconnected
                                    },
                                    move || {
                                        let label = match direct_usb.get() {
                                            wave_flasher::UsbDeviceState::OemController {
                                                product,
                                                ..
                                            } => i18n::tfr(
                                                locale,
                                                "overview.direct_usb_connected",
                                                &[(
                                                    "product",
                                                    product
                                                        .as_deref()
                                                        .unwrap_or("Stadia Controller rev. A"),
                                                )],
                                            ),
                                            wave_flasher::UsbDeviceState::NxpSdp
                                            | wave_flasher::UsbDeviceState::NxpFlashloader => {
                                                i18n::tr(locale, "overview.direct_usb_unlocked")
                                            }
                                            wave_flasher::UsbDeviceState::Disconnected => {
                                                String::new()
                                            }
                                        };
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .px_2()
                                            .py(px(1.5))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(rgb(0xfcd34d))
                                            .bg(rgb(0xfffbeb))
                                            .child(
                                                view()
                                                    .w(px(5.0))
                                                    .h(px(5.0))
                                                    .rounded_full()
                                                    .bg(rgb(0xd97706)),
                                            )
                                            .child(
                                                text(label)
                                                    .text_size(px(10.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(0xb45309))
                                                    .truncate(),
                                            )
                                    },
                                )),
                        )
                        // Layer 3 — Bottom Edge Midpoint: Wi-Fi / BLE badge + Pair button
                        .child(
                            view()
                                .absolute()
                                .left(px(260.0))
                                .top(px(124.0))
                                .w(px(270.0))
                                .items_center()
                                .gap(px(6.0))
                                .child(dynamic(move || {
                                    let s = model.get();
                                    let ble_cd = ble_countdown.get();
                                    let ble_active = ble_wizard.get() || ble_cd.is_some();
                                    let dual_ready = s.slots[0].ready && s.slots[1].ready;
                                    let any_ready = dual_ready
                                        || s.slots[0].ready
                                        || s.slots[1].ready
                                        || s.hardware.controllers.iter().any(|c| c.ready);

                                    let (label, dot_hex, text_hex) = if ble_active {
                                        let txt = if let Some(sec) = ble_cd {
                                            i18n::tfr(
                                                locale,
                                                "overview.ble_pairing_link_sec",
                                                &[("sec", &sec.to_string())],
                                            )
                                        } else {
                                            i18n::tr(locale, "overview.ble_pairing_link")
                                        };
                                        (txt, 0x2563eb, 0x1d4ed8)
                                    } else if dual_ready && s.tandem_mode {
                                        (
                                            i18n::tr(locale, "overview.wifi_24g_tandem"),
                                            MINT,
                                            MINT,
                                        )
                                    } else if dual_ready {
                                        (
                                            i18n::tr(locale, "overview.wifi_24g_dual"),
                                            MINT,
                                            MINT,
                                        )
                                    } else if any_ready {
                                        let txt = if let Some(c) =
                                            s.hardware.controllers.iter().find(|c| c.ready)
                                        {
                                            if let Some(pct) = c.battery_percent {
                                                format!("Wi-Fi 2.4G · {pct}%")
                                            } else {
                                                i18n::tr(locale, "overview.wifi_24g_connected")
                                            }
                                        } else {
                                            i18n::tr(locale, "overview.wifi_24g_connected")
                                        };
                                        (txt, MINT, MINT)
                                    } else if s.adapter_mode.is_connected() {
                                        (
                                            i18n::tr(locale, "overview.waiting_controller"),
                                            0x94a49e,
                                            MUTED,
                                        )
                                    } else {
                                        (
                                            i18n::tr(locale, "overview.disconnected"),
                                            0x94a49e,
                                            MUTED,
                                        )
                                    };

                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .px(px(7.0))
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(rgb(0xf4f9f7))
                                        .child(
                                            view()
                                                .w(px(6.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(rgb(dot_hex)),
                                        )
                                        .child(
                                            text(label)
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(text_hex)),
                                        )
                                }))
                                .child(dynamic(move || {
                                    let s = model.get();
                                    if s.slots[0].ready && s.slots[1].ready {
                                        text(i18n::tr(locale, "overview.max_two_controllers"))
                                            .text_size(px(10.5))
                                            .text_color(rgb(MUTED))
                                            .into_element()
                                    } else {
                                        button()
                                            .on_press(move || {
                                                ble_countdown.set(None);
                                                ble_wizard.set(true);
                                            })
                                            .child(
                                                view()
                                                    .px(px(10.0))
                                                    .py(px(2.5))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgb(0xa3cec2))
                                                    .bg(rgb(0xffffff))
                                                    .hover(|s| {
                                                        s.bg(rgb(0xe8f5f1))
                                                            .border_color(rgb(MINT))
                                                    })
                                                    .child(
                                                        text(format!(
                                                            "＋ {}",
                                                            i18n::tr(
                                                                locale,
                                                                "overview.pair_new_btn"
                                                            )
                                                        ))
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(MINT)),
                                                    ),
                                            )
                                            .into_element()
                                    }
                                })),
                        ),
                ),
        )
        .child(
            // Symmetrical 2-Column Control Panels: Left Adapter Card | Right Controller Card
            view()
                .flex_row()
                .items_stretch()
                .gap_3()
                .child(
                    // Left Card: Stadia Wave Adapter & Mode Switch
                    view()
                        .flex_1()
                        .p_3()
                        .gap_2()
                        .rounded_lg()
                        .bg(rgb(0xffffff))
                        .border_1()
                        .border_color(rgb(0xd4e4df))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(heading_tr(locale, "overview.adapter_title", 13.5))
                                        .child(when(
                                            move || model.get().adapter_mode.is_connected(),
                                            move || adapter_edition_badge(locale, model),
                                        )),
                                )
                                .child(info_hint(locale, "overview.adapter_hint")),
                        )
                        .child(dynamic({
                            let fw_shared_btn = fw_update_shared.clone();
                            move || {
                                let m = model.get();
                                let st = fw_update.get();
                                let has_fw_ver = m.firmware_version.is_some();
                                let cur_label = m
                                    .firmware_version
                                    .as_deref()
                                    .map(|v| format!("v{v}"))
                                    .unwrap_or_else(|| "—".into());
                                let has_update =
                                    st.is_update_available(m.firmware_version.as_deref());
                                let needs_action = !has_fw_ver || has_update;
                                let shared_click = fw_shared_btn.clone();

                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        text(i18n::tfr(
                                            locale,
                                            "overview.firmware_ver",
                                            &[("ver", &cur_label)],
                                        ))
                                        .text_size(px(11.5))
                                        .text_color(rgb(MUTED)),
                                    )
                                    .child(
                                        button()
                                            .on_press(move || {
                                                crate::adapter_updater::reset_if_finished(
                                                    &shared_click,
                                                );
                                                if fw_update.get().latest.is_none() {
                                                    crate::adapter_updater::trigger_check_now(
                                                        shared_click.clone(),
                                                    );
                                                }
                                                adapter_update_open.set(true);
                                            })
                                            .child(if needs_action && !st.checking {
                                                let txt = if !has_fw_ver {
                                                    format!(
                                                        "⚡ {}",
                                                        i18n::tr(locale, "overview.fw_flash_btn")
                                                    )
                                                } else {
                                                    format!(
                                                        "↑ {}",
                                                        i18n::tr(
                                                            locale,
                                                            "overview.fw_update_found"
                                                        )
                                                    )
                                                };
                                                view()
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgb(0xf59e0b))
                                                    .bg(rgb(0xfff7ed))
                                                    .hover(|s| {
                                                        s.bg(rgb(0xffedd5))
                                                            .border_color(rgb(0xd97706))
                                                    })
                                                    .child(
                                                        text(txt)
                                                            .text_size(px(11.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(0xb45309)),
                                                    )
                                            } else if st.checking {
                                                view()
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_md()
                                                    .bg(rgb(0xf4f6f5))
                                                    .child(
                                                        text(i18n::tr(
                                                            locale,
                                                            "overview.fw_checking",
                                                        ))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(MUTED)),
                                                    )
                                            } else if st.latest.is_some() {
                                                view()
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_md()
                                                    .bg(rgb(0xedf5f2))
                                                    .hover(|s| s.bg(rgb(0xdfeee9)))
                                                    .child(
                                                        text(format!(
                                                            "✓ {}",
                                                            i18n::tr(
                                                                locale,
                                                                "overview.fw_up_to_date"
                                                            )
                                                        ))
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(0x3a6359)),
                                                    )
                                            } else {
                                                view()
                                                    .px_2()
                                                    .py(px(2.0))
                                                    .rounded_full()
                                                    .border_1()
                                                    .border_color(rgb(0xc3d6d0))
                                                    .bg(rgb(0xffffff))
                                                    .hover(|s| {
                                                        s.bg(rgb(0xeaf5f2))
                                                            .border_color(rgb(0x8bc0b1))
                                                    })
                                                    .child(
                                                        text(i18n::tr(
                                                            locale,
                                                            "overview.fw_check_btn",
                                                        ))
                                                        .text_size(px(10.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(MINT)),
                                                    )
                                            }),
                                    )
                            }
                        }))
                        .child(
                            // Segmented Mode Switch Pill (sole primary hero switch)
                            view()
                                .flex_row()
                                .p_1()
                                .gap_1()
                                .rounded_full()
                                .bg(rgb(0xedf4f2))
                                .border_1()
                                .border_color(rgb(0xd7e6e1))
                                .child(
                                    button()
                                        .flex_1()
                                        .disabled(move || {
                                            let s = model.get();
                                            s.switching_mode || !s.adapter_mode.is_remote()
                                        })
                                        .on_press(move || {
                                            let _ = cmd_to_gamepad.send(Command::SwitchToGamepad);
                                        })
                                        .child(
                                            view()
                                                .h(px(28.0))
                                                .items_center()
                                                .justify_center()
                                                .rounded_full()
                                                .bg(move || {
                                                    rgb(if model.get().adapter_mode.is_gamepad() {
                                                        MINT
                                                    } else {
                                                        0xedf4f2
                                                    })
                                                })
                                                .child(
                                                    text(move || {
                                                        i18n::tr(locale, "overview.gamepad_mode")
                                                    })
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || {
                                                        rgb(if model
                                                            .get()
                                                            .adapter_mode
                                                            .is_gamepad()
                                                        {
                                                            0xffffff
                                                        } else {
                                                            INK
                                                        })
                                                    }),
                                                ),
                                        ),
                                )
                                .child(
                                    button()
                                        .flex_1()
                                        .disabled(move || {
                                            let s = model.get();
                                            s.switching_mode || !s.adapter_mode.is_gamepad()
                                        })
                                        .on_press(move || {
                                            let _ = cmd_to_remote.send(Command::SwitchToRemote);
                                        })
                                        .child(
                                            view()
                                                .h(px(28.0))
                                                .items_center()
                                                .justify_center()
                                                .rounded_full()
                                                .bg(move || {
                                                    rgb(if model.get().adapter_mode.is_remote() {
                                                        MINT
                                                    } else {
                                                        0xedf4f2
                                                    })
                                                })
                                                .child(
                                                    text(move || {
                                                        i18n::tr(locale, "overview.remote_mode")
                                                    })
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || {
                                                        rgb(if model
                                                            .get()
                                                            .adapter_mode
                                                            .is_remote()
                                                        {
                                                            0xffffff
                                                        } else {
                                                            INK
                                                        })
                                                    }),
                                                ),
                                        ),
                                ),
                        )
                        .child(when(
                            move || !is_remote(),
                            move || {
                                view()
                                    .gap_2()
                                    .child(dynamic(move || {
                                        let m = model.get();
                                        let kind = match (
                                            m.adapter_mode,
                                            m.tandem_mode,
                                            m.dual_usb_active,
                                        ) {
                                            (wave_adapter::AdapterMode::GamepadDs4, true, _) => {
                                                "DualShock 4 (Tandem)"
                                            }
                                            (
                                                wave_adapter::AdapterMode::GamepadDs4,
                                                false,
                                                true,
                                            ) => "DualShock 4 ×2",
                                            (
                                                wave_adapter::AdapterMode::GamepadDs4,
                                                false,
                                                false,
                                            ) => "DualShock 4 Controller",
                                            (
                                                wave_adapter::AdapterMode::GamepadXInput,
                                                true,
                                                _,
                                            ) => "Xbox 360 (Tandem)",
                                            (
                                                wave_adapter::AdapterMode::GamepadXInput,
                                                false,
                                                true,
                                            ) => "Xbox 360 ×2",
                                            (
                                                wave_adapter::AdapterMode::GamepadXInput,
                                                false,
                                                false,
                                            ) => "Xbox 360 Controller",
                                            _ => "—",
                                        };
                                        compact_row(locale, "overview.emulated_device", kind.into())
                                    }))
                                    .child(
                                        // Tactile Keycap Shortcut Box
                                        view()
                                            .px_2()
                                            .py(px(6.0))
                                            .gap(px(5.0))
                                            .rounded_md()
                                            .bg(rgb(0xf6faf8))
                                            .border_1()
                                            .border_color(rgb(0xe2ede9))
                                            .child(shortcut_row(
                                                &["L1", "R1", "Options"],
                                                Some("3s"),
                                                move || {
                                                    i18n::tr(
                                                        locale,
                                                        "overview.shortcut_switch_driver",
                                                    )
                                                },
                                            ))
                                            .child(shortcut_row(
                                                &["L1", "R1", "Menu"],
                                                Some("3s"),
                                                move || {
                                                    i18n::tr(
                                                        locale,
                                                        "overview.shortcut_switch_mode",
                                                    )
                                                },
                                            )),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .pt_1()
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        button()
                                                            .on_press(move || {
                                                                spawn(async move {
                                                                    let _ = open_url(
                                                                        "https://hardwaretester.com/gamepad",
                                                                    )
                                                                    .await;
                                                                });
                                                            })
                                                            .child(
                                                                text(move || {
                                                                    i18n::tr(
                                                                        locale,
                                                                        "overview.test_in_browser",
                                                                    )
                                                                })
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(MINT))
                                                                .hover(|s| s.underline()),
                                                            ),
                                                    )
                                                    .child(info_hint(
                                                        locale,
                                                        "overview.test_in_gamepad_hint",
                                                    )),
                                            )
                                            .child({
                                                let tx_prof = cmd_profile.clone();
                                                button()
                                                    .on_press(move || {
                                                        let _ = tx_prof.send(Command::FetchProfiles);
                                                        gamepad_profile_open.set(true);
                                                    })
                                                    .child(
                                                        view()
                                                            .px(px(12.0))
                                                            .py(px(4.5))
                                                            .rounded_full()
                                                            .border_1()
                                                            .border_color(rgb(0xb7d2ca))
                                                            .bg(rgb(0xf4f9f7))
                                                            .hover(|s| {
                                                                s.bg(rgb(0xe4f2ee))
                                                                    .border_color(rgb(MINT))
                                                            })
                                                            .child(
                                                                text(move || {
                                                                    format!(
                                                                        "⚙ {}",
                                                                        i18n::tr(
                                                                            locale,
                                                                            "overview.gamepad_profile_btn",
                                                                        )
                                                                    )
                                                                })
                                                                .text_size(px(11.5))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(MINT)),
                                                            ),
                                                    )
                                            }),
                                    )
                            },
                        ))
                        .child(when(is_remote, move || {
                            view()
                                .gap_2()
                                .child(
                                    view()
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .py_1()
                                                .child(
                                                    text(move || i18n::tr(locale, "overview.mic"))
                                                        .text_size(px(12.0))
                                                        .text_color(rgb(MUTED)),
                                                )
                                                .child(
                                                    select()
                                                        .items(move || {
                                                            input_devices
                                                                .get()
                                                                .into_iter()
                                                                .map(|name| {
                                                                    SelectItem::new(
                                                                        name.clone(),
                                                                        name,
                                                                    )
                                                                })
                                                                .collect::<Vec<_>>()
                                                        })
                                                        .value(move || {
                                                            Some(SharedString::from(
                                                                selected_mic.get(),
                                                            ))
                                                        })
                                                        .on_change(
                                                            move |next: &Option<SharedString>| {
                                                                if let Some(name) = next {
                                                                    let val = name.to_string();
                                                                    selected_mic.set(val.clone());
                                                                    crate::voxtmini::set_selected_mic(
                                                                        &val,
                                                                    );
                                                                }
                                                            },
                                                        )
                                                        .accessibility_label(move || {
                                                            Some(SharedString::from(i18n::tr(
                                                                locale,
                                                                "overview.mic",
                                                            )))
                                                        })
                                                        .offset(px(4.0))
                                                        .popup_style(|s| {
                                                            s.p_1()
                                                                .min_w(px(180.0))
                                                                .max_w(px(260.0))
                                                                .rounded_lg()
                                                                .border_1()
                                                                .border_color(rgb(0xd7e6e1))
                                                                .bg(rgb(0xffffff))
                                                                .shadow_md()
                                                        })
                                                        .item_class(
                                                            "rounded-md hover:bg-[#edf4f2] focus:bg-[#edf4f2] selected:font-medium",
                                                        )
                                                        .render_item(|item: &SelectEntry| {
                                                            view().px_2().py_1().child(
                                                                text(item.title.clone())
                                                                    .text_size(px(12.0))
                                                                    .text_color(rgb(INK)),
                                                            )
                                                        })
                                                        .trigger(
                                                            view()
                                                                .h(px(24.0))
                                                                .px_2()
                                                                .max_w(px(185.0))
                                                                .flex_row()
                                                                .items_center()
                                                                .gap_1()
                                                                .rounded_md()
                                                                .border_1()
                                                                .border_color(rgb(0xd7e6e1))
                                                                .bg(rgb(0xffffff))
                                                                .child(
                                                                    text(move || selected_mic.get())
                                                                        .text_size(px(12.0))
                                                                        .text_color(rgb(INK))
                                                                        .truncate(),
                                                                )
                                                                .child(
                                                                    text("▾")
                                                                        .text_size(px(10.0))
                                                                        .text_color(rgb(MUTED)),
                                                                ),
                                                        ),
                                                ),
                                        )
                                        .child(rule()),
                                )
                                .child(compact_row(
                                    locale,
                                    "overview.headphone",
                                    "StadiaWave Headphone".into(),
                                ))
                                .child(
                                    view()
                                        .px_2()
                                        .py(px(6.0))
                                        .rounded_md()
                                        .bg(rgb(0xf6faf8))
                                        .border_1()
                                        .border_color(rgb(0xe2ede9))
                                        .child(shortcut_row(
                                            &["L1", "R1", "Menu"],
                                            Some("3s"),
                                            move || {
                                                i18n::tr(locale, "overview.shortcut_back_gamepad")
                                            },
                                        )),
                                )
                                .child(
                                    view().pt_1().child(
                                        button()
                                            .on_press(move || page.set(1))
                                            .child(
                                                text(move || {
                                                    i18n::tr(locale, "overview.view_remote_keys")
                                                })
                                                .text_size(px(11.5))
                                                .text_color(rgb(MINT))
                                                .hover(|s| s.underline()),
                                            ),
                                    ),
                                )
                        })),
                )
                .child(
                    // Right Card: Stadia Controller (symmetrical elevated white card)
                    view()
                        .flex_1()
                        .p_3()
                        .gap_2()
                        .rounded_lg()
                        .bg(rgb(0xffffff))
                        .border_1()
                        .border_color(rgb(0xd4e4df))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(heading_tr(locale, "overview.controller_title", 13.5))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            button()
                                                .on_press(move || controller_guide_open.set(true))
                                                .child(
                                                    view()
                                                        .px(px(8.0))
                                                        .py(px(2.0))
                                                        .rounded_full()
                                                        .border_1()
                                                        .border_color(rgb(0xc3d6d0))
                                                        .bg(rgb(0xf4f9f7))
                                                        .hover(|s| {
                                                            s.bg(rgb(0xe4f2ee))
                                                                .border_color(rgb(MINT))
                                                        })
                                                        .child(
                                                            text(move || {
                                                                i18n::tr(
                                                                    locale,
                                                                    "overview.controller_guide_btn",
                                                                )
                                                            })
                                                            .text_size(px(10.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(MINT)),
                                                        ),
                                                ),
                                        )
                                        .child(info_hint(locale, "overview.controller_hint")),
                                ),
                        )
                        .child(dynamic({
                            let cmd_pulse = cmd_pulse.clone();
                            let cmd_swap = cmd_swap.clone();
                            let cmd_remote_slot = cmd_remote_slot.clone();
                            let cmd_tandem = cmd_tandem.clone();
                            move || {
                                let _ = locale.get();
                                let state = model.get();
                                let p1 = state.slots[0];
                                let p2 = state.slots[1];
                                let any_ready = p1.ready
                                    || p2.ready
                                    || state.hardware.controllers.iter().any(|c| c.ready);
                                if !any_ready {
                                    let mut empty = view().gap_2().child(
                                        text(if state.adapter_mode.is_connected() {
                                            i18n::tr(locale, "overview.waiting_wireless")
                                        } else {
                                            i18n::tr(locale, "overview.insert_adapter")
                                        })
                                        .text_size(px(12.0))
                                        .text_color(rgb(MUTED)),
                                    );
                                    if state.adapter_mode.is_connected() {
                                        empty = empty.child(
                                            text(i18n::tr(locale, "overview.waiting_power_tip"))
                                                .text_size(px(11.0))
                                                .text_color(rgb(MUTED)),
                                        );
                                    }
                                    let usb_st = direct_usb.get();
                                    if usb_st != wave_flasher::UsbDeviceState::Disconnected {
                                        let prod = match &usb_st {
                                            wave_flasher::UsbDeviceState::OemController {
                                                product,
                                                ..
                                            } => product
                                                .as_deref()
                                                .unwrap_or("Stadia Controller rev. A"),
                                            wave_flasher::UsbDeviceState::NxpSdp
                                            | wave_flasher::UsbDeviceState::NxpFlashloader => {
                                                "NXP Bootloader"
                                            }
                                            wave_flasher::UsbDeviceState::Disconnected => "",
                                        };
                                        empty = empty.child(
                                            view()
                                                .p_2()
                                                .rounded_md()
                                                .bg(rgb(0xfffbeb))
                                                .border_1()
                                                .border_color(rgb(0xfde68a))
                                                .child(
                                                    text(i18n::tfr(
                                                        locale,
                                                        "overview.direct_usb_card_note",
                                                        &[("product", prod)],
                                                    ))
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(0x92400e)),
                                                ),
                                        );
                                    }
                                    return empty;
                                }

                                let fmt_batt = |slot: wave_adapter::SlotTelemetry, is_p1: bool| {
                                    match slot.battery_percent {
                                        Some(v) if is_p1 && state.charging => i18n::tfr(
                                            locale,
                                            "overview.charging",
                                            &[("pct", &v.to_string())],
                                        ),
                                        Some(v) => format!("{v}%"),
                                        None => "—".into(),
                                    }
                                };

                                let out_name = default_output.get();
                                let out_is_stadia = out_name
                                    .as_deref()
                                    .is_some_and(|n| n.to_ascii_lowercase().contains("stadiawave"));
                                let out_label = out_name.unwrap_or_else(|| {
                                    i18n::tr(locale, "overview.no_default_output")
                                });

                                let both_ready = p1.ready && p2.ready;
                                let cmd_p1 = cmd_pulse.clone();
                                let cmd_p2 = cmd_pulse.clone();
                                let cmd_sw = cmd_swap.clone();
                                let cmd_rs1 = cmd_remote_slot.clone();
                                let cmd_rs2 = cmd_remote_slot.clone();
                                let cmd_td = cmd_tandem.clone();

                                let slot_pill = |tag: &'static str,
                                                 slot_idx: u8,
                                                 slot: wave_adapter::SlotTelemetry,
                                                 is_p1: bool,
                                                 cmd_btn: tokio::sync::mpsc::UnboundedSender<Command>| {
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .px_2()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(0xf4f9f7))
                                        .border_1()
                                        .border_color(rgb(0xdce8e4))
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .child(status_badge(
                                                    tag.into(),
                                                    0xe0f2ec,
                                                    0xadd7cb,
                                                    MINT,
                                                ))
                                                .child(
                                                    text(fmt_batt(slot, is_p1))
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(INK)),
                                                )
                                                .child(when(
                                                    move || !is_p1 && slot.headset,
                                                    move || {
                                                        text(i18n::tr(
                                                            locale,
                                                            "overview.dual_p2_audio_note",
                                                        ))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(MUTED))
                                                    },
                                                )),
                                        )
                                        .child(when(
                                            move || slot.rumble_ready,
                                            move || {
                                                let c = cmd_btn.clone();
                                                button()
                                                    .on_press(move || {
                                                        let _ = c.send(Command::PulseSlot {
                                                            slot: slot_idx,
                                                            count: slot_idx + 1,
                                                        });
                                                    })
                                                    .child(micro_action_btn_view(i18n::tr(
                                                        locale,
                                                        "overview.dual_find_btn",
                                                    )))
                                            },
                                        ))
                                };

                                let mut col = view().gap_1();
                                if both_ready {
                                    let tandem_on = state.tandem_mode;
                                    col = col
                                        .child(slot_pill("P1", 0, p1, true, cmd_p1))
                                        .child(slot_pill("P2", 1, p2, false, cmd_p2))
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .pt_1()
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(
                                                            text(i18n::tr(
                                                                locale,
                                                                "overview.tandem_label",
                                                            ))
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(MUTED)),
                                                        )
                                                        .child(info_hint(
                                                            locale,
                                                            "overview.tandem_hint",
                                                        )),
                                                )
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            button()
                                                                .on_press(move || {
                                                                    let _ = cmd_sw
                                                                        .send(Command::SwapSlots);
                                                                })
                                                                .child(micro_action_btn_view(
                                                                    i18n::tr(
                                                                        locale,
                                                                        "overview.dual_swap_btn",
                                                                    ),
                                                                )),
                                                        )
                                                        .child(
                                                            button()
                                                                .on_press(move || {
                                                                    let _ = cmd_td.send(
                                                                        Command::SetTandemMode(
                                                                            !tandem_on,
                                                                        ),
                                                                    );
                                                                })
                                                                .child(
                                                                    view()
                                                                        .px_2()
                                                                        .py(px(2.5))
                                                                        .rounded_full()
                                                                        .border_1()
                                                                        .border_color(rgb(
                                                                            if tandem_on {
                                                                                MINT
                                                                            } else {
                                                                                0xb9cbc5
                                                                            },
                                                                        ))
                                                                        .bg(rgb(if tandem_on {
                                                                            MINT
                                                                        } else {
                                                                            0xedf4f2
                                                                        }))
                                                                        .child(
                                                                            text(i18n::tr(
                                                                                locale,
                                                                                if tandem_on {
                                                                                    "overview.tandem_on"
                                                                                } else {
                                                                                    "overview.tandem_off"
                                                                                },
                                                                            ))
                                                                            .text_size(px(10.5))
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(rgb(
                                                                                if tandem_on {
                                                                                    0xffffff
                                                                                } else {
                                                                                    INK
                                                                                },
                                                                            )),
                                                                        ),
                                                                ),
                                                        ),
                                                ),
                                        );
                                    if state.adapter_mode.is_remote() {
                                        let active_slot = state.active_remote_slot;
                                        col = col
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .pt_1()
                                                    .child(
                                                        text(i18n::tr(
                                                            locale,
                                                            "overview.dual_remote_active",
                                                        ))
                                                        .text_size(px(11.5))
                                                        .text_color(rgb(MUTED)),
                                                    )
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .gap_1()
                                                            .child(
                                                                button()
                                                                    .on_press(move || {
                                                                        let _ = cmd_rs1.send(
                                                                            Command::SetRemoteSlot {
                                                                                slot: 0,
                                                                            },
                                                                        );
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .px(px(9.0))
                                                                            .py(px(2.5))
                                                                            .rounded_full()
                                                                            .border_1()
                                                                            .border_color(rgb(
                                                                                if active_slot == 0 {
                                                                                    MINT
                                                                                } else {
                                                                                    0xc3d6d0
                                                                                },
                                                                            ))
                                                                            .bg(rgb(
                                                                                if active_slot == 0 {
                                                                                    MINT
                                                                                } else {
                                                                                    0xffffff
                                                                                },
                                                                            ))
                                                                            .child(
                                                                                text("P1")
                                                                                    .text_size(px(
                                                                                        11.0,
                                                                                    ))
                                                                                    .font_weight(
                                                                                        FontWeight::MEDIUM,
                                                                                    )
                                                                                    .text_color(rgb(
                                                                                        if active_slot
                                                                                            == 0
                                                                                        {
                                                                                            0xffffff
                                                                                        } else {
                                                                                            INK
                                                                                        },
                                                                                    )),
                                                                            ),
                                                                    ),
                                                            )
                                                            .child(
                                                                button()
                                                                    .on_press(move || {
                                                                        let _ = cmd_rs2.send(
                                                                            Command::SetRemoteSlot {
                                                                                slot: 1,
                                                                            },
                                                                        );
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .px(px(9.0))
                                                                            .py(px(2.5))
                                                                            .rounded_full()
                                                                            .border_1()
                                                                            .border_color(rgb(
                                                                                if active_slot == 1 {
                                                                                    MINT
                                                                                } else {
                                                                                    0xc3d6d0
                                                                                },
                                                                            ))
                                                                            .bg(rgb(
                                                                                if active_slot == 1 {
                                                                                    MINT
                                                                                } else {
                                                                                    0xffffff
                                                                                },
                                                                            ))
                                                                            .child(
                                                                                text("P2")
                                                                                    .text_size(px(
                                                                                        11.0,
                                                                                    ))
                                                                                    .font_weight(
                                                                                        FontWeight::MEDIUM,
                                                                                    )
                                                                                    .text_color(rgb(
                                                                                        if active_slot
                                                                                            == 1
                                                                                        {
                                                                                            0xffffff
                                                                                        } else {
                                                                                            INK
                                                                                        },
                                                                                    )),
                                                                            ),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                text(i18n::tr(
                                                    locale,
                                                    "overview.dual_remote_hint",
                                                ))
                                                .text_size(px(10.5))
                                                .text_color(rgb(MUTED)),
                                            );
                                    }
                                } else {
                                    let active = if p1.ready { p1 } else { p2 };
                                    col = col.child(compact_row(
                                        locale,
                                        "overview.battery",
                                        fmt_batt(active, p1.ready),
                                    ));
                                }

                                col = col
                                    .child(compact_badge_row(
                                        locale,
                                        "overview.headset_35mm",
                                        if state.headset {
                                            "overview.inserted"
                                        } else {
                                            "overview.not_inserted"
                                        },
                                        state.headset,
                                    ))
                                    .child(when(
                                        move || state.headset,
                                        move || {
                                            let label = out_label.clone();
                                            view()
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_1()
                                                        .py_1()
                                                        .child(
                                                            text(move || {
                                                                i18n::tr(
                                                                    locale,
                                                                    "overview.default_output",
                                                                )
                                                            })
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(MUTED)),
                                                        )
                                                        .child(
                                                            text(if out_is_stadia {
                                                                format!("✓ {label}")
                                                            } else {
                                                                label
                                                            })
                                                            .text_size(px(11.5))
                                                            .font_weight(if out_is_stadia {
                                                                FontWeight::MEDIUM
                                                            } else {
                                                                FontWeight::NORMAL
                                                            })
                                                            .text_color(rgb(if out_is_stadia {
                                                                MINT
                                                            } else {
                                                                MUTED
                                                            })),
                                                        ),
                                                )
                                                .child(rule())
                                        },
                                    ))
                                    .child(compact_badge_row(
                                        locale,
                                        "overview.mic",
                                        if state.mic_on {
                                            "overview.mic_capturing"
                                        } else {
                                            "overview.mic_standby"
                                        },
                                        state.mic_on,
                                    ));

                                if !both_ready {
                                    col = col.child(
                                        view().pt_1().flex_row().items_center().child(
                                            button()
                                                .on_press(move || {
                                                    ble_countdown.set(None);
                                                    ble_wizard.set(true);
                                                })
                                                .child(micro_action_btn_view(i18n::tr(
                                                    locale,
                                                    "overview.dual_add_second",
                                                ))),
                                        ),
                                    );
                                }

                                col
                            }
                        }))
                        .child(when(
                            move || {
                                is_remote()
                                    && model
                                        .get()
                                        .hardware
                                        .controllers
                                        .iter()
                                        .any(|c| c.rumble_ready)
                            },
                            move || {
                                let cmd = cmd_rumble.clone();
                                view().pt_1().child(
                                    button()
                                        .on_press(move || {
                                            let _ = cmd.send(Command::Rumble {
                                                left: 180,
                                                right: 180,
                                                duration_ms: 280,
                                            });
                                        })
                                        .child(
                                            view()
                                                .w_full()
                                                .py_1()
                                                .px_3()
                                                .items_center()
                                                .rounded_full()
                                                .border_1()
                                                .border_color(rgb(0xb7d2ca))
                                                .bg(rgb(0xf4f9f7))
                                                .hover(|s| {
                                                    s.bg(rgb(0xe4f2ee)).border_color(rgb(MINT))
                                                })
                                                .child(
                                                    text(move || {
                                                        i18n::tr(locale, "overview.test_rumble")
                                                    })
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(MINT)),
                                                ),
                                        ),
                                )
                            },
                        )),
                ),
        )
        .child(view().flex_1())
        .child(
            // Compact voice dictation statistics strip filling the lower overview area
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .px_4()
                .py_2()
                .rounded_md()
                .bg(rgb(0xf2f7f5))
                .border_1()
                .border_color(rgb(0xdde8e4))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(move || i18n::tr(locale, "overview.voice_stats"))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(MUTED)),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_5()
                        .child(
                            text(move || i18n::tfr(locale, "overview.stats_received", &[("n", &stats.get().received.to_string())]))
                                .text_size(px(11.5))
                                .text_color(rgb(INK)),
                        )
                        .child(
                            text(move || i18n::tfr(locale, "overview.stats_success", &[("n", &stats.get().success.to_string())]))
                                .text_size(px(11.5))
                                .text_color(rgb(MINT)),
                        )
                        .child(
                            text(move || i18n::tfr(locale, "overview.stats_failure", &[("n", &stats.get().failure.to_string())]))
                                .text_size(px(11.5))
                                .text_color(rgb(MUTED)),
                        )
                        .child(
                            text(move || {
                                let sec = stats.get().seconds.round() as u64;
                                i18n::tfr(
                                    locale,
                                    "overview.stats_duration",
                                    &[("min", &(sec / 60).to_string()), ("sec", &(sec % 60).to_string())],
                                )
                            })
                            .text_size(px(11.5))
                            .text_color(rgb(INK)),
                        ),
                ),
        )
        .child(rule())
        .child(
            // Footer strip: Left instant command feedback | Right shortcut hint
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(move || {
                        let msg = model.get().command_result;
                        if msg.is_empty() {
                            i18n::tr(locale, "overview.ready")
                        } else {
                            msg
                        }
                    })
                    .text_size(px(11.0))
                    .text_color(move || {
                        rgb(if model.get().command_result.is_empty() {
                            MUTED
                        } else {
                            MINT
                        })
                    }),
                )
                .child(
                    text(move || i18n::tr(locale, "overview.footer_hint"))
                        .text_size(px(11.0))
                        .text_color(rgb(MUTED)),
                ),
        )
        .child(when(
            move || ble_wizard.get(),
            move || {
                let cmd_ble = cmd_ble.clone();
                dialog()
                    .on_cancel(move || {
                        ble_countdown.set(None);
                        ble_wizard.set(false);
                    })
                    .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x17232155))
                        .child(
                            view()
                                .w(px(480.0))
                                .p_5()
                                .gap_3()
                                .rounded_xl()
                                .bg(rgb(0xffffff))
                                .border_1()
                                .border_color(rgb(0xb8ddd4))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(heading_tr(locale, "overview.ble_title", 15.0))
                                        .child(
                                            button()
                                                .on_press(move || {
                                                    ble_countdown.set(None);
                                                    ble_wizard.set(false);
                                                })
                                                .child(
                                                    text("✕")
                                                        .text_size(px(13.0))
                                                        .text_color(rgb(MUTED)),
                                                ),
                                        ),
                                )
                                .child(rule())
                                .child(dynamic(move || {
                                    if ble_paired_success.get() {
                                        view()
                                            .relative()
                                            .w_full()
                                            .h(px(176.0))
                                            .rounded_lg()
                                            .overflow_hidden()
                                            .bg(rgb(0xedf7f4))
                                            .border_1()
                                            .border_color(rgb(0x9ecfc1))
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                canvas(move || {
                                                    draw_ble_confetti(ble_confetti_frame.get())
                                                })
                                                .absolute()
                                                .left(px(0.0))
                                                .top(px(0.0))
                                                .w(px(440.0))
                                                .h(px(176.0)),
                                            )
                                            .child(
                                                view()
                                                    .items_center()
                                                    .gap_1()
                                                    .px_4()
                                                    .child(
                                                        view()
                                                            .w(px(42.0))
                                                            .h(px(42.0))
                                                            .rounded_full()
                                                            .bg(rgb(MINT))
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                text("✓")
                                                                    .text_size(px(20.0))
                                                                    .font_weight(FontWeight::BOLD)
                                                                    .text_color(rgb(0xffffff)),
                                                            ),
                                                    )
                                                    .child(
                                                        text(move || {
                                                            i18n::tr(
                                                                locale,
                                                                "overview.ble_success_title",
                                                            )
                                                        })
                                                        .text_size(px(15.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(rgb(MINT)),
                                                    )
                                                    .child(
                                                        text(move || {
                                                            i18n::tr(
                                                                locale,
                                                                "overview.ble_success_subtitle",
                                                            )
                                                        })
                                                        .text_size(px(11.5))
                                                        .text_color(rgb(MUTED)),
                                                    ),
                                            )
                                            .into_element()
                                    } else if let Some(url) =
                                        crate::flasher_modal::find_bundled_video_url("ble-pair.mp4")
                                    {
                                        view()
                                            .w_full()
                                            .h(px(176.0))
                                            .rounded_lg()
                                            .overflow_hidden()
                                            .bg(rgb(0x162220))
                                            .child(
                                                video(url)
                                                    .muted(true)
                                                    .repeat(true)
                                                    .controls(false)
                                                    .paused(false)
                                                    .w_full()
                                                    .h(px(176.0)),
                                            )
                                            .into_element()
                                    } else {
                                        view()
                                            .w_full()
                                            .h(px(176.0))
                                            .rounded_lg()
                                            .overflow_hidden()
                                            .bg(rgb(0x162220))
                                            .items_center()
                                            .justify_center()
                                            .child(ble_guide_image().w_full().h(px(176.0)))
                                            .into_element()
                                    }
                                }))
                                .child(when(
                                    move || !ble_paired_success.get(),
                                    move || {
                                        view()
                                            .gap_2()
                                            .child(
                                                view()
                                                    .p_3()
                                                    .gap_2()
                                                    .rounded_md()
                                                    .bg(rgb(0xf6faf8))
                                                    .border_1()
                                                    .border_color(rgb(0xe2ede9))
                                                    .child(
                                                        text(move || {
                                                            i18n::tr(locale, "overview.ble_step1")
                                                        })
                                                        .text_size(px(12.5))
                                                        .text_color(rgb(INK)),
                                                    )
                                                    .child(
                                                        text(move || {
                                                            i18n::tr(locale, "overview.ble_step2")
                                                        })
                                                        .text_size(px(12.5))
                                                        .text_color(rgb(INK)),
                                                    )
                                                    .child(
                                                        text(move || {
                                                            i18n::tr(locale, "overview.ble_step3")
                                                        })
                                                        .text_size(px(12.5))
                                                        .text_color(rgb(MINT)),
                                                    ),
                                            )
                                            .child(when(
                                                move || ble_countdown.get().is_some(),
                                                move || {
                                                    view()
                                                        .px_3()
                                                        .py_2()
                                                        .rounded_md()
                                                        .border_1()
                                                        .border_color(rgb(0xb8ddd4))
                                                        .bg(rgb(0xedf7f4))
                                                        .child(
                                                            text(move || {
                                                                match ble_countdown.get() {
                                                                    Some(s) if s > 0 => i18n::tfr(
                                                                        locale,
                                                                        "overview.ble_countdown",
                                                                        &[("sec", &s.to_string())],
                                                                    ),
                                                                    _ => i18n::tr(
                                                                        locale,
                                                                        "overview.ble_countdown_done",
                                                                    ),
                                                                }
                                                            })
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(MINT)),
                                                        )
                                                },
                                            ))
                                            .child(when(
                                                move || !adapter_present(),
                                                move || {
                                                    view()
                                                        .p_2()
                                                        .rounded_md()
                                                        .bg(rgb(0xf4f8f7))
                                                        .child(
                                                            text(move || {
                                                                i18n::tr(
                                                                    locale,
                                                                    "overview.ble_no_adapter",
                                                                )
                                                            })
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(MUTED)),
                                                        )
                                                },
                                            ))
                                    },
                                ))
                                .child(
                                    view()
                                        .flex_row()
                                        .justify_end()
                                        .gap_2()
                                        .pt_1()
                                        .child(
                                            button()
                                                .on_press(move || {
                                                    ble_countdown.set(None);
                                                    ble_wizard.set(false);
                                                })
                                                .child(
                                                    view()
                                                        .px_4()
                                                        .py(px(6.0))
                                                        .rounded_full()
                                                        .border_1()
                                                        .border_color(rgb(0xb9cbc5))
                                                        .bg(rgb(0xffffff))
                                                        .hover(|s| s.bg(rgb(0xedf4f2)))
                                                        .child(
                                                            text(move || {
                                                                if ble_paired_success.get()
                                                                    || ble_countdown
                                                                        .get()
                                                                        .is_some()
                                                                {
                                                                    i18n::tr(locale, "common.close")
                                                                } else {
                                                                    i18n::tr(
                                                                        locale,
                                                                        "overview.cancel",
                                                                    )
                                                                }
                                                            })
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(INK)),
                                                        ),
                                                ),
                                        )
                                        .child(dynamic({
                                            let cmd_ble = cmd_ble.clone();
                                            move || {
                                                if ble_paired_success.get() {
                                                    button()
                                                        .on_press(move || {
                                                            spawn(async move {
                                                                let _ = open_url(
                                                                    "https://hardwaretester.com/gamepad",
                                                                )
                                                                .await;
                                                            });
                                                            ble_countdown.set(None);
                                                            ble_wizard.set(false);
                                                        })
                                                        .child(
                                                            view()
                                                                .px_4()
                                                                .py(px(6.0))
                                                                .rounded_full()
                                                                .bg(rgb(MINT))
                                                                .hover(|s| s.bg(rgb(0x0f5a4a)))
                                                                .child(
                                                                    text(move || {
                                                                        i18n::tr(
                                                                            locale,
                                                                            "overview.ble_success_test_btn",
                                                                        )
                                                                    })
                                                                    .text_size(px(12.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(0xffffff)),
                                                                ),
                                                        )
                                                        .into_element()
                                                } else {
                                                    let cmd_btn = cmd_ble.clone();
                                                    let active = adapter_present()
                                                        && !ble_countdown
                                                            .get()
                                                            .is_some_and(|s| s > 0);
                                                    button()
                                                        .disabled(move || !active)
                                                        .on_press(move || {
                                                            let _ = cmd_btn
                                                                .send(Command::TriggerBleProv);
                                                            ble_countdown.set(Some(40));
                                                        })
                                                        .child(
                                                            view()
                                                                .px_4()
                                                                .py(px(6.0))
                                                                .rounded_full()
                                                                .bg(rgb(if active {
                                                                    MINT
                                                                } else {
                                                                    0xc5d3ce
                                                                }))
                                                                .hover(move |s| {
                                                                    if active {
                                                                        s.bg(rgb(0x0f5a4a))
                                                                    } else {
                                                                        s
                                                                    }
                                                                })
                                                                .child(
                                                                    text(move || {
                                                                        match ble_countdown.get() {
                                                                            Some(s) if s > 0 => {
                                                                                i18n::tfr(
                                                                                    locale,
                                                                                    "overview.ble_provisioning",
                                                                                    &[(
                                                                                        "sec",
                                                                                        &s.to_string(),
                                                                                    )],
                                                                                )
                                                                            }
                                                                            Some(0) => i18n::tr(
                                                                                locale,
                                                                                "overview.ble_reprovision",
                                                                            ),
                                                                            _ => i18n::tr(
                                                                                locale,
                                                                                "overview.ble_provision",
                                                                            ),
                                                                        }
                                                                    })
                                                                    .text_size(px(12.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(0xffffff)),
                                                                ),
                                                        )
                                                        .into_element()
                                                }
                                            }
                                        })),
                                ),
                        ),
                )
            },
        ))
        .child(when(
            move || controller_guide_open.get(),
            move || {
                dialog()
                    .on_cancel(move || controller_guide_open.set(false))
                    .child(
                        view()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .p_6()
                            .bg(rgba(0x17232148))
                            .child(
                                view()
                                    .w(px(540.0))
                                    .p_5()
                                    .gap_3()
                                    .rounded_xl()
                                    .bg(rgb(0xffffff))
                                    .border_1()
                                    .border_color(rgb(0xb8ddd4))
                                    .shadow_lg()
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .child(heading_tr(
                                                locale,
                                                "overview.controller_guide_title",
                                                15.0,
                                            ))
                                            .child(
                                                button()
                                                    .on_press(move || {
                                                        controller_guide_open.set(false);
                                                    })
                                                    .child(
                                                        text("✕")
                                                            .text_size(px(13.0))
                                                            .text_color(rgb(MUTED)),
                                                    ),
                                            ),
                                    )
                                    .child(rule())
                                    .child(controller_quick_guide(
                                        locale,
                                        GuideLabelMode::from_adapter_mode(
                                            model.get().adapter_mode,
                                        ),
                                    ))
                                    .child(
                                        view().flex_row().justify_end().pt_1().child(
                                            button()
                                                .on_press(move || {
                                                    controller_guide_open.set(false);
                                                })
                                                .child(
                                                    view()
                                                        .px_4()
                                                        .py(px(6.0))
                                                        .rounded_full()
                                                        .bg(rgb(MINT))
                                                        .hover(|s| s.bg(rgb(0x0f5a4a)))
                                                        .child(
                                                            text(move || {
                                                                i18n::tr(locale, "guide.got_it")
                                                            })
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(0xffffff)),
                                                        ),
                                                ),
                                        ),
                                    ),
                            ),
                    )
            },
        ))
        .child(crate::flasher_modal::wizard(locale, flash_wizard, ble_wizard))
        .child(crate::adapter_update_modal::modal(
            locale,
            adapter_update_open,
            fw_update,
            fw_update_shared,
            model,
            cmd_fw_flash,
        ))
        .child(crate::gamepad_profile_modal::modal(
            locale,
            gamepad_profile_open,
            model,
            cmd_profile_modal,
        ))
}

fn saved_endpoint_for(p: &asr::Provider) -> String {
    Storage::get_item(&asr::endpoint_storage_key(p.id))
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            p.is_custom
                .then(|| Storage::get_item("asr.endpoint"))
                .flatten()
                .filter(|v| !v.trim().is_empty())
        })
        .unwrap_or_else(|| p.default_endpoint.into())
}

fn saved_model_for(p: &asr::Provider) -> String {
    Storage::get_item(&asr::model_storage_key(p.id))
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| p.default_model.into())
}

fn saved_app_id_for(p: &asr::Provider) -> String {
    Storage::get_item(&asr::app_id_storage_key(p.id)).unwrap_or_default()
}

fn is_provider_configured(p: &asr::Provider) -> bool {
    let ep = saved_endpoint_for(p);
    let key = asr::stored_api_key(p.id).unwrap_or_default();
    p.is_configured(&ep, &key)
}

fn status_dot(color_hex: u32) -> impl IntoElement {
    view()
        .w(px(7.0))
        .h(px(7.0))
        .rounded_full()
        .flex_none()
        .bg(rgb(color_hex))
}

#[allow(clippy::too_many_arguments)]
fn activate_provider(
    p: &'static asr::Provider,
    provider: Signal<String>,
    endpoint: Signal<String>,
    asr_model: Signal<String>,
    api_key: Signal<String>,
    app_id: Signal<String>,
    dictation: &Dictation,
) {
    let ep = saved_endpoint_for(p);
    let mdl = saved_model_for(p);
    let key = asr::stored_api_key(p.id).unwrap_or_default();
    let aid = saved_app_id_for(p);
    provider.set(p.id.into());
    endpoint.set(ep.clone());
    asr_model.set(mdl.clone());
    api_key.set(key.clone());
    app_id.set(aid.clone());
    let _ = Storage::set_item("asr.provider", p.id);
    dictation.provider(p.id.into());
    dictation.endpoint(ep);
    dictation.model(mdl);
    dictation.api_key(key);
    dictation.app_id(aid);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn asr_settings(
    locale: Signal<Locale>,
    model: Signal<ViewState>,
    provider: Signal<String>,
    endpoint: Signal<String>,
    asr_model: Signal<String>,
    api_key: Signal<String>,
    app_id: Signal<String>,
    language: Signal<String>,
    dictation: Dictation,
) -> impl IntoElement {
    let editing: Signal<Option<&'static str>> = signal(None);
    let draft_key = signal(String::new());
    let draft_app_id = signal(String::new());
    let draft_model = signal(String::new());
    let draft_endpoint = signal(String::new());
    let draft_notice = signal(String::new());
    let draft_ok = signal(true);
    let draft_checking = signal(false);
    let config_version = signal(0u64);
    let advanced_open = signal(false);

    let check_pending = Arc::new(Mutex::new(None::<(bool, String)>));
    let check_poll = check_pending.clone();
    set_interval(std::time::Duration::from_millis(100), move || {
        if let Some((ok, msg)) = check_poll.lock().unwrap().take() {
            draft_ok.set(ok);
            draft_notice.set(msg);
            draft_checking.set(false);
        }
    });

    let test_result = signal(String::new());
    let test_busy = signal(false);
    let test_pending = Arc::new(Mutex::new(None::<String>));
    let test_poll = test_pending.clone();
    set_interval(std::time::Duration::from_millis(100), move || {
        if let Some(msg) = test_poll.lock().unwrap().take() {
            test_result.set(msg);
            test_busy.set(false);
        }
    });

    let open_editor = move |p: &'static asr::Provider| {
        draft_endpoint.set(saved_endpoint_for(p));
        draft_model.set(saved_model_for(p));
        draft_key.set(asr::stored_api_key(p.id).unwrap_or_default());
        draft_app_id.set(saved_app_id_for(p));
        draft_notice.set(String::new());
        draft_ok.set(true);
        draft_checking.set(false);
        editing.set(Some(p.id));
    };

    let preset_rows: Vec<Vec<&'static asr::Provider>> = asr::remote_presets()
        .collect::<Vec<_>>()
        .chunks(2)
        .map(|chunk| chunk.to_vec())
        .collect();

    let voxt_dict = dictation.clone();
    let grid_dict = dictation.clone();
    let custom_dict = dictation.clone();
    let modal_dict = dictation.clone();

    view()
        .gap_4()
        .child(
            // Header row
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(move || i18n::tr(locale, "settings.title"))
                                .text_size(px(19.0))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(info_hint(locale, "settings.asr_hint")),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(rgb(0xeaf2ef))
                        .border_1()
                        .border_color(rgb(0xcbe2db))
                        .child(status_dot(MINT))
                        .child(
                            text(move || {
                                let p = asr::provider_by_id(&provider.get());
                                i18n::tfr(locale, "settings.current_provider", &[("label", p.localized_label(locale.get()))])
                            })
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(INK)),
                        ),
                ),
        )
        .child(rule())
        .child(voxtmini_section(
            locale,
            provider,
            endpoint,
            asr_model,
            api_key,
            app_id,
            voxt_dict,
        ))
        .child(obsidian_section(locale))
        .child(
            // Remote Services section (2-column card grid, VoxtMini style)
            view()
                .gap_3()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(heading_tr(locale, "settings.remote_services", 14.0))
                        .child(info_hint(locale, "settings.remote_services_hint")),
                )
                .children(
                    preset_rows
                        .into_iter()
                        .map(|row| {
                            let need_spacer = row.len() == 1;
                            let cards = row
                                .into_iter()
                                .map(|p| {
                                    remote_provider_card(
                                        locale,
                                        p,
                                        provider,
                                        endpoint,
                                        asr_model,
                                        api_key,
                                        app_id,
                                        config_version,
                                        grid_dict.clone(),
                                        open_editor,
                                    )
                                })
                                .collect::<Vec<_>>();
                            let container = view().flex_row().gap_3().children(cards);
                            if need_spacer {
                                container.child(view().flex_1())
                            } else {
                                container
                            }
                        })
                        .collect::<Vec<_>>(),
                ),
        )
        .child(
            // Collapsible "> 高级" section (custom OpenAI-compatible + language + recent recording test)
            view()
                .gap_3()
                .pt_1()
                .child(
                    button()
                        .on_press(move || advanced_open.set(!advanced_open.get()))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .py_1()
                                .child(
                                    text(move || if advanced_open.get() { "⌄" } else { "›" })
                                        .text_size(px(14.0))
                                        .text_color(rgb(MUTED)),
                                )
                                .child(
                                    text(move || i18n::tr(locale, "settings.advanced"))
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(INK)),
                                ),
                        ),
                )
                .child(when(
                    move || advanced_open.get(),
                    move || {
                        let custom_p = asr::provider_by_id(asr::CUSTOM_ID);
                        let custom_dict = custom_dict.clone();
                        let test_pending = test_pending.clone();
                        view()
                            .gap_3()
                            .child(
                                view()
                                    .flex_row()
                                    .gap_3()
                                    .child(remote_provider_card(
                                        locale,
                                        custom_p,
                                        provider,
                                        endpoint,
                                        asr_model,
                                        api_key,
                                        app_id,
                                        config_version,
                                        custom_dict,
                                        open_editor,
                                    ))
                                    .child(view().flex_1()),
                            )
                            .child(
                                // Recent WAV recording diagnostic strip
                                view()
                                    .p_3()
                                    .gap_2()
                                    .rounded_lg()
                                    .bg(rgb(0xf4f8f7))
                                    .border_1()
                                    .border_color(rgb(0xdde8e4))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                text(move || i18n::tr(locale, "settings.recent_recording"))
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(INK)),
                                            )
                                            .child(
                                                text(move || {
                                                    if let Some(audio) = model.get().audio {
                                                        i18n::tfr(
                                                            locale,
                                                            "settings.recording_info",
                                                            &[("sec", &format!("{:.2}", audio.seconds))],
                                                        )
                                                    } else {
                                                        i18n::tr(locale, "settings.no_recording")
                                                    }
                                                })
                                                .text_size(px(11.5))
                                                .text_color(rgb(MUTED)),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .flex_wrap()
                                            .child(
                                                button()
                                                    .disabled(move || {
                                                        test_busy.get()
                                                            || model.get().audio.is_none()
                                                            || provider.get() == asr::VOXTMINI_ID
                                                    })
                                                    .on_press(move || {
                                                        let Some(audio) = model.get().audio else {
                                                            return;
                                                        };
                                                        test_busy.set(true);
                                                        test_result.set(i18n::t("settings.testing_transcribe").into());
                                                        let pending = test_pending.clone();
                                                        let target = asr::Target {
                                                            provider: provider.get(),
                                                            endpoint: endpoint.get(),
                                                            model: asr_model.get(),
                                                            api_key: api_key.get(),
                                                            app_id: app_id.get(),
                                                        };
                                                        let lang = language.get();
                                                        std::thread::spawn(move || {
                                                            let started = std::time::Instant::now();
                                                            let model_override =
                                                                std::env::var("WAVE_ASR_MODEL")
                                                                    .ok();
                                                            let message =
                                                                tokio::runtime::Runtime::new()
                                                                    .map_err(anyhow::Error::from)
                                                                    .and_then(|rt| {
                                                                        rt.block_on(
                                                                            asr::transcribe(
                                                                                &target,
                                                                                model_override
                                                                                    .as_deref(),
                                                                                &lang,
                                                                                &audio.path,
                                                                            ),
                                                                        )
                                                                    });
                                                            *pending.lock().unwrap() = Some(
                                                                match message {
                                                                    Ok(val) => i18n::tf(
                                                                        "settings.transcribe_ok",
                                                                        &[
                                                                            ("sec", &format!("{:.2}", started.elapsed().as_secs_f64())),
                                                                            ("val", &val),
                                                                        ],
                                                                    ),
                                                                    Err(err) => format!("{err:#}"),
                                                                },
                                                            );
                                                        });
                                                    })
                                                    .child(
                                                        control().child(
                                                            text(move || i18n::tr(locale, "settings.test_transcribe")).text_size(px(12.0)),
                                                        ),
                                                    ),
                                            )
                                            .child(
                                                button()
                                                    .disabled(move || model.get().audio.is_none())
                                                    .on_press(move || {
                                                        if let Some(audio) = model.get().audio {
                                                            spawn(async move {
                                                                let _ = open_path(audio.path).await;
                                                            });
                                                        }
                                                    })
                                                    .child(
                                                        control().child(
                                                            text(move || i18n::tr(locale, "settings.play_recording")).text_size(px(12.0)),
                                                        ),
                                                    ),
                                            )
                                            .child(
                                                button()
                                                    .disabled(move || model.get().audio.is_none())
                                                    .on_press(move || {
                                                        if let Some(audio) = model.get().audio
                                                            && let Some(dir) = audio.path.parent()
                                                        {
                                                            let dir = dir.to_path_buf();
                                                            spawn(async move {
                                                                let _ = open_path(dir).await;
                                                            });
                                                        }
                                                    })
                                                    .child(
                                                        control().child(
                                                            text(move || i18n::tr(locale, "settings.open_folder")).text_size(px(12.0)),
                                                        ),
                                                    ),
                                            ),
                                    )
                                    .child(when(
                                        move || !test_result.get().is_empty(),
                                        move || {
                                            view()
                                                .p_2()
                                                .rounded_md()
                                                .bg(rgb(0xeaf2ef))
                                                .child(
                                                    text(move || test_result.get())
                                                        .text_size(px(12.0)),
                                                )
                                        },
                                    )),
                            )
                    },
                )),
        )
        .child(when(
            move || editing.get().is_some(),
            move || {
                let Some(pid) = editing.get() else {
                    return dialog().child(view());
                };
                let p = asr::provider_by_id(pid);
                let check_pending = check_pending.clone();
                let save_dict = modal_dict.clone();
                let key_url = p.key_url;
                let key_optional = p.key_optional;
                let has_app_id = p.has_app_id;
                let suggested = p.suggested_models;
                dialog().on_cancel(move || editing.set(None)).child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x17232155))
                        .child(
                            view()
                                .w(px(460.0))
                                .p_5()
                                .gap_3()
                                .rounded_lg()
                                .bg(rgb(0xffffff))
                                .border_1()
                                .border_color(rgb(0xb8ddd4))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            text(move || i18n::tfr(locale, "settings.configure_provider", &[("label", p.localized_label(locale.get()))]))
                                                .text_size(px(15.5))
                                                .font_weight(FontWeight::SEMIBOLD),
                                        )
                                        .child(
                                            button()
                                                .on_press(move || editing.set(None))
                                                .child(
                                                    text("✕")
                                                        .text_size(px(13.0))
                                                        .text_color(rgb(MUTED)),
                                                ),
                                        ),
                                )
                                .child(
                                    text(move || p.localized_summary(locale.get()))
                                        .text_size(px(12.0))
                                        .text_color(rgb(MUTED)),
                                )
                                .child(rule())
                                .child(
                                    // API Key field
                                    view()
                                        .gap_1()
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    text(move || {
                                                        if key_optional {
                                                            i18n::tr(locale, "settings.api_key_optional")
                                                        } else {
                                                            "API Key".into()
                                                        }
                                                    })
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM),
                                                )
                                                .child(when(
                                                    move || !key_url.is_empty(),
                                                    move || {
                                                        button()
                                                            .on_press(move || {
                                                                spawn(async move {
                                                                    let _ = open_url(key_url).await;
                                                                });
                                                            })
                                                            .child(
                                                                text(move || i18n::tr(locale, "settings.get_key"))
                                                                    .text_size(px(11.5))
                                                                    .text_color(rgb(MINT)),
                                                            )
                                                    },
                                                )),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_key.get())
                                                .placeholder(move || {
                                                    if key_optional {
                                                        i18n::tr(locale, "settings.api_key_placeholder_optional")
                                                    } else if has_app_id {
                                                        i18n::tr(locale, "settings.api_key_placeholder_doubao")
                                                    } else {
                                                        "sk-…".into()
                                                    }
                                                })
                                                .masked(true)
                                                .on_change(move |val: &str| {
                                                    draft_key.set(val.to_owned());
                                                })
                                                .h(px(34.0))
                                                .px_2()
                                                .rounded_md()
                                                .border(px(1.0))
                                                .border_color(rgb(RULE)),
                                        ),
                                )
                                .child(when(
                                    move || has_app_id,
                                    move || {
                                        view()
                                            .gap_1()
                                            .child(
                                                text(move || i18n::tr(locale, "settings.app_id_optional"))
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM),
                                            )
                                            .child(
                                                input()
                                                    .value(move || draft_app_id.get())
                                                    .placeholder(move || i18n::tr(locale, "settings.app_id_placeholder"))
                                                    .on_change(move |val: &str| {
                                                        draft_app_id.set(val.to_owned());
                                                    })
                                                    .h(px(34.0))
                                                    .px_2()
                                                    .rounded_md()
                                                    .border(px(1.0))
                                                    .border_color(rgb(RULE)),
                                            )
                                    },
                                ))
                                .child(
                                    // Model field + suggested chips
                                    view()
                                        .gap_1()
                                        .child(
                                            text(move || i18n::tr(locale, "settings.model"))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_model.get())
                                                .placeholder(move || {
                                                    if p.default_model.is_empty() {
                                                        i18n::tr(locale, "settings.model_placeholder_asr")
                                                    } else {
                                                        p.default_model.into()
                                                    }
                                                })
                                                .on_change(move |val: &str| {
                                                    draft_model.set(val.to_owned());
                                                })
                                                .h(px(34.0))
                                                .px_2()
                                                .rounded_md()
                                                .border(px(1.0))
                                                .border_color(rgb(RULE)),
                                        )
                                        .child(when(
                                            move || !suggested.is_empty(),
                                            move || {
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .flex_wrap()
                                                    .pt_1()
                                                    .children(
                                                        suggested
                                                            .iter()
                                                            .map(|&m| {
                                                                button()
                                                                    .on_press(move || {
                                                                        draft_model.set(m.into());
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .px_2()
                                                                            .py_1()
                                                                            .rounded_sm()
                                                                            .bg(move || {
                                                                                rgb(if draft_model
                                                                                    .get()
                                                                                    .trim()
                                                                                    == m
                                                                                {
                                                                                    0xd5ece6
                                                                                } else {
                                                                                    0xf0f5f3
                                                                                })
                                                                            })
                                                                            .child(
                                                                                text(m)
                                                                                    .text_size(px(
                                                                                        11.0,
                                                                                    ))
                                                                                    .text_color(
                                                                                        move || {
                                                                                            rgb(if draft_model.get().trim() == m {
                                                                                                MINT
                                                                                            } else {
                                                                                                MUTED
                                                                                            })
                                                                                        },
                                                                                    ),
                                                                            ),
                                                                    )
                                                            })
                                                            .collect::<Vec<_>>(),
                                                    )
                                            },
                                        )),
                                )
                                .child(
                                    // Endpoint field
                                    view()
                                        .gap_1()
                                        .child(
                                            text(move || i18n::tr(locale, "settings.endpoint"))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_endpoint.get())
                                                .placeholder("https://…/v1/audio/transcriptions")
                                                .on_change(move |val: &str| {
                                                    draft_endpoint.set(val.to_owned());
                                                })
                                                .h(px(34.0))
                                                .px_2()
                                                .rounded_md()
                                                .border(px(1.0))
                                                .border_color(rgb(RULE)),
                                        ),
                                )
                                .child(when(
                                    move || !draft_notice.get().is_empty(),
                                    move || {
                                        view()
                                            .p_2()
                                            .rounded_md()
                                            .bg(move || {
                                                rgb(if draft_ok.get() {
                                                    0xeaf2ef
                                                } else {
                                                    0xfdf2f2
                                                })
                                            })
                                            .child(
                                                text(move || draft_notice.get())
                                                    .text_size(px(11.5))
                                                    .text_color(move || {
                                                        rgb(if draft_ok.get() {
                                                            MINT
                                                        } else {
                                                            0xb91c1c
                                                        })
                                                    }),
                                            )
                                    },
                                ))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .pt_1()
                                        .child(
                                            button()
                                                .disabled(move || draft_checking.get())
                                                .on_press(move || {
                                                    draft_checking.set(true);
                                                    draft_ok.set(true);
                                                    draft_notice
                                                        .set(i18n::t("settings.checking_connectivity").into());
                                                    let pending = check_pending.clone();
                                                    let target = asr::Target {
                                                        provider: p.id.into(),
                                                        endpoint: draft_endpoint.get(),
                                                        model: draft_model.get(),
                                                        api_key: draft_key.get(),
                                                        app_id: draft_app_id.get(),
                                                    };
                                                    std::thread::spawn(move || {
                                                        let res = tokio::runtime::Runtime::new()
                                                            .map_err(anyhow::Error::from)
                                                            .and_then(|rt| {
                                                                rt.block_on(asr::check(&target))
                                                            });
                                                        *pending.lock().unwrap() = Some(match res {
                                                            Ok(msg) => (true, msg),
                                                            Err(err) => (false, format!("{err:#}")),
                                                        });
                                                    });
                                                })
                                                .child(control().child(
                                                    text(move || {
                                                        if draft_checking.get() {
                                                            i18n::tr(locale, "settings.checking_short")
                                                        } else {
                                                            i18n::tr(locale, "settings.check_connectivity")
                                                        }
                                                    })
                                                    .text_size(px(12.0)),
                                                )),
                                        )
                                        .child(
                                            view()
                                                .flex_row()
                                                .gap_2()
                                                .child(
                                                    button()
                                                        .on_press(move || editing.set(None))
                                                        .child(
                                                            control().child(
                                                                text(move || i18n::tr(locale, "overview.cancel")).text_size(px(12.0)),
                                                            ),
                                                        ),
                                                )
                                                .child(
                                                    button()
                                                        .on_press(move || {
                                                            let ep = draft_endpoint
                                                                .get()
                                                                .trim()
                                                                .to_owned();
                                                            let mdl =
                                                                draft_model.get().trim().to_owned();
                                                            let key =
                                                                draft_key.get().trim().to_owned();
                                                            let aid = draft_app_id
                                                                .get()
                                                                .trim()
                                                                .to_owned();
                                                            if let Err(err) = p.validate(&ep) {
                                                                draft_ok.set(false);
                                                                draft_notice
                                                                    .set(format!("{err:#}"));
                                                                return;
                                                            }
                                                            if !p.key_optional && key.is_empty() {
                                                                draft_ok.set(false);
                                                                draft_notice
                                                                    .set(i18n::t("settings.err_enter_api_key").into());
                                                                return;
                                                            }
                                                            if let Err(err) =
                                                                asr::store_api_key(p.id, &key)
                                                            {
                                                                draft_ok.set(false);
                                                                draft_notice
                                                                    .set(format!("{err:#}"));
                                                                return;
                                                            }
                                                            let _ = Storage::set_item(
                                                                &asr::endpoint_storage_key(p.id),
                                                                &ep,
                                                            );
                                                            let _ = Storage::set_item(
                                                                &asr::model_storage_key(p.id),
                                                                &mdl,
                                                            );
                                                            if p.has_app_id {
                                                                let _ = Storage::set_item(
                                                                    &asr::app_id_storage_key(p.id),
                                                                    &aid,
                                                                );
                                                            }
                                                            let _ = Storage::set_item(
                                                                "asr.provider",
                                                                p.id,
                                                            );
                                                            provider.set(p.id.into());
                                                            endpoint.set(ep.clone());
                                                            asr_model.set(mdl.clone());
                                                            api_key.set(key.clone());
                                                            app_id.set(aid.clone());
                                                            save_dict.provider(p.id.into());
                                                            save_dict.endpoint(ep);
                                                            save_dict.model(mdl);
                                                            save_dict.api_key(key);
                                                            save_dict.app_id(aid);
                                                            config_version
                                                                .set(config_version.get() + 1);
                                                            editing.set(None);
                                                        })
                                                        .child(
                                                            view()
                                                                .px_4()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(MINT))
                                                                .child(
                                                                    text(move || i18n::tr(locale, "settings.save_and_enable"))
                                                                        .text_size(px(12.0))
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(rgb(0xffffff)),
                                                                ),
                                                        ),
                                                ),
                                        ),
                                ),
                        ),
                )
            },
        ))
}

#[allow(clippy::too_many_arguments)]
fn remote_provider_card(
    locale: Signal<Locale>,
    p: &'static asr::Provider,
    provider: Signal<String>,
    endpoint: Signal<String>,
    asr_model: Signal<String>,
    api_key: Signal<String>,
    app_id: Signal<String>,
    config_version: Signal<u64>,
    dictation: Dictation,
    open_editor: impl Fn(&'static asr::Provider) + Copy + 'static,
) -> impl IntoElement {
    let activate_dict = dictation.clone();
    let is_stream = p.is_streaming();
    view()
        .flex_1()
        .p_3()
        .gap_2()
        .rounded_lg()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(move || {
            rgb(if provider.get() == p.id {
                MINT
            } else {
                0xdde8e4
            })
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    button()
                        .flex_1()
                        .on_press(move || {
                            if is_provider_configured(p) {
                                activate_provider(
                                    p,
                                    provider,
                                    endpoint,
                                    asr_model,
                                    api_key,
                                    app_id,
                                    &activate_dict,
                                );
                            } else {
                                open_editor(p);
                            }
                        })
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(dynamic(move || {
                                    let _ = config_version.get();
                                    let active = provider.get() == p.id;
                                    let configured = is_provider_configured(p);
                                    status_dot(if active {
                                        MINT
                                    } else if configured {
                                        0x8ecfc0
                                    } else {
                                        0xc7d0cd
                                    })
                                }))
                                .child(
                                    text(move || p.localized_label(locale.get()))
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(INK)),
                                ),
                        ),
                )
                .child(
                    button().on_press(move || open_editor(p)).child(
                        view()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(0xf4f8f7))
                            .child(text("•••").text_size(px(11.5)).text_color(rgb(MUTED))),
                    ),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    view()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(if is_stream { 0xdcf1eb } else { 0xedf4f2 }))
                        .child(
                            text(move || p.localized_mode_tag(locale.get()))
                                .text_size(px(10.5))
                                .text_color(rgb(if is_stream { MINT } else { MUTED })),
                        ),
                )
                .child(
                    text(move || {
                        let _ = config_version.get();
                        let m = saved_model_for(p);
                        if !m.is_empty() {
                            m
                        } else if p.is_custom {
                            let ep = saved_endpoint_for(p);
                            if ep.is_empty() {
                                i18n::tr(locale, "settings.click_to_configure")
                            } else {
                                ep
                            }
                        } else {
                            p.default_model.into()
                        }
                    })
                    .text_size(px(12.0))
                    .text_color(rgb(MUTED)),
                ),
        )
}

fn obsidian_section(locale: Signal<Locale>) -> impl IntoElement {
    let cfg = crate::obsidian::load_config();
    let enabled = signal(cfg.enabled);
    let vault = signal(cfg.vault);
    let heading = signal(cfg.heading);
    let ts_prefix = signal(cfg.timestamp_prefix);
    let vaults = signal(Vec::<String>::new());
    let status_msg = signal(String::new());
    let pending_vaults = Arc::new(Mutex::new(None::<Result<Vec<String>, String>>));
    let pending_test = Arc::new(Mutex::new(None::<String>));

    let pv_poll = pending_vaults.clone();
    let pt_poll = pending_test.clone();
    set_interval(std::time::Duration::from_millis(120), move || {
        if let Some(res) = pv_poll.lock().unwrap().take() {
            match res {
                Ok(list) => {
                    if vault.get().trim().is_empty()
                        && let Some(first) = list.first()
                    {
                        vault.set(first.clone());
                        let mut c = crate::obsidian::load_config();
                        c.vault = first.clone();
                        crate::obsidian::save_config(&c);
                    }
                    let count = list.len();
                    vaults.set(list);
                    status_msg.set(i18n::tfr(
                        locale,
                        "settings.obsidian_vaults_loaded",
                        &[("count", &count.to_string())],
                    ));
                }
                Err(err) => {
                    status_msg.set(i18n::tfr(
                        locale,
                        "settings.obsidian_vaults_failed",
                        &[("err", &err)],
                    ));
                }
            }
        }
        if let Some(msg) = pt_poll.lock().unwrap().take() {
            status_msg.set(msg);
        }
    });

    let persist = move || {
        crate::obsidian::save_config(&crate::obsidian::ObsidianConfig {
            enabled: enabled.get(),
            vault: vault.get(),
            heading: heading.get(),
            timestamp_prefix: ts_prefix.get(),
        });
    };

    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(heading_tr(locale, "settings.obsidian_title", 14.0))
                .child(info_hint(locale, "settings.obsidian_hint")),
        )
        .child(
            view()
                .p_4()
                .gap_3()
                .rounded_lg()
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xdde8e4))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    text(move || {
                                        i18n::tr(locale, "settings.obsidian_enable_label")
                                    })
                                    .text_size(px(13.0))
                                    .text_color(rgb(INK)),
                                )
                                .child(info_hint(locale, "settings.obsidian_enable_hint")),
                        )
                        .child(
                            button()
                                .px_3()
                                .py_1()
                                .rounded_md()
                                .bg(move || rgb(if enabled.get() { MINT } else { 0xe5e9e7 }))
                                .text_color(move || rgb(if enabled.get() { 0xffffff } else { INK }))
                                .on_press(move || {
                                    enabled.set(!enabled.get());
                                    persist();
                                })
                                .child(text(move || {
                                    if enabled.get() {
                                        i18n::tr(locale, "settings.enabled_on")
                                    } else {
                                        i18n::tr(locale, "settings.enabled_off")
                                    }
                                })),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            text(move || i18n::tr(locale, "settings.obsidian_vault_label"))
                                .w(px(110.0))
                                .text_size(px(12.5))
                                .text_color(rgb(MUTED)),
                        )
                        .child(
                            input()
                                .value(move || vault.get())
                                .placeholder(move || {
                                    i18n::tr(locale, "settings.obsidian_vault_placeholder")
                                })
                                .on_change(move |val: &str| {
                                    vault.set(val.to_owned());
                                    persist();
                                })
                                .flex_1()
                                .h(px(32.0))
                                .px_2()
                                .rounded_md()
                                .border(px(1.0))
                                .border_color(rgb(RULE)),
                        )
                        .child({
                            let pv = pending_vaults.clone();
                            button()
                                .px_3()
                                .py_1()
                                .on_press(move || {
                                    status_msg.set(i18n::tr(locale, "settings.obsidian_loading"));
                                    let pv = pv.clone();
                                    std::thread::spawn(move || {
                                        let res = crate::obsidian::list_vaults()
                                            .map_err(|e| format!("{e:#}"));
                                        *pv.lock().unwrap() = Some(res);
                                    });
                                })
                                .child(text(move || {
                                    i18n::tr(locale, "settings.obsidian_detect_vaults")
                                }))
                        }),
                )
                .child(when(
                    move || !vaults.get().is_empty(),
                    move || {
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .flex_wrap()
                            .children(vaults.get().into_iter().map(move |name| {
                                let name_select = name.clone();
                                let name_active = name.clone();
                                button()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(move || {
                                        rgb(if vault.get().trim() == name_active {
                                            0xd7efe8
                                        } else {
                                            0xf1f5f4
                                        })
                                    })
                                    .on_press(move || {
                                        vault.set(name_select.clone());
                                        persist();
                                    })
                                    .child(text(name).text_size(px(11.5)).text_color(rgb(INK)))
                            }))
                    },
                ))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            view()
                                .w(px(110.0))
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    text(move || {
                                        i18n::tr(locale, "settings.obsidian_heading_label")
                                    })
                                    .text_size(px(12.5))
                                    .text_color(rgb(MUTED)),
                                )
                                .child(info_hint(locale, "settings.obsidian_heading_hint")),
                        )
                        .child(
                            input()
                                .value(move || heading.get())
                                .placeholder(move || {
                                    i18n::tr(locale, "settings.obsidian_heading_placeholder")
                                })
                                .on_change(move |val: &str| {
                                    heading.set(val.to_owned());
                                    persist();
                                })
                                .flex_1()
                                .h(px(32.0))
                                .px_2()
                                .rounded_md()
                                .border(px(1.0))
                                .border_color(rgb(RULE)),
                        )
                        .child(
                            button()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(move || rgb(if ts_prefix.get() { 0xd7efe8 } else { 0xf1f5f4 }))
                                .on_press(move || {
                                    ts_prefix.set(!ts_prefix.get());
                                    persist();
                                })
                                .child(
                                    text(move || {
                                        if ts_prefix.get() {
                                            i18n::tr(locale, "settings.obsidian_ts_on")
                                        } else {
                                            i18n::tr(locale, "settings.obsidian_ts_off")
                                        }
                                    })
                                    .text_size(px(11.5)),
                                ),
                        ),
                )
                .child(when(
                    move || !status_msg.get().is_empty(),
                    move || {
                        text(move || status_msg.get())
                            .text_size(px(11.5))
                            .text_color(rgb(MUTED))
                    },
                )),
        )
}

#[cfg(target_os = "macos")]
fn voxtmini_section(
    locale: Signal<Locale>,
    provider: Signal<String>,
    endpoint: Signal<String>,
    asr_model: Signal<String>,
    api_key: Signal<String>,
    app_id: Signal<String>,
    dictation: Dictation,
) -> impl IntoElement {
    let status = signal(crate::voxtmini::check_status());
    let checking = signal(false);
    let pending = Arc::new(Mutex::new(None::<crate::voxtmini::VoxtMiniStatus>));
    let poll = pending.clone();
    set_interval(std::time::Duration::from_millis(120), move || {
        if let Some(next) = poll.lock().unwrap().take() {
            status.set(next);
            checking.set(false);
        }
    });
    let voxt_p = asr::provider_by_id(asr::VOXTMINI_ID);
    let activate_dict = dictation.clone();

    view()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(heading_tr(locale, "settings.local_coop_title", 14.0))
                .child(info_hint(locale, "settings.local_coop_desc")),
        )
        .child(
            view()
                .p_4()
                .gap_2()
                .rounded_lg()
                .bg(move || {
                    rgb(if provider.get() == asr::VOXTMINI_ID {
                        0xf4faf8
                    } else {
                        0xffffff
                    })
                })
                .border_1()
                .border_color(move || {
                    rgb(if provider.get() == asr::VOXTMINI_ID {
                        MINT
                    } else {
                        0xdde8e4
                    })
                })
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(dynamic(move || {
                                    let active = provider.get() == asr::VOXTMINI_ID;
                                    status_dot(if active && status.get().is_ready() {
                                        MINT
                                    } else if active {
                                        0xd97706
                                    } else {
                                        0xc7d0cd
                                    })
                                }))
                                .child(
                                    text("VoxtMini")
                                        .text_size(px(14.5))
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(
                                    view().px_2().py_1().rounded_sm().bg(rgb(0xd7efe8)).child(
                                        text(move || {
                                            i18n::tr(locale, "settings.recommended_badge")
                                        })
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(MINT)),
                                    ),
                                )
                                .child(
                                    view().px_2().py_1().rounded_sm().bg(rgb(0xedf4f2)).child(
                                        text(move || voxt_p.localized_mode_tag(locale.get()))
                                            .text_size(px(10.5))
                                            .text_color(rgb(MUTED)),
                                    ),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(
                                    button()
                                        .disabled(move || checking.get())
                                        .on_press(move || {
                                            checking.set(true);
                                            let pending = pending.clone();
                                            std::thread::spawn(move || {
                                                *pending.lock().unwrap() =
                                                    Some(crate::voxtmini::check_status());
                                            });
                                        })
                                        .child(
                                            control().child(
                                                text(move || {
                                                    if checking.get() {
                                                        i18n::tr(locale, "settings.detecting")
                                                    } else {
                                                        i18n::tr(locale, "settings.redetect")
                                                    }
                                                })
                                                .text_size(px(11.5)),
                                            ),
                                        ),
                                )
                                .child(
                                    button()
                                        .disabled(move || provider.get() == asr::VOXTMINI_ID)
                                        .on_press(move || {
                                            activate_provider(
                                                voxt_p,
                                                provider,
                                                endpoint,
                                                asr_model,
                                                api_key,
                                                app_id,
                                                &activate_dict,
                                            );
                                        })
                                        .child(
                                            view()
                                                .px_3()
                                                .py_1()
                                                .rounded_md()
                                                .bg(move || {
                                                    rgb(if provider.get() == asr::VOXTMINI_ID {
                                                        0xd7efe8
                                                    } else {
                                                        MINT
                                                    })
                                                })
                                                .child(
                                                    text(move || {
                                                        if provider.get() == asr::VOXTMINI_ID {
                                                            i18n::tr(locale, "settings.in_use")
                                                        } else {
                                                            i18n::tr(locale, "settings.set_active")
                                                        }
                                                    })
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(move || {
                                                        rgb(if provider.get() == asr::VOXTMINI_ID {
                                                            MINT
                                                        } else {
                                                            0xffffff
                                                        })
                                                    }),
                                                ),
                                        ),
                                ),
                        ),
                )
                .child(
                    text(move || {
                        let _ = locale.get();
                        status.get().summary()
                    })
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || rgb(if status.get().is_ready() { MINT } else { INK })),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            text(move || i18n::tr(locale, "settings.voxtmini_enable_hint"))
                                .text_size(px(11.5))
                                .text_color(rgb(MUTED)),
                        )
                        .child(
                            button()
                                .on_press(move || {
                                    spawn(async move {
                                        let _ = open_url(crate::voxtmini::REPO_URL).await;
                                    });
                                })
                                .child(
                                    text(move || i18n::tr(locale, "settings.download_voxtmini"))
                                        .text_size(px(11.5))
                                        .text_color(rgb(MINT)),
                                ),
                        ),
                ),
        )
}

#[cfg(not(target_os = "macos"))]
fn voxtmini_section(
    _locale: Signal<Locale>,
    _provider: Signal<String>,
    _endpoint: Signal<String>,
    _asr_model: Signal<String>,
    _api_key: Signal<String>,
    _app_id: Signal<String>,
    _dictation: Dictation,
) -> impl IntoElement {
    view()
}

pub(crate) fn llm_settings(locale: Signal<Locale>) -> impl IntoElement {
    use crate::llm;

    let initial = llm::active_target();
    let active_id = signal(initial.provider);
    let config_version = signal(0u64);
    let editing: Signal<Option<&'static str>> = signal(None);
    let draft_key = signal(String::new());
    let draft_model = signal(String::new());
    let draft_endpoint = signal(String::new());
    let draft_notice = signal(String::new());
    let draft_ok = signal(true);
    let draft_checking = signal(false);

    let check_pending = Arc::new(Mutex::new(None::<(bool, String)>));
    let check_poll = check_pending.clone();
    set_interval(std::time::Duration::from_millis(100), move || {
        if let Some((ok, msg)) = check_poll.lock().unwrap().take() {
            draft_ok.set(ok);
            draft_notice.set(msg);
            draft_checking.set(false);
        }
    });

    let open_editor = move |p: &'static llm::LlmProvider| {
        draft_endpoint.set(llm::saved_endpoint_for(p));
        draft_model.set(llm::saved_model_for(p));
        draft_key.set(llm::stored_api_key(p.id).unwrap_or_default());
        draft_notice.set(String::new());
        draft_ok.set(true);
        draft_checking.set(false);
        editing.set(Some(p.id));
    };

    let rows: Vec<Vec<&'static llm::LlmProvider>> = llm::PROVIDERS
        .chunks(2)
        .map(|chunk| chunk.iter().collect())
        .collect();

    view()
        .gap_3()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(heading_tr(locale, "settings.llm_title", 14.5))
                        .child(info_hint(locale, "settings.llm_desc")),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(rgb(0xeaf2ef))
                        .border_1()
                        .border_color(rgb(0xcbe2db))
                        .child(status_dot(MINT))
                        .child(
                            text(move || {
                                let _ = config_version.get();
                                let p = llm::provider_by_id(&active_id.get());
                                if llm::is_provider_configured(p) {
                                    i18n::tfr(locale, "settings.llm_text_configured", &[("label", p.localized_label(locale.get()))])
                                } else {
                                    i18n::tr(locale, "settings.llm_text_unconfigured")
                                }
                            })
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(INK)),
                        ),
                ),
        )
        .children(
            rows.into_iter()
                .map(|row| {
                    let need_spacer = row.len() == 1;
                    let cards = row
                        .into_iter()
                        .map(|p| {
                            view()
                                .flex_1()
                                .p_3()
                                .gap_2()
                                .rounded_lg()
                                .bg(rgb(0xffffff))
                                .border_1()
                                .border_color(move || {
                                    let _ = config_version.get();
                                    rgb(if active_id.get() == p.id && llm::is_provider_configured(p) {
                                        MINT
                                    } else {
                                        0xdde8e4
                                    })
                                })
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            button()
                                                .flex_1()
                                                .on_press(move || {
                                                    if llm::is_provider_configured(p) {
                                                        active_id.set(p.id.into());
                                                        let _ = Storage::set_item("llm.provider", p.id);
                                                        config_version.set(config_version.get() + 1);
                                                    } else {
                                                        open_editor(p);
                                                    }
                                                })
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(dynamic(move || {
                                                            let _ = config_version.get();
                                                            let configured = llm::is_provider_configured(p);
                                                            let active = active_id.get() == p.id && configured;
                                                            status_dot(if active {
                                                                MINT
                                                            } else if configured {
                                                                0x8ecfc0
                                                            } else {
                                                                0xc7d0cd
                                                            })
                                                        }))
                                                        .child(
                                                            text(move || p.localized_label(locale.get()))
                                                                .text_size(px(13.5))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(INK)),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            button()
                                                .on_press(move || open_editor(p))
                                                .child(
                                                    view()
                                                        .px_2()
                                                        .py_1()
                                                        .rounded_md()
                                                        .bg(rgb(0xf4f8f7))
                                                        .child(
                                                            text("•••")
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(MUTED)),
                                                        ),
                                                ),
                                        ),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            view()
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(rgb(0xdcf1eb))
                                                .child(
                                                    text(move || i18n::tr(locale, "settings.llm_text_badge"))
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(MINT)),
                                                ),
                                        )
                                        .child(
                                            text(move || {
                                                let _ = config_version.get();
                                                let m = llm::saved_model_for(p);
                                                if !m.is_empty() {
                                                    m
                                                } else {
                                                    i18n::tr(locale, "settings.click_to_configure")
                                                }
                                            })
                                            .text_size(px(12.0))
                                            .text_color(rgb(MUTED)),
                                        ),
                                )
                        })
                        .collect::<Vec<_>>();
                    let container = view().flex_row().gap_3().children(cards);
                    if need_spacer {
                        container.child(view().flex_1())
                    } else {
                        container
                    }
                })
                .collect::<Vec<_>>(),
        )
        .child(
            // Grayed-out future placeholders: Vision (Computer-Use) & System-1 Decision (Jev)
            view()
                .flex_row()
                .gap_3()
                .child(
                    view()
                        .flex_1()
                        .p_3()
                        .gap_2()
                        .rounded_lg()
                        .bg(rgb(0xf2f5f4))
                        .border_1()
                        .border_color(rgb(0xe1e8e5))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(status_dot(0xc7d0cd))
                                        .child(
                                            text(move || i18n::tr(locale, "settings.llm_vision_title"))
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(0x7c8c88)),
                                        ),
                                )
                                .child(
                                    view()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(0xe7eeec))
                                        .child(
                                            text(move || i18n::tr(locale, "settings.coming_soon"))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x7c8c88)),
                                        ),
                                ),
                        )
                        .child(
                            text(move || i18n::tr(locale, "settings.llm_vision_desc"))
                                .text_size(px(11.5))
                                .text_color(rgb(0x8a9995)),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .p_3()
                        .gap_2()
                        .rounded_lg()
                        .bg(rgb(0xf2f5f4))
                        .border_1()
                        .border_color(rgb(0xe1e8e5))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .child(status_dot(0xc7d0cd))
                                        .child(
                                            text(move || i18n::tr(locale, "settings.llm_judge_title"))
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(0x7c8c88)),
                                        ),
                                )
                                .child(
                                    view()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(0xe7eeec))
                                        .child(
                                            text(move || i18n::tr(locale, "settings.coming_soon"))
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x7c8c88)),
                                        ),
                                ),
                        )
                        .child(
                            text(move || i18n::tr(locale, "settings.llm_judge_desc"))
                                .text_size(px(11.5))
                                .text_color(rgb(0x8a9995)),
                        ),
                ),
        )
        .child(when(
            move || editing.get().is_some(),
            move || {
                let Some(pid) = editing.get() else {
                    return dialog().child(view());
                };
                let p = llm::provider_by_id(pid);
                let check_pending = check_pending.clone();
                let key_url = p.key_url;
                let key_optional = p.key_optional;
                let suggested = p.suggested_models;
                dialog().on_cancel(move || editing.set(None)).child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x17232155))
                        .child(
                            view()
                                .w(px(460.0))
                                .p_5()
                                .gap_3()
                                .rounded_lg()
                                .bg(rgb(0xffffff))
                                .border_1()
                                .border_color(rgb(0xb8ddd4))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            text(move || i18n::tfr(locale, "settings.configure_provider", &[("label", p.localized_label(locale.get()))]))
                                                .text_size(px(15.5))
                                                .font_weight(FontWeight::SEMIBOLD),
                                        )
                                        .child(
                                            button()
                                                .on_press(move || editing.set(None))
                                                .child(
                                                    text("✕")
                                                        .text_size(px(13.0))
                                                        .text_color(rgb(MUTED)),
                                                ),
                                        ),
                                )
                                .child(
                                    text(move || p.localized_summary(locale.get()))
                                        .text_size(px(12.0))
                                        .text_color(rgb(MUTED)),
                                )
                                .child(rule())
                                .child(
                                    view()
                                        .gap_1()
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    text(move || {
                                                        if key_optional {
                                                            i18n::tr(locale, "settings.api_key_optional")
                                                        } else {
                                                            "API Key".into()
                                                        }
                                                    })
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM),
                                                )
                                                .child(when(
                                                    move || !key_url.is_empty(),
                                                    move || {
                                                        button()
                                                            .on_press(move || {
                                                                spawn(async move {
                                                                    let _ = open_url(key_url).await;
                                                                });
                                                            })
                                                            .child(
                                                                text(move || i18n::tr(locale, "settings.get_key"))
                                                                    .text_size(px(11.5))
                                                                    .text_color(rgb(MINT)),
                                                            )
                                                    },
                                                )),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_key.get())
                                                .placeholder(move || {
                                                    if key_optional {
                                                        i18n::tr(locale, "settings.api_key_placeholder_ollama")
                                                    } else {
                                                        "sk-…".into()
                                                    }
                                                })
                                                .masked(true)
                                                .on_change(move |val: &str| {
                                                    draft_key.set(val.to_owned());
                                                })
                                                .h(px(34.0))
                                                .px_2()
                                                .rounded_md()
                                                .border(px(1.0))
                                                .border_color(rgb(RULE)),
                                        ),
                                )
                                .child(
                                    view()
                                        .gap_1()
                                        .child(
                                            text(move || i18n::tr(locale, "settings.model"))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_model.get())
                                                .placeholder(move || {
                                                    if p.default_model.is_empty() {
                                                        i18n::tr(locale, "settings.model_placeholder_llm")
                                                    } else {
                                                        p.default_model.into()
                                                    }
                                                })
                                                .on_change(move |val: &str| {
                                                    draft_model.set(val.to_owned());
                                                })
                                                .h(px(34.0))
                                                .px_2()
                                                .rounded_md()
                                                .border(px(1.0))
                                                .border_color(rgb(RULE)),
                                        )
                                        .child(when(
                                            move || !suggested.is_empty(),
                                            move || {
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .flex_wrap()
                                                    .pt_1()
                                                    .children(
                                                        suggested
                                                            .iter()
                                                            .map(|&m| {
                                                                button()
                                                                    .on_press(move || {
                                                                        draft_model.set(m.into());
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .px_2()
                                                                            .py_1()
                                                                            .rounded_sm()
                                                                            .bg(move || {
                                                                                rgb(if draft_model
                                                                                    .get()
                                                                                    .trim()
                                                                                    == m
                                                                                {
                                                                                    0xd5ece6
                                                                                } else {
                                                                                    0xf0f5f3
                                                                                })
                                                                            })
                                                                            .child(
                                                                                text(m)
                                                                                    .text_size(px(
                                                                                        11.0,
                                                                                    ))
                                                                                    .text_color(
                                                                                        move || {
                                                                                            rgb(if draft_model.get().trim() == m {
                                                                                                MINT
                                                                                            } else {
                                                                                                MUTED
                                                                                            })
                                                                                        },
                                                                                    ),
                                                                            ),
                                                                    )
                                                            })
                                                            .collect::<Vec<_>>(),
                                                    )
                                            },
                                        )),
                                )
                                .child(
                                    view()
                                        .gap_1()
                                        .child(
                                            text(move || i18n::tr(locale, "settings.endpoint"))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_endpoint.get())
                                                .placeholder("https://…/v1/chat/completions")
                                                .on_change(move |val: &str| {
                                                    draft_endpoint.set(val.to_owned());
                                                })
                                                .h(px(34.0))
                                                .px_2()
                                                .rounded_md()
                                                .border(px(1.0))
                                                .border_color(rgb(RULE)),
                                        ),
                                )
                                .child(when(
                                    move || !draft_notice.get().is_empty(),
                                    move || {
                                        view()
                                            .p_2()
                                            .rounded_md()
                                            .bg(move || {
                                                rgb(if draft_ok.get() {
                                                    0xeaf2ef
                                                } else {
                                                    0xfdf2f2
                                                })
                                            })
                                            .child(
                                                text(move || draft_notice.get())
                                                    .text_size(px(11.5))
                                                    .text_color(move || {
                                                        rgb(if draft_ok.get() {
                                                            MINT
                                                        } else {
                                                            0xb91c1c
                                                        })
                                                    }),
                                            )
                                    },
                                ))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .pt_1()
                                        .child(
                                            button()
                                                .disabled(move || draft_checking.get())
                                                .on_press(move || {
                                                    draft_checking.set(true);
                                                    draft_ok.set(true);
                                                    draft_notice
                                                        .set(i18n::t("settings.checking_model").into());
                                                    let pending = check_pending.clone();
                                                    let target = llm::LlmTarget {
                                                        provider: p.id.into(),
                                                        endpoint: draft_endpoint.get(),
                                                        model: draft_model.get(),
                                                        api_key: draft_key.get(),
                                                    };
                                                    std::thread::spawn(move || {
                                                        let res = tokio::runtime::Runtime::new()
                                                            .map_err(anyhow::Error::from)
                                                            .and_then(|rt| {
                                                                rt.block_on(llm::check(&target))
                                                            });
                                                        *pending.lock().unwrap() = Some(match res {
                                                            Ok(msg) => (true, msg),
                                                            Err(err) => (false, format!("{err:#}")),
                                                        });
                                                    });
                                                })
                                                .child(control().child(
                                                    text(move || {
                                                        if draft_checking.get() {
                                                            i18n::tr(locale, "settings.checking_short")
                                                        } else {
                                                            i18n::tr(locale, "settings.check_connectivity")
                                                        }
                                                    })
                                                    .text_size(px(12.0)),
                                                )),
                                        )
                                        .child(
                                            view()
                                                .flex_row()
                                                .gap_2()
                                                .child(
                                                    button()
                                                        .on_press(move || editing.set(None))
                                                        .child(
                                                            control().child(
                                                                text(move || i18n::tr(locale, "overview.cancel")).text_size(px(12.0)),
                                                            ),
                                                        ),
                                                )
                                                .child(
                                                    button()
                                                        .on_press(move || {
                                                            let ep = draft_endpoint
                                                                .get()
                                                                .trim()
                                                                .to_owned();
                                                            let mdl =
                                                                draft_model.get().trim().to_owned();
                                                            let key =
                                                                draft_key.get().trim().to_owned();
                                                            if let Err(err) =
                                                                llm::validate_endpoint(&ep)
                                                            {
                                                                draft_ok.set(false);
                                                                draft_notice
                                                                    .set(format!("{err:#}"));
                                                                return;
                                                            }
                                                            if !p.key_optional && key.is_empty() {
                                                                draft_ok.set(false);
                                                                draft_notice
                                                                    .set(i18n::t("settings.err_enter_api_key").into());
                                                                return;
                                                            }
                                                            if mdl.is_empty() {
                                                                draft_ok.set(false);
                                                                draft_notice
                                                                    .set(i18n::t("settings.err_enter_model").into());
                                                                return;
                                                            }
                                                            if let Err(err) =
                                                                llm::store_api_key(p.id, &key)
                                                            {
                                                                draft_ok.set(false);
                                                                draft_notice
                                                                    .set(format!("{err:#}"));
                                                                return;
                                                            }
                                                            let _ = Storage::set_item(
                                                                &llm::endpoint_storage_key(p.id),
                                                                &ep,
                                                            );
                                                            let _ = Storage::set_item(
                                                                &llm::model_storage_key(p.id),
                                                                &mdl,
                                                            );
                                                            let _ = Storage::set_item(
                                                                "llm.provider",
                                                                p.id,
                                                            );
                                                            active_id.set(p.id.into());
                                                            config_version
                                                                .set(config_version.get() + 1);
                                                            editing.set(None);
                                                        })
                                                        .child(
                                                            view()
                                                                .px_4()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(MINT))
                                                                .child(
                                                                    text(move || i18n::tr(locale, "settings.save_and_enable"))
                                                                        .text_size(px(12.0))
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(rgb(0xffffff)),
                                                                ),
                                                        ),
                                                ),
                                        ),
                                ),
                        ),
                )
            },
        ))
}

fn github_icon() -> impl IntoElement {
    let drawing = Painter::new()
        .scale(0.75, 0.75)
        .fill_style(rgb(INK))
        .fill_svg(
            "M12 2C6.477 2 2 6.484 2 12.017c0 4.425 2.865 8.18 6.839 9.504.5.092.682-.217.682-.483 0-.237-.008-.868-.013-1.703-2.782.605-3.369-1.343-3.369-1.343-.454-1.158-1.11-1.466-1.11-1.466-.908-.62.069-.608.069-.608 1.003.07 1.53 1.032 1.53 1.032.892 1.53 2.341 1.088 2.91.832.092-.647.35-1.088.636-1.338-2.22-.253-4.555-1.113-4.555-4.951 0-1.093.39-1.988 1.029-2.688-.103-.253-.446-1.272.098-2.65 0 0 .84-.27 2.75 1.026A9.564 9.564 0 0 1 12 6.844a9.59 9.59 0 0 1 2.504.337c1.909-1.296 2.747-1.027 2.747-1.027.546 1.379.202 2.398.1 2.651.64.7 1.028 1.595 1.028 2.688 0 3.848-2.339 4.695-4.566 4.943.359.309.678.92.678 1.855 0 1.338-.012 2.419-.012 2.747 0 .268.18.58.688.482A10.02 10.02 0 0 0 22 12.017C22 6.484 17.522 2 12 2Z",
        );
    canvas(drawing).w(px(18.0)).h(px(18.0)).flex_none()
}

fn twitter_bird_icon() -> impl IntoElement {
    let drawing = Painter::new()
        .scale(0.75, 0.75)
        .fill_style(rgb(0x1da1f2))
        .fill_svg(
            "M22.46 6c-.77.35-1.6.58-2.46.69.88-.53 1.56-1.37 1.88-2.38-.83.5-1.75.85-2.72 1.05C18.37 4.5 17.26 4 16 4c-2.35 0-4.27 1.92-4.27 4.29 0 .34.04.67.11.98C8.28 9.09 5.11 7.38 3 4.79c-.37.63-.58 1.37-.58 2.15 0 1.49.75 2.81 1.91 3.56-.71 0-1.37-.2-1.95-.5v.03c0 2.08 1.48 3.82 3.44 4.21a4.22 4.22 0 0 1-1.93.07 4.28 4.28 0 0 0 4 2.98 8.521 8.521 0 0 1-5.33 1.84c-.34 0-.68-.02-1.02-.06C3.44 20.29 5.7 21 8.12 21 16 21 20.33 14.46 20.33 8.79c0-.19 0-.37-.01-.56.84-.6 1.56-1.36 2.14-2.23Z",
        );
    canvas(drawing).w(px(18.0)).h(px(18.0)).flex_none()
}

pub(crate) fn update_icon() -> impl IntoElement {
    let drawing = Painter::new()
        .stroke_style(rgb(MUTED))
        .line_width(1.4)
        .begin_path()
        .arc(7.0, 7.0, px(4.6), 0.3, 5.2)
        .move_to(8.8, 1.8)
        .line_to(11.2, 2.8)
        .line_to(9.8, 5.2);
    canvas(drawing.stroke()).w(px(14.0)).h(px(14.0)).flex_none()
}

pub(crate) fn nav_icon(index: usize, selected: bool) -> impl IntoElement {
    let color = rgb(if selected { MINT } else { INK });
    let drawing = Painter::new()
        .stroke_style(color)
        .line_width(1.5)
        .begin_path();
    let drawing = match index {
        0 => drawing
            .move_to(2.0, 9.0)
            .line_to(10.0, 2.0)
            .line_to(18.0, 9.0)
            .move_to(4.0, 8.0)
            .line_to(4.0, 17.0)
            .line_to(8.0, 17.0)
            .line_to(8.0, 12.0)
            .line_to(12.0, 12.0)
            .line_to(12.0, 17.0)
            .line_to(16.0, 17.0)
            .line_to(16.0, 8.0),
        1 => drawing
            .move_to(6.0, 6.0)
            .line_to(14.0, 6.0)
            .quadratic_curve_to(point(px(17.0), px(6.0)), point(px(18.5), px(13.0)))
            .quadratic_curve_to(point(px(19.0), px(17.0)), point(px(14.0), px(13.0)))
            .line_to(6.0, 13.0)
            .quadratic_curve_to(point(px(1.0), px(17.0)), point(px(1.5), px(13.0)))
            .quadratic_curve_to(point(px(3.0), px(6.0)), point(px(6.0), px(6.0)))
            .move_to(4.5, 9.5)
            .line_to(8.5, 9.5)
            .move_to(6.5, 7.5)
            .line_to(6.5, 11.5)
            .move_to(13.5, 9.5)
            .line_to(15.0, 9.5),
        2 => drawing
            .arc(10.0, 10.0, px(3.0), 0.0, std::f32::consts::TAU)
            .move_to(8.0, 2.0)
            .line_to(12.0, 2.0)
            .line_to(13.0, 5.0)
            .line_to(16.0, 5.0)
            .line_to(18.0, 9.0)
            .line_to(16.0, 11.0)
            .line_to(16.0, 15.0)
            .line_to(12.0, 17.0)
            .line_to(9.0, 15.0)
            .line_to(6.0, 17.0)
            .line_to(3.0, 14.0)
            .line_to(4.0, 11.0)
            .line_to(2.0, 9.0)
            .line_to(4.0, 5.0)
            .line_to(7.0, 5.0)
            .line_to(8.0, 2.0),
        _ => drawing
            .arc(10.0, 10.0, px(8.0), 0.0, std::f32::consts::TAU)
            .move_to(10.0, 9.0)
            .line_to(10.0, 14.0)
            .move_to(10.0, 6.0)
            .line_to(10.0, 7.0),
    };
    canvas(drawing.stroke()).w(px(20.0)).h(px(20.0)).flex_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_label_mode_follows_adapter_driver_and_top_webp_is_valid() {
        assert_eq!(
            GuideLabelMode::from_adapter_mode(wave_adapter::AdapterMode::GamepadDs4),
            GuideLabelMode::Ds4
        );
        assert_eq!(
            GuideLabelMode::from_adapter_mode(wave_adapter::AdapterMode::GamepadXInput),
            GuideLabelMode::Xbox
        );
        assert_eq!(
            GuideLabelMode::from_adapter_mode(wave_adapter::AdapterMode::Remote),
            GuideLabelMode::Stadia
        );
        assert_eq!(
            GuideLabelMode::from_adapter_mode(wave_adapter::AdapterMode::Disconnected),
            GuideLabelMode::Stadia
        );

        let webp = include_bytes!("../assets/controller-top.webp");
        assert!(webp.len() > 1024);
        assert_eq!(&webp[0..4], b"RIFF");
        assert_eq!(&webp[8..12], b"WEBP");
    }
}
