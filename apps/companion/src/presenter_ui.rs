//! Pinned Tabs bar (`Basic Remote` / `Presenter Pro`) with Official vs Promo
//! badge + hover tooltip, and the Presenter Pro v1.1 overlay control panel
//! featuring the visual `L1 + ABXY` diamond slot configurator.

use nsh_base::{SelectEntry, SelectItem, button, select, tooltip};
use nsh_core::{
    element::{Painter, canvas, input},
    prelude::*,
};
use tokio::sync::mpsc;

use crate::{
    commercial_plugins::{
        ActiveProfile, BUILDERCLUB_STORE_URL, EntitlementContext, EntitlementPolicy,
        EntitlementVerdict, PRESENTER_PRO_APP_ID, PRESENTER_PRO_SLUG, evaluate_entitlement,
        now_unix_secs, verify_installed_bundle,
    },
    i18n::{self, Locale},
    network::Command,
    pages,
    presenter::{self, BrowserShortcutPreset, ChordSlot, DeckAppKind, SYSTEM_DEFAULT_BROWSER},
};

const DECK_OPT_KEYNOTE: &str = "__deck_keynote__";
const DECK_OPT_POWERPOINT: &str = "__deck_powerpoint__";
const APP_OPT_UNSET: &str = "__app_unset__";

fn current_verdict(ctx: &EntitlementContext) -> EntitlementVerdict {
    if let Some(Err(err)) = verify_installed_bundle(PRESENTER_PRO_SLUG, PRESENTER_PRO_APP_ID) {
        return EntitlementVerdict::Locked {
            reason: format!("Signed package verification failed: {err}"),
            store_url: BUILDERCLUB_STORE_URL,
        };
    }
    let policy = EntitlementPolicy::from_env();
    evaluate_entitlement(PRESENTER_PRO_SLUG, ctx, &policy, now_unix_secs())
}

fn open_store_url(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
}

/// Crisp 13x13 SVG vector badge icon for the Presenter Pro tab (Phosphor 256x256 paths).
fn entitlement_badge_icon(verdict: &EntitlementVerdict) -> impl IntoElement {
    const MEDAL_PATH: &str = "M216,96A88,88,0,1,0,72,163.83V240a8,8,0,0,0,11.58,7.16L128,225l44.43,22.21A8.07,8.07,0,0,0,176,248a8,8,0,0,0,8-8V163.83A87.85,87.85,0,0,0,216,96ZM56,96a72,72,0,1,1,72,72A72.08,72.08,0,0,1,56,96ZM168,227.06l-36.43-18.21a8,8,0,0,0-7.16,0L88,227.06V174.37a87.89,87.89,0,0,0,80,0ZM128,152A56,56,0,1,0,72,96,56.06,56.06,0,0,0,128,152Zm0-96A40,40,0,1,1,88,96,40,40,0,0,1,128,56Z";
    const SPARKLE_PATH: &str = "M197.58,129.06l-51.61-19-19-51.65a15.92,15.92,0,0,0-29.88,0L78.07,110l-51.65,19a15.92,15.92,0,0,0,0,29.88L78,178l19,51.62a15.92,15.92,0,0,0,29.88,0l19-51.61,51.65-19a15.92,15.92,0,0,0,0-29.88ZM140.39,163a15.87,15.87,0,0,0-9.43,9.43l-19,51.46L93,172.39A15.87,15.87,0,0,0,83.61,163h0L32.15,144l51.46-19A15.87,15.87,0,0,0,93,115.61l19-51.46,19,51.46a15.87,15.87,0,0,0,9.43,9.43l51.46,19Z";
    const CHECK_CIRCLE_PATH: &str = "M173.66,98.34a8,8,0,0,1,0,11.32l-56,56a8,8,0,0,1-11.32,0l-24-24a8,8,0,0,1,11.32-11.32L112,148.69l50.34-50.35A8,8,0,0,1,173.66,98.34ZM232,128A104,104,0,1,1,128,24,104.11,104.11,0,0,1,232,128Zm-16,0a88,88,0,1,0-88,88A88.1,88.1,0,0,0,216,128Z";
    const LOCK_PATH: &str = "M208,80H176V56a48,48,0,0,0-96,0V80H48A16,16,0,0,0,32,96V208a16,16,0,0,0,16,16H208a16,16,0,0,0,16-16V96A16,16,0,0,0,208,80ZM96,56a32,32,0,0,1,64,0V80H96ZM208,208H48V96H208V208Zm-68-56a12,12,0,1,1-12-12A12,12,0,0,1,140,152Z";

    let (svg_path, color) = match verdict {
        EntitlementVerdict::OfficialHardware { .. } => (MEDAL_PATH, 0x126b58u32),
        EntitlementVerdict::CommunityPromo { .. } => (SPARKLE_PATH, 0xd97706u32),
        EntitlementVerdict::PaidLicense { .. } => (CHECK_CIRCLE_PATH, 0x075985u32),
        EntitlementVerdict::Locked { .. } => (LOCK_PATH, 0x64748bu32),
    };
    let scale = 13.0 / 256.0;
    let drawing = Painter::new()
        .scale(scale, scale)
        .fill_style(rgb(color))
        .fill_svg(svg_path);
    canvas(drawing).w(px(13.0)).h(px(13.0)).flex_none()
}

