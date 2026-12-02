use crate::{
    asr,
    dictation::Dictation,
    network::{Command, ViewState},
};
use base64::Engine;
use nsh_base::{button, dialog, tooltip};
use nsh_core::element::{ImageSrc, Painter, canvas, image, input};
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

fn controller(width: f32) -> impl IntoElement {
    controller_image().w(px(width)).h(px(width / 2.0))
}

fn adapter_photo(width: f32) -> impl IntoElement {
    adapter_image().w(px(width)).h(px(width * 396.0 / 760.0))
}

fn macbook_photo(width: f32) -> impl IntoElement {
    macbook_image().w(px(width)).h(px(width * 246.0 / 380.0))
}

fn info_hint(tip: &'static str) -> impl IntoElement {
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
                    .child(text(tip)),
            ),
        )
        .child(text("ⓘ").text_size(px(12.0)).text_color(rgb(MUTED)))
}

fn compact_row(label: &'static str, value: String) -> impl IntoElement {
    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_2()
                .py_1()
                .child(text(label).text_size(px(12.0)).text_color(rgb(MUTED)))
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

pub fn about(mark: ImageSrc, update_notice: Signal<String>) -> impl IntoElement {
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
    let open_licenses = |label: &'static str, path: PathBuf| {
        button()
            .on_press(move || {
                if std::process::Command::new("/usr/bin/open")
                    .arg(&path)
                    .status()
                    .is_ok_and(|status| status.success())
                {
                    notice_feedback.set(String::new());
                } else {
                    notice_feedback.set("无法打开许可文件。".into());
                }
            })
            .child(control().child(text(label).text_size(px(12.0))))
    };

    view()
        .gap_4()
        .text_color(rgb(INK))
        .text_size(px(12.5))
        .child(heading("关于", 19.0))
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
                    button()
                        .on_press(move || update_notice.set("尚未配置更新发布来源。".into()))
                        .child(control().child(text("检查更新").text_size(px(12.0)))),
                ),
        )
        .child(
            text(
                "配合 StadiaWave USB 适配器，让每一支 Stadia 手柄重新焕发生命——在即插即用的游戏手柄与桌面遥控之间自由切换，通过高度个性化的按键功能编排与无线语音输入，释放这支如今最好玩的开源手柄的无限潜能。",
            )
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
                .child(heading("特别感谢", 14.0))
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
                                    text("特别感谢 Stadiacast 项目在 Stadia 手柄 Wi-Fi 协议逆向、配网与音频链路上的技术指引，为 StadiaWave 适配器提供了关键参考。")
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
                                    text("项目主页 ↗")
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
                                    text("感谢开源语音输入项目 VoxtMini 在 macOS 外部触发协作与多服务商 ASR 协议上的设计参考。")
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
                                    text("项目主页 ↗")
                                        .text_size(px(12.0))
                                        .text_color(rgb(MINT)),
                                ),
                        ),
                ),
        )
        .child(
            view()
                .gap_2()
                .child(heading("开源许可", 14.0))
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
                                            text("源代码 ↗")
                                                .text_size(px(12.0))
                                                .text_color(rgb(MINT)),
                                        ),
                                )
                                .child(if cfg!(target_os = "macos") && project_license.is_file() {
                                    open_licenses("查看许可", project_license).into_element()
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
                                            text("查看许可 ↗")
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
                                .child(heading("第三方组件", 13.0))
                                .child(
                                    text("依赖清单、许可正文和版权声明")
                                        .text_size(px(12.0))
                                        .text_color(rgb(MUTED)),
                                ),
                        )
                        .child(if let Some(directory) = licenses {
                            open_licenses("打开许可文件夹", directory).into_element()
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
                                    text("查看依赖 ↗")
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
                    text(
                        "商标声明：Google、Stadia 及相关标识均为 Google LLC 的注册商标。Stadia Wave 为独立的开源社区项目，与 Google LLC 无任何关联，亦未获得其官方认可或赞助。",
                    )
                    .text_size(px(11.0))
                    .text_color(rgb(MUTED)),
                ),
        )
}

