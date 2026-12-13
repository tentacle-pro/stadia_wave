use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use nsh_base::{button, dialog, tooltip};
use nsh_core::element::input;
use nsh_core::file_dialog::{FileFilter, OpenDialog, SaveDialog};
use nsh_core::prelude::*;
use wave_flasher::{
    FirmwareMode, FirmwareTarget, UsbDeviceState, VerifyReport, classify_build, detect_usb_state,
    fetch_or_load, flash_unlocked_controller, load_local_firmware, prepare_local_bundle,
    prepare_target_bundle, verify_oem_controller,
};

use crate::i18n::{self, Locale};
use crate::pages::{INK, MINT, MUTED, RULE, control, rule};

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectedSource {
    Wifi282115,
    Bluetooth337784,
    LocalBin,
}

#[derive(Clone, Default)]
struct FlashWorkerState {
    running: bool,
    percent: u8,
    message: String,
    error: Option<String>,
    done: bool,
}

#[derive(Clone, Default)]
struct VerifyWorkerState {
    checking: bool,
    report: Option<VerifyReport>,
    error: Option<String>,
}

fn download_firmware(target: FirmwareTarget, downloading: Signal<bool>, message: Signal<String>) {
    if downloading.get() {
        return;
    }
    downloading.set(true);
    message.set(String::new());
    spawn(async move {
        let result: anyhow::Result<bool> = async {
            let spec = target.entry();
            let dialog = SaveDialog::new()
                .file_name(spec.filename)
                .filter(FileFilter::new(i18n::t("flasher.dialog_filter"), ["bin"]));
            let Some(path) = pick_save_path(dialog).await.map_err(anyhow::Error::msg)? else {
                return Ok(false);
            };

            message.set(i18n::t("flasher.download_in_progress").into());
            let (mut send, receive) = tokio::sync::oneshot::channel();
            std::thread::Builder::new().spawn(move || {
                let result = (|| -> anyhow::Result<()> {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    let bytes = runtime.block_on(async {
                        tokio::select! {
                            _ = send.closed() => Ok(None),
                            result = fetch_or_load(spec) => result.map(Some),
                        }
                    })?;
                    if let Some(bytes) = bytes
                        && !send.is_closed()
                    {
                        std::fs::write(path, bytes)?;
                    }
                    Ok(())
                })();
                let _ = send.send(result);
            })?;
            receive.await??;
            Ok(true)
        }
        .await;
        message.set(match result {
            Ok(true) => i18n::t("flasher.download_saved").into(),
            Ok(false) => String::new(),
            Err(err) => i18n::tf("flasher.download_failed", &[("err", &format!("{err:#}"))]),
        });
        downloading.set(false);
    });
}

fn step_pill(idx: usize, label: String, current: usize) -> impl IntoElement {
    let active = idx == current;
    let done = idx < current;
    view()
        .flex_row()
        .items_center()
        .gap_1()
        .px_2()
        .py_1()
        .rounded_full()
        .bg(rgb(if active {
            0xd7efe8
        } else if done {
            0xedf7f4
        } else {
            0xf2f5f4
        }))
        .child(
            text(if done {
                format!("✓ {label}")
            } else {
                format!("{}. {label}", idx + 1)
            })
            .text_size(px(11.0))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(rgb(if active || done { MINT } else { MUTED })),
        )
}

