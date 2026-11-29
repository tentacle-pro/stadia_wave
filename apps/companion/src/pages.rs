use crate::{
    asr, desktop,
    dictation::Dictation,
    network::{Command, ViewState},
};
use base64::Engine;
use nsh_base::button;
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

fn controller(width: f32) -> impl IntoElement {
    controller_image().w(px(width)).h(px(width / 2.0))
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

fn vertical_rule() -> impl IntoElement {
    view().w(px(1.0)).flex_none().bg(rgb(RULE))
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

fn row(label: &'static str, value: String) -> impl IntoElement {
    view()
        .child(
            view()
                .flex_row()
                .gap_2()
                .py_2()
                .child(text(label).w(px(80.0)).flex_none().text_color(rgb(MUTED)))
                .child(text(value).flex_1()),
        )
        .child(rule())
}

fn link(label: &'static str, url: &'static str) -> impl IntoElement {
    button()
        .py_1()
        .on_press(move || {
            spawn(async move {
                let _ = open_url(url).await;
            });
        })
        .child(text(format!("{label} ↗")).text_color(rgb(MINT)))
}

// The modern extension host ignores `?privacy-…` as an anchor; the legacy host
// forwards to the same pane and keeps the anchor, which the system resolves.
const ACCESSIBILITY_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";

fn shorten_path(path: &str) -> String {
    const LIMIT: usize = 38;
    if path.chars().count() <= LIMIT {
        return path.to_string();
    }
    let tail: String = path
        .chars()
        .skip(path.chars().count() - (LIMIT - 1))
        .collect();
    format!("…{tail}")
}

fn permission_row(
    label: &'static str,
    status: impl Fn() -> String + 'static,
    settings: &'static str,
    hint: &'static str,
) -> impl IntoElement {
    view()
        .gap_1()
        .py_1()
        .child(text(label).text_size(px(12.0)).text_color(rgb(MUTED)))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(text(status).flex_1().text_size(px(13.0)))
                .child(
                    button()
                        .on_press(move || {
                            spawn(async move {
                                let _ = open_url(settings).await;
                            });
                        })
                        .child(control().child(text("打开"))),
                ),
        )
        .child(when(
            move || !hint.is_empty(),
            move || text(hint).text_size(px(11.0)).text_color(rgb(MUTED)),
        ))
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
            .child(control().child(text(label)))
    };

    view()
        .gap_5()
        .text_color(rgb(INK))
        .child(heading("关于", 33.0))
        .child(
            view()
                .flex_row()
                .gap_4()
                .items_center()
                .p_5()
                .rounded_lg()
                .bg(rgb(0xe0f0ed))
                .child(
                    view()
                        .w(px(64.0))
                        .h(px(64.0))
                        .flex_none()
                        .rounded_lg()
                        .bg(rgb(SURFACE))
                        .items_center()
                        .justify_center()
                        .child(image(mark).w(px(38.0)).h(px(38.0))),
                )
                .child(
                    view()
                        .flex_1()
                        .gap_1()
                        .child(heading("Stadia Wave", 26.0))
                        .child(
                            text(concat!("Wave Companion · ", env!("CARGO_PKG_VERSION")))
                                .text_color(rgb(MUTED)),
                        ),
                )
                .child(
                    button()
                        .on_press(move || update_notice.set("尚未配置更新发布来源。".into()))
                        .child(control().child(text("检查更新"))),
                ),
        )
        .child(when(
            move || !update_notice.get().is_empty(),
            move || text(move || update_notice.get()).text_color(rgb(MUTED)),
        ))
        .child(
            view()
                .gap_2()
                .child(heading("开源许可", 20.0))
                .child(rule())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .py_2()
                        .child(
                            view()
                                .gap_1()
                                .child(heading("Stadia Wave", 16.0))
                                .child(text("Apache License 2.0").text_color(rgb(MUTED))),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(link(
                                    "源代码",
                                    "https://github.com/tentacle-pro/stadia_wave",
                                ))
                                .child(if cfg!(target_os = "macos") && project_license.is_file() {
                                    open_licenses("查看许可", project_license).into_element()
                                } else {
                                    link("查看许可", "https://www.apache.org/licenses/LICENSE-2.0")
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
                        .py_2()
                        .child(
                            view()
                                .gap_1()
                                .flex_1()
                                .child(heading("Stadiacast", 16.0))
                                .child(
                                    text("MIT License · 三份 Google 协议定义的例外见上游 NOTICE。")
                                        .text_color(rgb(MUTED)),
                                ),
                        )
                        .child(link(
                            "项目与许可",
                            "https://github.com/jkfran/stadiacast#legal",
                        )),
                )
                .child(rule())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .py_2()
                        .child(
                            view()
                                .gap_1()
                                .child(heading("第三方组件", 16.0))
                                .child(text("依赖清单、许可正文和版权声明").text_color(rgb(MUTED))),
                        )
                        .child(if let Some(directory) = licenses {
                            open_licenses("打开许可文件夹", directory).into_element()
                        } else {
                            link(
                                "查看依赖",
                                "https://github.com/tentacle-pro/stadia_wave/blob/main/Cargo.lock",
                            )
                            .into_element()
                        }),
                )
                .child(rule())
                .child(when(
                    move || !notice_feedback.get().is_empty(),
                    move || text(move || notice_feedback.get()).text_color(rgb(MUTED)),
                )),
        )
}

fn connection(
    label: impl Fn() -> &'static str + 'static,
    active: impl Fn() -> bool + Copy + 'static,
) -> impl IntoElement {
    view()
        .flex_1()
        .items_center()
        .gap_2()
        .child(
            view()
                .flex_row()
                .gap_2()
                .items_center()
                .child(
                    view()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded_full()
                        .bg(move || rgb(if active() { MINT } else { 0x82948d })),
                )
                .child(
                    text(label)
                        .text_size(px(12.0))
                        .text_color(move || rgb(if active() { MINT } else { MUTED })),
                ),
        )
        .child(
            view()
                .h(px(1.0))
                .w_full()
                .bg(move || rgb(if active() { 0x5aa795 } else { RULE })),
        )
}

pub fn overview(
    model: Signal<ViewState>,
    provider: Signal<String>,
    endpoint: Signal<String>,
    commands: tokio::sync::mpsc::UnboundedSender<Command>,
) -> impl IntoElement {
    let authorized = signal(desktop::authorized());
    let stats = signal(crate::statistics::read());
    let identity = desktop::identity();
    set_interval(std::time::Duration::from_millis(750), move || {
        let next = desktop::authorized();
        if next != authorized.get() {
            authorized.set(next);
        }
        let next = crate::statistics::read();
        if next != stats.get() {
            stats.set(next);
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
    let cmd_ble = commands;
    view()
        .gap_5()
        .text_color(rgb(INK))
        .text_size(px(14.0))
        .child(
            view().gap_1().child(heading("概览", 33.0)).child(
                text(move || model.get().status).text_color(rgb(MUTED)),
            ),
        )
        .child(
            view()
                .pt_5()
                .gap_4()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .child(controller(120.0))
                        .child(connection(
                            move || {
                                if controller_ready() {
                                    "Wi-Fi 已连接"
                                } else if is_remote() {
                                    "等待手柄"
                                } else {
                                    "手柄模式"
                                }
                            },
                            move || controller_ready() || model.get().adapter_mode.is_gamepad(),
                        ))
                        .child(node_icon(false))
                        .child(connection(
                            move || {
                                if is_remote() {
                                    "USB 遥控"
                                } else if adapter_present() {
                                    "USB 手柄"
                                } else {
                                    "未插入"
                                }
                            },
                            adapter_present,
                        ))
                        .child(node_icon(true)),
                )
                .child(
                    view()
                        .flex_row()
                        .gap_5()
                        .child(
                            view()
                                .flex_1()
                                .gap_2()
                                .child(heading("Stadia 手柄", 20.0))
                                .child(dynamic(move || {
                                    let state = model.get();
                                    if !state.adapter_mode.is_remote() {
                                        return vec![
                                            view().p_2().child(
                                                text(if state.adapter_mode.is_gamepad() {
                                                    "当前为免驱手柄模式，遥测信息在遥控模式下可用。"
                                                } else {
                                                    "请先插入 StadiaWave USB 适配器。"
                                                })
                                                .text_color(rgb(MUTED)),
                                            ),
                                        ];
                                    }
                                    let controllers = state.hardware.controllers;
                                    if controllers.is_empty() {
                                        return vec![
                                            view()
                                                .p_2()
                                                .child(text("等待手柄无线连接…").text_color(rgb(MUTED))),
                                        ];
                                    }
                                    controllers
                                        .into_iter()
                                        .map(|device| {
                                            let batt = match device.battery_percent {
                                                Some(v) if state.charging => format!("{v}%（充电中）"),
                                                Some(v) => format!("{v}%"),
                                                None => "未知".into(),
                                            };
                                            view()
                                                .child(row("名称", "Stadia Controller".into()))
                                                .child(row("电量", batt))
                                                .child(row(
                                                    "3.5mm 耳机",
                                                    if state.headset { "已插入" } else { "未插入" }
                                                        .into(),
                                                ))
                                                .child(row(
                                                    "麦克风",
                                                    if state.mic_on { "收音中" } else { "待机" }
                                                        .into(),
                                                ))
                                        })
                                        .collect::<Vec<_>>()
                                }))
                                .child(when(
                                    move || {
                                        model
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
                                                .child(control().child(text("测试震动"))),
                                        )
                                    },
                                ))
                                .child(link(
                                    "如何刷 282115 稳定版 Wi-Fi 固件",
                                    "https://github.com/luigimannoni/stadia-controller-flasher",
                                )),
                        )
                        .child(vertical_rule())
                        .child(
                            view()
                                .flex_1()
                                .gap_2()
                                .child(heading("StadiaWave USB 适配器", 20.0))
                                .child(dynamic(move || {
                                    let state = model.get();
                                    let audio_text = if state.adapter_mode.is_connected() {
                                        "StadiaWave Headphone + Mic".into()
                                    } else {
                                        "—".into()
                                    };
                                    let fallback_text = if state.adapter_mode.is_remote() {
                                        if state.fallback_xinput {
                                            "Xbox 360 (XInput)"
                                        } else {
                                            "DS4 HID"
                                        }
                                        .into()
                                    } else {
                                        "—".into()
                                    };
                                    view()
                                        .child(row("当前模式", state.adapter_mode.label().into()))
                                        .child(row("USB 音频", audio_text))
                                        .child(row("回退模式", fallback_text))
                                }))
                                .child(
                                    view()
                                        .pt_2()
                                        .gap_2()
                                        .child(
                                            text("工作模式切换")
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD),
                                        )
                                        .child(
                                            view()
                                                .flex_row()
                                                .gap_2()
                                                .flex_wrap()
                                                .child(
                                                    button()
                                                        .disabled(move || {
                                                            let s = model.get();
                                                            s.switching_mode
                                                                || !s.adapter_mode.is_remote()
                                                        })
                                                        .on_press(move || {
                                                            let _ = cmd_to_gamepad
                                                                .send(Command::SwitchToGamepad);
                                                        })
                                                        .child(
                                                            view()
                                                                .px_3()
                                                                .py_2()
                                                                .rounded_md()
                                                                .border_1()
                                                                .border_color(rgb(RULE))
                                                                .bg(move || {
                                                                    rgb(if model
                                                                        .get()
                                                                        .adapter_mode
                                                                        .is_gamepad()
                                                                    {
                                                                        0xc3e6df
                                                                    } else {
                                                                        0xf0f4f2
                                                                    })
                                                                })
                                                                .child(text("手柄模式")),
                                                        ),
                                                )
                                                .child(
                                                    button()
                                                        .disabled(move || {
                                                            let s = model.get();
                                                            s.switching_mode
                                                                || !s.adapter_mode.is_gamepad()
                                                        })
                                                        .on_press(move || {
                                                            let _ = cmd_to_remote
                                                                .send(Command::SwitchToRemote);
                                                        })
                                                        .child(
                                                            view()
                                                                .px_3()
                                                                .py_2()
                                                                .rounded_md()
                                                                .border_1()
                                                                .border_color(rgb(RULE))
                                                                .bg(move || {
                                                                    rgb(if model
                                                                        .get()
                                                                        .adapter_mode
                                                                        .is_remote()
                                                                    {
                                                                        0xc3e6df
                                                                    } else {
                                                                        0xf0f4f2
                                                                    })
                                                                })
                                                                .child(text("遥控模式")),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            text(
                                                "遥控模式仅临时生效（不写入设备 NVS），退出 Companion 后自动切回手柄模式。",
                                            )
                                            .text_size(px(12.0))
                                            .text_color(rgb(MUTED)),
                                        )
                                        .child(when(
                                            move || !model.get().command_result.is_empty(),
                                            move || {
                                                text(move || model.get().command_result)
                                                    .text_size(px(12.0))
                                                    .text_color(rgb(MINT))
                                            },
                                        ))
                                        .child(
                                            view()
                                                .pt_1()
                                                .gap_1()
                                                .child(
                                                    text("手柄按键与摇杆测试请在「手柄模式」下前往浏览器测试：")
                                                        .text_size(px(12.0))
                                                        .text_color(rgb(MUTED)),
                                                )
                                                .child(link(
                                                    "打开 Hardware Tester (Gamepad)",
                                                    "https://hardwaretester.com/gamepad",
                                                )),
                                        )
                                        .child(when(is_remote, move || {
                                            let cmd = cmd_ble.clone();
                                            view().pt_1().child(
                                                button()
                                                    .on_press(move || {
                                                        let _ = cmd.send(Command::TriggerBleProv);
                                                    })
                                                    .child(control().child(text("触发 BLE 配网"))),
                                            )
                                        })),
                                ),
                        )
                        .child(vertical_rule())
                        .child(
                            view()
                                .flex_1()
                                .gap_2()
                                .child(heading("Wave Companion", 20.0))
                                .child(dynamic(move || {
                                    let p = provider.get();
                                    let label = if p == asr::VOXTMINI_ID {
                                        "VoxtMini（外部触发）".into()
                                    } else {
                                        format!(
                                            "{} · {}",
                                            asr::provider_by_id(&p).label,
                                            endpoint.get()
                                        )
                                    };
                                    row("语音识别", label)
                                }))
                                .child(dynamic(move || {
                                    row(
                                        "状态",
                                        if model.get().recording.is_some() {
                                            "正在录音"
                                        } else {
                                            "等待语音输入"
                                        }
                                        .into(),
                                    )
                                }))
                                .child(row("运行身份", identity.name.clone()))
                                .child(row("位置", shorten_path(&identity.path)))
                                .child(row("启动方", identity.launcher.clone()))
                                .child(
                                    view()
                                        .pt_3()
                                        .gap_2()
                                        .child(heading("系统权限", 16.0))
                                        .child(permission_row(
                                            "设备控制和数据访问",
                                            move || {
                                                if authorized.get() {
                                                    "已授权".into()
                                                } else {
                                                    "未授权".into()
                                                }
                                            },
                                            ACCESSIBILITY_SETTINGS,
                                            "",
                                        ))
                                        .child(
                                            text("授权对象是上方「运行身份」，用于遥控模式下模拟键盘与鼠标输入。")
                                                .text_size(px(12.0))
                                                .text_color(rgb(MUTED)),
                                        ),
                                ),
                        ),
                ),
        )
        .child(rule())
        .child(
            view()
                .gap_4()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_4()
                        .child(heading("使用统计", 22.0))
                        .child(text("累计 · 本机").text_color(rgb(MUTED))),
                )
                .child(
                    view()
                        .flex_row()
                        .gap_4()
                        .child(metric("已接收录音", move || {
                            stats.get().received.to_string()
                        }))
                        .child(vertical_rule())
                        .child(metric("转写成功", move || {
                            stats.get().success.to_string()
                        }))
                        .child(vertical_rule())
                        .child(metric("转写失败", move || {
                            stats.get().failure.to_string()
                        }))
                        .child(vertical_rule())
                        .child(metric("录音时长", move || {
                            let seconds = stats.get().seconds.round() as u64;
                            format!("{} 分 {} 秒", seconds / 60, seconds % 60)
                        })),
                ),
        )
        .child(rule())
        .child(
            text("切入遥控模式后，按住 Assistant 说话，松开后检查浮窗：A 粘贴，B 丢弃重说。")
                .text_color(rgb(MUTED)),
        )
}

fn metric(label: &'static str, value: impl Fn() -> String + 'static) -> impl IntoElement {
    view()
        .flex_1()
        .gap_1()
        .child(
            text(value)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(24.0)),
        )
        .child(text(label).text_color(rgb(MUTED)))
}

pub(crate) fn asr_settings(
    provider: Signal<String>,
    endpoint: Signal<String>,
    api_key: Signal<String>,
    language: Signal<String>,
    dictation: Dictation,
) -> impl IntoElement {
    let picker = dictation.clone();
    let change_endpoint = dictation.clone();
    let detect = dictation.clone();
    let key_dictation = dictation.clone();
    let language_dictation = dictation.clone();
    let notice = signal(String::new());
    let key_notice = signal(String::new());
    view()
        .gap_3()
        .child(
            view()
                .gap_1()
                .child(heading("ASR 服务", 22.0))
                .child(
                    text(move || asr::provider_by_id(&provider.get()).summary.to_string())
                        .text_size(px(12.0))
                        .text_color(rgb(MUTED)),
                ),
        )
        .child(dynamic(move || {
            asr::PROVIDERS
                .iter()
                .map(|item| {
                    let selected = provider.get() == item.id;
                    let dictation = picker.clone();
                    button()
                        .on_press(move || {
                            provider.set(item.id.into());
                            let _ = Storage::set_item("asr.provider", item.id);
                            dictation.provider(item.id.into());
                            if asr::validate(item.id, &endpoint.get()).is_err() {
                                endpoint.set(String::new());
                                dictation.endpoint(String::new());
                                let _ = Storage::set_item("asr.endpoint", "");
                            }
                            let key = if item.secret {
                                asr::stored_api_key(item.id).unwrap_or_default()
                            } else {
                                String::new()
                            };
                            api_key.set(key.clone());
                            dictation.api_key(key);
                            notice.set(String::new());
                            key_notice.set(String::new());
                        })
                        .child(
                            control()
                                .bg(if selected { rgb(0xeaf2ef) } else { rgb(SURFACE) })
                                .child(
                                    text(item.label)
                                        .text_color(if selected { rgb(MINT) } else { rgb(INK) }),
                                ),
                        )
                })
                .collect::<Vec<_>>()
        }))
        .child(when(
            move || provider.get() == asr::VOXTMINI_ID,
            move || voxtmini_card(),
        ))
        .child(when(
            move || !asr::provider_by_id(&provider.get()).address_label.is_empty(),
            move || {
                let change_endpoint = change_endpoint.clone();
                let detect = detect.clone();
                view()
                    .gap_2()
                    .child(
                        text(move || {
                            asr::provider_by_id(&provider.get())
                                .address_label
                                .to_string()
                        })
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                input()
                                    .value(move || endpoint.get())
                                    .placeholder(move || {
                                        asr::provider_by_id(&provider.get())
                                            .address_placeholder
                                            .to_string()
                                    })
                                    .on_change(move |value: &str| {
                                        endpoint.set(value.to_owned());
                                        change_endpoint.endpoint(value.to_owned());
                                        if asr::validate(&provider.get(), value).is_ok() {
                                            let _ = Storage::set_item("asr.endpoint", value.trim());
                                        }
                                    })
                                    .flex_1()
                                    .h(px(38.0))
                                    .p_2()
                                    .rounded_md()
                                    .border(px(1.0))
                                    .border_color(rgb(RULE)),
                            )
                            .child(when(
                                move || asr::provider_by_id(&provider.get()).discovery,
                                move || {
                                    let detect = detect.clone();
                                    button()
                                        .on_press(move || {
                                            match asr::connector_for(&provider.get()).discover() {
                                                Some(found) => {
                                                    endpoint.set(found.clone());
                                                    detect.endpoint(found.clone());
                                                    let _ =
                                                        Storage::set_item("asr.endpoint", &found);
                                                    notice.set(format!("已找到 {found}"));
                                                }
                                                None => notice.set(
                                                    "未找到运行中的 qwen3_asr_server".into(),
                                                ),
                                            }
                                        })
                                        .child(control().child(text("检测")))
                                },
                            )),
                    )
                    .child(when(
                        move || !notice.get().is_empty(),
                        move || {
                            text(move || notice.get())
                                .text_size(px(13.0))
                                .text_color(rgb(MINT))
                        },
                    ))
                    .child(
                        text(move || {
                            if asr::provider_by_id(&provider.get()).discovery {
                                "端口由本机服务动态分配；点「检测」读取当前监听端口，或用 WAVE_ASR_URL 覆盖。"
                                    .to_string()
                            } else {
                                "地址填到 API 根（含 /v1 也可以）；密钥保存在钥匙串。".to_string()
                            }
                        })
                        .text_size(px(13.0))
                        .text_color(rgb(MUTED)),
                    )
            },
        ))
        .child(when(
            move || asr::provider_by_id(&provider.get()).secret,
            move || {
                let dictation = key_dictation.clone();
                view()
                    .gap_2()
                    .pt_2()
                    .child(text("API key").font_weight(FontWeight::SEMIBOLD))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                input()
                                    .value(move || api_key.get())
                                    .placeholder("sk-…")
                                    .masked(true)
                                    .on_change(move |value: &str| {
                                        api_key.set(value.to_owned());
                                        dictation.api_key(value.to_owned());
                                    })
                                    .flex_1()
                                    .h(px(38.0))
                                    .p_2()
                                    .rounded_md()
                                    .border(px(1.0))
                                    .border_color(rgb(RULE)),
                            )
                            .child(
                                button()
                                    .on_press(move || {
                                        let id = provider.get();
                                        match asr::store_api_key(&id, &api_key.get()) {
                                            Ok(()) => {
                                                key_notice.set("密钥已保存到钥匙串".into())
                                            }
                                            Err(error) => key_notice.set(format!("{error:#}")),
                                        }
                                    })
                                    .child(control().child(text("保存密钥"))),
                            ),
                    )
                    .child(when(
                        move || !key_notice.get().is_empty(),
                        move || {
                            text(move || key_notice.get())
                                .text_size(px(13.0))
                                .text_color(rgb(MINT))
                        },
                    ))
            },
        ))
        .child(when(
            move || asr::provider_by_id(&provider.get()).language,
            move || {
                let dictation = language_dictation.clone();
                view()
                    .gap_2()
                    .pt_2()
                    .child(text("识别语言").font_weight(FontWeight::SEMIBOLD))
                    .child(
                        input()
                            .value(move || language.get())
                            .placeholder("留空自动识别")
                            .on_change(move |value: &str| {
                                language.set(value.to_owned());
                                dictation.language(value.to_owned());
                                let _ = Storage::set_item("asr.language", value.trim());
                            })
                            .w(px(180.0))
                            .h(px(38.0))
                            .p_2()
                            .rounded_md()
                            .border(px(1.0))
                            .border_color(rgb(RULE)),
                    )
            },
        ))
}