fn usb_c_plug(pointing_right: bool, active: bool) -> impl IntoElement {
    let body = rgb(if active { 0x2c4b43 } else { 0x8f9e99 });
    let metal = rgb(if active { 0x8ba39c } else { 0xbcc7c3 });
    let stroke = rgb(if active { 0x5aa795 } else { RULE });
    let mut p = Painter::new();
    if pointing_right {
        // Strain relief -> plug body -> silver Type-C tongue pointing right
        p = p
            .fill_style(stroke)
            .begin_path()
            .rect(bounds(point(px(0.0), px(7.0)), size(px(4.0), px(4.0))))
            .fill()
            .fill_style(body)
            .begin_path()
            .rect(bounds(point(px(4.0), px(4.0)), size(px(11.0), px(10.0))))
            .fill()
            .fill_style(metal)
            .begin_path()
            .rect(bounds(point(px(15.0), px(6.0)), size(px(7.0), px(6.0))))
            .fill();
    } else {
        // Silver Type-C tongue pointing left -> plug body -> strain relief
        p = p
            .fill_style(metal)
            .begin_path()
            .rect(bounds(point(px(0.0), px(6.0)), size(px(7.0), px(6.0))))
            .fill()
            .fill_style(body)
            .begin_path()
            .rect(bounds(point(px(7.0), px(4.0)), size(px(11.0), px(10.0))))
            .fill()
            .fill_style(stroke)
            .begin_path()
            .rect(bounds(point(px(18.0), px(7.0)), size(px(4.0), px(4.0))))
            .fill();
    }
    canvas(p).w(px(22.0)).h(px(18.0)).flex_none()
}

fn usb_c_cable(
    label: impl Fn() -> String + 'static,
    active: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_1()
        .flex_row()
        .items_center()
        .child(dynamic(move || usb_c_plug(false, active())))
        .child(
            view()
                .flex_1()
                .h(px(2.0))
                .bg(move || rgb(if active() { 0x5aa795 } else { RULE })),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .rounded_full()
                .border_1()
                .border_color(move || rgb(if active() { 0xb8ddd4 } else { RULE }))
                .bg(move || rgb(if active() { 0xedf7f4 } else { 0xf2f5f4 }))
                .child(
                    view()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(move || rgb(if active() { MINT } else { 0x94a49e })),
                )
                .child(
                    text(label)
                        .text_size(px(11.0))
                        .text_color(move || rgb(if active() { MINT } else { MUTED })),
                ),
        )
        .child(
            view()
                .flex_1()
                .h(px(2.0))
                .bg(move || rgb(if active() { 0x5aa795 } else { RULE })),
        )
        .child(dynamic(move || usb_c_plug(true, active())))
}

fn connection(
    label: impl Fn() -> String + 'static,
    active: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            view()
                .flex_1()
                .h(px(1.0))
                .bg(move || rgb(if active() { 0x6cb5a3 } else { RULE })),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .rounded_full()
                .border_1()
                .border_color(move || rgb(if active() { 0xb8ddd4 } else { RULE }))
                .bg(move || rgb(if active() { 0xedf7f4 } else { 0xf2f5f4 }))
                .child(
                    view()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(move || rgb(if active() { MINT } else { 0x94a49e })),
                )
                .child(
                    text(label)
                        .text_size(px(11.0))
                        .text_color(move || rgb(if active() { MINT } else { MUTED })),
                ),
        )
        .child(
            view()
                .flex_1()
                .h(px(1.0))
                .bg(move || rgb(if active() { 0x6cb5a3 } else { RULE })),
        )
}