pub(crate) fn wizard(
    locale: Signal<Locale>,
    open: Signal<bool>,
    ble_wizard: Signal<bool>,
) -> impl IntoElement {
    // 0 = Select target, 1 = Verify OEM, 2 = Unlock SDP, 3 = Flashing, 4 = Done
    let step = signal(0usize);
    let source = signal(SelectedSource::Wifi282115);
    let preferred_bt = signal(false);
    let local_path = signal(String::new());
    let local_summary = signal(String::new());
    let local_error = signal(String::new());
    let local_is_wifi = signal(true);
    let local_bytes: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));

    let usb_state = signal(UsbDeviceState::Disconnected);
    let manual_battery_ok = signal(false);

    let verify_shared = Arc::new(Mutex::new(VerifyWorkerState::default()));
    let verify_checking = signal(false);
    let verify_report: Signal<Option<VerifyReport>> = signal(None);
    let verify_error = signal(String::new());
    let auto_verified = signal(false);

    let flash_shared = Arc::new(Mutex::new(FlashWorkerState::default()));
    let flash_running = signal(false);
    let flash_percent = signal(0u8);
    let flash_message = signal(String::new());
    let flash_error = signal(String::new());
    let downloading = signal(false);
    let download_message = signal(String::new());

    // Background poller: only active while modal is open
    let v_poll = verify_shared.clone();
    let f_poll = flash_shared.clone();
    set_interval(Duration::from_millis(220), move || {
        if !open.get() {
            return;
        }
        let cur_step = step.get();
        if cur_step == 1 || cur_step == 2 {
            let next_usb = detect_usb_state();
            if next_usb != usb_state.get() {
                let became_oem = matches!(next_usb, UsbDeviceState::OemController { .. });
                usb_state.set(next_usb);
                if !became_oem {
                    auto_verified.set(false);
                }
            }
            if cur_step == 1
                && matches!(usb_state.get(), UsbDeviceState::OemController { .. })
                && !auto_verified.get()
                && !verify_checking.get()
            {
                auto_verified.set(true);
                trigger_verify(v_poll.clone());
            }
        }
        {
            let v = v_poll.lock().unwrap();
            if v.checking != verify_checking.get() {
                verify_checking.set(v.checking);
            }
            let err_s = v.error.clone().unwrap_or_default();
            if err_s != verify_error.get() {
                verify_error.set(err_s);
            }
            let changed = match (&v.report, verify_report.get()) {
                (Some(a), Some(b)) => {
                    a.serial_number != b.serial_number
                        || a.build_number != b.build_number
                        || a.battery_percent != b.battery_percent
                }
                (None, None) => false,
                _ => true,
            };
            if changed {
                verify_report.set(v.report.clone());
            }
        }
        {
            let mut f = f_poll.lock().unwrap();
            if f.running != flash_running.get() {
                flash_running.set(f.running);
            }
            if f.percent != flash_percent.get() {
                flash_percent.set(f.percent);
            }
            if f.message != flash_message.get() {
                flash_message.set(f.message.clone());
            }
            let err_s = f.error.clone().unwrap_or_default();
            if err_s != flash_error.get() {
                flash_error.set(err_s);
            }
            if f.done && step.get() == 3 {
                f.done = false;
                step.set(4);
            }
        }
    });

    let reset_all = {
        let v_reset = verify_shared.clone();
        let f_reset = flash_shared.clone();
        let l_reset = local_bytes.clone();
        move || {
            if flash_running.get() {
                return;
            }
            step.set(0);
            manual_battery_ok.set(false);
            auto_verified.set(false);
            verify_report.set(None);
            verify_error.set(String::new());
            flash_percent.set(0);
            flash_message.set(String::new());
            flash_error.set(String::new());
            downloading.set(false);
            download_message.set(String::new());
            *v_reset.lock().unwrap() = VerifyWorkerState::default();
            *f_reset.lock().unwrap() = FlashWorkerState::default();
            let _ = l_reset;
            open.set(false);
        }
    };

    let start_flash = {
        let f_start = flash_shared.clone();
        let l_bytes = local_bytes.clone();
        move || {
            let sel = source.get();
            let maybe_local = if sel == SelectedSource::LocalBin {
                l_bytes.lock().unwrap().clone()
            } else {
                None
            };
            if sel == SelectedSource::LocalBin && maybe_local.is_none() {
                flash_error.set(i18n::t("flasher.err_load_local_bin").into());
                return;
            }
            {
                let mut f = f_start.lock().unwrap();
                f.running = true;
                f.percent = 0;
                f.message = i18n::t("flasher.status_preparing").into();
                f.error = None;
                f.done = false;
            }
            step.set(3);
            let f_bg = f_start.clone();
            std::thread::spawn(move || {
                let res: anyhow::Result<()> = (|| {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    let bundle = match sel {
                        SelectedSource::Wifi282115 => rt.block_on(prepare_target_bundle(
                            FirmwareTarget::WifiGotham282115,
                            |msg| {
                                f_bg.lock().unwrap().message = msg.to_owned();
                            },
                        ))?,
                        SelectedSource::Bluetooth337784 => rt.block_on(prepare_target_bundle(
                            FirmwareTarget::BluetoothBruce337784,
                            |msg| {
                                f_bg.lock().unwrap().message = msg.to_owned();
                            },
                        ))?,
                        SelectedSource::LocalBin => {
                            let bytes = maybe_local.unwrap();
                            rt.block_on(prepare_local_bundle(bytes, |msg| {
                                f_bg.lock().unwrap().message = msg.to_owned();
                            }))?
                        }
                    };
                    flash_unlocked_controller(&bundle, |p| {
                        let mut guard = f_bg.lock().unwrap();
                        guard.percent = p.percent;
                        guard.message = p.message;
                    })
                })();
                let mut guard = f_bg.lock().unwrap();
                guard.running = false;
                match res {
                    Ok(()) => {
                        guard.percent = 100;
                        guard.message = i18n::t("flasher.status_done").into();
                        guard.done = true;
                    }
                    Err(err) => {
                        guard.error = Some(format!("{err:#}"));
                    }
                }
            });
        }
    };

    when(
        move || open.get(),
        move || {
            let close_x = reset_all.clone();
            let close_cancel = reset_all.clone();
            let close_done = reset_all.clone();
            let close_to_ble = reset_all.clone();
            let v_retry = verify_shared.clone();
            let l_load = local_bytes.clone();
            let do_flash = start_flash.clone();
            let do_retry_flash = start_flash.clone();

            dialog()
                .on_cancel(move || close_cancel())
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x17232166))
                        .child(
                            view()
                                .w(px(560.0))
                                .p_5()
                                .gap_3()
                                .rounded_lg()
                                .bg(rgb(0xffffff))
                                .border_1()
                                .border_color(rgb(0xb8ddd4))
                                .child(
                                    // Title bar
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            text(move || i18n::tr(locale, "flasher.title"))
                                                .text_size(px(15.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(INK)),
                                        )
                                        .child(
                                            button()
                                                .disabled(move || flash_running.get())
                                                .on_press(move || close_x())
                                                .child(
                                                    text("✕")
                                                        .text_size(px(13.0))
                                                        .text_color(rgb(MUTED)),
                                                ),
                                        ),
                                )
                                .child(
                                    // Stepper pills
                                    dynamic(move || {
                                        let _ = locale.get();
                                        let cur = step.get();
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .flex_wrap()
                                            .child(step_pill(0, i18n::tr(locale, "flasher.step_target"), cur))
                                            .child(step_pill(1, i18n::tr(locale, "flasher.step_verify"), cur))
                                            .child(step_pill(2, i18n::tr(locale, "flasher.step_unlock"), cur))
                                            .child(step_pill(3, i18n::tr(locale, "flasher.step_flash"), cur))
                                            .child(step_pill(4, i18n::tr(locale, "flasher.step_done"), cur))
                                    }),
                                )
                                .child(rule())
                                .child(when(
                                    move || !download_message.get().is_empty(),
                                    move || text(move || download_message.get())
                                        .text_size(px(11.5))
                                        .text_color(rgb(INK)),
                                ))
                                // Step 0: Target Firmware Selection
                                .child(when(
                                    move || step.get() == 0,
                                    move || {
                                        let l_load = l_load.clone();
                                        view()
                                            .gap_3()
                                            .child(
                                                text(move || i18n::tr(locale, "flasher.select_prompt"))
                                                    .text_size(px(12.0))
                                                    .text_color(rgb(MUTED)),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .gap_3()
                                                    .child(
                                                        button()
                                                            .flex_1()
                                                            .on_press(move || {
                                                                source.set(SelectedSource::Wifi282115);
                                                                preferred_bt.set(false);
                                                                local_summary.set(String::new());
                                                                local_error.set(String::new());
                                                            })
                                                            .child(
                                                                view()
                                                                    .flex_1()
                                                                    .p_3()
                                                                    .gap_2()
                                                                    .rounded_lg()
                                                                    .bg(move || {
                                                                        rgb(if source.get() == SelectedSource::Wifi282115 {
                                                                            0xf2faf7
                                                                        } else {
                                                                            0xffffff
                                                                        })
                                                                    })
                                                                    .border_1()
                                                                    .border_color(move || {
                                                                        rgb(if source.get() == SelectedSource::Wifi282115 {
                                                                            MINT
                                                                        } else {
                                                                            0xdde8e4
                                                                        })
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .flex_row()
                                                                            .items_center()
                                                                            .gap_2()
                                                                            .child(
                                                                                text(move || i18n::tr(locale, "flasher.wifi_mode"))
                                                                                    .text_size(px(14.0))
                                                                                    .font_weight(FontWeight::SEMIBOLD),
                                                                            )
                                                                            .child(
                                                                                view()
                                                                                    .px_2()
                                                                                    .py_1()
                                                                                    .rounded_sm()
                                                                                    .bg(rgb(0xd7efe8))
                                                                                    .child(
                                                                                        text(move || i18n::tr(locale, "flasher.wifi_recommended"))
                                                                                            .text_size(px(10.0))
                                                                                            .font_weight(FontWeight::MEDIUM)
                                                                                            .text_color(rgb(MINT)),
                                                                                    ),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "flasher.wifi_desc"))
                                                                            .text_size(px(11.5))
                                                                            .text_color(rgb(MUTED)),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        button()
                                                            .flex_1()
                                                            .on_press(move || {
                                                                source.set(SelectedSource::Bluetooth337784);
                                                                preferred_bt.set(true);
                                                                local_summary.set(String::new());
                                                                local_error.set(String::new());
                                                            })
                                                            .child(
                                                                view()
                                                                    .flex_1()
                                                                    .p_3()
                                                                    .gap_2()
                                                                    .rounded_lg()
                                                                    .bg(move || {
                                                                        rgb(if source.get() == SelectedSource::Bluetooth337784 {
                                                                            0xfef9f2
                                                                        } else {
                                                                            0xffffff
                                                                        })
                                                                    })
                                                                    .border_1()
                                                                    .border_color(move || {
                                                                        rgb(if source.get() == SelectedSource::Bluetooth337784 {
                                                                            0xd97706
                                                                        } else {
                                                                            0xdde8e4
                                                                        })
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .flex_row()
                                                                            .items_center()
                                                                            .gap_2()
                                                                            .child(
                                                                                text(move || i18n::tr(locale, "flasher.bt_mode"))
                                                                                    .text_size(px(14.0))
                                                                                    .font_weight(FontWeight::SEMIBOLD),
                                                                            )
                                                                            .child(
                                                                                view()
                                                                                    .px_2()
                                                                                    .py_1()
                                                                                    .rounded_sm()
                                                                                    .bg(rgb(0xedf4f2))
                                                                                    .child(
                                                                                        text("337784")
                                                                                            .text_size(px(10.0))
                                                                                            .text_color(rgb(MUTED)),
                                                                                    ),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "flasher.bt_desc"))
                                                                            .text_size(px(11.5))
                                                                            .text_color(rgb(0xb45309)),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                // Optional local .bin import row
                                                view()
                                                    .p_2()
                                                    .gap_2()
                                                    .rounded_md()
                                                    .bg(rgb(0xf4f8f7))
                                                    .border_1()
                                                    .border_color(move || {
                                                        rgb(if source.get() == SelectedSource::LocalBin {
                                                            MINT
                                                        } else {
                                                            0xdde8e4
                                                        })
                                                    })
                                                    .child({
                                                        let l_pick = l_load.clone();
                                                        let l_manual = l_load.clone();
                                                        view()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(
                                                                text(move || i18n::tr(locale, "flasher.or_import_local"))
                                                                    .text_size(px(11.5))
                                                                    .text_color(rgb(MUTED)),
                                                            )
                                                            .child(
                                                                button()
                                                                    .disabled(move || downloading.get())
                                                                    .on_press(move || {
                                                                        download_firmware(FirmwareTarget::WifiGotham282115, downloading, download_message);
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .w(px(24.0))
                                                                            .h(px(24.0))
                                                                            .flex_none()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .rounded_md()
                                                                            .bg(rgb(0xe8f3f0))
                                                                            .border_1()
                                                                            .border_color(rgb(0xcbe2db))
                                                                            .tooltip(
                                                                                tooltip().delay(180.0).child(
                                                                                    view()
                                                                                        .px_2()
                                                                                        .py_1()
                                                                                        .rounded_md()
                                                                                        .bg(rgb(0x1f2d2a))
                                                                                        .text_color(rgb(0xf4f8f7))
                                                                                        .text_size(px(11.5))
                                                                                        .child(text(move || i18n::tr(locale, "flasher.download_282115_tooltip"))),
                                                                                ),
                                                                            )
                                                                            .child(
                                                                                text("↓")
                                                                                    .text_size(px(12.5))
                                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                                    .text_color(rgb(MINT)),
                                                                            ),
                                                                    ),
                                                            )
                                                            .child(
                                                                input()
                                                                    .value(move || local_path.get())
                                                                    .placeholder(move || {
                                                                        if preferred_bt.get() {
                                                                            "bruce_pvt_a_prod_signed.bin"
                                                                        } else {
                                                                            "ota.282115.stable-channel.gotham-pvt-a...bin"
                                                                        }
                                                                    })
                                                                    .on_change(move |v: &str| {
                                                                        local_path.set(v.to_owned());
                                                                    })
                                                                    .flex_1()
                                                                    .h(px(28.0))
                                                                    .px_2()
                                                                    .rounded_md()
                                                                    .border(px(1.0))
                                                                    .border_color(rgb(RULE)),
                                                            )
                                                            .child(
                                                                button()
                                                                    .on_press(move || {
                                                                        let l_pick = l_pick.clone();
                                                                        spawn(async move {
                                                                            let dlg = OpenDialog::files()
                                                                                .title(i18n::t("flasher.dialog_title"))
                                                                                .filter(FileFilter::new(
                                                                                    i18n::t("flasher.dialog_filter"),
                                                                                    ["bin"],
                                                                                ));
                                                                            match pick_paths(dlg).await {
                                                                                Ok(Some(paths)) => {
                                                                                    if let Some(chosen) = paths.into_iter().next() {
                                                                                        local_path.set(chosen.to_string_lossy().into_owned());
                                                                                        match load_local_firmware(&chosen) {
                                                                                            Ok((bytes, info, _)) => {
                                                                                                let mode = classify_build(info.build_id_high);
                                                                                                local_is_wifi.set(mode == FirmwareMode::WifiGotham);
                                                                                                *l_pick.lock().unwrap() = Some(bytes);
                                                                                                local_error.set(String::new());
                                                                                                local_summary.set(i18n::tf(
                                                                                                    "flasher.local_selected",
                                                                                                    &[
                                                                                                        ("build", &info.build_id_high.to_string()),
                                                                                                        ("kind", mode.label()),
                                                                                                        ("size", info.partition.name),
                                                                                                        ("crc", &format!("{:08X}", info.partition.offset)),
                                                                                                    ],
                                                                                                ));
                                                                                                source.set(SelectedSource::LocalBin);
                                                                                            }
                                                                                            Err(err) => {
                                                                                                local_summary.set(String::new());
                                                                                                local_error.set(format!("{err:#}"));
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                                Ok(None) => {}
                                                                                Err(err) => {
                                                                                    local_error.set(i18n::tf("flasher.err_open_dialog", &[("err", &err.to_string())]));
                                                                                }
                                                                            }
                                                                        });
                                                                    })
                                                                    .child(
                                                                        control().child(
                                                                            text(move || i18n::tr(locale, "flasher.choose_file")).text_size(px(11.5)),
                                                                        ),
                                                                    ),
                                                            )
                                                            .child(
                                                                button()
                                                                    .on_press(move || {
                                                                        let p = local_path.get();
                                                                        let trimmed = p.trim();
                                                                        if trimmed.is_empty() {
                                                                            local_error.set(i18n::t("flasher.err_empty_path").into());
                                                                            return;
                                                                        }
                                                                        match load_local_firmware(&PathBuf::from(trimmed)) {
                                                                            Ok((bytes, info, _)) => {
                                                                                let mode = classify_build(info.build_id_high);
                                                                                local_is_wifi.set(mode == FirmwareMode::WifiGotham);
                                                                                *l_manual.lock().unwrap() = Some(bytes);
                                                                                local_error.set(String::new());
                                                                                local_summary.set(i18n::tf(
                                                                                    "flasher.local_selected",
                                                                                    &[
                                                                                        ("build", &info.build_id_high.to_string()),
                                                                                        ("kind", mode.label()),
                                                                                        ("size", info.partition.name),
                                                                                        ("crc", &format!("{:08X}", info.partition.offset)),
                                                                                    ],
                                                                                ));
                                                                                source.set(SelectedSource::LocalBin);
                                                                            }
                                                                            Err(err) => {
                                                                                local_summary.set(String::new());
                                                                                local_error.set(format!("{err:#}"));
                                                                            }
                                                                        }
                                                                    })
                                                                    .child(
                                                                        control().child(
                                                                            text(move || i18n::tr(locale, "flasher.verify_btn")).text_size(px(11.5)),
                                                                        ),
                                                                    ),
                                                            )
                                                    })
                                                    .child(when(
                                                        move || !local_summary.get().is_empty(),
                                                        move || {
                                                            text(move || local_summary.get())
                                                                .text_size(px(11.0))
                                                                .text_color(rgb(MINT))
                                                        },
                                                    ))
                                                    .child(when(
                                                        move || !local_error.get().is_empty(),
                                                        move || {
                                                            text(move || local_error.get())
                                                                .text_size(px(11.0))
                                                                .text_color(rgb(0xb91c1c))
                                                        },
                                                    )),
                                            )
                                            .child(
                                                text(move || i18n::tr(locale, "flasher.safety_note"))
                                                    .text_size(px(11.0))
                                                    .text_color(rgb(MUTED)),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .child(
                                                        text(move || match source.get() {
                                                            SelectedSource::Wifi282115 => {
                                                                i18n::tr(locale, "flasher.target_wifi")
                                                            }
                                                            SelectedSource::Bluetooth337784 => {
                                                                i18n::tr(locale, "flasher.target_bt")
                                                            }
                                                            SelectedSource::LocalBin => {
                                                                let kind = if local_is_wifi.get() {
                                                                    "Wi-Fi".to_string()
                                                                } else {
                                                                    i18n::tr(locale, "flasher.kind_bt")
                                                                };
                                                                i18n::tfr(locale, "flasher.target_local", &[("kind", &kind)])
                                                            }
                                                        })
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rgb(MINT)),
                                                    )
                                                    .child(
                                                        button()
                                                            .disabled(move || downloading.get())
                                                            .on_press(move || {
                                                                auto_verified.set(false);
                                                                step.set(1);
                                                            })
                                                            .child(
                                                                view()
                                                                    .px_4()
                                                                    .py_1()
                                                                    .rounded_md()
                                                                    .bg(rgb(MINT))
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "flasher.next_verify"))
                                                                            .text_size(px(12.0))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(rgb(0xffffff)),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                    },
                                ))
                                // Step 1: USB Direct Verify (18D1:9400)
                                .child(when(
                                    move || step.get() == 1,
                                    move || {
                                        let v_retry = v_retry.clone();
                                        let target_opt = move || match source.get() {
                                            SelectedSource::Wifi282115 => Some(FirmwareTarget::WifiGotham282115),
                                            SelectedSource::Bluetooth337784 => Some(FirmwareTarget::BluetoothBruce337784),
                                            SelectedSource::LocalBin => Some(if local_is_wifi.get() {
                                                FirmwareTarget::WifiGotham282115
                                            } else {
                                                FirmwareTarget::BluetoothBruce337784
                                            }),
                                        };
                                        let can_proceed = move || {
                                            if matches!(
                                                usb_state.get(),
                                                UsbDeviceState::NxpSdp | UsbDeviceState::NxpFlashloader
                                            ) {
                                                return true;
                                            }
                                            let Some(rep) = verify_report.get() else {
                                                return false;
                                            };
                                            if let Some(t) = target_opt()
                                                && rep.check_allowed(t).is_err()
                                            {
                                                return false;
                                            }
                                            rep.battery_percent.is_some() || manual_battery_ok.get()
                                        };

                                        view()
                                            .gap_3()
                                            .child(
                                                text(move || i18n::tr(locale, "flasher.usb_prompt"))
                                                    .text_size(px(12.0))
                                                    .text_color(rgb(INK)),
                                            )
                                            .child(dynamic(move || match usb_state.get() {
                                                UsbDeviceState::Disconnected => view()
                                                    .p_3()
                                                    .gap_1()
                                                    .rounded_md()
                                                    .bg(rgb(0xf4f8f7))
                                                    .border_1()
                                                    .border_color(rgb(0xdde8e4))
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.waiting_usb"))
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(INK)),
                                                    )
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.usb_tip"))
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(MUTED)),
                                                    ),
                                                UsbDeviceState::NxpSdp | UsbDeviceState::NxpFlashloader => view()
                                                    .p_3()
                                                    .gap_1()
                                                    .rounded_md()
                                                    .bg(rgb(0xedf7f4))
                                                    .border_1()
                                                    .border_color(rgb(0xb8ddd4))
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.already_unlocked"))
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(MINT)),
                                                    )
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.already_unlocked_tip"))
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(MUTED)),
                                                    ),
                                                UsbDeviceState::OemController { .. } => {
                                                    if verify_checking.get() {
                                                        return view()
                                                            .p_3()
                                                            .rounded_md()
                                                            .bg(rgb(0xf4f8f7))
                                                            .child(
                                                                text(i18n::tr(locale, "flasher.reading_info"))
                                                                    .text_size(px(12.5))
                                                                    .text_color(rgb(MINT)),
                                                            );
                                                    }
                                                    let err = verify_error.get();
                                                    if !err.is_empty() {
                                                        return view()
                                                            .p_3()
                                                            .gap_1()
                                                            .rounded_md()
                                                            .bg(rgb(0xfdf2f2))
                                                            .border_1()
                                                            .border_color(rgb(0xf5c2c7))
                                                            .child(
                                                                text(i18n::tfr(locale, "flasher.verify_failed", &[("err", &err)]))
                                                                    .text_size(px(12.0))
                                                                    .text_color(rgb(0xb91c1c)),
                                                            );
                                                    }
                                                    if let Some(rep) = verify_report.get() {
                                                        let gate_err = target_opt()
                                                            .and_then(|t| rep.check_allowed(t).err())
                                                            .map(|e| format!("{e:#}"));
                                                        let has_gate_err = gate_err.is_some();
                                                        let batt_str = match rep.battery_percent {
                                                            Some(pct) => format!("{pct}%"),
                                                            None => i18n::tr(locale, "flasher.unreadable"),
                                                        };
                                                        let need_manual = rep.battery_percent.is_none();
                                                        return view()
                                                            .p_3()
                                                            .gap_2()
                                                            .rounded_md()
                                                            .bg(rgb(0xf4faf8))
                                                            .border_1()
                                                            .border_color(rgb(0xb8ddd4))
                                                            .child(
                                                                text(i18n::tr(locale, "flasher.oem_detected"))
                                                                    .text_size(px(12.5))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(rgb(MINT)),
                                                            )
                                                            .child(
                                                                text(i18n::tfr(
                                                                    locale,
                                                                    "flasher.oem_info",
                                                                    &[
                                                                        ("serial", &rep.serial_number),
                                                                        ("rev", &format!("{:?}", rep.hardware)),
                                                                        ("fw", &rep.build_number.to_string()),
                                                                        ("kind", rep.mode.label()),
                                                                        ("bat", &batt_str),
                                                                    ],
                                                                ))
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(INK)),
                                                            )
                                                            .child(when(
                                                                move || has_gate_err,
                                                                move || {
                                                                    text(gate_err.clone().unwrap_or_default())
                                                                        .text_size(px(11.5))
                                                                        .text_color(rgb(0xb91c1c))
                                                                },
                                                            ))
                                                            .child(when(
                                                                move || need_manual,
                                                                move || {
                                                                    button()
                                                                        .on_press(move || {
                                                                            manual_battery_ok.set(!manual_battery_ok.get());
                                                                        })
                                                                        .child(
                                                                            text(move || {
                                                                                if manual_battery_ok.get() {
                                                                                    i18n::tr(locale, "flasher.battery_checked")
                                                                                } else {
                                                                                    i18n::tr(locale, "flasher.battery_unchecked")
                                                                                }
                                                                            })
                                                                            .text_size(px(11.5))
                                                                            .text_color(rgb(0xb45309)),
                                                                        )
                                                                },
                                                            ));
                                                    }
                                                    view()
                                                }
                                            }))
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        button()
                                                            .on_press(move || step.set(0))
                                                            .child(control().child(text(move || i18n::tr(locale, "flasher.prev_step")).text_size(px(12.0)))),
                                                    )
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .gap_2()
                                                            .child(
                                                                button()
                                                                    .disabled(move || verify_checking.get())
                                                                    .on_press(move || {
                                                                        trigger_verify(v_retry.clone());
                                                                    })
                                                                    .child(control().child(text(move || i18n::tr(locale, "flasher.reverify")).text_size(px(12.0)))),
                                                            )
                                                            .child(
                                                                button()
                                                                    .disabled(move || !can_proceed())
                                                                    .on_press(move || step.set(2))
                                                                    .child(
                                                                        view()
                                                                            .px_4()
                                                                            .py_1()
                                                                            .rounded_md()
                                                                            .bg(move || {
                                                                                rgb(if can_proceed() {
                                                                                    MINT
                                                                                } else {
                                                                                    0xc5d3ce
                                                                                })
                                                                            })
                                                                            .child(
                                                                                text(move || i18n::tr(locale, "flasher.next_unlock"))
                                                                                    .text_size(px(12.0))
                                                                                    .font_weight(FontWeight::MEDIUM)
                                                                                    .text_color(rgb(0xffffff)),
                                                                            ),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                    },
                                ))
                                // Step 2: Official 4-button Unlock into NXP SDP (1FC9:0135)
                                .child(when(
                                    move || step.get() == 2,
                                    move || {
                                        let do_flash = do_flash.clone();
                                        let unlocked = move || {
                                            matches!(
                                                usb_state.get(),
                                                UsbDeviceState::NxpSdp | UsbDeviceState::NxpFlashloader
                                            )
                                        };
                                        view()
                                            .gap_3()
                                            .child(
                                                view()
                                                    .p_3()
                                                    .gap_2()
                                                    .rounded_md()
                                                    .bg(rgb(0xf4f8f7))
                                                    .border_1()
                                                    .border_color(rgb(0xdde8e4))
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.unlock_title"))
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(INK)),
                                                    )
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.unlock_step1"))
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(INK)),
                                                    )
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.unlock_step2"))
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(INK)),
                                                    )
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.unlock_step3"))
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(MINT)),
                                                    ),
                                            )
                                            .child(
                                                view()
                                                    .p_2()
                                                    .rounded_md()
                                                    .bg(move || {
                                                        rgb(if unlocked() { 0xedf7f4 } else { 0xf8faf9 })
                                                    })
                                                    .border_1()
                                                    .border_color(move || {
                                                        rgb(if unlocked() { 0xb8ddd4 } else { 0xdde8e4 })
                                                    })
                                                    .child(
                                                        text(move || match usb_state.get() {
                                                            UsbDeviceState::NxpSdp => {
                                                                i18n::tr(locale, "flasher.unlock_sdp")
                                                            }
                                                            UsbDeviceState::NxpFlashloader => {
                                                                i18n::tr(locale, "flasher.unlock_flashloader")
                                                            }
                                                            UsbDeviceState::OemController { .. } => {
                                                                i18n::tr(locale, "flasher.unlock_oem_hint")
                                                            }
                                                            UsbDeviceState::Disconnected => {
                                                                i18n::tr(locale, "flasher.unlock_waiting")
                                                            }
                                                        })
                                                        .text_size(px(12.0))
                                                        .text_color(move || {
                                                            rgb(if unlocked() { MINT } else { MUTED })
                                                        }),
                                                    ),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        button()
                                                            .on_press(move || step.set(1))
                                                            .child(control().child(text(move || i18n::tr(locale, "flasher.prev_step")).text_size(px(12.0)))),
                                                    )
                                                    .child(
                                                        button()
                                                            .disabled(move || !unlocked())
                                                            .on_press(move || do_flash())
                                                            .child(
                                                                view()
                                                                    .px_4()
                                                                    .py_1()
                                                                    .rounded_md()
                                                                    .bg(move || {
                                                                        rgb(if unlocked() {
                                                                            MINT
                                                                        } else {
                                                                            0xc5d3ce
                                                                        })
                                                                    })
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "flasher.start_flash"))
                                                                            .text_size(px(12.0))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(rgb(0xffffff)),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                    },
                                ))
                                // Step 3: Downloading / Flashing Progress
                                .child(when(
                                    move || step.get() == 3,
                                    move || {
                                        let do_retry_flash = do_retry_flash.clone();
                                        view()
                                            .gap_3()
                                            .child(
                                                text(move || {
                                                    let m = flash_message.get();
                                                    if m.is_empty() {
                                                        i18n::tr(locale, "flasher.preparing_flash")
                                                    } else {
                                                        m
                                                    }
                                                })
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(INK)),
                                            )
                                            .child(
                                                // Progress bar
                                                view()
                                                    .h(px(10.0))
                                                    .w_full()
                                                    .rounded_full()
                                                    .bg(rgb(0xe4eeeb))
                                                    .child(
                                                        view()
                                                            .h(px(10.0))
                                                            .w(move || {
                                                                px(5.18 * flash_percent.get() as f32)
                                                            })
                                                            .rounded_full()
                                                            .bg(rgb(MINT)),
                                                    ),
                                            )
                                            .child(
                                                text(move || i18n::tr(locale, "flasher.flashing_warning"))
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(MUTED)),
                                            )
                                            .child(when(
                                                move || !flash_error.get().is_empty(),
                                                move || {
                                                    let retry = do_retry_flash.clone();
                                                    view()
                                                        .p_3()
                                                        .gap_2()
                                                        .rounded_md()
                                                        .bg(rgb(0xfdf2f2))
                                                        .border_1()
                                                        .border_color(rgb(0xf5c2c7))
                                                        .child(
                                                            text(move || {
                                                                i18n::tfr(locale, "flasher.flash_interrupted", &[("err", &flash_error.get())])
                                                            })
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(0xb91c1c)),
                                                        )
                                                        .child(
                                                            text(move || i18n::tr(locale, "flasher.no_brick_tip"))
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(INK)),
                                                        )
                                                        .child(
                                                            view()
                                                                .flex_row()
                                                                .items_center()
                                                                .gap_3()
                                                                .flex_wrap()
                                                                .child(
                                                                    button()
                                                                        .disabled(move || downloading.get())
                                                                        .on_press(move || {
                                                                            let target = match source.get() {
                                                                                SelectedSource::Bluetooth337784 => FirmwareTarget::BluetoothBruce337784,
                                                                                _ => FirmwareTarget::WifiGotham282115,
                                                                            };
                                                                            download_firmware(target, downloading, download_message);
                                                                        })
                                                                        .child(
                                                                            text(move || match source.get() {
                                                                                SelectedSource::Bluetooth337784 => {
                                                                                    i18n::tr(locale, "flasher.manual_dl_bt")
                                                                                }
                                                                                _ => i18n::tr(locale, "flasher.manual_dl_wifi"),
                                                                            })
                                                                            .text_size(px(11.5))
                                                                            .text_color(rgb(MINT)),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            view()
                                                                .flex_row()
                                                                .gap_2()
                                                                .child(
                                                                    button()
                                                                        .disabled(move || downloading.get())
                                                                        .on_press(move || {
                                                                            flash_error.set(String::new());
                                                                            step.set(0);
                                                                        })
                                                                        .child(control().child(text(move || i18n::tr(locale, "flasher.back_step1_local")).text_size(px(11.5)))),
                                                                )
                                                                .child(
                                                                    button()
                                                                        .disabled(move || downloading.get())
                                                                        .on_press(move || {
                                                                            flash_error.set(String::new());
                                                                            step.set(2);
                                                                        })
                                                                        .child(control().child(text(move || i18n::tr(locale, "flasher.back_unlock")).text_size(px(11.5)))),
                                                                )
                                                                .child(
                                                                    button()
                                                                        .disabled(move || downloading.get())
                                                                        .on_press(move || retry())
                                                                        .child(control().child(text(move || i18n::tr(locale, "flasher.retry_now")).text_size(px(11.5)))),
                                                                ),
                                                        )
                                                },
                                            ))
                                    },
                                ))
                                // Step 4: Done!
                                .child(when(
                                    move || step.get() == 4,
                                    move || {
                                        let close_done = close_done.clone();
                                        let close_to_ble = close_to_ble.clone();
                                        let is_wifi = match source.get() {
                                            SelectedSource::Wifi282115 => true,
                                            SelectedSource::Bluetooth337784 => false,
                                            SelectedSource::LocalBin => local_is_wifi.get(),
                                        };
                                        view()
                                            .gap_3()
                                            .child(
                                                view()
                                                    .p_3()
                                                    .gap_2()
                                                    .rounded_md()
                                                    .bg(rgb(0xedf7f4))
                                                    .border_1()
                                                    .border_color(rgb(0xb8ddd4))
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.success_title"))
                                                            .text_size(px(14.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(MINT)),
                                                    )
                                                    .child(
                                                        text(move || i18n::tr(locale, "flasher.success_step1"))
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(INK)),
                                                    )
                                                    .child(when(
                                                        move || is_wifi,
                                                        move || {
                                                            text(move || i18n::tr(locale, "flasher.success_wifi_step2"))
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(MUTED))
                                                        },
                                                    ))
                                                    .child(when(
                                                        move || !is_wifi,
                                                        move || {
                                                            text(move || i18n::tr(locale, "flasher.success_bt_step2"))
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(MUTED))
                                                        },
                                                    )),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .justify_end()
                                                    .gap_2()
                                                    .child(
                                                        button()
                                                            .on_press(move || close_done())
                                                            .child(control().child(text(move || i18n::tr(locale, "flasher.done_close")).text_size(px(12.0)))),
                                                    )
                                                    .child(when(
                                                        move || is_wifi,
                                                        move || {
                                                            let go_ble = close_to_ble.clone();
                                                            button()
                                                                .on_press(move || {
                                                                    go_ble();
                                                                    ble_wizard.set(true);
                                                                })
                                                                .child(
                                                                    view()
                                                                        .px_4()
                                                                        .py_1()
                                                                        .rounded_md()
                                                                        .bg(rgb(MINT))
                                                                        .child(
                                                                            text(move || i18n::tr(locale, "flasher.next_ble_setup"))
                                                                                .text_size(px(12.0))
                                                                                .font_weight(FontWeight::MEDIUM)
                                                                                .text_color(rgb(0xffffff)),
                                                                        ),
                                                                )
                                                        },
                                                    )),
                                            )
                                    },
                                )),
                        ),
                )
        },
    )
}

fn trigger_verify(shared: Arc<Mutex<VerifyWorkerState>>) {
    {
        let mut guard = shared.lock().unwrap();
        if guard.checking {
            return;
        }
        guard.checking = true;
        guard.error = None;
        guard.report = None;
    }
    std::thread::spawn(move || {
        let res = verify_oem_controller();
        let mut guard = shared.lock().unwrap();
        guard.checking = false;
        match res {
            Ok(rep) => guard.report = Some(rep),
            Err(err) => guard.error = Some(format!("{err:#}")),
        }
    });
}
