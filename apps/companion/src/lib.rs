mod adapter_update_modal;
mod adapter_updater;
mod app_update_modal;
mod app_updater;
mod asr;
mod asr_stream;
mod attest_client;
mod behaviors;
mod commercial_plugins;
mod desktop;
mod diag_log;
mod dictation;
mod flasher_modal;
mod gamepad_profile_modal;
mod i18n;
mod laser_overlay;
mod llm;
mod mapping;
mod mapping_page;
pub mod network;
mod obsidian;
mod orchestrator;
mod pages;
mod presenter;
mod presenter_ui;
mod statistics;
mod voxtmini;

use base64::Engine;
use nsh_base::{button, dialog, tooltip};
#[cfg(target_os = "macos")]
use nsh_core::desktop::{TitleBarOptions, TitleBarStyle};
use nsh_core::desktop::{WindowAttributes, WindowFrame, WindowKind, WindowPosition};
use nsh_core::element::desktop::{
    MenuItem, current_window, on_app_quit, open_window, quit, set_tray, tray,
    window as desktop_window,
};
use nsh_core::element::{ImageSrc, image};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;

use std::time::Duration;

#[native_module("wave-companion/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

fn update_tray(
    wave_mark: ImageSrc,
    active: commercial_plugins::ActiveProfile,
    commands: tokio::sync::mpsc::UnboundedSender<network::Command>,
) {
    let basic_label = format!(
        "{} {}",
        if active == commercial_plugins::ActiveProfile::BasicRemote {
            "✓"
        } else {
            " "
        },
        i18n::t("plugins.basic_remote_btn")
    );
    let presenter_label = format!(
        "{} {}",
        if active == commercial_plugins::ActiveProfile::PresenterPro {
            "✓"
        } else {
            " "
        },
        i18n::t("plugins.presenter_pro_tab")
    );
    let basic_cmds = commands.clone();
    let basic_mark = wave_mark.clone();
    let presenter_cmds = commands.clone();
    let presenter_mark = wave_mark.clone();
    set_tray(
        tray()
            .icon(wave_mark)
            .tooltip(i18n::t("tray.tooltip"))
            .menu([
                MenuItem::new(i18n::t("tray.open")).on_select(move || {
                    desktop::set_dock_visible(true);
                    let _ = open_window(desktop_window().id("main"));
                }),
                MenuItem::new(basic_label).on_select(move || {
                    let _ = basic_cmds.send(network::Command::SetActiveProfile(
                        commercial_plugins::ActiveProfile::BasicRemote,
                    ));
                    update_tray(
                        basic_mark.clone(),
                        commercial_plugins::ActiveProfile::BasicRemote,
                        basic_cmds.clone(),
                    );
                }),
                MenuItem::new(presenter_label).on_select(move || {
                    let _ = presenter_cmds.send(network::Command::SetActiveProfile(
                        commercial_plugins::ActiveProfile::PresenterPro,
                    ));
                    update_tray(
                        presenter_mark.clone(),
                        commercial_plugins::ActiveProfile::PresenterPro,
                        presenter_cmds.clone(),
                    );
                }),
                MenuItem::new(i18n::t("tray.quit")).on_select(quit),
            ]),
    );
}

fn pad_badge(letter: &'static str, bg_hex: u32) -> impl IntoElement {
    view()
        .w(px(19.0))
        .h(px(19.0))
        .rounded_full()
        .bg(rgb(bg_hex))
        .items_center()
        .justify_center()
        .child(
            text(letter)
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(0xffffff)),
        )
}