#[cfg(target_os = "macos")]
fn voxtmini_card() -> impl IntoElement {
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
    view()
        .gap_3()
        .p_4()
        .rounded_md()
        .bg(rgb(0xeaf2ef))
        .border_1()
        .border_color(rgb(RULE))
        .child(
            text("推荐使用 VoxtMini（macOS 开源语音输入）")
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(
                "VoxtMini 专注语音识别本身，内置本地/云端模型管理、热词词典与大模型文本纠错，术业有专攻。\n\
                 与 StadiaWave 遥控模式搭配时：按住手柄 Assistant 键由 VoxtMini 实时采集 StadiaWave Mic 并纠错，松手后将结果回传至 StadiaWave 确认浮窗（A 粘贴上屏 / B 丢弃；录音中按 B 可直接取消），避免离座时误上屏。",
            )
            .text_size(px(13.0))
            .text_color(rgb(MUTED)),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .flex_wrap()
                .child(
                    text(move || status.get().summary())
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(move || {
                            rgb(if status.get().is_ready() { MINT } else { INK })
                        }),
                )
                .child(
                    button()
                        .disabled(move || checking.get())
                        .on_press(move || {
                            checking.set(true);
                            let pending = pending.clone();
                            std::thread::spawn(move || {
                                *pending.lock().unwrap() = Some(crate::voxtmini::check_status());
                            });
                        })
                        .child(control().child(text(move || {
                            if checking.get() { "检测中…" } else { "重新检测" }
                        }))),
                ),
        )
        .child(
            text(
                "配置提示：请先在 VoxtMini 内完成语音模型配置并确保可正常转写，随后打开 VoxtMini「设置 → 开发与集成」，开启「允许外部应用触发」。",
            )
            .text_size(px(12.0))
            .text_color(rgb(MUTED)),
        )
        .child(link("了解并下载 VoxtMini", crate::voxtmini::REPO_URL))
}

