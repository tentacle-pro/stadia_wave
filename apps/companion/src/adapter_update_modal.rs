use std::sync::{Arc, Mutex};

use nsh_base::{button, dialog};
use nsh_core::prelude::*;

use crate::adapter_updater::{self, AdapterUpdateState, FlashStage};
use crate::i18n::{self, Locale};
use crate::network::{Command, ViewState};
use crate::pages::{INK, MINT, MUTED, control, rule};

pub(crate) fn modal(
    locale: Signal<Locale>,
    open: Signal<bool>,
    fw_update: Signal<AdapterUpdateState>,
    fw_update_shared: Arc<Mutex<AdapterUpdateState>>,
    model: Signal<ViewState>,
    cmd_tx: tokio::sync::mpsc::UnboundedSender<Command>,
) -> impl IntoElement {
    when(
        move || open.get(),
        move || {
            let shared_cancel = fw_update_shared.clone();
            let shared_close_x = fw_update_shared.clone();
            let shared_close_done = fw_update_shared.clone();
            let shared_close_idle = fw_update_shared.clone();
            let shared_check = fw_update_shared.clone();
            let shared_flash = fw_update_shared.clone();
            let cmd_flash = cmd_tx.clone();

            dialog()
                .on_cancel(move || {
                    if !fw_update.get().stage.is_busy() {
                        adapter_updater::reset_if_finished(&shared_cancel);
                        open.set(false);
                    }
                })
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
                                            text(move || i18n::tr(locale, "adapter_update.title"))
                                                .text_size(px(15.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(INK)),
                                        )
                                        .child(
                                            button()
                                                .disabled(move || fw_update.get().stage.is_busy())
                                                .on_press(move || {
                                                    adapter_updater::reset_if_finished(
                                                        &shared_close_x,
                                                    );
                                                    open.set(false);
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
                                    let _ = locale.get();
                                    let st = fw_update.get();
                                    let cur_ver = model
                                        .get()
                                        .firmware_version
                                        .map(|v| format!("v{v}"))
                                        .unwrap_or_else(|| i18n::tr(locale, "adapter_update.not_detected"));
                                    let latest_ver = st
                                        .latest
                                        .as_ref()
                                        .map(|r| format!("v{}", r.version))
                                        .unwrap_or_else(|| "—".into());

                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .px_3()
                                        .py_2()
                                        .rounded_md()
                                        .bg(rgb(0xf4f8f7))
                                        .child(
                                            text(i18n::tfr(locale, "adapter_update.current_fw", &[("ver", &cur_ver)]))
                                                .text_size(px(12.0))
                                                .text_color(rgb(MUTED)),
                                        )
                                        .child(
                                            text(i18n::tfr(locale, "adapter_update.latest_fw", &[("ver", &latest_ver)]))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(MINT)),
                                        )
                                }))
                                .child(
                                    // Preserve NVS configuration callout
                                    view()
                                        .p_3()
                                        .rounded_md()
                                        .bg(rgb(0xedf7f4))
                                        .border_1()
                                        .border_color(rgb(0xc7e5dc))
                                        .child(
                                            text(move || i18n::tr(locale, "adapter_update.safe_callout"))
                                                .text_size(px(11.5))
                                                .text_color(rgb(0x1f5c4e)),
                                        ),
                                )
                                .child(dynamic(move || {
                                    let _ = locale.get();
                                    let st = fw_update.get();
                                    if let Some(rel) = st.latest {
                                        view()
                                            .gap_1()
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        text(i18n::tfr(locale, "common.changelog", &[("title", &rel.title)]))
                                                            .text_size(px(12.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(INK)),
                                                    )
                                                    .child(
                                                        button()
                                                            .on_press({
                                                                let url = rel.html_url.clone();
                                                                move || {
                                                                    let u = url.clone();
                                                                    spawn(async move {
                                                                        let _ = open_url(&u).await;
                                                                    });
                                                                }
                                                            })
                                                            .child(
                                                                text(i18n::tr(locale, "common.view_on_github"))
                                                                    .text_size(px(11.0))
                                                                    .text_color(rgb(MINT)),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                scroll()
                                                    .max_h(px(160.0))
                                                    .p_3()
                                                    .rounded_md()
                                                    .bg(rgb(0xf8fbfa))
                                                    .border_1()
                                                    .border_color(rgb(0xe2ebe8))
                                                    .child(
                                                        text(rel.changelog)
                                                            .text_size(px(11.5))
                                                            .text_color(rgb(INK)),
                                                    ),
                                            )
                                    } else if let Some(err) = st.check_error {
                                        view().p_2().child(
                                            text(i18n::tfr(locale, "common.check_failed", &[("err", &err)]))
                                                .text_size(px(11.5))
                                                .text_color(rgb(0xb42318)),
                                        )
                                    } else {
                                        view().p_2().child(
                                            text(if st.checking {
                                                i18n::tr(locale, "adapter_update.fetching_github")
                                            } else {
                                                i18n::tr(locale, "adapter_update.no_firmware")
                                            })
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED)),
                                        )
                                    }
                                }))
                                .child(dynamic(move || {
                                    let st = fw_update.get();
                                    if matches!(st.stage, FlashStage::Idle) {
                                        return view().into_element();
                                    }
                                    let is_err = matches!(st.stage, FlashStage::Failed(_));
                                    let is_done = matches!(st.stage, FlashStage::Done);
                                    let pct_w = (st.progress.clamp(0.0, 1.0) * 516.0).max(8.0);
                                    let bar_color = if is_err {
                                        0xd92d20
                                    } else {
                                        MINT
                                    };
                                    let text_color = if is_err {
                                        0xb42318
                                    } else if is_done {
                                        0x1f5c4e
                                    } else {
                                        INK
                                    };
                                    view()
                                        .gap_1()
                                        .pt_1()
                                        .child(
                                            view()
                                                .w(px(516.0))
                                                .h(px(6.0))
                                                .rounded_full()
                                                .bg(rgb(0xe6efec))
                                                .child(
                                                    view()
                                                        .w(px(pct_w))
                                                        .h(px(6.0))
                                                        .rounded_full()
                                                        .bg(rgb(bar_color)),
                                                ),
                                        )
                                        .child(
                                            text(st.status_text)
                                                .text_size(px(11.5))
                                                .text_color(rgb(text_color)),
                                        )
                                        .child({
                                            let has_logs = !st.logs.is_empty();
                                            let log_text = st.logs.join("\n");
                                            when(
                                                move || has_logs,
                                                move || {
                                                    let t = log_text.clone();
                                                    scroll()
                                                        .mt_1()
                                                        .max_h(px(120.0))
                                                        .p_2()
                                                        .rounded_md()
                                                        .bg(rgb(0xf4f8f7))
                                                        .border_1()
                                                        .border_color(rgb(0xdbe7e3))
                                                        .child(
                                                            text(t)
                                                                .text_size(px(10.5))
                                                                .text_color(rgb(MUTED)),
                                                        )
                                                },
                                            )
                                        })
                                        .child(when(
                                            move || is_err,
                                            move || {
                                                view()
                                                    .mt_1()
                                                    .p_2()
                                                    .rounded_md()
                                                    .bg(rgb(0xfffbeb))
                                                    .border_1()
                                                    .border_color(rgb(0xfde68a))
                                                    .child(
                                                        text(i18n::tr(
                                                            locale,
                                                            "adapter_update.manual_boot_tip",
                                                        ))
                                                        .text_size(px(11.5))
                                                        .text_color(rgb(0x92400e)),
                                                    )
                                            },
                                        ))
                                        .into_element()
                                }))
                                .child(rule())
                                .child(dynamic(move || {
                                    let _ = locale.get();
                                    let st = fw_update.get();
                                    let is_done = matches!(st.stage, FlashStage::Done);
                                    let is_busy = st.stage.is_busy();
                                    let is_checking = st.checking;
                                    let has_latest = st.latest.is_some();
                                    let is_failed = matches!(st.stage, FlashStage::Failed(_));

                                    if is_done {
                                        let s_done = shared_close_done.clone();
                                        return view()
                                            .flex_row()
                                            .items_center()
                                            .justify_end()
                                            .child(
                                                button()
                                                    .on_press(move || {
                                                        adapter_updater::reset_if_finished(&s_done);
                                                        open.set(false);
                                                    })
                                                    .child(
                                                        view()
                                                            .px_4()
                                                            .py_1()
                                                            .rounded_md()
                                                            .bg(rgb(MINT))
                                                            .child(
                                                                text(i18n::tr(locale, "common.close"))
                                                                    .text_size(px(12.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(0xffffff)),
                                                            ),
                                                    ),
                                            )
                                            .into_element();
                                    }

                                    let s_chk = shared_check.clone();
                                    let s_fl = shared_flash.clone();
                                    let s_idle = shared_close_idle.clone();
                                    let tx_fl = cmd_flash.clone();

                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            button()
                                                .disabled(move || is_checking || is_busy)
                                                .on_press(move || {
                                                    adapter_updater::trigger_check_now(
                                                        s_chk.clone(),
                                                    )
                                                })
                                                .child(
                                                    control().child(
                                                        text(if is_checking {
                                                            i18n::tr(locale, "common.checking")
                                                        } else {
                                                            i18n::tr(locale, "common.recheck")
                                                        })
                                                        .text_size(px(12.0))
                                                        .text_color(rgb(INK)),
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
                                                        .disabled(move || is_busy)
                                                        .on_press(move || {
                                                            adapter_updater::reset_if_finished(
                                                                &s_idle,
                                                            );
                                                            open.set(false);
                                                        })
                                                        .child(
                                                            control().child(
                                                                text(i18n::tr(locale, "common.close"))
                                                                    .text_size(px(12.0))
                                                                    .text_color(rgb(MUTED)),
                                                            ),
                                                        ),
                                                )
                                                .child(
                                                    button()
                                                        .disabled(move || is_busy || !has_latest)
                                                        .on_press(move || {
                                                            if let Some(rel) =
                                                                fw_update.get().latest
                                                            {
                                                                adapter_updater::start_flash_update(
                                                                    s_fl.clone(),
                                                                    tx_fl.clone(),
                                                                    rel,
                                                                );
                                                            }
                                                        })
                                                        .child(
                                                            view()
                                                                .px_3()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(MINT))
                                                                .child(
                                                                    text(if is_busy {
                                                                        i18n::tr(locale, "adapter_update.upgrading")
                                                                    } else if is_failed {
                                                                        i18n::tr(locale, "adapter_update.retry_upgrade")
                                                                    } else {
                                                                        i18n::tr(locale, "adapter_update.upgrade_now")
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
        },
    )
}