#[component]
pub fn App() -> impl IntoElement {
    obsidian::init_config();
    let show_onboarding = Storage::get_item("onboarding.wifi282115.seen").is_none();
    let locale = if show_onboarding {
        let detected = i18n::detect_system_locale();
        i18n::set_locale(detected);
        signal(detected)
    } else {
        signal(i18n::init_locale())
    };
    let page = signal(0usize);
    let flash_wizard = signal(false);
    let onboarding_open = signal(show_onboarding);
    voxtmini::init_selected_mic(Storage::get_item(voxtmini::STORAGE_SELECTED_MIC));
    let log_drawer_open = signal(false);

    // Single-instance & Dock/Finder reopen: bring main window back even if hidden to tray.
    nsh_core::element::desktop::on_reopen(move || {
        desktop::set_dock_visible(true);
        let _ = open_window(desktop_window().id("main"));
    });
    spawn(async move {
        loop {
            let _ = next_second_instance().await;
            desktop::set_dock_visible(true);
            let _ = open_window(desktop_window().id("main"));
        }
    });
    let log_ver = signal(0u64);
    let last_show_seq = signal(0u64);
    let mapping_dirty = signal(false);
    let mapping_notice = signal(String::new());
    let update_notice = signal(String::new());
    let mut window_attributes = WindowAttributes::default();
    window_attributes.close_on_press = Some(false);
    window_attributes.min_size = Some(Some(Size::new(px(1020.0), px(635.0))));
    #[cfg(target_os = "macos")]
    {
        let mut title_bar = TitleBarOptions::default();
        title_bar.style = TitleBarStyle::Hidden;
        title_bar.height = Some(px(38.0));
        title_bar.controls_offset = Some(Point::new(px(14.0), px(12.0)));
        window_attributes.title_bar = Some(title_bar);
    }
    let tray_png =
        base64::engine::general_purpose::STANDARD.encode(include_bytes!("../assets/menubar.png"));
    let wave_mark = ImageSrc::from(format!("data:image/png;base64,{tray_png}"));
    let about_mark = wave_mark.clone();
    let tray_mark = wave_mark.clone();
    let provider = signal({
        let raw = std::env::var("WAVE_ASR_PROVIDER")
            .ok()
            .or_else(|| Storage::get_item("asr.provider"))
            .unwrap_or_else(|| asr::default_provider().id.into());
        asr::provider_by_id(&raw).id.to_owned()
    });
    let endpoint = signal({
        let current = asr::provider_by_id(&provider.get());
        std::env::var("WAVE_ASR_URL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                Storage::get_item(&asr::endpoint_storage_key(current.id))
                    .filter(|value| !value.trim().is_empty())
            })
            .or_else(|| {
                current
                    .is_custom
                    .then(|| Storage::get_item("asr.endpoint"))
                    .flatten()
                    .filter(|value| !value.trim().is_empty())
            })
            .unwrap_or_else(|| current.default_endpoint.into())
    });
    let asr_model = signal({
        let current = asr::provider_by_id(&provider.get());
        std::env::var("WAVE_ASR_MODEL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                Storage::get_item(&asr::model_storage_key(current.id))
                    .filter(|value| !value.trim().is_empty())
            })
            .unwrap_or_else(|| current.default_model.into())
    });
    let api_key = signal(
        std::env::var("WAVE_ASR_API_KEY")
            .ok()
            .or_else(|| {
                let current = asr::provider_by_id(&provider.get());
                asr::stored_api_key(current.id)
            })
            .unwrap_or_default(),
    );
    let app_id = signal({
        let current = asr::provider_by_id(&provider.get());
        Storage::get_item(&asr::app_id_storage_key(current.id)).unwrap_or_default()
    });
    let language = signal(std::env::var("WAVE_ASR_LANGUAGE").ok().unwrap_or_default());
    let dictation = dictation::Dictation::start(
        asr::Target {
            provider: provider.get(),
            endpoint: endpoint.get(),
            model: asr_model.get(),
            api_key: api_key.get(),
            app_id: app_id.get(),
        },
        language.get(),
    );
    let worker = network::start_for_desktop(Some(dictation.clone()));
    let shutdown_tx = worker.commands.clone();
    on_app_quit(move || {
        let tx = shutdown_tx.clone();
        async move {
            mapping::pause(true);
            laser_overlay::set_box_active(false);
            laser_overlay::set_active(false);
            let (done, rx) = tokio::sync::oneshot::channel();
            if tx.send(network::Command::Shutdown(done)).is_ok() {
                let _ = tokio::time::timeout(Duration::from_secs(1), rx).await;
            }
        }
    });
    let panel = signal(
        None::<(
            String,
            dictation::Phase,
            Option<String>,
            dictation::DeliveryTarget,
        )>,
    );
    let draft_text = signal(String::new());
    let dictation_notice = signal(String::new());
    let overlay_font_size = signal(
        Storage::get_item("overlay.font_size")
            .and_then(|s| s.parse::<f32>().ok())
            .map(|v| v.clamp(14.0, 36.0))
            .unwrap_or(18.0),
    );
    let poll = dictation.clone();
    let overlay_commands = worker.commands.clone();
    let model = signal(network::ViewState::default());
    let active_profile = signal(commercial_plugins::ActiveProfile::BasicRemote);
    let official_entitlement = signal(commercial_plugins::EntitlementContext::default());
    let shared = worker.state;
    if Storage::get_item("behaviors.cleaned_defaults_v1").is_none() {
        behaviors::remove_default_examples();
        let _ = Storage::set_item("behaviors.cleaned_defaults_v1", "1");
    }
    mapping::start(shared.clone(), dictation.clone(), worker.commands.clone());
    presenter::set_rumble_sender(worker.commands.clone());
    let tray_cmds_init = worker.commands.clone();
    update_tray(
        wave_mark.clone(),
        commercial_plugins::ActiveProfile::BasicRemote,
        tray_cmds_init,
    );
    let tray_mark_interval = wave_mark.clone();
    let tray_cmds_interval = worker.commands.clone();
    let last_tray_profile = signal(commercial_plugins::ActiveProfile::BasicRemote);
    set_interval(Duration::from_millis(150), move || {
        let (next, upd) = {
            let view = shared.lock().unwrap();
            let upd = poll.update_desktop(view.active_bridge.as_deref());
            (view.clone(), upd)
        };
        if next.active_profile != last_tray_profile.get() {
            last_tray_profile.set(next.active_profile);
            update_tray(
                tray_mark_interval.clone(),
                next.active_profile,
                tray_cmds_interval.clone(),
            );
        }
        if upd.rumble {
            let _ = overlay_commands.send(network::Command::Rumble {
                left: 40,
                right: 80,
                duration_ms: 120,
            });
        }
        if next.show_window_seq != last_show_seq.get() {
            last_show_seq.set(next.show_window_seq);
            desktop::set_dock_visible(true);
            let _ = open_window(desktop_window().id("main"));
        }
        if log_drawer_open.get() {
            let v = diag_log::version();
            if v != log_ver.get() {
                log_ver.set(v);
            }
        }
        let draft_value = upd
            .draft
            .as_ref()
            .map(|draft| draft.text.as_str())
            .unwrap_or_default();
        if draft_text.get() != draft_value {
            draft_text.set(draft_value.to_owned());
        }
        let summary = upd.draft.map(|draft| {
            (
                draft.id().to_owned(),
                draft.phase.clone(),
                draft.target_name().map(str::to_owned),
                draft.delivery,
            )
        });
        if summary != panel.get() {
            log::info!(
                "dictation-preview panel changed: is_some={}",
                summary.is_some()
            );
            panel.set(summary);
        }
        if upd.notice != dictation_notice.get() {
            dictation_notice.set(upd.notice);
        }
        if next.active_profile != active_profile.get() {
            active_profile.set(next.active_profile);
        }
        let next_ent = commercial_plugins::EntitlementContext {
            official_adapter_verified: next.official_adapter_verified,
            official_adapter_mac: next.official_adapter_mac.clone(),
            official_adapter_batch_id: next.official_adapter_batch_id.clone(),
            paid_license_token: None,
        };
        if next_ent != official_entitlement.get() {
            official_entitlement.set(next_ent);
        }
        if next != model.get() {
            model.set(next);
        }
    });
    let fw_update_shared = std::sync::Arc::new(std::sync::Mutex::new(
        adapter_updater::AdapterUpdateState::default(),
    ));
    adapter_updater::spawn_periodic_checker(fw_update_shared.clone());
    let fw_update = signal(adapter_updater::AdapterUpdateState::default());

    let app_update_shared =
        std::sync::Arc::new(std::sync::Mutex::new(app_updater::AppUpdateState::default()));
    app_updater::spawn_periodic_checker(app_update_shared.clone());
    let app_update = signal(app_updater::AppUpdateState::default());

    set_interval(Duration::from_millis(250), {
        let shared = fw_update_shared.clone();
        let app_shared = app_update_shared.clone();
        move || {
            let next_fw = shared.lock().unwrap().clone();
            if next_fw != fw_update.get() {
                fw_update.set(next_fw);
            }
            let (next_app, restart) = {
                let mut state = app_shared.lock().unwrap();
                let restart = state.poll_restart(std::time::Instant::now());
                (state.clone(), restart)
            };
            if next_app != app_update.get() {
                app_update.set(next_app);
            }
            if let Some(executable) = restart {
                match app_updater::launch_after_exit(&executable) {
                    Ok(()) => quit(),
                    Err(error) => {
                        log::error!("Could not restart Wave Companion after updating: {error}");
                        app_shared.lock().unwrap().restart_failed();
                    }
                }
            }
        }
    });
    let adapter_commands = worker.commands.clone();
    let main_title = std::env::var("WAVE_COMPANION_PROFILE")
        .map(|profile| format!("Stadia Wave Companion · {profile}"))
        .unwrap_or_else(|_| "Stadia Wave Companion".to_owned());
    desktop_window()
        .id("main")
        .kind(WindowKind::Normal)
        .title(main_title)
        .default_size(Size::new(px(1020.0), px(635.0)))
        .default_position(WindowPosition::Center)
        .attributes(window_attributes)
        .content(move || {
            let window = current_window();
            let hide_window = window.clone();
            window.on_close_press(move |_| hide_window.hide());
            let dock_visible = computed({
                let window = window.clone();
                move || {
                    window
                        .state()
                        .is_none_or(|state| state.visible || state.minimized)
                }
            });
            effect(move || desktop::set_dock_visible(dock_visible.get()));
            // The content renders again whenever the window reopens, so the
            // values the nested closures take by move are cloned each render.
            let wave_mark = wave_mark.clone();
            let adapter_commands = adapter_commands.clone();
            let dictation = dictation.clone();
            let about_mark = about_mark.clone();
            let onboarding_mark = about_mark.clone();
            let fw_update_shared = fw_update_shared.clone();
            let app_update_shared = app_update_shared.clone();
            let app_update_open = signal(false);
            view()
                .flex_1()
                .bg(rgb(pages::SURFACE))
                .text_color(rgb(pages::INK))
                .child(
                    desktop_window()
                        .id("dictation-preview")
                        .kind(WindowKind::Panel)
                        .title("Stadia Wave")
                        .default_size(Size::new(px(600.0), px(284.0)))
                        .default_position(WindowPosition::Center)
                        .attributes({
                            let mut attributes = WindowAttributes::default();
                            attributes.activate = Some(false);
                            attributes.focusable = Some(false);
                            attributes.resizable = Some(false);
                            attributes.closable = Some(false);
                            attributes
                        })
                        .open(move || {
                            panel.get().is_some()
                                || (model.get().recording.is_some()
                                    && provider.get() != asr::VOXTMINI_ID)
                        })
                        .content({
                            let actions = dictation.clone();
                            move || {
                                let window = current_window();
                                effect(move || {
                                    let displays = nsh_core::element::desktop::displays();
                                    let display = desktop::focused_display(&displays)
                                        .or_else(|| displays.iter().find(|display| display.primary));
                                    if let Some(display) = display {
                                        let bounds = display.visible_bounds;
                                        window.set_bounds(WindowFrame {
                                            x: Some(bounds.origin.x + (bounds.size.width - px(600.0)).max(px(0.0)) / 2.0),
                                            y: Some(bounds.origin.y),
                                            ..WindowFrame::default()
                                        });
                                    }
                                });
                                let paste = actions.clone();
                                let switch_target = actions.clone();
                                let discard = actions.clone();
                                let discard_close = actions.clone();
                                let retry = actions.clone();
                                view()
                                    .flex_1()
                                    .p_4()
                                    .gap_2()
                                    .bg(rgb(0xf7f9f6))
                                    .text_color(rgb(0x202b28))
                                    .child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                text(move || {
                                                    let _ = locale.get();
                                                    match panel.get() {
                                                        Some((_, dictation::Phase::Ready, _, _)) => {
                                                            String::new()
                                                        }
                                                        Some((_, dictation::Phase::Error(_), _, _)) => {
                                                            i18n::tr(locale, "overlay.transcribe_failed")
                                                        }
                                                        Some(_) => i18n::tr(locale, "overlay.transcribing"),
                                                        None => i18n::tr(locale, "overlay.recording"),
                                                    }
                                                })
                                                .text_size(px(13.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(0x52635e)),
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
                                                            .rounded_md()
                                                            .bg(rgb(0xe4f1ee))
                                                            .child(
                                                                text(move || {
                                                                    let _ = locale.get();
                                                                    match panel.get() {
                                                                        Some((_, _, _, dictation::DeliveryTarget::Obsidian)) => {
                                                                            let cfg = obsidian::load_config();
                                                                            let vault = if cfg.vault.trim().is_empty() {
                                                                                i18n::tr(locale, "obsidian.active_vault")
                                                                            } else {
                                                                                cfg.vault
                                                                            };
                                                                            i18n::tfr(locale, "overlay.target_obsidian", &[("vault", &vault)])
                                                                        }
                                                                        Some((_, _, Some(app_name), dictation::DeliveryTarget::Paste)) => {
                                                                            i18n::tfr(locale, "overlay.target_app", &[("app", &app_name)])
                                                                        }
                                                                        Some((_, _, None, dictation::DeliveryTarget::Paste)) => {
                                                                            i18n::tr(locale, "overlay.target_none")
                                                                        }
                                                                        None => String::new(),
                                                                    }
                                                                })
                                                                .text_size(px(12.0))
                                                                .text_color(rgb(0x1f3a36)),
                                                            ),
                                                    )
                                                    .child(
                                                        button()
                                                            .px_2()
                                                            .py_1()
                                                            .on_press(move || {
                                                                let next = (overlay_font_size.get() - 2.0).clamp(14.0, 36.0);
                                                                overlay_font_size.set(next);
                                                                let _ = Storage::set_item("overlay.font_size", format!("{next:.0}"));
                                                            })
                                                            .child(text("A-").text_size(px(11.0))),
                                                    )
                                                    .child(
                                                        button()
                                                            .px_2()
                                                            .py_1()
                                                            .on_press(move || {
                                                                let next = (overlay_font_size.get() + 2.0).clamp(14.0, 36.0);
                                                                overlay_font_size.set(next);
                                                                let _ = Storage::set_item("overlay.font_size", format!("{next:.0}"));
                                                            })
                                                            .child(text("A+").text_size(px(11.0))),
                                                    )
                                                    .child(
                                                        button()
                                                            .w(px(24.0))
                                                            .h(px(24.0))
                                                            .rounded_full()
                                                            .items_center()
                                                            .justify_center()
                                                            .on_press(move || {
                                                                if let Some((id, _, _, _)) = panel.get() {
                                                                    discard_close.discard(&id);
                                                                }
                                                            })
                                                            .child(
                                                                text("✕")
                                                                    .text_size(px(12.0))
                                                                    .text_color(rgb(0x52635e)),
                                                            ),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        view()
                                            .relative()
                                            .flex_1()
                                            .child(
                                                scroll().flex_1().pb(px(52.0)).pr_2().child(
                                                    text(move || match panel.get() {
                                                        Some((
                                                            _,
                                                            dictation::Phase::Error(error),
                                                            _,
                                                            _,
                                                        )) => error,
                                                        _ => draft_text.get(),
                                                    })
                                                    .text_size(move || px(overlay_font_size.get()))
                                                    .text_color(rgb(0x202b28)),
                                                ),
                                            )
                                            .child(when(
                                                move || {
                                                    !dictation_notice.get().trim().is_empty()
                                                        || matches!(
                                                            panel.get(),
                                                            Some((
                                                                _,
                                                                dictation::Phase::Error(_),
                                                                _,
                                                                _
                                                            ))
                                                        )
                                                },
                                                move || {
                                                    let retry = retry.clone();
                                                    view()
                                                        .absolute()
                                                        .bottom_0()
                                                        .left_0()
                                                        .max_w(px(360.0))
                                                        .px_2()
                                                        .py_1()
                                                        .rounded_md()
                                                        .bg(rgba(0xf7f9f6e6))
                                                        .border_1()
                                                        .border_color(rgba(0xdde8e4cc))
                                                        .gap_1()
                                                        .child(when(
                                                            move || {
                                                                matches!(
                                                                    panel.get(),
                                                                    Some((
                                                                        _,
                                                                        dictation::Phase::Error(_),
                                                                        _,
                                                                        _
                                                                    ))
                                                                )
                                                            },
                                                            move || {
                                                                let retry = retry.clone();
                                                                button()
                                                                    .px_2()
                                                                    .py_1()
                                                                    .on_press(move || {
                                                                        if let Some((id, _, _, _)) =
                                                                            panel.get()
                                                                        {
                                                                            retry.retry(&id);
                                                                        }
                                                                    })
                                                                    .child(
                                                                        text(move || {
                                                                            i18n::tr(
                                                                                locale,
                                                                                "overlay.retry",
                                                                            )
                                                                        })
                                                                        .text_size(px(12.0)),
                                                                    )
                                                            },
                                                        ))
                                                        .child(
                                                            text(move || dictation_notice.get())
                                                                .text_size(px(12.0))
                                                                .text_color(rgb(0xb91c1c)),
                                                        )
                                                },
                                            ))
                                            .child(
                                                // Translucent floating Stadia diamond cluster (Top: Y, Right: B, Bottom: A)
                                                view()
                                                    .absolute()
                                                    .bottom_0()
                                                    .right_0()
                                                    .p_2()
                                                    .gap_1()
                                                    .items_start()
                                                    .rounded_lg()
                                                    .bg(rgba(0xf7f9f6d9))
                                                    .border_1()
                                                    .border_color(rgba(0xdde8e4cc))
                                                    .child(
                                                        button()
                                                            .px_2()
                                                            .py_1()
                                                            .rounded_md()
                                                            .on_press(move || {
                                                                if let Some((id, _, _, _)) = panel.get() {
                                                                    switch_target.toggle_delivery(&id);
                                                                }
                                                            })
                                                            .child(
                                                                view()
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .gap_1()
                                                                    .child(pad_badge("Y", 0xd97706))
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "overlay.switch_target"))
                                                                            .text_size(px(12.5)),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        view().pl(px(48.0)).child(
                                                            button()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .on_press(move || {
                                                                    if let Some((id, _, _, _)) =
                                                                        panel.get()
                                                                    {
                                                                        discard.discard(&id);
                                                                    }
                                                                })
                                                                .child(
                                                                    view()
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .gap_1()
                                                                        .child(pad_badge(
                                                                            "B", 0xdc2626,
                                                                        ))
                                                                        .child(
                                                                            text(move || {
                                                                                i18n::tr(
                                                                                    locale,
                                                                                    "overlay.discard",
                                                                                )
                                                                            })
                                                                            .text_size(px(12.5)),
                                                                        ),
                                                                ),
                                                        ),
                                                    )
                                                    .child(
                                                        button()
                                                            .px_2()
                                                            .py_1()
                                                            .rounded_md()
                                                            .on_press(move || {
                                                                if let Some((id, _, _, _)) = panel.get() {
                                                                    paste.confirm(&id);
                                                                }
                                                            })
                                                            .child(
                                                                view()
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .gap_1()
                                                                    .child(pad_badge("A", 0x16a34a))
                                                                    .child(
                                                                        text(move || {
                                                                            let _ = locale.get();
                                                                            match panel.get() {
                                                                                Some((_, _, _, dictation::DeliveryTarget::Obsidian)) => {
                                                                                    i18n::tr(locale, "overlay.append_obsidian")
                                                                                }
                                                                                _ => i18n::tr(locale, "overlay.paste"),
                                                                            }
                                                                        })
                                                                        .text_size(px(12.5)),
                                                                    ),
                                                            ),
                                                    ),
                                            ),
                                    )
                            }
                        }),
                )
                .child(
                    view()
                        .flex_row()
                        .flex_1()
                        .child(
                            view()
                                .w(px(150.0))
                                .flex_none()
                                .p_3()
                                .pt_2()
                                .gap_1()
                                .bg(rgb(0xe4f1ee))
                                .text_color(rgb(pages::INK))
                                .child(
                                    // Draggable top strip so macOS traffic lights float cleanly on the sidebar
                                    view()
                                        .h(px(if cfg!(target_os = "macos") { 28.0 } else { 8.0 }))
                                        .w_full()
                                        .window_drag(true),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .items_start()
                                        .gap_2()
                                        .px_1()
                                        .pb_4()
                                        .window_drag(true)
                                        .child(
                                            image(wave_mark)
                                                .w(px(20.0))
                                                .h(px(20.0))
                                                .mt_1()
                                                .flex_none(),
                                        )
                                        .child(
                                            view()
                                                .child(
                                                    text("Stadia Wave")
                                                        .text_size(px(14.5))
                                                        .font_weight(FontWeight::SEMIBOLD),
                                                )
                                                .child(
                                                    text("Companion")
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(pages::MUTED)),
                                                ),
                                        ),
                                )
                                .children(
                                    ["nav.overview", "nav.plugins", "nav.settings", "nav.about"]
                                        .into_iter()
                                        .enumerate()
                                        .map(|(index, label_key)| {
                                            button()
                                                .selected(move || page.get() == index)
                                                .on_press(move || {
                                                    if page.get() == 1
                                                        && mapping_dirty.get()
                                                        && index != 1
                                                    {
                                                        mapping_notice.set(
                                                            i18n::t("nav.unsaved_notice").into(),
                                                        );
                                                    } else {
                                                        page.set(index);
                                                    }
                                                })
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .px_2()
                                                        .h(px(34.0))
                                                        .rounded_md()
                                                        .bg(move || {
                                                            rgb(if page.get() == index {
                                                                0xc8e6df
                                                            } else {
                                                                0xe4f1ee
                                                            })
                                                        })
                                                        .child(dynamic(move || {
                                                            pages::nav_icon(
                                                                index,
                                                                page.get() == index,
                                                            )
                                                        }))
                                                        .child(
                                                            text(move || i18n::tr(locale, label_key))
                                                                .text_size(px(13.0)),
                                                        ),
                                                )
                                        })
                                        .collect::<Vec<_>>(),
                                )
                                .child(view().flex_1())
                                .child(
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .gap_1()
                                        .p_1()
                                        .rounded_md()
                                        .bg(rgb(0xd7e8e3))
                                        .children(
                                            i18n::Locale::ALL
                                                .iter()
                                                .copied()
                                                .map(|loc| {
                                                    let tray_mark = tray_mark.clone();
                                                    let tray_cmds = adapter_commands.clone();
                                                    button()
                                                        .flex_1()
                                                        .on_press(move || {
                                                            if locale.get() != loc {
                                                                i18n::set_locale(loc);
                                                                locale.set(loc);
                                                                update_tray(
                                                                    tray_mark.clone(),
                                                                    model.get().active_profile,
                                                                    tray_cmds.clone(),
                                                                );
                                                            }
                                                        })
                                                        .child(
                                                            view()
                                                                .h(px(24.0))
                                                                .items_center()
                                                                .justify_center()
                                                                .rounded_sm()
                                                                .bg(move || {
                                                                    rgb(if locale.get() == loc {
                                                                        0xffffff
                                                                    } else {
                                                                        0xd7e8e3
                                                                    })
                                                                })
                                                                .child(
                                                                    text(loc.short_label())
                                                                        .text_size(px(11.0))
                                                                        .text_color(move || {
                                                                            rgb(if locale.get() == loc {
                                                                                pages::INK
                                                                            } else {
                                                                                pages::MUTED
                                                                            })
                                                                        }),
                                                                ),
                                                        )
                                                })
                                                .collect::<Vec<_>>(),
                                        ),
                                )
                                .child(
                                    view()
                                        .flex_row()
                                        .gap_2()
                                        .items_center()
                                        .justify_between()
                                        .px_1()
                                        .pt_2()
                                        .child(
                                            text(move || {
                                                let _ = locale.get();
                                                if let Some(rel) = app_update.get().latest {
                                                    i18n::tfr(locale, "nav.new_version", &[("ver", &rel.version.to_string())])
                                                } else {
                                                    concat!("v", env!("CARGO_PKG_VERSION")).into()
                                                }
                                            })
                                            .text_size(px(11.0))
                                            .text_color(move || {
                                                rgb(if app_update.get().is_update_available() {
                                                    0xc2410c
                                                } else {
                                                    pages::MUTED
                                                })
                                            }),
                                        )
                                        .child(
                                            button()
                                                .on_press({
                                                    let s = app_update_shared.clone();
                                                    move || {
                                                        if app_update.get().latest.is_none() {
                                                            app_updater::trigger_check_now(
                                                                s.clone(),
                                                            );
                                                        }
                                                        app_update_open.set(true);
                                                    }
                                                })
                                                .child(
                                                    view()
                                                        .w(px(24.0))
                                                        .h(px(24.0))
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded_md()
                                                        .bg(move || {
                                                            rgb(if app_update
                                                                .get()
                                                                .is_update_available()
                                                            {
                                                                0xffedd5
                                                            } else {
                                                                0xd7e8e3
                                                            })
                                                        })
                                                        .tooltip(
                                                            tooltip().delay(180.0).child(
                                                                view()
                                                                    .px_2()
                                                                    .py_1()
                                                                    .rounded_md()
                                                                    .bg(rgb(0x1f2d2a))
                                                                    .text_color(rgb(0xf4f8f7))
                                                                    .text_size(px(11.5))
                                                                    .child(text(move || i18n::tr(locale, "nav.check_update"))),
                                                            ),
                                                        )
                                                        .child(pages::update_icon()),
                                                ),
                                        ),
                                ),
                        )
                        .child(
                            view()
                                .flex_1()
                                .child(when(
                                    move || page.get() == 0,
                                    {
                                        let overview_commands = adapter_commands.clone();
                                        move || {
                                            pages::overview(
                                                locale,
                                                model,
                                                provider,
                                                endpoint,
                                                page,
                                                overview_commands.clone(),
                                                fw_update,
                                                fw_update_shared.clone(),
                                                flash_wizard,
                                            )
                                        }
                                    },
                                ))
                                .child(when(
                                    move || page.get() == 1,
                                    {
                                        let mapping_commands = adapter_commands.clone();
                                        move || {
                                            view()
                                                .flex_1()
                                                .min_h(px(0.0))
                                                .p_5()
                                                .child(mapping_page::page(
                                                    locale,
                                                    model,
                                                    active_profile,
                                                    official_entitlement,
                                                    page,
                                                    log_drawer_open,
                                                    mapping_dirty,
                                                    mapping_notice,
                                                    mapping_commands.clone(),
                                                ))
                                        }
                                    },
                                ))
                                .child(when(
                                    move || page.get() == 2 || page.get() == 3,
                                    move || {
                                        let settings_dictation = dictation.clone();
                                        let about_icon = about_mark.clone();
                                        scroll().flex_1().child(
                                            view()
                                                .p_5()
                                                .gap_4()
                                                .child(when(
                                                    move || page.get() == 2,
                                                    move || {
                                                        view()
                                                            .gap_4()
                                                            .child(pages::asr_settings(
                                                                locale,
                                                                model,
                                                                provider,
                                                                endpoint,
                                                                asr_model,
                                                                api_key,
                                                                app_id,
                                                                language,
                                                                settings_dictation.clone(),
                                                            ))
                                                            .child(pages::rule())
                                                            .child(pages::llm_settings(locale))
                                                    },
                                                ))
                                                .child(when(
                                                    move || page.get() == 3,
                                                    move || {
                                                        pages::about(
                                                            locale,
                                                            about_icon.clone(),
                                                            update_notice,
                                                        )
                                                    },
                                                )),
                                        )
                                    },
                                )),
                        )
                        .child(app_update_modal::modal(
                            locale,
                            app_update_open,
                            app_update,
                            app_update_shared.clone(),
                        ))
                        .child(when(
                            move || onboarding_open.get(),
                            {
                                let onboarding_icon = onboarding_mark.clone();
                                let onboarding_tray_mark = onboarding_mark.clone();
                                move || {
                                    let tray_mark_for_lang = onboarding_tray_mark.clone();
                                    let close_onboarding = move || {
                                        let _ = Storage::set_item("onboarding.wifi282115.seen", "1");
                                        onboarding_open.set(false);
                                    };
                                    dialog()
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
                                                        .bg(rgb(pages::SURFACE))
                                                        .border_1()
                                                        .border_color(rgb(0xd5e2de))
                                                        .shadow_lg()
                                                        .text_color(rgb(pages::INK))
                                                        .child(
                                                            view()
                                                                .flex_row()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap_3()
                                                                .child(
                                                                    view()
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .gap_3()
                                                                        .child(
                                                                            view()
                                                                                .w(px(36.0))
                                                                                .h(px(36.0))
                                                                                .rounded_lg()
                                                                                .bg(rgb(0xe8f3f0))
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .child(
                                                                                    image(onboarding_icon.clone())
                                                                                        .w(px(22.0))
                                                                                        .h(px(22.0)),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            text(move || i18n::tr(locale, "onboarding.title"))
                                                                                .text_size(px(16.0))
                                                                                .font_weight(FontWeight::SEMIBOLD),
                                                                        ),
                                                                )
                                                                .child(
                                                                    view()
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .gap_1()
                                                                        .p_1()
                                                                        .rounded_md()
                                                                        .bg(rgb(0xe4f1ee))
                                                                        .children(
                                                                            i18n::Locale::ALL
                                                                                .iter()
                                                                                .copied()
                                                                                .map(|loc| {
                                                                                    let tray_mark = tray_mark_for_lang.clone();
                                                                                    let tray_cmds = adapter_commands.clone();
                                                                                    button()
                                                                                        .on_press(move || {
                                                                                            if locale.get() != loc {
                                                                                                i18n::set_locale(loc);
                                                                                                locale.set(loc);
                                                                                                update_tray(
                                                                                                    tray_mark.clone(),
                                                                                                    model.get().active_profile,
                                                                                                    tray_cmds.clone(),
                                                                                                );
                                                                                            }
                                                                                        })
                                                                                        .child(
                                                                                            view()
                                                                                                .px_2()
                                                                                                .h(px(22.0))
                                                                                                .items_center()
                                                                                                .justify_center()
                                                                                                .rounded_sm()
                                                                                                .bg(move || {
                                                                                                    rgb(if locale.get() == loc {
                                                                                                        0xffffff
                                                                                                    } else {
                                                                                                        0xe4f1ee
                                                                                                    })
                                                                                                })
                                                                                                .child(
                                                                                                    text(loc.short_label())
                                                                                                        .text_size(px(10.5))
                                                                                                        .text_color(move || {
                                                                                                            rgb(if locale.get() == loc {
                                                                                                                pages::INK
                                                                                                            } else {
                                                                                                                pages::MUTED
                                                                                                            })
                                                                                                        }),
                                                                                                ),
                                                                                        )
                                                                                })
                                                                                .collect::<Vec<_>>(),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(pages::controller_quick_guide(
                                                            locale,
                                                            pages::GuideLabelMode::Stadia,
                                                        ))
                                                        .child(
                                                            text(move || i18n::tr(locale, "onboarding.body"))
                                                                .text_size(px(12.5))
                                                                .text_color(rgb(pages::INK)),
                                                        )
                                                        .child(
                                                            view()
                                                                .flex_row()
                                                                .items_center()
                                                                .justify_end()
                                                                .gap_2()
                                                                .pt_1()
                                                                .child(
                                                                    button()
                                                                        .on_press(move || {
                                                                            close_onboarding();
                                                                            page.set(0);
                                                                            flash_wizard.set(true);
                                                                        })
                                                                        .child(
                                                                            view()
                                                                                .px_4()
                                                                                .py(px(6.0))
                                                                                .rounded_full()
                                                                                .bg(rgb(pages::MINT))
                                                                                .hover(|s| {
                                                                                    s.bg(rgb(0x0f5a4a))
                                                                                })
                                                                                .child(
                                                                                    text(move || i18n::tr(locale, "onboarding.btn_flash"))
                                                                                        .text_size(px(12.0))
                                                                                        .font_weight(FontWeight::MEDIUM)
                                                                                        .text_color(rgb(0xffffff)),
                                                                                ),
                                                                        ),
                                                                ),
                                                        ),
                                                ),
                                        )
                                }
                            },
                        ))
                        .child(when(
                            move || log_drawer_open.get(),
                            move || {
                                let copy_notice = signal(String::new());
                                dialog()
                                    .on_cancel(move || log_drawer_open.set(false))
                                    .child(
                                        view()
                                            .flex_1()
                                            .justify_end()
                                            .pt(px(56.0))
                                            .px_4()
                                            .pb_3()
                                            .bg(rgba(0x17232124))
                                            .child(
                                                view()
                                                    .w_full()
                                                    .flex_1()
                                                    .min_h(px(0.0))
                                                    .p_4()
                                                    .gap_2()
                                                    .rounded_xl()
                                                    .bg(rgb(0xffffff))
                                                    .text_color(rgb(pages::INK))
                                                    .border_1()
                                                    .border_color(rgb(0xd5e2de))
                                                    .shadow_lg()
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
                                                                    .child(
                                                                        text(move || i18n::tr(locale, "diag.title"))
                                                                            .text_size(px(13.0))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(rgb(pages::INK)),
                                                                    )
                                                                    .child(
                                                                        text(move || copy_notice.get())
                                                                            .text_size(px(11.0))
                                                                            .text_color(rgb(pages::MINT)),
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
                                                                                let all = diag_log::format_all();
                                                                                match desktop::copy(&all) {
                                                                                    Ok(()) => copy_notice.set(i18n::t("diag.copied_all").into()),
                                                                                    Err(e) => copy_notice.set(i18n::tf("diag.copy_failed", &[("err", &e.to_string())])),
                                                                                }
                                                                            })
                                                                            .child(
                                                                                view()
                                                                                    .px_2()
                                                                                    .py_1()
                                                                                    .rounded_md()
                                                                                    .bg(rgb(0xf0f4f2))
                                                                                    .child(
                                                                                        text(move || i18n::tr(locale, "diag.copy_all"))
                                                                                            .text_size(px(11.0))
                                                                                            .text_color(rgb(pages::INK)),
                                                                                    ),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        button()
                                                                            .on_press(move || {
                                                                                diag_log::clear();
                                                                                log_ver.set(diag_log::version());
                                                                                copy_notice.set(i18n::t("diag.cleared").into());
                                                                            })
                                                                            .child(
                                                                                view()
                                                                                    .px_2()
                                                                                    .py_1()
                                                                                    .rounded_md()
                                                                                    .bg(rgb(0xf0f4f2))
                                                                                    .child(
                                                                                        text(move || i18n::tr(locale, "diag.clear"))
                                                                                            .text_size(px(11.0))
                                                                                            .text_color(rgb(pages::INK)),
                                                                                    ),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        button()
                                                                            .on_press(move || log_drawer_open.set(false))
                                                                            .child(
                                                                                view()
                                                                                    .px_2()
                                                                                    .py_1()
                                                                                    .rounded_md()
                                                                                    .bg(rgb(pages::MINT))
                                                                                    .child(
                                                                                        text(move || i18n::tr(locale, "diag.collapse"))
                                                                                            .text_size(px(11.0))
                                                                                            .text_color(rgb(0xffffff)),
                                                                                    ),
                                                                            ),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(pages::rule())
                                                    .child(
                                                        scroll().flex_1().min_h(px(0.0)).child(dynamic(move || {
                                                            let _ = log_ver.get();
                                                            let entries = diag_log::snapshot();
                                                            if entries.is_empty() {
                                                                return view().p_2().child(
                                                                    text(move || i18n::tr(locale, "diag.empty"))
                                                                        .text_size(px(11.5))
                                                                        .text_color(rgb(pages::MUTED)),
                                                                );
                                                            }
                                                            view().gap_1().p_1().children(
                                                                entries
                                                                    .into_iter()
                                                                    .rev()
                                                                    .map(|e| {
                                                                        text(format!(
                                                                            "[{}] [{}] {}",
                                                                            e.time, e.tag, e.message
                                                                        ))
                                                                        .text_size(px(11.0))
                                                                        .text_color(rgb(match e.tag {
                                                                            "ERROR" => 0xb91c1c,
                                                                            "TOOL" | "PLUGIN" => 0x0f766e,
                                                                            "LLM" => 0x1d4ed8,
                                                                            _ => pages::INK,
                                                                        }))
                                                                    })
                                                                    .collect::<Vec<_>>(),
                                                            )
                                                        })),
                                                    ),
                                            ),
                                    )
                            },
                        )),
                )
        })
}
