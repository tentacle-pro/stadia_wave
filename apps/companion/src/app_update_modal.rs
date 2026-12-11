use std::sync::{Arc, Mutex};

use nsh_base::{button, dialog};
use nsh_core::prelude::*;

use crate::app_updater::{self, AppUpdateStage, AppUpdateState};
use crate::i18n::{self, Locale};
use crate::pages::{INK, MINT, MUTED, control, rule};

pub(crate) fn modal(
    locale: Signal<Locale>,
    open: Signal<bool>,
    app_update: Signal<AppUpdateState>,
    app_update_shared: Arc<Mutex<AppUpdateState>>,
) -> impl IntoElement {
    when(
        move || open.get(),
        move || {
            let shared_check = app_update_shared.clone();
            let shared_install = app_update_shared.clone();

            dialog()
                .on_cancel(move || {
                    if !app_update.get().stage.is_busy() {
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
                                .w(px(540.0))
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
                                            text(move || i18n::tr(locale, "app_update.title"))
                                                .text_size(px(15.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(INK)),
                                        )
                                        .child(
                                            button()
                                                .disabled(move || app_update.get().stage.is_busy())
                                                .on_press(move || open.set(false))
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
                                    let st = app_update.get();
                                    let cur_ver = format!("v{}", app_updater::current_app_version());
                                    let latest_ver = st
                                        .latest
                                        .as_ref()
                                        .map(|r| format!("v{}", r.version))
                                        .unwrap_or_else(|| i18n::tr(locale, "app_update.up_to_date"));

                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .px_3()
                                        .py_2()
                                        .rounded_md()
                                        .bg(rgb(0xf4f8f7))
                                        .child(
                                            text(i18n::tfr(locale, "app_update.current_version", &[("ver", &cur_ver)]))
                                                .text_size(px(12.0))
                                                .text_color(rgb(MUTED)),
                                        )
                                        .child(
                                            text(i18n::tfr(locale, "app_update.latest_version", &[("ver", &latest_ver)]))
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(MINT)),
                                        )
                                }))
                                .child(dynamic(move || {
                                    let _ = locale.get();
                                    let st = app_update.get();
                                    if let Some(rel) = st.latest {
                                        view()
                                            .gap_2()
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
                                            .child(when(
                                                move || !st.can_install,
                                                move || {
                                                    view()
                                                        .p_2()
                                                        .rounded_md()
                                                        .bg(rgb(0xfff7ed))
                                                        .border_1()
                                                        .border_color(rgb(0xfed7aa))
                                                        .child(
                                                            text(move || i18n::tr(locale, "app_update.dev_env_notice"))
                                                                .text_size(px(11.5))
                                                                .text_color(rgb(0x9a3412)),
                                                        )
                                                },
                                            ))
                                    } else if let Some(err) = st.check_error {
                                        view().p_2().child(
                                            text(i18n::tfr(locale, "common.check_failed", &[("err", &err)]))
                                                .text_size(px(11.5))
                                                .text_color(rgb(0xb42318)),
                                        )
                                    } else {
                                        view().p_2().child(
                                            text(if st.checking {
                                                i18n::tr(locale, "app_update.checking_github")
                                            } else {
                                                i18n::tr(locale, "app_update.already_latest")
                                            })
                                            .text_size(px(11.5))
                                            .text_color(rgb(MUTED)),
                                        )
                                    }
                                }))
                                .child(dynamic(move || {
                                    let st = app_update.get();
                                    if matches!(st.stage, AppUpdateStage::Idle) {
                                        return view().into_element();
                                    }
                                    let is_err = matches!(
                                        st.stage,
                                        AppUpdateStage::Failed(_) | AppUpdateStage::RestartNeeded(_)
                                    );
                                    let pct_w = (st.progress.clamp(0.0, 1.0) * 496.0).max(8.0);
                                    let bar_color = if is_err { 0xd92d20 } else { MINT };
                                    let text_color = if is_err { 0xb42318 } else { INK };
                                    view()
                                        .gap_1()
                                        .pt_1()
                                        .child(
                                            view()
                                                .w(px(496.0))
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
                                        .into_element()
                                }))
                                .child(rule())
                                .child(dynamic(move || {
                                    let _ = locale.get();
                                    let st = app_update.get();
                                    let is_busy = st.stage.is_busy();
                                    let is_checking = st.checking;
                                    let is_failed = matches!(st.stage, AppUpdateStage::Failed(_));
                                    let latest_rel = st.latest.clone();
                                    let can_install = st.can_install;

                                    if matches!(st.stage, AppUpdateStage::RestartNeeded(_)) {
                                        let shared = shared_install.clone();
                                        return view()
                                            .flex_row()
                                            .items_center()
                                            .justify_end()
                                            .gap_2()
                                            .child(
                                                button().on_press(move || open.set(false)).child(
                                                    control().child(
                                                        text(i18n::tr(locale, "common.close"))
                                                            .text_size(px(12.0))
                                                            .text_color(rgb(MUTED)),
                                                    ),
                                                ),
                                            )
                                            .child(
                                                button()
                                                    .on_press(move || shared.lock().unwrap().retry_restart())
                                                    .child(
                                                        view()
                                                            .px_3()
                                                            .py_1()
                                                            .rounded_md()
                                                            .bg(rgb(MINT))
                                                            .child(
                                                                text(i18n::tr(locale, "app_update.retry_restart"))
                                                                    .text_size(px(12.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(rgb(0xffffff)),
                                                            ),
                                                    ),
                                            )
                                            .into_element();
                                    }

                                    let s_chk = shared_check.clone();
                                    let s_inst = shared_install.clone();

                                    view()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            button()
                                                .disabled(move || is_checking || is_busy)
                                                .on_press(move || {
                                                    app_updater::trigger_check_now(s_chk.clone())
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
                                                        .on_press(move || open.set(false))
                                                        .child(
                                                            control().child(
                                                                text(i18n::tr(locale, "common.close"))
                                                                    .text_size(px(12.0))
                                                                    .text_color(rgb(MUTED)),
                                                            ),
                                                        ),
                                                )
                                                .child(when(
                                                    {
                                                        let has_rel = latest_rel.is_some();
                                                        move || has_rel
                                                    },
                                                    move || {
                                                        let rel_btn = latest_rel.clone().unwrap();
                                                        let s_go = s_inst.clone();
                                                        button()
                                                            .disabled(move || is_busy)
                                                            .on_press(move || {
                                                                if can_install {
                                                                    app_updater::start_app_update(
                                                                        s_go.clone(),
                                                                        rel_btn.clone(),
                                                                    );
                                                                } else {
                                                                    let u = rel_btn.html_url.clone();
                                                                    spawn(async move {
                                                                        let _ = open_url(&u).await;
                                                                    });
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
                                                                            i18n::tr(locale, "app_update.updating")
                                                                        } else if !can_install {
                                                                            i18n::tr(locale, "app_update.go_download")
                                                                        } else if is_failed {
                                                                            i18n::tr(locale, "app_update.retry_update")
                                                                        } else {
                                                                            i18n::tr(locale, "app_update.update_and_restart")
                                                                        })
                                                                        .text_size(px(12.0))
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(rgb(0xffffff)),
                                                                    ),
                                                            )
                                                    },
                                                )),
                                        )
                                        .into_element()
                                })),
                        ),
                )
        },
    )
}