/// Segmented Tabs bar pinned above the scroll area.
/// Uses fine-grained `active_profile` and `official_entitlement` signals so
/// controller `X` clicks never tear down tab buttons mid-press.
pub fn profile_tabs_bar(
    locale: Signal<Locale>,
    active_profile: Signal<ActiveProfile>,
    official_entitlement: Signal<EntitlementContext>,
    commands: mpsc::UnboundedSender<Command>,
) -> impl IntoElement {
    let basic_cmds = commands.clone();
    let presenter_cmds = commands;
    let active = active_profile.get();
    let ent = official_entitlement.get();
    let verdict = current_verdict(&ent);

    let (badge_key, tip_key, pill_bg, pill_fg) = match &verdict {
        EntitlementVerdict::OfficialHardware { .. } => (
            "plugins.badge_official",
            "plugins.tip_official",
            0xdcfce7u32,
            0x0f5132u32,
        ),
        EntitlementVerdict::CommunityPromo { .. } => (
            "plugins.badge_promo",
            "plugins.tip_promo",
            0xfef3c7u32,
            0x92400eu32,
        ),
        EntitlementVerdict::PaidLicense { .. } => (
            "plugins.badge_paid",
            "plugins.tip_paid",
            0xe0f2feu32,
            0x075985u32,
        ),
        EntitlementVerdict::Locked { .. } => (
            "plugins.badge_locked",
            "plugins.tip_locked",
            0xf1f5f9u32,
            0x475569u32,
        ),
    };

    view()
        .flex_row()
        .items_center()
        .gap_1()
        .p_1()
        .rounded_lg()
        .bg(rgb(0xe8f1ee))
        .border_1()
        .border_color(rgb(0xd4e3de))
        .child(
            button()
                .flex_1()
                .on_press(move || {
                    active_profile.set(ActiveProfile::BasicRemote);
                    let _ = basic_cmds.send(Command::SetActiveProfile(ActiveProfile::BasicRemote));
                })
                .child(
                    view()
                        .h(px(28.0))
                        .px_2()
                        .rounded_md()
                        .items_center()
                        .justify_center()
                        .bg(rgb(if active == ActiveProfile::BasicRemote {
                            0xffffff
                        } else {
                            0xe8f1ee
                        }))
                        .child(
                            text(move || i18n::tr(locale, "plugins.basic_remote_btn"))
                                .text_size(px(11.5))
                                .font_weight(if active == ActiveProfile::BasicRemote {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(rgb(if active == ActiveProfile::BasicRemote {
                                    pages::INK
                                } else {
                                    pages::MUTED
                                })),
                        ),
                ),
        )
        .child(
            button()
                .flex_1()
                .on_press(move || {
                    active_profile.set(ActiveProfile::PresenterPro);
                    let _ =
                        presenter_cmds.send(Command::SetActiveProfile(ActiveProfile::PresenterPro));
                })
                .child(
                    view()
                        .h(px(28.0))
                        .px_2()
                        .rounded_md()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_1()
                        .bg(rgb(if active == ActiveProfile::PresenterPro {
                            0xffffff
                        } else {
                            0xe8f1ee
                        }))
                        .child(
                            text(move || i18n::tr(locale, "plugins.presenter_pro_tab"))
                                .text_size(px(11.5))
                                .font_weight(if active == ActiveProfile::PresenterPro {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(rgb(if active == ActiveProfile::PresenterPro {
                                    pages::INK
                                } else {
                                    pages::MUTED
                                })),
                        )
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .px_1()
                                .py(px(1.5))
                                .rounded_full()
                                .bg(rgb(pill_bg))
                                .tooltip(
                                    tooltip().delay(180.0).child(
                                        view()
                                            .px_2()
                                            .py_1()
                                            .max_w(px(260.0))
                                            .rounded_md()
                                            .bg(rgb(0x1f2d2a))
                                            .text_color(rgb(0xf4f8f7))
                                            .text_size(px(11.0))
                                            .child(text(move || i18n::tr(locale, tip_key))),
                                    ),
                                )
                                .child(entitlement_badge_icon(&verdict))
                                .child(
                                    text(move || i18n::tr(locale, badge_key))
                                        .text_size(px(9.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(pill_fg)),
                                ),
                        ),
                ),
        )
}

fn format_mm_ss(total_secs: i64) -> String {
    let neg = total_secs < 0;
    let abs = total_secs.unsigned_abs();
    let mins = abs / 60;
    let secs = abs % 60;
    if neg {
        format!("-{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

fn styled_select(
    items: Vec<SelectItem>,
    selected_value: String,
    trigger_label: String,
    a11y_label: &'static str,
    on_pick: impl Fn(String) + 'static,
) -> impl IntoElement {
    select()
        .items(move || items.clone())
        .value(move || Some(SharedString::from(selected_value.clone())))
        .on_change(move |next: &Option<SharedString>| {
            if let Some(v) = next {
                on_pick(v.to_string());
            }
        })
        .accessibility_label(move || Some(SharedString::from(a11y_label)))
        .offset(px(4.0))
        .popup_style(|s| {
            s.p_1()
                .min_w(px(180.0))
                .max_w(px(280.0))
                .rounded_lg()
                .border_1()
                .border_color(rgb(0xd7e6e1))
                .bg(rgb(0xffffff))
                .shadow_md()
        })
        .item_class("rounded-md hover:bg-[#edf4f2] focus:bg-[#edf4f2] selected:font-medium")
        .render_item(|item: &SelectEntry| {
            view().px_2().py_1().child(
                text(item.title.clone())
                    .text_size(px(11.0))
                    .text_color(rgb(pages::INK)),
            )
        })
        .trigger(
            view()
                .h(px(26.0))
                .px_2()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(0xd7e6e1))
                .bg(rgb(0xffffff))
                .child(
                    text(trigger_label)
                        .text_size(px(11.0))
                        .text_color(rgb(pages::INK)),
                )
                .child(text("▾").text_size(px(10.0)).text_color(rgb(pages::MUTED))),
        )
}

fn slot_pad(
    letter: &'static str,
    label: String,
    selected: bool,
    configured: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    let bg = if selected {
        pages::MINT
    } else if configured {
        0xeaf4f1u32
    } else {
        0xf3f6f5u32
    };
    let fg = if selected { 0xffffffu32 } else { pages::INK };
    let border = if selected {
        pages::MINT
    } else if configured {
        0x9cc7bbu32
    } else {
        0xdbe5e2u32
    };
    button().on_press(on_press).child(
        view()
            .w(px(48.0))
            .h(px(42.0))
            .rounded_lg()
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .items_center()
            .justify_center()
            .gap(px(1.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(3.0))
                    .child(
                        text(letter)
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(fg)),
                    )
                    .when(configured && !selected, |el| {
                        el.child(
                            view()
                                .w(px(5.0))
                                .h(px(5.0))
                                .rounded_full()
                                .bg(rgb(pages::MINT)),
                        )
                    }),
            )
            .child(text(label).text_size(px(9.0)).text_color(rgb(if selected {
                0xdcfce7
            } else {
                pages::MUTED
            }))),
    )
}

fn small_pill_button(
    label: impl Fn() -> String + 'static,
    primary: bool,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    button().flex_shrink_0().on_press(on_press).child(
        view()
            .px_2()
            .py(px(4.0))
            .rounded_md()
            .bg(rgb(if primary { pages::MINT } else { 0xf0f5f3 }))
            .child(
                text(label)
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(if primary { 0xffffff } else { pages::INK })),
            ),
    )
}

/// Presenter Pro v1.3 interactive panel rendered inside the scroll area.
pub fn presenter_pro_panel(
    locale: Signal<Locale>,
    official_entitlement: Signal<EntitlementContext>,
    ui_ver: Signal<u64>,
    selected_slot: Signal<u8>,
) -> impl IntoElement {
    let ent = official_entitlement.get();
    let verdict = current_verdict(&ent);
    let _ = ui_ver.get();
    let slot_idx = selected_slot.get();

    if verdict.is_locked() {
        return view()
            .p_4()
            .gap_3()
            .rounded_lg()
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(rgb(0xdbe5e2))
            .child(
                text(move || i18n::tr(locale, "presenter.locked_title"))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pages::INK)),
            )
            .child(
                text(move || i18n::tr(locale, "presenter.locked_desc"))
                    .text_size(px(11.0))
                    .text_color(rgb(pages::MUTED)),
            )
            .child(
                button()
                    .on_press(|| open_store_url(BUILDERCLUB_STORE_URL))
                    .child(
                        view()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(rgb(pages::MINT))
                            .items_center()
                            .justify_center()
                            .child(
                                text(move || i18n::tr(locale, "presenter.open_store"))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xffffff)),
                            ),
                    ),
            );
    }

    let snap = presenter::snapshot();
    let cfg = snap.config.clone();
    let rem_text = format_mm_ss(snap.remaining_secs);
    let rem_color = if snap.remaining_secs <= 0 {
        0xdc2626u32
    } else if snap.remaining_secs <= (cfg.warn_final_mins as i64) * 60 {
        0xd97706u32
    } else {
        pages::MINT
    };
    let timer_running = snap.timer_running;
    let cur_mins = cfg.timer_duration_mins;
    let current_slot = match slot_idx {
        0 => ChordSlot::B,
        1 => ChordSlot::A,
        2 => ChordSlot::X,
        _ => ChordSlot::Y,
    };
    let last_status = if snap.last_status_slot == Some(current_slot) {
        snap.last_status.clone()
    } else {
        String::new()
    };

    let browsers = presenter::installed_browsers();
    let apps = presenter::installed_apps();

    let b_configured = true;
    let a_configured = !cfg.video.file_path.trim().is_empty();
    let x_configured = !cfg.web.url.trim().is_empty();
    let y_configured = !cfg.app.app_name.trim().is_empty();

    let slot_detail = match slot_idx {
        // L1 + B: Primary Deck
        0 => {
            let mut deck_items = Vec::new();
            #[cfg(target_os = "macos")]
            deck_items.push(SelectItem::new(DECK_OPT_KEYNOTE, "Keynote"));
            deck_items.push(SelectItem::new(DECK_OPT_POWERPOINT, "Microsoft PowerPoint"));
            for b in &browsers {
                if b != SYSTEM_DEFAULT_BROWSER {
                    deck_items.push(SelectItem::new(b.clone(), b.clone()));
                }
            }
            let current_deck_val = match cfg.deck.app_kind {
                DeckAppKind::Keynote => DECK_OPT_KEYNOTE.to_string(),
                DeckAppKind::PowerPoint => DECK_OPT_POWERPOINT.to_string(),
                DeckAppKind::Browser => {
                    if cfg.deck.browser == SYSTEM_DEFAULT_BROWSER {
                        browsers
                            .iter()
                            .find(|b| *b != SYSTEM_DEFAULT_BROWSER)
                            .cloned()
                            .unwrap_or_else(|| SYSTEM_DEFAULT_BROWSER.to_string())
                    } else {
                        cfg.deck.browser.clone()
                    }
                }
            };
            let current_deck_label = match cfg.deck.app_kind {
                DeckAppKind::Keynote => "Keynote".to_string(),
                DeckAppKind::PowerPoint => "Microsoft PowerPoint".to_string(),
                DeckAppKind::Browser => current_deck_val.clone(),
            };
            let is_browser_deck = cfg.deck.app_kind == DeckAppKind::Browser;
            let deck_file = signal(cfg.deck.file_path.clone());
            let deck_url = signal(cfg.deck.url.clone());
            let deck_browser_for_warm = current_deck_label.clone();
            let preset = cfg.deck.shortcut_preset;
            let custom_mods = cfg.deck.custom_mods.clone();
            let custom_key = signal(cfg.deck.custom_key.clone());

            view()
                .key("slot-detail-b")
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(move || i18n::tr(locale, "presenter.slot_b_title"))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pages::INK)),
                        )
                        .child(small_pill_button(
                            move || i18n::tr(locale, "presenter.test_run"),
                            false,
                            move || {
                                presenter::trigger_slot_now(ChordSlot::B);
                                ui_ver.set(ui_ver.get().wrapping_add(1));
                            },
                        )),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            text(move || i18n::tr(locale, "presenter.deck_app_label"))
                                .text_size(px(10.5))
                                .text_color(rgb(pages::MUTED)),
                        )
                        .child(styled_select(
                            deck_items,
                            current_deck_val,
                            current_deck_label,
                            "Primary deck app",
                            move |val| {
                                let mut next = presenter::load_config();
                                match val.as_str() {
                                    DECK_OPT_KEYNOTE => next.deck.app_kind = DeckAppKind::Keynote,
                                    DECK_OPT_POWERPOINT => {
                                        next.deck.app_kind = DeckAppKind::PowerPoint
                                    }
                                    browser_name => {
                                        next.deck.app_kind = DeckAppKind::Browser;
                                        next.deck.browser = browser_name.to_string();
                                    }
                                }
                                let _ = presenter::save_config(&next);
                                ui_ver.set(ui_ver.get().wrapping_add(1));
                            },
                        )),
                )
                .child(if !is_browser_deck {
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            input()
                                .key("input-deck-file")
                                .flex_1()
                                .value(move || deck_file.get())
                                .placeholder(move || {
                                    i18n::tr(locale, "presenter.deck_file_placeholder")
                                })
                                .on_change(move |val: &str| {
                                    deck_file.set(val.to_string());
                                    let mut next = presenter::load_config();
                                    next.deck.file_path = val.to_string();
                                    let _ = presenter::save_config(&next);
                                }),
                        )
                        .child(small_pill_button(
                            move || i18n::tr(locale, "presenter.browse"),
                            false,
                            move || {
                                spawn(async move {
                                    let picked = tokio::task::spawn_blocking(|| {
                                        presenter::pick_local_file(
                                            "Select Keynote or PowerPoint deck",
                                            &["key", "pptx", "ppt"],
                                        )
                                    })
                                    .await
                                    .ok()
                                    .flatten();
                                    if let Some(path) = picked {
                                        let mut next = presenter::load_config();
                                        next.deck.file_path = path;
                                        let _ = presenter::save_config(&next);
                                        ui_ver.set(ui_ver.get().wrapping_add(1));
                                    }
                                });
                            },
                        ))
                } else {
                    view()
                        .gap_2()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(
                                    input()
                                        .key("input-deck-url")
                                        .flex_1()
                                        .value(move || deck_url.get())
                                        .placeholder(move || {
                                            i18n::tr(locale, "presenter.deck_url_placeholder")
                                        })
                                        .on_change(move |val: &str| {
                                            deck_url.set(val.to_string());
                                            let mut next = presenter::load_config();
                                            next.deck.url = val.to_string();
                                            let _ = presenter::save_config(&next);
                                        }),
                                )
                                .child(small_pill_button(
                                    move || i18n::tr(locale, "presenter.warmup"),
                                    false,
                                    move || {
                                        let cur = presenter::load_config();
                                        presenter::preflight_warm_web(
                                            ChordSlot::B,
                                            &deck_browser_for_warm,
                                            &cur.deck.url,
                                        );
                                        ui_ver.set(ui_ver.get().wrapping_add(1));
                                    },
                                )),
                        )
                        .child(
                            view()
                                .gap_1()
                                .child(
                                    text(move || i18n::tr(locale, "presenter.deck_shortcut_label"))
                                        .text_size(px(10.0))
                                        .text_color(rgb(pages::MUTED)),
                                )
                                .child(
                                    view().flex_row().items_center().gap_1().children(
                                        [
                                            (
                                                BrowserShortcutPreset::Fullscreen,
                                                "presenter.preset_fullscreen",
                                            ),
                                            (
                                                BrowserShortcutPreset::GoogleSlides,
                                                "presenter.preset_google_slides",
                                            ),
                                            (
                                                BrowserShortcutPreset::Custom,
                                                "presenter.preset_custom",
                                            ),
                                        ]
                                        .into_iter()
                                        .map(|(p, key)| {
                                            let is_sel = preset == p;
                                            button()
                                                .on_press(move || {
                                                    let mut next = presenter::load_config();
                                                    next.deck.shortcut_preset = p;
                                                    let _ = presenter::save_config(&next);
                                                    ui_ver.set(ui_ver.get().wrapping_add(1));
                                                })
                                                .child(
                                                    view()
                                                        .px_2()
                                                        .py(px(3.0))
                                                        .rounded_md()
                                                        .bg(rgb(if is_sel {
                                                            0xdcfce7
                                                        } else {
                                                            0xf3f6f5
                                                        }))
                                                        .child(
                                                            text(move || i18n::tr(locale, key))
                                                                .text_size(px(10.0))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(rgb(if is_sel {
                                                                    pages::MINT
                                                                } else {
                                                                    pages::MUTED
                                                                })),
                                                        ),
                                                )
                                        }),
                                    ),
                                )
                                .when(preset == BrowserShortcutPreset::Custom, |el| {
                                    el.child(
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .children(
                                                ["cmd", "ctrl", "shift", "alt"].into_iter().map(
                                                    |m| {
                                                        let active =
                                                            custom_mods.iter().any(|x| x == m);
                                                        let label = match m {
                                                            "cmd" if cfg!(target_os = "macos") => {
                                                                "⌘"
                                                            }
                                                            "cmd" => "Win",
                                                            "ctrl" => "Ctrl",
                                                            "shift" => "⇧",
                                                            _ => "⌥",
                                                        };
                                                        button()
                                                            .on_press(move || {
                                                                let mut next =
                                                                    presenter::load_config();
                                                                if let Some(pos) = next
                                                                    .deck
                                                                    .custom_mods
                                                                    .iter()
                                                                    .position(|x| x == m)
                                                                {
                                                                    next.deck
                                                                        .custom_mods
                                                                        .remove(pos);
                                                                } else {
                                                                    next.deck
                                                                        .custom_mods
                                                                        .push(m.to_string());
                                                                }
                                                                let _ =
                                                                    presenter::save_config(&next);
                                                                ui_ver.set(
                                                                    ui_ver.get().wrapping_add(1),
                                                                );
                                                            })
                                                            .child(
                                                                view()
                                                                    .px_2()
                                                                    .py(px(3.0))
                                                                    .rounded_md()
                                                                    .bg(rgb(if active {
                                                                        pages::MINT
                                                                    } else {
                                                                        0xf0f5f3
                                                                    }))
                                                                    .child(
                                                                        text(label)
                                                                            .text_size(px(10.0))
                                                                            .text_color(rgb(
                                                                                if active {
                                                                                    0xffffff
                                                                                } else {
                                                                                    pages::INK
                                                                                },
                                                                            )),
                                                                    ),
                                                            )
                                                    },
                                                ),
                                            )
                                            .child(
                                                input()
                                                    .key("input-deck-custom-key")
                                                    .flex_1()
                                                    .value(move || custom_key.get())
                                                    .placeholder(move || {
                                                        i18n::tr(
                                                            locale,
                                                            "presenter.custom_key_placeholder",
                                                        )
                                                    })
                                                    .on_change(move |val: &str| {
                                                        custom_key.set(val.to_string());
                                                        let mut next = presenter::load_config();
                                                        next.deck.custom_key =
                                                            val.trim().to_string();
                                                        let _ = presenter::save_config(&next);
                                                    }),
                                            ),
                                    )
                                }),
                        )
                })
        }
        // L1 + A: Local Video
        1 => {
            let video_path = signal(cfg.video.file_path.clone());
            view()
                .key("slot-detail-a")
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(move || i18n::tr(locale, "presenter.slot_a_title"))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pages::INK)),
                        )
                        .child(small_pill_button(
                            move || i18n::tr(locale, "presenter.test_run"),
                            false,
                            move || {
                                presenter::trigger_slot_now(ChordSlot::A);
                                ui_ver.set(ui_ver.get().wrapping_add(1));
                            },
                        )),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            input()
                                .key("input-video-path")
                                .flex_1()
                                .value(move || video_path.get())
                                .placeholder(move || {
                                    i18n::tr(locale, "presenter.video_path_placeholder")
                                })
                                .on_change(move |val: &str| {
                                    video_path.set(val.to_string());
                                    let mut next = presenter::load_config();
                                    next.video.file_path = val.to_string();
                                    let _ = presenter::save_config(&next);
                                }),
                        )
                        .child(small_pill_button(
                            move || i18n::tr(locale, "presenter.browse"),
                            false,
                            move || {
                                spawn(async move {
                                    let picked = tokio::task::spawn_blocking(|| {
                                        presenter::pick_local_file(
                                            "Select demo video file",
                                            &["mp4", "mov", "m4v", "mkv", "webm"],
                                        )
                                    })
                                    .await
                                    .ok()
                                    .flatten();
                                    if let Some(path) = picked {
                                        let mut next = presenter::load_config();
                                        next.video.file_path = path;
                                        let _ = presenter::save_config(&next);
                                        ui_ver.set(ui_ver.get().wrapping_add(1));
                                    }
                                });
                            },
                        )),
                )
                .child(
                    text(move || i18n::tr(locale, "presenter.video_hint"))
                        .text_size(px(10.0))
                        .text_color(rgb(pages::MUTED)),
                )
        }
        // L1 + X: Web URL
        2 => {
            let web_items: Vec<SelectItem> = browsers
                .iter()
                .map(|b| SelectItem::new(b.clone(), b.clone()))
                .collect();
            let cur_browser = if cfg.web.browser.trim().is_empty() {
                SYSTEM_DEFAULT_BROWSER.to_string()
            } else {
                cfg.web.browser.clone()
            };
            let web_url = signal(cfg.web.url.clone());
            let browser_for_warm = cur_browser.clone();

            view()
                .key("slot-detail-x")
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(move || i18n::tr(locale, "presenter.slot_x_title"))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pages::INK)),
                        )
                        .child(small_pill_button(
                            move || i18n::tr(locale, "presenter.test_run"),
                            false,
                            move || {
                                presenter::trigger_slot_now(ChordSlot::X);
                                ui_ver.set(ui_ver.get().wrapping_add(1));
                            },
                        )),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            text(move || i18n::tr(locale, "presenter.deck_browser_label"))
                                .text_size(px(10.5))
                                .text_color(rgb(pages::MUTED)),
                        )
                        .child(styled_select(
                            web_items,
                            cur_browser.clone(),
                            cur_browser,
                            "Web browser",
                            move |val| {
                                let mut next = presenter::load_config();
                                next.web.browser = val;
                                let _ = presenter::save_config(&next);
                                ui_ver.set(ui_ver.get().wrapping_add(1));
                            },
                        )),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(
                            input()
                                .key("input-web-url")
                                .flex_1()
                                .value(move || web_url.get())
                                .placeholder(move || {
                                    i18n::tr(locale, "presenter.web_url_placeholder")
                                })
                                .on_change(move |val: &str| {
                                    web_url.set(val.to_string());
                                    let mut next = presenter::load_config();
                                    next.web.url = val.to_string();
                                    let _ = presenter::save_config(&next);
                                }),
                        )
                        .child(small_pill_button(
                            move || i18n::tr(locale, "presenter.warmup"),
                            false,
                            move || {
                                let cur = presenter::load_config();
                                presenter::preflight_warm_web(
                                    ChordSlot::X,
                                    &browser_for_warm,
                                    &cur.web.url,
                                );
                                ui_ver.set(ui_ver.get().wrapping_add(1));
                            },
                        )),
                )
                .child(
                    text(move || i18n::tr(locale, "presenter.web_hint"))
                        .text_size(px(10.0))
                        .text_color(rgb(pages::MUTED)),
                )
        }
        // L1 + Y: Local App
        _ => {
            let mut app_items = vec![SelectItem::new(
                APP_OPT_UNSET,
                i18n::tr(locale, "presenter.app_unset"),
            )];
            for a in &apps {
                app_items.push(SelectItem::new(a.clone(), a.clone()));
            }
            let cur_app_val = if cfg.app.app_name.trim().is_empty() {
                APP_OPT_UNSET.to_string()
            } else {
                cfg.app.app_name.clone()
            };
            let cur_app_label = if cfg.app.app_name.trim().is_empty() {
                i18n::tr(locale, "presenter.app_unset").to_string()
            } else {
                cfg.app.app_name.clone()
            };

            view()
                .key("slot-detail-y")
                .gap_2()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(move || i18n::tr(locale, "presenter.slot_y_title"))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pages::INK)),
                        )
                        .child(small_pill_button(
                            move || i18n::tr(locale, "presenter.test_run"),
                            false,
                            move || {
                                presenter::trigger_slot_now(ChordSlot::Y);
                                ui_ver.set(ui_ver.get().wrapping_add(1));
                            },
                        )),
                )
                .child(styled_select(
                    app_items,
                    cur_app_val,
                    cur_app_label,
                    "Target local app",
                    move |val| {
                        let mut next = presenter::load_config();
                        next.app.app_name = if val == APP_OPT_UNSET {
                            String::new()
                        } else {
                            val
                        };
                        let _ = presenter::save_config(&next);
                        ui_ver.set(ui_ver.get().wrapping_add(1));
                    },
                ))
                .child(
                    text(move || i18n::tr(locale, "presenter.app_hint"))
                        .text_size(px(10.0))
                        .text_color(rgb(pages::MUTED)),
                )
        }
    };

    view()
        .gap_2()
        // 1. Countdown Timer Card (Marker 2 banner removed)
        .child(
            view()
                .p_3()
                .gap_2()
                .rounded_lg()
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xe3ebe8))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            text(move || i18n::tr(locale, "presenter.timer_title"))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pages::INK)),
                        )
                        .child(
                            text(rem_text)
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(rem_color)),
                        ),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .children([5u32, 10, 15, 30].into_iter().map(|mins| {
                            let is_sel = cur_mins == mins;
                            button()
                                .on_press(move || {
                                    let mut next = presenter::load_config();
                                    next.timer_duration_mins = mins;
                                    let _ = presenter::save_config(&next);
                                    presenter::timer_reset();
                                    ui_ver.set(ui_ver.get().wrapping_add(1));
                                })
                                .child(
                                    view()
                                        .px_2()
                                        .py(px(3.0))
                                        .rounded_md()
                                        .bg(rgb(if is_sel { 0xdcfce7 } else { 0xf3f6f5 }))
                                        .child(
                                            text(format!("{mins}m"))
                                                .text_size(px(10.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(if is_sel {
                                                    pages::MINT
                                                } else {
                                                    pages::MUTED
                                                })),
                                        ),
                                )
                        }))
                        .child(view().flex_1())
                        .child(small_pill_button(
                            move || {
                                i18n::tr(
                                    locale,
                                    if timer_running {
                                        "presenter.timer_pause"
                                    } else {
                                        "presenter.timer_start"
                                    },
                                )
                            },
                            true,
                            move || {
                                presenter::timer_toggle();
                                ui_ver.set(ui_ver.get().wrapping_add(1));
                            },
                        ))
                        .child(small_pill_button(
                            move || i18n::tr(locale, "presenter.timer_reset"),
                            false,
                            move || {
                                presenter::timer_reset();
                                ui_ver.set(ui_ver.get().wrapping_add(1));
                            },
                        )),
                )
                .child(
                    text(move || i18n::tr(locale, "presenter.timer_haptic_hint"))
                        .text_size(px(10.0))
                        .text_color(rgb(pages::MUTED)),
                ),
        )
        // 2. Visual L1 + ABXY Diamond Configurator Card
        .child(
            view()
                .p_3()
                .gap_2()
                .rounded_lg()
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xe3ebe8))
                .child(
                    view()
                        .gap(px(2.0))
                        .child(
                            text(move || i18n::tr(locale, "presenter.slots_title"))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pages::INK)),
                        )
                        .child(
                            text(move || i18n::tr(locale, "presenter.slots_hint"))
                                .text_size(px(10.0))
                                .text_color(rgb(pages::MUTED)),
                        ),
                )
                // Diamond keypad row: [L1] + [   Y   ]
                //                            [ X   B ]
                //                            [   A   ]
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .py_1()
                        .child(
                            view().px_3().py_1().rounded_md().bg(rgb(0x1f2d2a)).child(
                                text("L1")
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(0xffffff)),
                            ),
                        )
                        .child(text("+").text_size(px(13.0)).text_color(rgb(pages::MUTED)))
                        .child(
                            view()
                                .items_center()
                                .gap_1()
                                .child(slot_pad(
                                    "Y",
                                    i18n::tr(locale, "presenter.slot_y_short").to_string(),
                                    slot_idx == 3,
                                    y_configured,
                                    move || {
                                        presenter::clear_status();
                                        selected_slot.set(3);
                                    },
                                ))
                                .child(
                                    view()
                                        .flex_row()
                                        .gap_6()
                                        .child(slot_pad(
                                            "X",
                                            i18n::tr(locale, "presenter.slot_x_short").to_string(),
                                            slot_idx == 2,
                                            x_configured,
                                            move || {
                                                presenter::clear_status();
                                                selected_slot.set(2);
                                            },
                                        ))
                                        .child(slot_pad(
                                            "B",
                                            i18n::tr(locale, "presenter.slot_b_short").to_string(),
                                            slot_idx == 0,
                                            b_configured,
                                            move || {
                                                presenter::clear_status();
                                                selected_slot.set(0);
                                            },
                                        )),
                                )
                                .child(slot_pad(
                                    "A",
                                    i18n::tr(locale, "presenter.slot_a_short").to_string(),
                                    slot_idx == 1,
                                    a_configured,
                                    move || {
                                        presenter::clear_status();
                                        selected_slot.set(1);
                                    },
                                )),
                        ),
                )
                .child(view().h(px(1.0)).bg(rgb(0xe8efec)))
                .child(slot_detail)
                .when(!last_status.is_empty(), |el| {
                    el.child(
                        text(last_status)
                            .text_size(px(10.0))
                            .text_color(rgb(pages::MINT)),
                    )
                }),
        )
        // 3. Minimal 3-row override legend
        .child(
            view()
                .p_3()
                .gap_1()
                .rounded_lg()
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(0xe3ebe8))
                .child(
                    text(move || i18n::tr(locale, "presenter.override_title"))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(pages::INK)),
                )
                .children(
                    [
                        (
                            i18n::tr(locale, "presenter.override_l1_key"),
                            "presenter.override_l1",
                        ),
                        (
                            i18n::tr(locale, "presenter.override_laser_key"),
                            "presenter.override_laser",
                        ),
                        (
                            i18n::tr(locale, "presenter.override_box_key"),
                            "presenter.override_box",
                        ),
                        ("Capture".to_string(), "presenter.override_capture"),
                        ("Menu".to_string(), "presenter.override_menu"),
                    ]
                    .into_iter()
                    .map(|(k, desc_key)| {
                        view()
                            .flex_row()
                            .items_start()
                            .gap_3()
                            .py(px(2.0))
                            .child(
                                text(k)
                                    .w(px(118.0))
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(pages::INK)),
                            )
                            .child(
                                view().flex_1().child(
                                    text(move || i18n::tr(locale, desc_key))
                                        .whitespace_normal()
                                        .text_size(px(10.0))
                                        .text_color(rgb(pages::MUTED)),
                                ),
                            )
                    }),
                )
                .child(
                    text(move || i18n::tr(locale, "presenter.override_inherit"))
                        .pt_1()
                        .text_size(px(9.5))
                        .text_color(rgb(pages::MUTED)),
                ),
        )
}