#[cfg(not(target_os = "macos"))]
fn voxtmini_card() -> impl IntoElement {
    view()
}

pub(crate) fn asr_test(
    model: Signal<ViewState>,
    provider: Signal<String>,
    endpoint: Signal<String>,
    api_key: Signal<String>,
    language: Signal<String>,
) -> impl IntoElement {
    let result = signal(String::new());
    let busy = signal(false);
    let pending = Arc::new(Mutex::new(None::<String>));
    let poll = pending.clone();
    set_interval(std::time::Duration::from_millis(100), move || {
        if let Some(message) = poll.lock().unwrap().take() {
            result.set(message);
            busy.set(false);
        }
    });
    let health = pending.clone();
    view()
        .gap_3()
        .text_size(px(14.0))
        .text_color(rgb(INK))
        .child(heading("ASR 测试与最近录音", 22.0))
        .child(
            text(move || {
                let p = provider.get();
                if p == asr::VOXTMINI_ID {
                    "VoxtMini · 外部触发（请直接按住手柄 Assistant 键说话测试）".into()
                } else {
                    format!("{} · {}", asr::provider_by_id(&p).label, endpoint.get())
                }
            })
            .text_color(rgb(MUTED)),
        )
        .child(
            view()
                .flex_row()
                .gap_2()
                .flex_wrap()
                .child(
                    button()
                        .disabled(move || busy.get())
                        .on_press(move || {
                            busy.set(true);
                            result.set("正在检查服务…".into());
                            let pending = health.clone();
                            let target = asr::Target {
                                provider: provider.get(),
                                endpoint: endpoint.get(),
                                api_key: api_key.get(),
                            };
                            std::thread::spawn(move || {
                                let message = tokio::runtime::Runtime::new()
                                    .map_err(anyhow::Error::from)
                                    .and_then(|runtime| runtime.block_on(asr::check(&target)));
                                *pending.lock().unwrap() =
                                    Some(message.unwrap_or_else(|error| format!("{error:#}")));
                            });
                        })
                        .child(control().child(text("检查服务"))),
                )
                .child(
                    button()
                        .disabled(move || busy.get() || model.get().audio.is_none())
                        .on_press(move || {
                            let Some(audio) = model.get().audio else {
                                return;
                            };
                            busy.set(true);
                            result.set("正在测试转写…".into());
                            let pending = pending.clone();
                            let target = asr::Target {
                                provider: provider.get(),
                                endpoint: endpoint.get(),
                                api_key: api_key.get(),
                            };
                            let language = language.get();
                            std::thread::spawn(move || {
                                let started = std::time::Instant::now();
                                let model_id = std::env::var("WAVE_ASR_MODEL").ok();
                                let message = tokio::runtime::Runtime::new()
                                    .map_err(anyhow::Error::from)
                                    .and_then(|runtime| {
                                        runtime.block_on(asr::transcribe(
                                            &target,
                                            model_id.as_deref(),
                                            &language,
                                            &audio.path,
                                        ))
                                    });
                                *pending.lock().unwrap() = Some(match message {
                                    Ok(value) => format!(
                                        "最近转写  {:.2} 秒\n{value}",
                                        started.elapsed().as_secs_f64()
                                    ),
                                    Err(error) => format!("{error:#}"),
                                });
                            });
                        })
                        .child(control().child(text("测试转写"))),
                ),
        )
        .child(when(
            move || !result.get().is_empty(),
            move || {
                view()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(0xeaf2ef))
                    .child(text(move || result.get()))
            },
        ))
        .child(dynamic(move || {
            model.get().audio.map(|audio| {
                let folder = audio.path.parent().map(std::path::Path::to_path_buf);
                let recording = audio.path;
                view()
                    .gap_2()
                    .pt_2()
                    .child(
                        text(format!("最近一次录音  {:.2} 秒 · 16kHz WAV", audio.seconds))
                            .text_color(rgb(MUTED)),
                    )
                    .child(
                        view()
                            .flex_row()
                            .gap_2()
                            .child(
                                button()
                                    .on_press(move || {
                                        let path = recording.clone();
                                        spawn(async move {
                                            let _ = open_path(path).await;
                                        });
                                    })
                                    .child(control().child(text("播放录音"))),
                            )
                            .child(
                                button()
                                    .on_press(move || {
                                        if let Some(path) = folder.clone() {
                                            spawn(async move {
                                                let _ = open_path(path).await;
                                            });
                                        }
                                    })
                                    .child(control().child(text("打开位置"))),
                            ),
                    )
            })
        }))
}

fn node_icon(laptop: bool) -> impl IntoElement {
    let mut drawing = Painter::new().stroke_style(rgb(0x253b33)).line_width(2.0);
    if laptop {
        drawing = drawing
            .begin_path()
            .rect(bounds(point(px(24.0), px(12.0)), size(px(64.0), px(40.0))))
            .stroke()
            .begin_path()
            .move_to(15.0, 58.0)
            .line_to(97.0, 58.0)
            .stroke();
    } else {
        for y in [12.0, 38.0] {
            drawing = drawing
                .begin_path()
                .rect(bounds(point(px(24.0), px(y)), size(px(64.0), px(20.0))))
                .stroke();
        }
    }
    canvas(drawing).w(px(112.0)).h(px(74.0))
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
