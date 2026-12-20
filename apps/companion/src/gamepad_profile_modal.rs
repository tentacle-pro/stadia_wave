use nsh_base::{SelectEntry, SelectItem, button, dialog, select};
use nsh_core::prelude::*;
use tokio::sync::mpsc;
use wave_adapter::{
    AdapterMode, GP_BTN_COUNT, GamepadProfile, ProfileTarget, TURBO_HZ_PRESETS, TurboMode,
};

use crate::i18n::{self, Locale};
use crate::network::{Command, ViewState};
use crate::pages::{INK, MINT, MUTED, control, rule};

fn physical_btn_label(locale: Signal<Locale>, idx: usize) -> String {
    match idx {
        0 => "A".into(),
        1 => "B".into(),
        2 => "X".into(),
        3 => "Y".into(),
        4 => "L1".into(),
        5 => "R1".into(),
        6 => "L2".into(),
        7 => "R2".into(),
        8 => "L3".into(),
        9 => "R3".into(),
        10 => i18n::tr(locale, "gamepad_profile.btn_up"),
        11 => i18n::tr(locale, "gamepad_profile.btn_down"),
        12 => i18n::tr(locale, "gamepad_profile.btn_left"),
        13 => i18n::tr(locale, "gamepad_profile.btn_right"),
        14 => "Options (⋯)".into(),
        15 => "Menu (≡)".into(),
        _ => format!("Btn {idx}"),
    }
}

fn target_btn_label(locale: Signal<Locale>, target: ProfileTarget, idx: usize) -> String {
    match (target, idx) {
        (ProfileTarget::Ds4, 0) => "A (×)".into(),
        (ProfileTarget::Ds4, 1) => "B (○)".into(),
        (ProfileTarget::Ds4, 2) => "X (□)".into(),
        (ProfileTarget::Ds4, 3) => "Y (△)".into(),
        (ProfileTarget::Ds4, 14) => "Share (⋯)".into(),
        (ProfileTarget::Ds4, 15) => "Options (≡)".into(),
        (ProfileTarget::XInput, 4) => "LB (L1)".into(),
        (ProfileTarget::XInput, 5) => "RB (R1)".into(),
        (ProfileTarget::XInput, 6) => "LT (L2)".into(),
        (ProfileTarget::XInput, 7) => "RT (R2)".into(),
        (ProfileTarget::XInput, 14) => "Back (⋯)".into(),
        (ProfileTarget::XInput, 15) => "Start (≡)".into(),
        _ => physical_btn_label(locale, idx),
    }
}