pub fn overview(
    model: Signal<ViewState>,
    provider: Signal<String>,
    endpoint: Signal<String>,
    page: Signal<usize>,
    commands: tokio::sync::mpsc::UnboundedSender<Command>,
    fw_update: Signal<crate::adapter_updater::AdapterUpdateState>,
    fw_update_shared: std::sync::Arc<std::sync::Mutex<crate::adapter_updater::AdapterUpdateState>>,
) -> impl IntoElement {
    let stats = signal(crate::statistics::read());
    let default_output = signal(wave_adapter::audio::default_output_device_name());
    let ble_wizard = signal(false);
    let ble_countdown = signal(Option::<u8>::None);
    let flash_wizard = signal(false);
    let adapter_update_open = signal(false);
    set_interval(std::time::Duration::from_secs(1), move || {
        if let Some(secs) = ble_countdown.get() {
            if !ble_wizard.get() {
                ble_countdown.set(None);
            } else if secs > 0 {
                ble_countdown.set(Some(secs - 1));
            }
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
    let cmd_to_gamepad = commands.clone();
    let cmd_to_remote = commands.clone();
    let cmd_fw_flash = commands.clone();
    let cmd_ble = commands;
    view()
        .flex_1()
        .p_5()
        .gap_4()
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
                        .child(heading("概览", 19.0))
                        .child(info_hint(
                            "StadiaWave 通过专用 USB 适配器无线连接 Stadia 手柄：默认免驱手柄模式即插即玩；切入遥控模式后激活按键编排与语音输入。",
                        )),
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
                                    "正在切换模式…"
                                } else if s.adapter_mode.is_remote() && controller_ready() {
                                    "遥控模式已就绪"
                                } else if s.adapter_mode.is_remote() {
                                    "遥控模式 · 等待手柄"
                                } else {
                                    s.adapter_mode.label()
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
            // Hardware topology studio strip: Left MacBook Pro --(Type-C Cable)-- Center Slim Adapter --(Wi-Fi)-- Right Controller
            view()
                .flex_row()
                .items_center()
                .px_2()
                .py_1()
                .gap_2()
                .child(macbook_photo(106.0))
                .child(usb_c_cable(
                    move || {
                        if model.get().adapter_mode.is_connected() {
                            "USB 已连接".into()
                        } else {
                            "未插入".into()
                        }
                    },
                    adapter_present,
                ))
                .child(adapter_photo(156.0))
                .child(
                    view()
                        .flex_1()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .child(view().h(px(16.0)))
                        .child(connection(
                            move || {
                                let s = model.get();
                                if let Some(c) = s.hardware.controllers.iter().find(|c| c.ready) {
                                    if let Some(pct) = c.battery_percent {
                                        format!("Wi-Fi · {pct}%")
                                    } else {
                                        "Wi-Fi 已连接".into()
                                    }
                                } else if s.adapter_mode.is_connected() {
                                    "等待手柄".into()
                                } else {
                                    "未连接".into()
                                }
                            },
                            controller_ready,
                        ))
                        .child(
                            button()
                                .on_press(move || {
                                    ble_countdown.set(None);
                                    ble_wizard.set(true);
                                })
                                .child(
                                    text("新手柄？开始配网")
                                        .text_size(px(11.0))
                                        .text_color(rgb(MINT)),
                                ),
                        ),
                )
                .child(controller(110.0)),
        )
        .child(
            // 3-Column info row: Left Companion | Center HERO Adapter Card | Right Stadia Controller
            view()
                .flex_row()
                .items_start()
                .gap_4()
                .child(
                    // Left column: Companion essentials (clean, no redundant title)
                    view()
                        .flex_1()
                        .gap_1()
                        .pt_3()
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
                                            text("语音识别")
                                                .text_size(px(12.0))
                                                .text_color(rgb(MUTED)),
                                        )
                                        .child(
                                            button()
                                                .on_press(move || page.set(2))
                                                .child(
                                                    text(move || {
                                                        let p = asr::provider_by_id(&provider.get());
                                                        if p.id == asr::VOXTMINI_ID {
                                                            "VoxtMini ↗".to_string()
                                                        } else if !endpoint.get().trim().is_empty() {
                                                            format!("{} ↗", p.label)
                                                        } else {
                                                            "去配置 ↗".to_string()
                                                        }
                                                    })
                                                    .text_size(px(12.0))
                                                    .text_color(rgb(MINT)),
                                                ),
                                        ),
                                )
                                .child(rule()),
                        ),
                )
                .child(
                    // Center column: HERO elevated white card for StadiaWave Adapter & Mode Switch
                    view()
                        .w(px(292.0))
                        .flex_none()
                        .p_3()
                        .gap_2()
                        .rounded_lg()
                        .bg(rgb(0xffffff))
                        .border_1()
                        .border_color(rgb(0xb8ddd4))
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .child(heading("StadiaWave 适配器", 13.5))
                                .child(info_hint(
                                    "遥控模式仅临时生效（不写入设备 NVS），退出 Companion 后自动切回手柄模式；手柄上长按 L1+R1+Options+Menu 3秒可切换 DS4 / Xbox 360。",
                                )),
                        )
                        .child(dynamic({
                            let fw_shared_btn = fw_update_shared.clone();
                            move || {
                                let m = model.get();
                                let st = fw_update.get();
                                let cur_label = m
                                    .firmware_version
                                    .as_deref()
                                    .map(|v| format!("v{v}"))
                                    .unwrap_or_else(|| "—".into());
                                let has_update =
                                    st.is_update_available(m.firmware_version.as_deref());
                                let latest_ver = st
                                    .latest
                                    .as_ref()
                                    .map(|r| format!("v{}", r.version))
                                    .unwrap_or_default();
                                let shared_click = fw_shared_btn.clone();

                                view()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        text(format!("固件 {cur_label}"))
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED)),
                                    )
                                    .child(
                                        button()
                                            .on_press(move || {
                                                if fw_update.get().latest.is_none() {
                                                    crate::adapter_updater::trigger_check_now(
                                                        shared_click.clone(),
                                                    );
                                                }
                                                adapter_update_open.set(true);
                                            })
                                            .child(
                                                text(if has_update {
                                                    format!("发现新固件 {latest_ver} · 查看日志")
                                                } else if st.checking {
                                                    "正在检查更新…".into()
                                                } else if st.latest.is_some() {
                                                    "已是最新 · 查看日志".into()
                                                } else {
                                                    "检查固件更新".into()
                                                })
                                                .text_size(px(11.5))
                                                .font_weight(if has_update {
                                                    FontWeight::MEDIUM
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(rgb(if has_update {
                                                    0xc2410c
                                                } else {
                                                    MINT
                                                })),
                                            ),
                                    )
                            }
                        }))
                        .child(
                            // Segmented Mode Switch Pill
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
                                                    text("手柄模式")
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
                                                    text("✦ 遥控模式")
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
                                    .gap_1()
                                    .child(dynamic(move || {
                                        let kind = match model.get().adapter_mode {
                                            wave_adapter::AdapterMode::GamepadDs4 => {
                                                "DualShock 4 Controller"
                                            }
                                            wave_adapter::AdapterMode::GamepadXInput => {
                                                "Xbox 360 Controller"
                                            }
                                            _ => "—",
                                        };
                                        compact_row("模拟设备", kind.into())
                                    }))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .pt_1()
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
                                                        text("在浏览器测试按键 ↗")
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(MINT)),
                                                    ),
                                            )
                                            .child(info_hint(
                                                "请在「手柄模式」下前往 Hardware Tester 测试全部按键与摇杆。",
                                            )),
                                    )
                            },
                        ))
                        .child(when(is_remote, move || {
                            view()
                                .gap_1()
                                .child(compact_row("麦克风", "StadiaWave Mic".into()))
                                .child(compact_row("耳机", "StadiaWave Headphone".into()))
                                .child(compact_row("键盘", "StadiaWave Remote".into()))
                                .child(
                                    view().pt_1().child(
                                        button()
                                            .on_press(move || page.set(1))
                                            .child(
                                                text("查看遥控按键说明 ↗")
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(MINT)),
                                            ),
                                    ),
                                )
                        })),
                )
                .child(
                    // Right column: Stadia Controller
                    view()
                        .flex_1()
                        .gap_1()
                        .pt_2()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .pb_1()
                                .child(heading("Stadia 手柄", 13.5))
                                .child(info_hint(
                                    "手柄需刷入 282115 稳定版 Wi-Fi 固件；手柄模式与遥控模式均支持实时电量、耳机与麦克风状态上报。",
                                )),
                        )
                        .child(dynamic(move || {
                            let state = model.get();
                            let ctrl = state.hardware.controllers.into_iter().find(|c| c.ready);
                            let Some(device) = ctrl else {
                                return view().gap_2().child(
                                    text(if state.adapter_mode.is_connected() {
                                        "等待手柄无线连接…"
                                    } else {
                                        "请先插入 USB 适配器"
                                    })
                                    .text_size(px(12.0))
                                    .text_color(rgb(MUTED)),
                                );
                            };
                            let batt = match device.battery_percent {
                                Some(v) if state.charging => format!("{v}%（充电中）"),
                                Some(v) => format!("{v}%"),
                                None => "—".into(),
                            };
                            let out_name = default_output.get();
                            let out_is_stadia = out_name
                                .as_deref()
                                .is_some_and(|n| n.to_ascii_lowercase().contains("stadiawave"));
                            let out_label = out_name.unwrap_or_else(|| "未检测到默认输出".into());
                            view()
                                .child(compact_row("电量", batt))
                                .child(compact_row(
                                    "3.5mm 耳机",
                                    if state.headset { "已插入" } else { "未插入" }.into(),
                                ))
                                .child(when(
                                    move || state.headset,
                                    move || {
                                        let label = out_label.clone();
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_1()
                                            .py_1()
                                            .child(
                                                text("默认输出")
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(MUTED)),
                                            )
                                            .child(
                                                text(if out_is_stadia {
                                                    format!("✓ {label}")
                                                } else {
                                                    label
                                                })
                                                .text_size(px(11.0))
                                                .text_color(rgb(if out_is_stadia {
                                                    MINT
                                                } else {
                                                    MUTED
                                                })),
                                            )
                                    },
                                ))
                                .child(compact_row(
                                    "麦克风",
                                    if state.mic_on { "收音中" } else { "待机" }.into(),
                                ))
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
                                view().pt_2().child(
                                    button()
                                        .on_press(move || {
                                            let _ = cmd.send(Command::Rumble {
                                                left: 180,
                                                right: 180,
                                                duration_ms: 280,
                                            });
                                        })
                                        .child(
                                            control()
                                                .w_full()
                                                .items_center()
                                                .child(text("测试震动").text_size(px(11.5))),
                                        ),
                                )
                            },
                        ))
                        .child(
                            view().pt_1().child(
                                button()
                                    .on_press(move || flash_wizard.set(true))
                                    .child(
                                        text("刷写官方 Wi-Fi / 蓝牙固件")
                                            .text_size(px(11.5))
                                            .text_color(rgb(MINT)),
                                    ),
                            ),
                        ),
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
                            text("语音使用统计")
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
                            text(move || format!("已接收录音 {}", stats.get().received))
                                .text_size(px(11.5))
                                .text_color(rgb(INK)),
                        )
                        .child(
                            text(move || format!("转写成功 {}", stats.get().success))
                                .text_size(px(11.5))
                                .text_color(rgb(MINT)),
                        )
                        .child(
                            text(move || format!("失败 {}", stats.get().failure))
                                .text_size(px(11.5))
                                .text_color(rgb(MUTED)),
                        )
                        .child(
                            text(move || {
                                let sec = stats.get().seconds.round() as u64;
                                format!("累计时长 {} 分 {} 秒", sec / 60, sec % 60)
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
                            "准备就绪".into()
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
                    text("按住 Assistant 说话 · A 粘贴 / B 丢弃")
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
                                .w(px(440.0))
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
                                        .child(heading("连接新 Stadia 手柄 · BLE 配网向导", 15.0))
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
                                .child(
                                    view()
                                        .gap_2()
                                        .child(
                                            text("1. 确认手柄电量在 20% 以上，并拔掉所有 USB 连线。")
                                                .text_size(px(12.5))
                                                .text_color(rgb(INK)),
                                        )
                                        .child(
                                            text("2. 若手柄处于开机状态，先长按 Stadia 按钮关机。")
                                                .text_size(px(12.5))
                                                .text_color(rgb(INK)),
                                        )
                                        .child(
                                            text("3. 关机状态下同时长按 Y + Stadia，直到指示灯变为橙色闪动。")
                                                .text_size(px(12.5))
                                                .text_color(rgb(INK)),
                                        )
                                        .child(
                                            text("4. 看到橙色灯闪动后，点击下方「配网」按钮触发适配器 BLE 配网。")
                                                .text_size(px(12.5))
                                                .text_color(rgb(MINT)),
                                        )
                                        .child(
                                            view()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            text("5. 耐心等待手柄白灯稍暗常亮点击「")
                                                                .text_size(px(12.5))
                                                                .text_color(rgb(INK)),
                                                        )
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
                                                                    text("这里")
                                                                        .text_size(px(12.5))
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(rgb(MINT)),
                                                                ),
                                                        )
                                                        .child(
                                                            text("」测试按键。")
                                                                .text_size(px(12.5))
                                                                .text_color(rgb(INK)),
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
                                                                        Some(s) if s > 0 => format!(
                                                                            "已触发配网，请耐心等待手柄连接… 倒计时 {s} 秒"
                                                                        ),
                                                                        _ => "倒计时结束：若白灯已稍暗常亮，可点击上方「这里」测试按键；未连上可点击下方重新配网。".into(),
                                                                    }
                                                                })
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(MINT)),
                                                            )
                                                    },
                                                )),
                                        ),
                                )
                                .child(when(
                                    move || !adapter_present(),
                                    move || {
                                        view()
                                            .p_2()
                                            .rounded_md()
                                            .bg(rgb(0xf4f8f7))
                                            .child(
                                                text("未检测到 StadiaWave USB 适配器，请先插入电脑 USB 口。")
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(MUTED)),
                                            )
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
                                                    control().child(
                                                        text(move || {
                                                            if ble_countdown.get().is_some() {
                                                                "关闭"
                                                            } else {
                                                                "取消"
                                                            }
                                                        })
                                                        .text_size(px(12.0)),
                                                    ),
                                                ),
                                        )
                                        .child(
                                            button()
                                                .disabled(move || {
                                                    !adapter_present()
                                                        || ble_countdown
                                                            .get()
                                                            .is_some_and(|s| s > 0)
                                                })
                                                .on_press(move || {
                                                    let _ = cmd_ble.send(Command::TriggerBleProv);
                                                    ble_countdown.set(Some(40));
                                                })
                                                .child(
                                                    view()
                                                        .px_4()
                                                        .py_1()
                                                        .rounded_md()
                                                        .bg(move || {
                                                            let active = adapter_present()
                                                                && !ble_countdown
                                                                    .get()
                                                                    .is_some_and(|s| s > 0);
                                                            rgb(if active {
                                                                MINT
                                                            } else {
                                                                0xc5d3ce
                                                            })
                                                        })
                                                        .child(
                                                            text(move || {
                                                                match ble_countdown.get() {
                                                                    Some(s) if s > 0 => {
                                                                        format!("配网中 ({s}s)")
                                                                    }
                                                                    Some(0) => "重新配网".into(),
                                                                    _ => "配网".into(),
                                                                }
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
        .child(crate::flasher_modal::wizard(flash_wizard, ble_wizard))
        .child(crate::adapter_update_modal::modal(
            adapter_update_open,
            fw_update,
            fw_update_shared,
            model,
            cmd_fw_flash,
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
                            text("设置")
                                .text_size(px(19.0))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(info_hint(
                            "选择语音识别引擎；遥控模式下按住手柄 Assistant 键说话，松手后在悬浮窗按 A 粘贴 / B 丢弃。",
                        )),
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
                                format!("当前：{}", asr::provider_by_id(&provider.get()).label)
                            })
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(INK)),
                        ),
                ),
        )
        .child(rule())
        .child(voxtmini_section(
            provider,
            endpoint,
            asr_model,
            api_key,
            app_id,
            voxt_dict,
        ))
        .child(
            // Remote Services section (2-column card grid, VoxtMini style)
            view()
                .gap_3()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(heading("远程服务", 14.0))
                        .child(info_hint(
                            "支持「流式」实时边说边出字与「上传」转写；配置 API Key 即可使用，密钥加密保存在系统钥匙串中。",
                        )),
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
                                    text("高级")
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
                                                text("最近一次录音诊断")
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rgb(INK)),
                                            )
                                            .child(
                                                text(move || {
                                                    if let Some(audio) = model.get().audio {
                                                        format!(
                                                            "{:.2} 秒 · 16kHz WAV",
                                                            audio.seconds
                                                        )
                                                    } else {
                                                        "暂无本地录音（使用远程服务录音后生成）"
                                                            .into()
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
                                                        test_result.set("正在测试转写…".into());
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
                                                                    Ok(val) => format!(
                                                                        "转写成功（{:.2} 秒）：{val}",
                                                                        started
                                                                            .elapsed()
                                                                            .as_secs_f64()
                                                                    ),
                                                                    Err(err) => format!("{err:#}"),
                                                                },
                                                            );
                                                        });
                                                    })
                                                    .child(
                                                        control().child(
                                                            text("测试转写").text_size(px(12.0)),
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
                                                            text("播放录音").text_size(px(12.0)),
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
                                                            text("打开位置").text_size(px(12.0)),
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
                                            text(format!("配置 {}", p.label))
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
                                    text(p.summary)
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
                                                    text(if key_optional {
                                                        "API Key（可选）"
                                                    } else {
                                                        "API Key"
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
                                                                text("获取密钥 ↗")
                                                                    .text_size(px(11.5))
                                                                    .text_color(rgb(MINT)),
                                                            )
                                                    },
                                                )),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_key.get())
                                                .placeholder(if key_optional {
                                                    "留空表示免鉴权，或填入 sk-…"
                                                } else if has_app_id {
                                                    "新版控制台填 API Key；旧版填 Access Token"
                                                } else {
                                                    "sk-…"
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
                                                text("App ID（可选）")
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::MEDIUM),
                                            )
                                            .child(
                                                input()
                                                    .value(move || draft_app_id.get())
                                                    .placeholder("使用旧版控制台 Access Token 时填写，新版 API Key 留空")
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
                                            text("模型")
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_model.get())
                                                .placeholder(if p.default_model.is_empty() {
                                                    "填写服务端支持的模型名（如 whisper-1）"
                                                } else {
                                                    p.default_model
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
                                            text("接口地址 (Endpoint)")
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
                                                        .set("正在验证接口与密钥连通性…".into());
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
                                                            "检查中…"
                                                        } else {
                                                            "检查连通"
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
                                                                text("取消").text_size(px(12.0)),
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
                                                                    .set("请先填写 API Key".into());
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
                                                                    text("保存并启用")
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
                                    text(p.label)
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
                        .bg(rgb(if is_stream { 0xdcf1eb } else { 0xedf4f2 }))
                        .child(
                            text(p.mode_tag)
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
                                "点击 ••• 配置".into()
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

#[cfg(target_os = "macos")]
fn voxtmini_section(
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
                .child(heading("本地协同（macOS 推荐）", 14.0))
                .child(info_hint(
                    "VoxtMini 专注语音识别本身，内置本地/云端模型管理、热词词典与大模型文本纠错；按住 Assistant 键实时采麦，松手后在 StadiaWave 悬浮窗按 A 粘贴 / B 丢弃。",
                )),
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
                                    view()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(0xd7efe8))
                                        .child(
                                            text("推荐")
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(MINT)),
                                        ),
                                )
                                .child(
                                    view()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(rgb(0xedf4f2))
                                        .child(
                                            text("托管采麦")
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
                                        .child(control().child(
                                            text(move || {
                                                if checking.get() {
                                                    "检测中…"
                                                } else {
                                                    "重新检测"
                                                }
                                            })
                                            .text_size(px(11.5)),
                                        )),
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
                                                            "✓ 当前使用"
                                                        } else {
                                                            "设为当前"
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
                    text(move || status.get().summary())
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            rgb(if status.get().is_ready() { MINT } else { INK })
                        }),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            text(
                                "请在 VoxtMini「设置 → 开发与集成」开启「允许外部应用触发」。",
                            )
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
                                    text("下载 VoxtMini ↗")
                                        .text_size(px(11.5))
                                        .text_color(rgb(MINT)),
                                ),
                        ),
                ),
        )
}

#[cfg(not(target_os = "macos"))]
fn voxtmini_section(
    _provider: Signal<String>,
    _endpoint: Signal<String>,
    _asr_model: Signal<String>,
    _api_key: Signal<String>,
    _app_id: Signal<String>,
    _dictation: Dictation,
) -> impl IntoElement {
    view()
}

pub(crate) fn llm_settings() -> impl IntoElement {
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
                        .child(heading("AI 编排模型", 14.5))
                        .child(info_hint(
                            "用于「编排」页自然语言对话生成与热挂载手柄插件；密钥加密保存在系统钥匙串。",
                        )),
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
                                    format!("文本型：{}", p.label)
                                } else {
                                    "文本型：未配置".into()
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
                                                            text(p.label)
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
                                                    text("文本型")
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
                                                    "点击 ••• 配置".into()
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
                                            text("视觉型 · Computer-Use")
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
                                            text("即将支持")
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x7c8c88)),
                                        ),
                                ),
                        )
                        .child(
                            text("识别屏幕元素并执行跨应用视觉操控（预留架构槽位）。")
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
                                            text("判定型 · System-1 (Jev)")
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
                                            text("即将支持")
                                                .text_size(px(10.0))
                                                .text_color(rgb(0x7c8c88)),
                                        ),
                                ),
                        )
                        .child(
                            text("低延迟快思考状态判定与多步决策（预留架构槽位）。")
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
                                            text(format!("配置 {}", p.label))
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
                                    text(p.summary)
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
                                                    text(if key_optional {
                                                        "API Key（可选）"
                                                    } else {
                                                        "API Key"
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
                                                                text("获取密钥 ↗")
                                                                    .text_size(px(11.5))
                                                                    .text_color(rgb(MINT)),
                                                            )
                                                    },
                                                )),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_key.get())
                                                .placeholder(if key_optional {
                                                    "留空表示免鉴权（如本机 Ollama），或填入 sk-…"
                                                } else {
                                                    "sk-…"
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
                                            text("模型")
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(
                                            input()
                                                .value(move || draft_model.get())
                                                .placeholder(if p.default_model.is_empty() {
                                                    "填写模型名（如 deepseek-chat / qwen2.5-coder）"
                                                } else {
                                                    p.default_model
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
                                            text("接口地址 (Endpoint)")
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
                                                        .set("正在验证模型接口连通性…".into());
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
                                                            "检查中…"
                                                        } else {
                                                            "检查连通"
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
                                                                text("取消").text_size(px(12.0)),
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
                                                                    .set("请先填写 API Key".into());
                                                                return;
                                                            }
                                                            if mdl.is_empty() {
                                                                draft_ok.set(false);
                                                                draft_notice
                                                                    .set("请先填写模型名称".into());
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
                                                                    text("保存并启用")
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