pub(crate) fn modal(
    locale: Signal<Locale>,
    open: Signal<bool>,
    model: Signal<ViewState>,
    cmd_tx: mpsc::UnboundedSender<Command>,
) -> impl IntoElement {
    let active_tab = signal(ProfileTarget::Ds4);
    let draft_ds4 = signal(GamepadProfile::default_for(ProfileTarget::Ds4));
    let draft_xi = signal(GamepadProfile::default_for(ProfileTarget::XInput));
    let last_sync_seq = signal(0u64);
    let prev_open = signal(false);

    effect(move || {
        let is_open = open.get();
        if is_open && !prev_open.get_untracked() {
            let vs = model.get_untracked();
            let default_tab = match vs.adapter_mode {
                AdapterMode::GamepadXInput => ProfileTarget::XInput,
                AdapterMode::Remote if vs.fallback_xinput => ProfileTarget::XInput,
                _ => ProfileTarget::Ds4,
            };
            active_tab.set(default_tab);
            draft_ds4.set(vs.ds4_profile);
            draft_xi.set(vs.xinput_profile);
            last_sync_seq.set(vs.profile_sync_seq);
        }
        prev_open.set(is_open);
    });

    effect(move || {
        let vs = model.get();
        if vs.profile_sync_seq != last_sync_seq.get_untracked() {
            draft_ds4.set(vs.ds4_profile);
            draft_xi.set(vs.xinput_profile);
            last_sync_seq.set(vs.profile_sync_seq);
        }
    });

    when(
        move || open.get(),
        move || {
            let cmd_save = cmd_tx.clone();
            let current_draft_sig = move || match active_tab.get() {
                ProfileTarget::Ds4 => draft_ds4,
                ProfileTarget::XInput => draft_xi,
            };
            let update_active = move |f: &dyn Fn(&mut GamepadProfile)| {
                let sig = match active_tab.get_untracked() {
                    ProfileTarget::Ds4 => draft_ds4,
                    ProfileTarget::XInput => draft_xi,
                };
                let mut next = sig.get_untracked();
                f(&mut next);
                sig.set(next);
            };

            dialog()
                .on_cancel(move || open.set(false))
                .child(
                    view()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .bg(rgba(0x17232166))
                        .child(
                            view()
                                .w(px(620.0))
                                .p_5()
                                .gap_3()
                                .rounded_lg()
                                .bg(rgb(0xffffff))
                                .border_1()
                                .border_color(rgb(0xb8ddd4))
                                .child(
                                    // Header
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            text(move || i18n::tr(locale, "gamepad_profile.title"))
                                                .text_size(px(15.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(INK)),
                                        )
                                        .child(
                                            button()
                                                .on_press(move || open.set(false))
                                                .child(
                                                    text("✕")
                                                        .text_size(px(13.0))
                                                        .text_color(rgb(MUTED)),
                                                ),
                                        ),
                                )
                                .child(rule())
                                .child(
                                    // Driver Profile Switch Tabs (DS4 / Xbox 360)
                                    dynamic(move || {
                                        let _ = locale.get();
                                        let tab = active_tab.get();
                                        let vs = model.get();
                                        let live_driver = match vs.adapter_mode {
                                            AdapterMode::GamepadXInput => Some(ProfileTarget::XInput),
                                            AdapterMode::GamepadDs4 => Some(ProfileTarget::Ds4),
                                            AdapterMode::Remote => Some(if vs.fallback_xinput {
                                                ProfileTarget::XInput
                                            } else {
                                                ProfileTarget::Ds4
                                            }),
                                            AdapterMode::Disconnected => None,
                                        };
                                        let make_tab = |target: ProfileTarget, key: &'static str| {
                                            let selected = tab == target;
                                            let is_live = live_driver == Some(target);
                                            let suffix = if is_live {
                                                format!(" · {}", i18n::tr(locale, "gamepad_profile.active_tag"))
                                            } else {
                                                String::new()
                                            };
                                            button()
                                                .flex_1()
                                                .on_press(move || active_tab.set(target))
                                                .child(
                                                    view()
                                                        .h(px(30.0))
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded_full()
                                                        .bg(rgb(if selected { MINT } else { 0xedf4f2 }))
                                                        .child(
                                                            text(format!(
                                                                "{}{suffix}",
                                                                i18n::tr(locale, key)
                                                            ))
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(if selected {
                                                                0xffffff
                                                            } else {
                                                                INK
                                                            })),
                                                        ),
                                                )
                                        };
                                        view()
                                            .flex_row()
                                            .p_1()
                                            .gap_1()
                                            .rounded_full()
                                            .bg(rgb(0xedf4f2))
                                            .border_1()
                                            .border_color(rgb(0xd7e6e1))
                                            .child(make_tab(
                                                ProfileTarget::Ds4,
                                                "gamepad_profile.tab_ds4",
                                            ))
                                            .child(make_tab(
                                                ProfileTarget::XInput,
                                                "gamepad_profile.tab_xinput",
                                            ))
                                            .into_element()
                                    }),
                                )
                                .child(
                                    // Info banner
                                    view()
                                        .px_3()
                                        .py_2()
                                        .rounded_md()
                                        .bg(rgb(0xf4f8f7))
                                        .border_1()
                                        .border_color(rgb(0xdbe7e3))
                                        .child(
                                            text(move || i18n::tr(locale, "gamepad_profile.note"))
                                                .text_size(px(11.0))
                                                .text_color(rgb(MUTED)),
                                        ),
                                )
                                .child(
                                    // Quick Presets + Turbo Speed Row
                                    dynamic(move || {
                                        let _ = locale.get();
                                        let prof = current_draft_sig().get();
                                        let make_preset_btn = |key: &'static str, action: u8| {
                                            button()
                                                .on_press(move || {
                                                    update_active(&move |p| match action {
                                                        0 => p.reset_remap(),
                                                        1 => p.apply_nintendo_preset(),
                                                        2 => p.apply_swap_ab_preset(),
                                                        _ => p.reset_all(),
                                                    });
                                                })
                                                .child(
                                                    control().child(
                                                        text(i18n::tr(locale, key))
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(INK)),
                                                    ),
                                                )
                                        };
                                        let mut hz_row = view().flex_row().items_center().gap_1();
                                        for &hz in &TURBO_HZ_PRESETS {
                                            let active = prof.turbo_hz == hz;
                                            hz_row = hz_row.child(
                                                button()
                                                    .on_press(move || {
                                                        update_active(&move |p| p.turbo_hz = hz);
                                                    })
                                                    .child(
                                                        view()
                                                            .px_2()
                                                            .h(px(24.0))
                                                            .items_center()
                                                            .justify_center()
                                                            .rounded_md()
                                                            .border_1()
                                                            .border_color(rgb(if active {
                                                                MINT
                                                            } else {
                                                                0xd7e6e1
                                                            }))
                                                            .bg(rgb(if active {
                                                                MINT
                                                            } else {
                                                                0xf7faf9
                                                            }))
                                                            .child(
                                                                text(format!("{hz} Hz"))
                                                                    .text_size(px(11.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(if active {
                                                                        0xffffff
                                                                    } else {
                                                                        INK
                                                                    })),
                                                            ),
                                                    ),
                                            );
                                        }

                                        view()
                                            .gap_2()
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .child(
                                                        text(i18n::tr(
                                                            locale,
                                                            "gamepad_profile.presets",
                                                        ))
                                                        .text_size(px(11.5))
                                                        .text_color(rgb(MUTED)),
                                                    )
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_1()
                                                            .child(make_preset_btn(
                                                                "gamepad_profile.preset_default",
                                                                0,
                                                            ))
                                                            .child(make_preset_btn(
                                                                "gamepad_profile.preset_nintendo",
                                                                1,
                                                            ))
                                                            .child(make_preset_btn(
                                                                "gamepad_profile.preset_swap_ab",
                                                                2,
                                                            ))
                                                            .child(make_preset_btn(
                                                                "gamepad_profile.preset_reset_all",
                                                                3,
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .child(
                                                        text(i18n::tr(
                                                            locale,
                                                            "gamepad_profile.turbo_speed",
                                                        ))
                                                        .text_size(px(11.5))
                                                        .text_color(rgb(MUTED)),
                                                    )
                                                    .child(hz_row),
                                            )
                                            .into_element()
                                    }),
                                )
                                .child(
                                    // Table Header
                                    view()
                                        .flex_row()
                                        .items_center()
                                        .px_2()
                                        .py_1()
                                        .border_b_1()
                                        .border_color(rgb(0xe2ebe8))
                                        .child(
                                            view().w(px(130.0)).child(
                                                text(move || {
                                                    i18n::tr(locale, "gamepad_profile.col_physical")
                                                })
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(MUTED)),
                                            ),
                                        )
                                        .child(
                                            view().w(px(195.0)).child(
                                                text(move || {
                                                    i18n::tr(locale, "gamepad_profile.col_output")
                                                })
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(MUTED)),
                                            ),
                                        )
                                        .child(
                                            view().flex_1().items_end().child(
                                                text(move || {
                                                    i18n::tr(locale, "gamepad_profile.col_turbo")
                                                })
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(MUTED)),
                                            ),
                                        ),
                                )
                                .child(
                                    // Scrollable 16-button list
                                    scroll()
                                        .max_h(px(280.0))
                                        .child(dynamic(move || {
                                            let _ = locale.get();
                                            let tab = active_tab.get();
                                            let prof = current_draft_sig().get();
                                            let items: Vec<SelectItem> = (0..GP_BTN_COUNT)
                                                .map(|out_idx| {
                                                    SelectItem::new(
                                                        out_idx.to_string(),
                                                        target_btn_label(locale, tab, out_idx),
                                                    )
                                                })
                                                .collect();

                                            let mut list = view().gap_1();
                                            for idx in 0..GP_BTN_COUNT {
                                                let out_idx = usize::from(prof.remap[idx])
                                                    .min(GP_BTN_COUNT - 1);
                                                let remapped = out_idx != idx;
                                                let out_label =
                                                    target_btn_label(locale, tab, out_idx);
                                                let turbo_mode = prof.turbo_mode_of(idx);
                                                let row_items = items.clone();

                                                let turbo_cell = if GamepadProfile::turbo_allows(idx)
                                                {
                                                    let mk_t = |tm: TurboMode, key: &'static str| {
                                                        let sel = turbo_mode == tm;
                                                        button()
                                                            .on_press(move || {
                                                                update_active(&move |p| {
                                                                    p.set_turbo_mode(idx, tm)
                                                                });
                                                            })
                                                            .child(
                                                                view()
                                                                    .px_2()
                                                                    .h(px(22.0))
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .rounded_sm()
                                                                    .bg(rgb(if sel {
                                                                        if tm == TurboMode::Off {
                                                                            0xd7e6e1
                                                                        } else {
                                                                            MINT
                                                                        }
                                                                    } else {
                                                                        0xf4f8f7
                                                                    }))
                                                                    .child(
                                                                        text(i18n::tr(locale, key))
                                                                            .text_size(px(10.5))
                                                                            .font_weight(
                                                                                if sel {
                                                                                    FontWeight::MEDIUM
                                                                                } else {
                                                                                    FontWeight::NORMAL
                                                                                },
                                                                            )
                                                                            .text_color(rgb(
                                                                                if sel
                                                                                    && tm
                                                                                        != TurboMode::Off
                                                                                {
                                                                                    0xffffff
                                                                                } else {
                                                                                    INK
                                                                                },
                                                                            )),
                                                                    ),
                                                            )
                                                    };
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_1()
                                                        .child(mk_t(
                                                            TurboMode::Off,
                                                            "gamepad_profile.turbo_off",
                                                        ))
                                                        .child(mk_t(
                                                            TurboMode::Hold,
                                                            "gamepad_profile.turbo_hold",
                                                        ))
                                                        .child(mk_t(
                                                            TurboMode::Auto,
                                                            "gamepad_profile.turbo_auto",
                                                        ))
                                                        .into_element()
                                                } else {
                                                    text(i18n::tr(
                                                        locale,
                                                        "gamepad_profile.turbo_na",
                                                    ))
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(MUTED))
                                                    .into_element()
                                                };

                                                list = list.child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .px_2()
                                                        .py_1()
                                                        .rounded_md()
                                                        .bg(rgb(if remapped {
                                                            0xf2faf7
                                                        } else {
                                                            0xfbfdfc
                                                        }))
                                                        .border_1()
                                                        .border_color(rgb(if remapped {
                                                            0x9fd0c3
                                                        } else {
                                                            0xecf2ef
                                                        }))
                                                        .child(
                                                            view().w(px(130.0)).child(
                                                                text(physical_btn_label(locale, idx))
                                                                    .text_size(px(12.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(INK)),
                                                            ),
                                                        )
                                                        .child(
                                                            view().w(px(195.0)).child(
                                                                select()
                                                                    .items(move || row_items.clone())
                                                                    .value(move || {
                                                                        Some(SharedString::from(
                                                                            out_idx.to_string(),
                                                                        ))
                                                                    })
                                                                    .on_change(
                                                                        move |next: &Option<
                                                                            SharedString,
                                                                        >| {
                                                                            if let Some(s) = next
                                                                                && let Ok(v) =
                                                                                    s.parse::<u8>()
                                                                            {
                                                                                update_active(
                                                                                    &move |p| {
                                                                                        if (v as usize)
                                                                                            < GP_BTN_COUNT
                                                                                        {
                                                                                            p.remap[idx] = v;
                                                                                        }
                                                                                    },
                                                                                );
                                                                            }
                                                                        },
                                                                    )
                                                                    .offset(px(4.0))
                                                                    .popup_style(|s| {
                                                                        s.p_1()
                                                                            .min_w(px(160.0))
                                                                            .max_w(px(220.0))
                                                                            .rounded_lg()
                                                                            .border_1()
                                                                            .border_color(rgb(
                                                                                0xd7e6e1,
                                                                            ))
                                                                            .bg(rgb(0xffffff))
                                                                            .shadow_md()
                                                                    })
                                                                    .item_class("rounded-md hover:bg-[#edf4f2] focus:bg-[#edf4f2] selected:font-medium")
                                                                    .render_item(
                                                                        |item: &SelectEntry| {
                                                                            view()
                                                                                .px_2()
                                                                                .py_1()
                                                                                .child(
                                                                                    text(
                                                                                        item.title
                                                                                            .clone(),
                                                                                    )
                                                                                    .text_size(px(
                                                                                        11.5,
                                                                                    ))
                                                                                    .text_color(
                                                                                        rgb(INK),
                                                                                    ),
                                                                                )
                                                                        },
                                                                    )
                                                                    .trigger(
                                                                        view()
                                                                            .h(px(24.0))
                                                                            .px_2()
                                                                            .w(px(155.0))
                                                                            .flex_row()
                                                                            .items_center()
                                                                            .justify_between()
                                                                            .rounded_md()
                                                                            .border_1()
                                                                            .border_color(rgb(
                                                                                if remapped {
                                                                                    MINT
                                                                                } else {
                                                                                    0xd7e6e1
                                                                                },
                                                                            ))
                                                                            .bg(rgb(0xffffff))
                                                                            .child(
                                                                                text(out_label)
                                                                                    .text_size(px(
                                                                                        11.5,
                                                                                    ))
                                                                                    .font_weight(
                                                                                        if remapped {
                                                                                            FontWeight::MEDIUM
                                                                                        } else {
                                                                                            FontWeight::NORMAL
                                                                                        },
                                                                                    )
                                                                                    .text_color(
                                                                                        rgb(if remapped {
                                                                                            MINT
                                                                                        } else {
                                                                                            INK
                                                                                        }),
                                                                                    ),
                                                                            )
                                                                            .child(
                                                                                text("▾")
                                                                                    .text_size(px(
                                                                                        10.0,
                                                                                    ))
                                                                                    .text_color(
                                                                                        rgb(MUTED),
                                                                                    ),
                                                                            ),
                                                                    ),
                                                            ),
                                                        )
                                                        .child(
                                                            view()
                                                                .flex_1()
                                                                .items_end()
                                                                .child(turbo_cell),
                                                        ),
                                                );
                                            }
                                            list.into_element()
                                        })),
                                )
                                .child(rule())
                                .child(dynamic(move || {
                                    let _ = locale.get();
                                    let vs = model.get();
                                    let connected = vs.adapter_mode.is_connected();
                                    let saving = vs.profile_saving;
                                    let feedback = if !connected {
                                        i18n::tr(locale, "gamepad_profile.disconnected_hint")
                                    } else {
                                        vs.profile_feedback.clone()
                                    };
                                    let fb_color = if !connected || vs.profile_feedback_is_error {
                                        0xb42318
                                    } else {
                                        MINT
                                    };
                                    let tx_save = cmd_save.clone();

                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            view().flex_1().child(
                                                text(feedback)
                                                    .text_size(px(11.5))
                                                    .text_color(rgb(fb_color)),
                                            ),
                                        )
                                        .child(
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    button()
                                                        .on_press(move || open.set(false))
                                                        .child(
                                                            control().child(
                                                                text(i18n::tr(
                                                                    locale,
                                                                    "common.close",
                                                                ))
                                                                .text_size(px(12.0))
                                                                .text_color(rgb(MUTED)),
                                                            ),
                                                        ),
                                                )
                                                .child(
                                                    button()
                                                        .disabled(move || !connected || saving)
                                                        .on_press(move || {
                                                            let prof = current_draft_sig()
                                                                .get_untracked()
                                                                .sanitized();
                                                            let _ = tx_save.send(
                                                                Command::SaveProfile(prof),
                                                            );
                                                        })
                                                        .child(
                                                            view()
                                                                .px_3()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(MINT))
                                                                .child(
                                                                    text(if saving {
                                                                        i18n::tr(
                                                                            locale,
                                                                            "gamepad_profile.saving",
                                                                        )
                                                                    } else {
                                                                        i18n::tr(
                                                                            locale,
                                                                            "gamepad_profile.save",
                                                                        )
                                                                    })
                                                                    .text_size(px(12.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(0xffffff)),
                                                                ),
                                                        ),
                                                ),
                                        )
                                        .into_element()
                                })),
                        ),
                )
                .into_element()
        },
    )
}
