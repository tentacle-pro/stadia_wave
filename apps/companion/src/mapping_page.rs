use crate::{
    diag_log,
    i18n::{self, Locale},
    llm,
    mapping::{self, Action, Config, Shortcut},
    network::ViewState,
    orchestrator::{self, ChatMessage, ChatRole},
    pages,
};
use base64::Engine;
use nsh_base::{button, switch};
use nsh_core::{
    element::{ImageSrc, Painter, canvas, image, input},
    keyboard::{KeyCapture, KeyEvent},
    prelude::*,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

const HOTSPOTS: &[(&str, f32, f32)] = &[
    ("l1", 117.0, 21.0),
    ("r1", 352.0, 21.0),
    ("l2", 62.0, 21.0),
    ("r2", 408.0, 21.0),
    ("dpad_up", 132.0, 112.0),
    ("dpad_down", 132.0, 151.0),
    ("dpad_left", 111.0, 132.0),
    ("dpad_right", 154.0, 132.0),
    ("a", 345.0, 155.0),
    ("b", 369.0, 130.0),
    ("x", 319.0, 130.0),
    ("y", 344.0, 105.0),
    ("left_stick", 179.0, 181.0),
    ("right_stick", 295.0, 181.0),
    ("options", 195.0, 104.0),
    ("menu", 280.0, 104.0),
    ("capture", 263.0, 131.0),
];

const ALL_HOTSPOTS: &[(&str, f32, f32)] = &[
    ("l2", 74.0, 22.0),
    ("l1", 126.0, 44.0),
    ("r1", 344.0, 44.0),
    ("r2", 396.0, 22.0),
    ("dpad_up", 131.0, 114.0),
    ("dpad_down", 131.0, 152.0),
    ("dpad_left", 111.0, 133.0),
    ("dpad_right", 151.0, 133.0),
    ("a", 339.0, 156.0),
    ("b", 363.0, 132.0),
    ("x", 314.0, 132.0),
    ("y", 339.0, 108.0),
    ("left_stick", 178.0, 181.0),
    ("right_stick", 292.0, 181.0),
    ("options", 191.0, 108.0),
    ("menu", 277.0, 108.0),
    ("assistant", 207.0, 134.0),
    ("capture", 261.0, 134.0),
    ("stadia", 235.0, 181.0),
];

fn controller_uri() -> String {
    format!(
        "data:image/webp;base64,{}",
        base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../assets/controller.webp"))
    )
}

fn button_guide(locale: Locale, id: &str) -> (&'static str, &'static str, &'static str) {
    let (name_k, layer_k, desc_k) = match id {
        "stadia" => (
            "plugins.key.stadia_name",
            "plugins.key.stadia_layer",
            "plugins.key.stadia_desc",
        ),
        "assistant" => (
            "plugins.key.assistant_name",
            "plugins.key.assistant_layer",
            "plugins.key.assistant_desc",
        ),
        "options" => ("plugins.key.options_name", "", "plugins.key.options_desc"),
        "menu" => ("plugins.key.menu_name", "", "plugins.key.menu_desc"),
        "capture" => ("plugins.key.capture_name", "", "plugins.key.capture_desc"),
        "l1" => ("plugins.key.l1_name", "", "plugins.key.l1_desc"),
        "r1" => ("plugins.key.r1_name", "", "plugins.key.r1_desc"),
        "l2" => ("plugins.key.l2_name", "", "plugins.key.l2_desc"),
        "r2" => ("plugins.key.r2_name", "", "plugins.key.r2_desc"),
        "dpad_up" => ("plugins.key.dpad_up_name", "", "plugins.key.dpad_up_desc"),
        "dpad_down" => (
            "plugins.key.dpad_down_name",
            "",
            "plugins.key.dpad_down_desc",
        ),
        "dpad_left" => (
            "plugins.key.dpad_left_name",
            "",
            "plugins.key.dpad_left_desc",
        ),
        "dpad_right" => (
            "plugins.key.dpad_right_name",
            "",
            "plugins.key.dpad_right_desc",
        ),
        "a" => ("plugins.key.a_name", "", "plugins.key.a_desc"),
        "b" => ("plugins.key.b_name", "", "plugins.key.b_desc"),
        "x" => ("plugins.key.x_name", "", "plugins.key.x_desc"),
        "y" => ("plugins.key.y_name", "", "plugins.key.y_desc"),
        "left_stick" => ("plugins.key.lstick_name", "", "plugins.key.lstick_desc"),
        "right_stick" => ("plugins.key.rstick_name", "", "plugins.key.rstick_desc"),
        _ => ("plugins.key.default_name", "", "plugins.key.default_desc"),
    };
    let layer = if layer_k.is_empty() {
        "Layer 1/2"
    } else {
        i18n::t_for(locale, layer_k)
    };
    (
        i18n::t_for(locale, name_k),
        layer,
        i18n::t_for(locale, desc_k),
    )
}

fn mini_switch(
    label: impl Fn() -> String + 'static,
    checked: impl Fn() -> bool + 'static,
    on_change: impl Fn(&bool) + 'static,
) -> impl IntoElement {
    switch()
        .accessibility_label(move || Some(label().into()))
        .checked(checked)
        .on_change(on_change)
        .track_style(|s| {
            s.w(px(34.0))
                .p(px(2.0))
                .rounded_full()
                .bg(rgb(0x9fb0aa))
                .checked(|s| s.bg(rgb(pages::MINT)))
        })
        .thumb_style(|s| {
            s.size(px(16.0))
                .rounded_full()
                .bg(rgb(0xffffff))
                .shadow_sm()
                .checked(|s| s.translate_x(px(14.0)))
        })
}

fn small_button_tr(
    locale: Signal<Locale>,
    key: &'static str,
    action: impl Fn() + 'static,
) -> impl IntoElement {
    button()
        .on_press(action)
        .child(pages::control().child(text(move || i18n::tr(locale, key)).text_size(px(12.0))))
}

fn selected_action(config: &Config, selected: &str) -> Action {
    config
        .bindings
        .get(selected)
        .cloned()
        .unwrap_or(Action::None)
}
fn set_action(draft: Signal<Config>, selected: Signal<String>, action: Action) {
    let mut config = draft.get();
    config.bindings.insert(selected.get(), action);
    draft.set(config);
}

fn format_plugin_source(locale: Locale, def: &wave_behavior::Definition) -> String {
    match &def.program {
        wave_behavior::Program::Script { source } => {
            let inputs: Vec<&str> = def.inputs.iter().map(String::as_str).collect();
            let app = if def.app_filter.is_empty() {
                i18n::t_for(locale, "plugins.scope_global").to_owned()
            } else {
                def.app_filter.join(", ")
            };
            i18n::tf_for(
                locale,
                "plugins.source_header",
                &[
                    ("name", &def.name),
                    ("id", &def.id),
                    ("inputs", &inputs.join(", ")),
                    ("scope", &app),
                    (
                        "desc",
                        if def.description.is_empty() {
                            "-"
                        } else {
                            &def.description
                        },
                    ),
                    ("code", source.trim()),
                ],
            )
        }
        wave_behavior::Program::Rules { .. } => {
            serde_json::to_string_pretty(def).unwrap_or_default()
        }
    }
}

pub fn page(
    locale: Signal<Locale>,
    model: Signal<ViewState>,
    nav_page: Signal<usize>,
    log_drawer_open: Signal<bool>,
    dirty_state: Signal<bool>,
    notice: Signal<String>,
) -> impl IntoElement {
    let show_base = signal(false);
    let selected_plugin: Signal<Option<String>> = signal(None);
    let plugin_ver = signal(0u64);
    let base_ver = signal(0u64);
    let inspected_btn = signal("options".to_owned());
    let show_code = signal(false);
    let renaming = signal(false);
    let rename_draft = signal(String::new());
    let composer = signal(String::new());
    let sending = signal(false);
    let stage_text = signal(String::new());
    let chat_error = signal(String::new());
    let chat_ver = signal(0u64);

    // In-memory only: 1 Session = 1 Plugin (None = New Plugin), hard-capped to 5 turns, cleared on restart.
    let sessions: Arc<Mutex<HashMap<Option<String>, Vec<ChatMessage>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let pending_reply: Arc<
        Mutex<
            Option<(
                Option<String>,
                anyhow::Result<orchestrator::OrchestratorReply>,
            )>,
        >,
    > = Arc::new(Mutex::new(None));
    let live_stage: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));

    let poll_pending = pending_reply.clone();
    let poll_sessions = sessions.clone();
    let poll_stage = live_stage.clone();
    set_interval(Duration::from_millis(120), move || {
        if sending.get() {
            let st = poll_stage.lock().unwrap().clone();
            if stage_text.get() != st {
                stage_text.set(st);
            }
        }
        if let Some((session_key, result)) = poll_pending.lock().unwrap().take() {
            sending.set(false);
            stage_text.set(String::new());
            match result {
                Ok(reply) => {
                    chat_error.set(String::new());
                    let mut map = poll_sessions.lock().unwrap();
                    let next_key = if session_key.is_none() && reply.mounted_plugin_id.is_some() {
                        let new_id = reply.mounted_plugin_id.clone();
                        let mut existing = map.remove(&None).unwrap_or_default();
                        existing.push(ChatMessage {
                            role: ChatRole::Assistant,
                            text: reply.text,
                            mounted_plugin_id: reply.mounted_plugin_id.clone(),
                        });
                        orchestrator::trim_history(&mut existing);
                        map.insert(new_id.clone(), existing);
                        new_id
                    } else {
                        let entry = map.entry(session_key.clone()).or_default();
                        entry.push(ChatMessage {
                            role: ChatRole::Assistant,
                            text: reply.text,
                            mounted_plugin_id: reply.mounted_plugin_id.clone(),
                        });
                        orchestrator::trim_history(entry);
                        session_key
                    };
                    drop(map);
                    if reply.mounted_plugin_id.is_some() {
                        selected_plugin.set(next_key);
                        plugin_ver.set(plugin_ver.get() + 1);
                    }
                    chat_ver.set(chat_ver.get() + 1);
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    diag_log::push("ERROR", format!("AI 编排请求失败：{msg}"));
                    chat_error.set(msg);
                }
            }
        }
    });

    let send_prompt = {
        let sessions = sessions.clone();
        let pending_reply = pending_reply.clone();
        let live_stage = live_stage.clone();
        move |prompt_text: String| {
            let trimmed = prompt_text.trim().to_owned();
            if trimmed.is_empty() || sending.get() {
                return;
            }
            let key = selected_plugin.get();
            let history_snapshot = {
                let mut map = sessions.lock().unwrap();
                let entry = map.entry(key.clone()).or_default();
                let prev = entry.clone();
                entry.push(ChatMessage {
                    role: ChatRole::User,
                    text: trimmed.clone(),
                    mounted_plugin_id: None,
                });
                orchestrator::trim_history(entry);
                prev
            };
            // Must read Storage/Keychain on the UI thread before spawning worker thread!
            let target = llm::active_target();
            diag_log::push(
                "LLM",
                format!(
                    "开始编排对话：provider={} model={} endpoint={}",
                    target.provider, target.model, target.endpoint
                ),
            );
            composer.set(String::new());
            chat_error.set(String::new());
            *live_stage.lock().unwrap() = i18n::t("plugins.preparing_request").into();
            stage_text.set(i18n::t("plugins.preparing_request").into());
            sending.set(true);
            chat_ver.set(chat_ver.get() + 1);

            let pending = pending_reply.clone();
            let stage_cb = live_stage.clone();
            std::thread::spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(anyhow::Error::from)
                        .and_then(|rt| {
                            rt.block_on(orchestrator::run_turn(
                                &target,
                                key.as_deref(),
                                &history_snapshot,
                                &trimmed,
                                |st| {
                                    *stage_cb.lock().unwrap() = st.to_owned();
                                },
                            ))
                        })
                }))
                .unwrap_or_else(|panic_val| {
                    let msg = panic_val
                        .downcast_ref::<&str>()
                        .copied()
                        .or_else(|| panic_val.downcast_ref::<String>().map(String::as_str))
                        .unwrap_or("unknown panic");
                    Err(anyhow::anyhow!(
                        "{}",
                        i18n::tf("plugins.err_worker_panicked", &[("msg", msg)])
                    ))
                });
                *pending.lock().unwrap() = Some((key, res));
            });
        }
    };

    view()
        .flex_1()
        .min_h(px(0.0))
        .gap_2()
        .child(when(
            move || !show_base.get(),
            move || {
                let sessions_view = sessions.clone();
                let sessions_pills = sessions.clone();
                let sessions_ctrl = sessions.clone();
                let send_btn = send_prompt.clone();
                let send_conflict = send_prompt.clone();
                let send_chip1 = send_prompt.clone();
                let send_chip2 = send_prompt.clone();
                let send_chip3 = send_prompt.clone();
                let uri = controller_uri();

                let llm_ready = llm::is_provider_configured(llm::provider_by_id(
                    &llm::active_target().provider,
                ));

                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap_2()
                    .child(
                        // Compact top header bar
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .child(
                                        text(move || i18n::tr(locale, "plugins.title"))
                                            .text_size(px(18.0))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .child(
                                        text(move || i18n::tr(locale, "plugins.subtitle"))
                                            .text_size(px(11.5))
                                            .text_color(rgb(pages::MUTED)),
                                    ),
                            )
                            .child(when(
                                move || !llm_ready,
                                move || {
                                    button()
                                        .on_press(move || nav_page.set(2))
                                        .child(
                                            view()
                                                .px_2()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(0xfef3c7))
                                                .child(
                                                    text(move || i18n::tr(locale, "plugins.configure_llm_first"))
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(0xb45309)),
                                                ),
                                        )
                                },
                            )),
                    )
                    .child(pages::rule())
                    .child(
                        // 50/50 Split Studio Body (stretches with window height)
                        view()
                            .flex_1()
                            .min_h(px(0.0))
                            .flex_row()
                            .gap_4()
                            .child(
                                // LEFT HALF (~50%): Interactive Controller Diagram + Layer 0 + Layer 1
                                view()
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .gap_2()
                                    .child(
                                        // Interactive Controller Diagram Card
                                        view()
                                            .p_2()
                                            .gap_1()
                                            .rounded_lg()
                                            .bg(rgb(0xf4f8f6))
                                            .border_1()
                                            .border_color(rgb(0xdde8e4))
                                            .items_center()
                                            .child({
                                                let scale = 0.72_f32;
                                                let y_offset = 4.0_f32;
                                                view()
                                                    .relative()
                                                    .w(px(470.0 * scale))
                                                    .h(px(300.0 * scale - y_offset))
                                                    .child(
                                                        image(ImageSrc::from(uri))
                                                            .absolute()
                                                            .left(px(0.0))
                                                            .top(px(65.0 * scale - y_offset))
                                                            .w(px(470.0 * scale))
                                                            .h(px(235.0 * scale)),
                                                    )
                                                    .child(
                                                        // Draw L2 / R2 trigger silhouettes & subtle shoulder guide lines
                                                        canvas(move || {
                                                            let s = scale;
                                                            let yo = y_offset;
                                                            // Left trigger (L2) silhouette to the left of L2 badge
                                                            let mut p = Painter::new()
                                                                .stroke_style(rgb(0x7c968d))
                                                                .fill_style(rgba(0x7c968d33))
                                                                .line_width(1.6)
                                                                .begin_path()
                                                                .move_to(54.0 * s, 10.0 * s - yo)
                                                                .line_to(41.0 * s, 13.0 * s - yo)
                                                                .line_to(35.0 * s, 27.0 * s - yo)
                                                                .line_to(44.0 * s, 35.0 * s - yo)
                                                                .line_to(54.0 * s, 28.0 * s - yo)
                                                                .close_path()
                                                                .fill()
                                                                .stroke();
                                                            // Right trigger (R2) silhouette to the right of R2 badge
                                                            p = p
                                                                .begin_path()
                                                                .move_to(416.0 * s, 10.0 * s - yo)
                                                                .line_to(429.0 * s, 13.0 * s - yo)
                                                                .line_to(435.0 * s, 27.0 * s - yo)
                                                                .line_to(426.0 * s, 35.0 * s - yo)
                                                                .line_to(416.0 * s, 28.0 * s - yo)
                                                                .close_path()
                                                                .fill()
                                                                .stroke();
                                                            // Subtle guide lines connecting L2/L1 and R1/R2 to shoulders
                                                            p.stroke_style(rgb(0xb4c7c0))
                                                                .line_width(1.0)
                                                                .begin_path()
                                                                .move_to(74.0 * s, 34.0 * s - yo)
                                                                .line_to(86.0 * s, 60.0 * s - yo)
                                                                .move_to(126.0 * s, 56.0 * s - yo)
                                                                .line_to(130.0 * s, 68.0 * s - yo)
                                                                .move_to(344.0 * s, 56.0 * s - yo)
                                                                .line_to(340.0 * s, 68.0 * s - yo)
                                                                .move_to(396.0 * s, 34.0 * s - yo)
                                                                .line_to(384.0 * s, 60.0 * s - yo)
                                                                .stroke()
                                                        })
                                                        .absolute()
                                                        .w_full()
                                                        .h_full(),
                                                    )
                                                    .children(ALL_HOTSPOTS.iter().map(
                                                        |&(id, x, y)| {
                                                            let is_l0 =
                                                                id == "stadia" || id == "assistant";
                                                            let sx = x * scale;
                                                            let sy = y * scale - y_offset;
                                                            button()
                                                                .absolute()
                                                                .left(px(sx - 11.0))
                                                                .top(px(sy - 11.0))
                                                                .on_press(move || {
                                                                    inspected_btn.set(id.into());
                                                                })
                                                                .child(
                                                                    view()
                                                                        .w(px(22.0))
                                                                        .h(px(22.0))
                                                                        .rounded_full()
                                                                        .border(px(1.5))
                                                                        .border_color(move || {
                                                                            let held = model
                                                                                .get()
                                                                                .held
                                                                                .iter()
                                                                                .any(|k| {
                                                                                    k.eq_ignore_ascii_case(
                                                                                        id,
                                                                                    )
                                                                                });
                                                                            if held
                                                                                || inspected_btn
                                                                                    .get()
                                                                                    == id
                                                                            {
                                                                                rgb(if is_l0 {
                                                                                    0xd97706
                                                                                } else {
                                                                                    pages::MINT
                                                                                })
                                                                            } else {
                                                                                rgb(if is_l0 {
                                                                                    0xe5c185
                                                                                } else {
                                                                                    0xa6bfb6
                                                                                })
                                                                            }
                                                                        })
                                                                        .bg(move || {
                                                                            let held = model
                                                                                .get()
                                                                                .held
                                                                                .iter()
                                                                                .any(|k| {
                                                                                    k.eq_ignore_ascii_case(
                                                                                        id,
                                                                                    )
                                                                                });
                                                                            if held {
                                                                                rgba(0x21ad8977)
                                                                            } else if inspected_btn
                                                                                .get()
                                                                                == id
                                                                            {
                                                                                rgba(0x21ad8933)
                                                                            } else {
                                                                                rgba(0x00000000)
                                                                            }
                                                                        })
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .child(
                                                                            text(match id {
                                                                                "l1" => "L1",
                                                                                "r1" => "R1",
                                                                                "l2" => "L2",
                                                                                "r2" => "R2",
                                                                                _ => "",
                                                                            })
                                                                            .text_size(px(8.5))
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(rgb(
                                                                                pages::INK,
                                                                            )),
                                                                        ),
                                                                )
                                                        },
                                                    ))
                                            })
                                            .child(
                                                // Active / selected button callout bar
                                                view()
                                                    .w_full()
                                                    .flex_row()
                                                    .items_center()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_md()
                                                    .bg(rgb(0xffffff))
                                                    .child(
                                                        text(move || {
                                                            let held = model.get().held;
                                                            let active_id = held
                                                                .first()
                                                                .map(|s| s.to_ascii_lowercase())
                                                                .unwrap_or_else(|| {
                                                                    inspected_btn.get()
                                                                });
                                                            let (name, _, desc) =
                                                                button_guide(locale.get(), &active_id);
                                                            format!("{name} · {desc}")
                                                        })
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(pages::INK)),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        // Scrollable Layer 0 + Layer 1 list
                                        scroll().flex_1().min_h(px(0.0)).child(dynamic(move || {
                                            let _ = locale.get();
                                            let _ = base_ver.get();
                                            let (cfg, _) = mapping::load();
                                            let defaults = Config::default();
                                            let master_on = cfg.enabled;

                                            // Order Layer 1 bindings cleanly
                                            let l1_order: Vec<&str> = vec![
                                                "left_stick",
                                                "right_stick",
                                                "l1",
                                                "l2",
                                                "r2",
                                                "a",
                                                "b",
                                                "x",
                                                "y",
                                                "dpad_left",
                                                "dpad_right",
                                                "dpad_up",
                                                "dpad_down",
                                                "r1",
                                                "options",
                                                "menu",
                                                "capture",
                                                "l3",
                                                "r3",
                                            ];
                                            let l1_rows: Vec<(String, String, String, bool)> =
                                                l1_order
                                                    .into_iter()
                                                    .filter_map(|k| {
                                                        let def_act = defaults.bindings.get(k);
                                                        let cur_act = cfg.bindings.get(k);
                                                        // Show all keys that have a default mapping or a custom mapping
                                                        let display_act = match (cur_act, def_act) {
                                                            (Some(a), _)
                                                                if !matches!(a, Action::None) =>
                                                            {
                                                                (a.label(), true)
                                                            }
                                                            (_, Some(d))
                                                                if !matches!(d, Action::None) =>
                                                            {
                                                                (d.label(), false)
                                                            }
                                                            _ => return None,
                                                        };
                                                        let label = mapping::input_label(k).to_owned();
                                                        Some((
                                                            k.to_owned(),
                                                            label,
                                                            display_act.0,
                                                            display_act.1,
                                                        ))
                                                    })
                                                    .collect();

                                            view()
                                                .gap_2()
                                                .pr_1()
                                                .child(
                                                    // Reserved system keys card (Fixed)
                                                    view()
                                                        .p_2()
                                                        .gap_1()
                                                        .rounded_md()
                                                        .bg(rgb(0xfefbf3))
                                                        .border_1()
                                                        .border_color(rgb(0xf3e4c3))
                                                        .child(
                                                            text(move || i18n::tr(locale, "plugins.reserved_title"))
                                                                .text_size(px(11.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(rgb(0x9a6700)),
                                                        )
                                                        .child(
                                                            text(move || i18n::tr(locale, "plugins.reserved_stadia"))
                                                                .text_size(px(10.5))
                                                                .text_color(rgb(pages::INK)),
                                                        )
                                                        .child(
                                                            text(move || i18n::tr(locale, "plugins.reserved_assistant"))
                                                                .text_size(px(10.5))
                                                                .text_color(rgb(pages::INK)),
                                                        ),
                                                )
                                                .child(
                                                    // Base remote header + Master Switch
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .justify_between()
                                                        .pt_1()
                                                        .child(
                                                            view()
                                                                .flex_row()
                                                                .items_center()
                                                                .gap_2()
                                                                .child(
                                                                    text(move || i18n::tr(locale, "plugins.basic_remote_btn"))
                                                                        .text_size(px(11.5))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(
                                                                            pages::INK,
                                                                        )),
                                                                )
                                                                .child(mini_switch(
                                                                    move || i18n::tr(locale, "plugins.basic_remote_btn").to_owned(),
                                                                    move || master_on,
                                                                    move |&on: &bool| {
                                                                        let (mut c, _) =
                                                                            mapping::load();
                                                                        c.enabled = on;
                                                                        let _ = mapping::save(c);
                                                                        base_ver
                                                                            .set(base_ver.get() + 1);
                                                                    },
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    view().flex_row().items_center().justify_between().gap_2()
                                                        .child(text(move || i18n::tr(locale, "mapping.invert_scroll"))
                                                            .text_size(px(11.0)))
                                                        .child(mini_switch(
                                                            move || i18n::tr(locale, "mapping.invert_scroll").to_owned(),
                                                            move || cfg.reverse_scroll,
                                                            move |&on| {
                                                                let (mut config, _) = mapping::load();
                                                                config.reverse_scroll = on;
                                                                if let Err(error) = mapping::save(config) {
                                                                    log::warn!("Could not save scroll direction: {error:#}");
                                                                }
                                                                base_ver.set(base_ver.get() + 1);
                                                            },
                                                        )),
                                                )
                                                .child(text(move || i18n::tr(locale, "mapping.r1_chords"))
                                                    .text_size(px(10.5))
                                                    .text_color(rgb(pages::MUTED)))
                                                .children(l1_rows.into_iter().map(
                                                    |(key_id, key_label, act_label, is_on)| {
                                                        let k_click = key_id.clone();
                                                        let k_toggle = key_id.clone();
                                                        let switch_key = key_id.clone();
                                                        view()
                                                            .flex_row()
                                                            .items_center()
                                                            .justify_between()
                                                            .px_2()
                                                            .py_1()
                                                            .rounded_md()
                                                            .bg(rgb(if is_on && master_on {
                                                                0xffffff
                                                            } else {
                                                                0xf6f8f7
                                                            }))
                                                            .border_1()
                                                            .border_color(rgb(0xe3ebe8))
                                                            .child(
                                                                button()
                                                                    .flex_1()
                                                                    .on_press(move || {
                                                                        inspected_btn
                                                                            .set(k_click.clone());
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .flex_row()
                                                                            .items_center()
                                                                            .gap_2()
                                                                            .child(
                                                                                text(key_label)
                                                                                    .text_size(px(
                                                                                        11.0,
                                                                                    ))
                                                                                    .font_weight(
                                                                                        FontWeight::MEDIUM,
                                                                                    )
                                                                                    .text_color(
                                                                                        rgb(pages::INK),
                                                                                    ),
                                                                            )
                                                                            .child(
                                                                                text(act_label)
                                                                                    .text_size(px(
                                                                                        10.5,
                                                                                    ))
                                                                                    .text_color(
                                                                                        rgb(pages::MUTED),
                                                                                    ),
                                                                            ),
                                                                    ),
                                                            )
                                                            .child(mini_switch(
                                                                move || mapping::input_label(&switch_key).to_owned(),
                                                                move || is_on,
                                                                move |&on: &bool| {
                                                                    let (mut c, _) =
                                                                        mapping::load();
                                                                    if on {
                                                                        let restored =
                                                                            Config::default()
                                                                                .bindings
                                                                                .get(&k_toggle)
                                                                                .cloned()
                                                                                .unwrap_or(
                                                                                    Action::None,
                                                                                );
                                                                        c.bindings.insert(
                                                                            k_toggle.clone(),
                                                                            restored,
                                                                        );
                                                                    } else {
                                                                        c.bindings.insert(
                                                                            k_toggle.clone(),
                                                                            Action::None,
                                                                        );
                                                                    }
                                                                    let _ = mapping::save(c);
                                                                    base_ver
                                                                        .set(base_ver.get() + 1);
                                                                },
                                                            ))
                                                    },
                                                ))
                                        })),
                                    ),
                            )
                            .child(
                                // RIGHT HALF (~50%): Layer 2 AI Plugin Studio (Session Pills + Control Bar + Spacious ChatBot)
                                view()
                                    .flex_1()
                                    .min_h(px(0.0))
                                    .gap_2()
                                    .child(
                                        // Top horizontal Session Pills (1 Session = 1 Plugin; switching preserves in-memory 5-turn chat)
                                        view()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .flex_wrap()
                                            .child(
                                                button()
                                                    .on_press(move || {
                                                        selected_plugin.set(None);
                                                        show_code.set(false);
                                                        renaming.set(false);
                                                        chat_error.set(String::new());
                                                        chat_ver.set(chat_ver.get() + 1);
                                                    })
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_1()
                                                            .px_2()
                                                            .py_1()
                                                            .rounded_full()
                                                            .bg(move || {
                                                                rgb(if selected_plugin
                                                                    .get()
                                                                    .is_none()
                                                                {
                                                                    pages::MINT
                                                                } else {
                                                                    0xeaf4f1
                                                                })
                                                            })
                                                            .child(
                                                                text(move || i18n::tr(locale, "plugins.new_plugin_btn"))
                                                                    .text_size(px(11.0))
                                                                    .font_weight(
                                                                        FontWeight::MEDIUM,
                                                                    )
                                                                    .text_color(move || {
                                                                        rgb(if selected_plugin
                                                                            .get()
                                                                            .is_none()
                                                                        {
                                                                            0xffffff
                                                                        } else {
                                                                            pages::MINT
                                                                        })
                                                                    }),
                                                            )
                                                            .child(
                                                                view()
                                                                    .px(px(5.0))
                                                                    .py(px(0.5))
                                                                    .rounded_full()
                                                                    .bg(move || {
                                                                        if selected_plugin
                                                                            .get()
                                                                            .is_none()
                                                                        {
                                                                            rgba(0xffffff33)
                                                                        } else {
                                                                            rgba(0xd7ede7ff)
                                                                        }
                                                                    })
                                                                    .child(
                                                                        text("beta")
                                                                            .text_size(px(9.0))
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(move || {
                                                                                rgb(if selected_plugin
                                                                                    .get()
                                                                                    .is_none()
                                                                                {
                                                                                    0xffffff
                                                                                } else {
                                                                                    pages::MINT
                                                                                })
                                                                            }),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            .child(dynamic(move || {
                                                let _ = plugin_ver.get();
                                                let _ = chat_ver.get();
                                                let has_draft_chat = sessions_pills
                                                    .lock()
                                                    .unwrap()
                                                    .get(&None)
                                                    .is_some_and(|v| !v.is_empty());
                                                let defs = mapping::behavior_definitions();
                                                let cur = selected_plugin.get();
                                                let cur_is_none = cur.is_none();
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .flex_wrap()
                                                    .child(when(
                                                        move || has_draft_chat,
                                                        move || {
                                                            let is_sel = cur_is_none;
                                                            button()
                                                                .on_press(move || {
                                                                    selected_plugin.set(None);
                                                                    show_code.set(false);
                                                                    renaming.set(false);
                                                                    chat_error.set(String::new());
                                                                    chat_ver
                                                                        .set(chat_ver.get() + 1);
                                                                })
                                                                .child(
                                                                    view()
                                                                        .flex_row()
                                                                        .items_center()
                                                                        .gap_1()
                                                                        .px_2()
                                                                        .py_1()
                                                                        .rounded_full()
                                                                        .bg(rgb(if is_sel {
                                                                            0xedf7f4
                                                                        } else {
                                                                            0xffffff
                                                                        }))
                                                                        .border_1()
                                                                        .border_color(rgb(
                                                                            if is_sel {
                                                                                pages::MINT
                                                                            } else {
                                                                                0xdde8e4
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            text("○")
                                                                                .text_size(px(9.0))
                                                                                .text_color(rgb(
                                                                                    0x9aa9a3,
                                                                                )),
                                                                        )
                                                                        .child(
                                                                            text(move || i18n::tr(locale, "plugins.unnamed_plugin"))
                                                                                .text_size(px(11.0))
                                                                                .font_weight(
                                                                                    if is_sel {
                                                                                        FontWeight::SEMIBOLD
                                                                                    } else {
                                                                                        FontWeight::NORMAL
                                                                                    },
                                                                                )
                                                                                .text_color(rgb(
                                                                                    pages::INK,
                                                                                )),
                                                                        ),
                                                                )
                                                        },
                                                    ))
                                                    .children(defs.into_iter().map(|def| {
                                                        let id = def.id.clone();
                                                        let is_sel = cur.as_deref() == Some(&id);
                                                        let dot = if def.enabled { "●" } else { "○" };
                                                        let status_color = if def.enabled {
                                                            pages::MINT
                                                        } else {
                                                            0x9aa9a3
                                                        };
                                                        button()
                                                            .on_press(move || {
                                                                selected_plugin
                                                                    .set(Some(id.clone()));
                                                                show_code.set(false);
                                                                renaming.set(false);
                                                                chat_error.set(String::new());
                                                                chat_ver.set(chat_ver.get() + 1);
                                                            })
                                                            .child(
                                                                view()
                                                                    .flex_row()
                                                                    .items_center()
                                                                    .gap_1()
                                                                    .px_2()
                                                                    .py_1()
                                                                    .rounded_full()
                                                                    .bg(rgb(if is_sel {
                                                                        0xedf7f4
                                                                    } else {
                                                                        0xffffff
                                                                    }))
                                                                    .border_1()
                                                                    .border_color(rgb(if is_sel {
                                                                        pages::MINT
                                                                    } else {
                                                                        0xdde8e4
                                                                    }))
                                                                    .child(
                                                                        text(dot)
                                                                            .text_size(px(9.0))
                                                                            .text_color(rgb(
                                                                                status_color,
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        text(def.name)
                                                                            .text_size(px(11.0))
                                                                            .font_weight(
                                                                                if is_sel {
                                                                                    FontWeight::SEMIBOLD
                                                                                } else {
                                                                                    FontWeight::NORMAL
                                                                                },
                                                                            )
                                                                            .text_color(rgb(
                                                                                pages::INK,
                                                                            )),
                                                                    ),
                                                            )
                                                    }))
                                            })),
                                    )
                                    .child(
                                        // Plugin Control Bar above ChatBot (Enable switch with AI conflict check + Rename + Source + Delete)
                                        dynamic(move || {
                                            let _ = plugin_ver.get();
                                            let _ = chat_ver.get();
                                            let is_renaming = renaming.get();
                                            let send_c = send_conflict.clone();
                                            let Some(id) = selected_plugin.get() else {
                                                let has_draft_chat = sessions_ctrl
                                                    .lock()
                                                    .unwrap()
                                                    .get(&None)
                                                    .is_some_and(|v| !v.is_empty());
                                                return view()
                                                    .px_3()
                                                    .py_2()
                                                    .rounded_md()
                                                    .bg(rgb(0xf2f7f5))
                                                    .border_1()
                                                    .border_color(rgb(0xdde8e4))
                                                    .child(
                                                        text(if has_draft_chat {
                                                            i18n::tr(locale, "plugins.unnamed_session_title")
                                                        } else {
                                                            i18n::tr(locale, "plugins.new_session_title")
                                                        })
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(pages::MUTED)),
                                                    );
                                            };
                                            let Some(def) = mapping::behavior_definition(&id)
                                            else {
                                                return view();
                                            };
                                            let is_enabled = def.enabled;
                                            let def_name_for_rename = def.name.clone();
                                            let switch_label = def.name.clone();
                                            let id_sw = id.clone();
                                            let id_del = id.clone();
                                            let keys_text = if def.inputs.is_empty() {
                                                i18n::tr(locale, "plugins.no_inputs")
                                            } else {
                                                def.inputs
                                                    .iter()
                                                    .cloned()
                                                    .collect::<Vec<_>>()
                                                    .join(" + ")
                                            };
                                            let app_text = if def.app_filter.is_empty() {
                                                i18n::tr(locale, "plugins.scope_global")
                                            } else {
                                                def.app_filter.join(",")
                                            };
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .justify_between()
                                                .gap_2()
                                                .px_3()
                                                .py_2()
                                                .rounded_md()
                                                .bg(rgb(0xf2f7f5))
                                                .border_1()
                                                .border_color(rgb(0xdde8e4))
                                                .child(
                                                    view()
                                                        .flex_1()
                                                        .child(
                                                            text(format!(
                                                                "{}  [{}]",
                                                                def.name, app_text
                                                            ))
                                                            .text_size(px(11.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(pages::INK)),
                                                        )
                                                        .child(
                                                            text(format!(
                                                                "{} · {}",
                                                                if is_enabled {
                                                                    i18n::tr(locale, "plugins.status_enabled")
                                                                } else {
                                                                    i18n::tr(locale, "plugins.status_disabled")
                                                                },
                                                                keys_text
                                                            ))
                                                            .text_size(px(10.0))
                                                            .text_color(rgb(if is_enabled {
                                                                pages::MINT
                                                            } else {
                                                                pages::MUTED
                                                            })),
                                                        ),
                                                )
                                                .child(
                                                    view()
                                                        .flex_row()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(mini_switch(
                                                            move || switch_label.clone(),
                                                            move || is_enabled,
                                                            move |&on: &bool| {
                                                                if !on {
                                                                    let _ =
                                                                        mapping::enable_behavior(
                                                                            &id_sw, false,
                                                                        );
                                                                    diag_log::push(
                                                                        "PLUGIN",
                                                                        i18n::tf("plugins.toast_disabled", &[("id", &id_sw)]),
                                                                    );
                                                                    plugin_ver
                                                                        .set(plugin_ver.get() + 1);
                                                                    return;
                                                                }
                                                                let conflicts =
                                                                    orchestrator::check_enable_conflicts(
                                                                        &id_sw,
                                                                    );
                                                                if conflicts.is_empty() {
                                                                    let _ =
                                                                        mapping::enable_behavior(
                                                                            &id_sw, true,
                                                                        );
                                                                    diag_log::push(
                                                                        "PLUGIN",
                                                                        i18n::tf("plugins.toast_enabled", &[("id", &id_sw)]),
                                                                    );
                                                                    plugin_ver
                                                                        .set(plugin_ver.get() + 1);
                                                                } else {
                                                                    // Refuse to enable and ask AI in chat to discuss resolution
                                                                    diag_log::push(
                                                                        "PLUGIN",
                                                                        i18n::tf(
                                                                            "plugins.toast_blocked",
                                                                            &[
                                                                                ("id", &id_sw),
                                                                                ("n", &conflicts.len().to_string()),
                                                                                ("list", &conflicts.join("; ")),
                                                                            ],
                                                                        ),
                                                                    );
                                                                    plugin_ver
                                                                        .set(plugin_ver.get() + 1);
                                                                    let list = conflicts
                                                                        .iter()
                                                                        .map(|c| format!("- {c}"))
                                                                        .collect::<Vec<_>>()
                                                                        .join("\n");
                                                                    let prompt = i18n::tf(
                                                                        "plugins.conflict_prompt",
                                                                        &[("list", &list)],
                                                                    );
                                                                    send_c(prompt);
                                                                }
                                                            },
                                                        ))
                                                        .child(
                                                            button()
                                                                .on_press(move || {
                                                                    if is_renaming {
                                                                        renaming.set(false);
                                                                    } else {
                                                                        rename_draft.set(
                                                                            def_name_for_rename
                                                                                .clone(),
                                                                        );
                                                                        renaming.set(true);
                                                                    }
                                                                })
                                                                .child(
                                                                    text(if is_renaming {
                                                                        i18n::tr(locale, "plugins.cancel_rename")
                                                                    } else {
                                                                        i18n::tr(locale, "plugins.rename")
                                                                    })
                                                                    .text_size(px(10.5))
                                                                    .text_color(rgb(pages::INK)),
                                                                ),
                                                        )
                                                        .child(
                                                            button()
                                                                .on_press(move || {
                                                                    show_code.set(!show_code.get());
                                                                })
                                                                .child(
                                                                    text(move || {
                                                                        if show_code.get() {
                                                                            i18n::tr(locale, "plugins.hide_source")
                                                                        } else {
                                                                            i18n::tr(locale, "plugins.view_source")
                                                                        }
                                                                    })
                                                                    .text_size(px(10.5))
                                                                    .text_color(rgb(pages::MINT)),
                                                                ),
                                                        )
                                                        .child(
                                                            button()
                                                                .on_press(move || {
                                                                    let _ =
                                                                        mapping::delete_behavior(
                                                                            &id_del,
                                                                        );
                                                                    diag_log::push(
                                                                        "PLUGIN",
                                                                        i18n::tf("plugins.toast_deleted", &[("id", &id_del)]),
                                                                    );
                                                                    selected_plugin.set(None);
                                                                    show_code.set(false);
                                                                    renaming.set(false);
                                                                    plugin_ver
                                                                        .set(plugin_ver.get() + 1);
                                                                })
                                                                .child(
                                                                    text(move || i18n::tr(locale, "plugins.delete"))
                                                                        .text_size(px(10.5))
                                                                        .text_color(rgb(0xb91c1c)),
                                                                ),
                                                        ),
                                                )
                                        }),
                                    )
                                    .child(when(
                                        move || renaming.get() && selected_plugin.get().is_some(),
                                        move || {
                                            view()
                                                .flex_row()
                                                .items_center()
                                                .gap_2()
                                                .px_2()
                                                .py_1()
                                                .rounded_md()
                                                .bg(rgb(0xffffff))
                                                .border_1()
                                                .border_color(rgb(pages::MINT))
                                                .child(
                                                    input()
                                                        .value(move || rename_draft.get())
                                                        .placeholder(move || i18n::tr(locale, "plugins.rename_placeholder"))
                                                        .on_change(move |v: &str| {
                                                            rename_draft.set(v.to_owned());
                                                        })
                                                        .flex_1()
                                                        .h(px(26.0))
                                                        .px_2()
                                                        .text_size(px(11.5))
                                                        .border(px(0.0)),
                                                )
                                                .child(
                                                    button()
                                                        .on_press(move || {
                                                            if let Some(id) = selected_plugin.get()
                                                            {
                                                                let next = rename_draft.get();
                                                                if mapping::rename_behavior(
                                                                    &id, &next,
                                                                )
                                                                .is_ok()
                                                                {
                                                                    diag_log::push(
                                                                        "PLUGIN",
                                                                        i18n::tf("plugins.toast_renamed", &[("id", &id), ("name", next.trim())]),
                                                                    );
                                                                    renaming.set(false);
                                                                    plugin_ver
                                                                        .set(plugin_ver.get() + 1);
                                                                }
                                                            }
                                                        })
                                                        .child(
                                                            view()
                                                                .px_2()
                                                                .py_1()
                                                                .rounded_md()
                                                                .bg(rgb(pages::MINT))
                                                                .child(
                                                                    text(move || i18n::tr(locale, "plugins.save"))
                                                                        .text_size(px(10.5))
                                                                        .text_color(rgb(0xffffff)),
                                                                ),
                                                        ),
                                                )
                                        },
                                    ))
                                    .child(when(
                                        move || show_code.get() && selected_plugin.get().is_some(),
                                        move || {
                                            let src_str = selected_plugin
                                                .get()
                                                .and_then(|id| mapping::behavior_definition(&id))
                                                .map(|d| format_plugin_source(locale.get(), &d))
                                                .unwrap_or_default();
                                            scroll()
                                                .h(px(120.0))
                                                .p_2()
                                                .rounded_md()
                                                .bg(rgb(0xf8faf9))
                                                .border_1()
                                                .border_color(rgb(pages::RULE))
                                                .child(
                                                    text(src_str)
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(pages::INK)),
                                                )
                                        },
                                    ))
                                    .child(
                                        // Spacious Conversation Feed
                                        scroll().flex_1().min_h(px(0.0)).child(dynamic(move || {
                                            let _ = locale.get();
                                            let _ = chat_ver.get();
                                            let _ = plugin_ver.get();
                                            let key = selected_plugin.get();
                                            let msgs = sessions_view
                                                .lock()
                                                .unwrap()
                                                .get(&key)
                                                .cloned()
                                                .unwrap_or_default();
                                            let send_c1 = send_chip1.clone();
                                            let send_c2 = send_chip2.clone();
                                            let send_c3 = send_chip3.clone();

                                            if msgs.is_empty() {
                                                let is_new = key.is_none();
                                                let intro = match key
                                                    .as_deref()
                                                    .and_then(mapping::behavior_definition)
                                                {
                                                    Some(def) => {
                                                        let state = if def.description.is_empty() {
                                                            if def.enabled {
                                                                i18n::tr(locale, "plugins.welcome_existing_enabled")
                                                            } else {
                                                                i18n::tr(locale, "plugins.welcome_existing_disabled")
                                                            }
                                                        } else {
                                                            def.description.clone()
                                                        };
                                                        i18n::tfr(
                                                            locale,
                                                            "plugins.welcome_existing",
                                                            &[("name", &def.name), ("state", &state)],
                                                        )
                                                    }
                                                    None => i18n::tr(locale, "plugins.welcome_new"),
                                                };
                                                let c1 = send_c1.clone();
                                                let c2 = send_c2.clone();
                                                let c3 = send_c3.clone();
                                                return view().p_1().child(
                                                    view()
                                                        .p_3()
                                                        .gap_2()
                                                        .rounded_lg()
                                                        .bg(rgb(0xffffff))
                                                        .border_1()
                                                        .border_color(rgb(0xdde8e4))
                                                        .child(
                                                            view()
                                                                .flex_row()
                                                                .items_center()
                                                                .justify_between()
                                                                .child(
                                                                    text(i18n::tr(locale, "plugins.ai_assistant"))
                                                                        .text_size(px(10.5))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .text_color(rgb(
                                                                            pages::MINT,
                                                                        )),
                                                                )
                                                                .child(
                                                                    text(i18n::tr(locale, "plugins.quick_start"))
                                                                        .text_size(px(9.5))
                                                                        .text_color(rgb(
                                                                            pages::MUTED,
                                                                        )),
                                                                ),
                                                        )
                                                        .child(
                                                            text(intro)
                                                                .text_size(px(12.0))
                                                                .text_color(rgb(pages::INK)),
                                                        )
                                                        .child(
                                                            view()
                                                                .p_2()
                                                                .gap_1()
                                                                .rounded_md()
                                                                .bg(rgb(0xf4f9f7))
                                                                .border_1()
                                                                .border_color(rgb(0xdcece6))
                                                                .child(
                                                                    text(if is_new {
                                                                        i18n::tr(locale, "plugins.prompt_label_new")
                                                                    } else {
                                                                        i18n::tr(locale, "plugins.prompt_label_existing")
                                                                    })
                                                                    .text_size(px(10.5))
                                                                    .text_color(rgb(pages::MUTED)),
                                                                )
                                                                .child(
                                                                    view()
                                                                        .flex_row()
                                                                        .gap_1()
                                                                        .flex_wrap()
                                                                        .child(starter_chip(
                                                                            locale,
                                                                            if is_new {
                                                                                "plugins.prompt_1_new"
                                                                            } else {
                                                                                "plugins.prompt_1_existing"
                                                                            },
                                                                            c1,
                                                                        ))
                                                                        .child(starter_chip(
                                                                            locale,
                                                                            if is_new {
                                                                                "plugins.prompt_2_new"
                                                                            } else {
                                                                                "plugins.prompt_2_existing"
                                                                            },
                                                                            c2,
                                                                        ))
                                                                        .child(when(
                                                                            move || !is_new,
                                                                            move || {
                                                                                starter_chip(
                                                                                    locale,
                                                                                    "plugins.prompt_3_existing",
                                                                                    c3.clone(),
                                                                                )
                                                                            },
                                                                        )),
                                                                ),
                                                        ),
                                                );
                                            }

                                            view()
                                                .p_1()
                                                .gap_2()
                                                .children(
                                                    msgs.into_iter()
                                                        .map(|m| {
                                                            let is_user = m.role == ChatRole::User;
                                                            let mounted = m.mounted_plugin_id;
                                                            view()
                                                                .p_2()
                                                                .gap_1()
                                                                .rounded_md()
                                                                .bg(rgb(if is_user {
                                                                    0xeaf4f1
                                                                } else {
                                                                    0xffffff
                                                                }))
                                                                .border_1()
                                                                .border_color(rgb(if is_user {
                                                                    0xc8e4dc
                                                                } else {
                                                                    0xdde8e4
                                                                }))
                                                                .child(
                                                                    text(if is_user {
                                                                        i18n::tr(locale, "plugins.role_user")
                                                                    } else {
                                                                        i18n::tr(locale, "plugins.ai_assistant")
                                                                    })
                                                                    .text_size(px(10.0))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(rgb(if is_user {
                                                                        pages::MINT
                                                                    } else {
                                                                        pages::MUTED
                                                                    })),
                                                                )
                                                                .child(
                                                                    text(m.text)
                                                                        .text_size(px(11.5))
                                                                        .text_color(rgb(
                                                                            pages::INK,
                                                                        )),
                                                                )
                                                                .child(when(
                                                                    {
                                                                        let has_mounted =
                                                                            mounted.is_some();
                                                                        move || has_mounted
                                                                    },
                                                                    {
                                                                        let mounted_id =
                                                                            mounted.clone();
                                                                        move || {
                                                                            let pid = mounted_id
                                                                                .clone()
                                                                                .unwrap_or_default();
                                                                            let initial_name =
                                                                                mapping::behavior_definition(&pid)
                                                                                    .map(|d| d.name)
                                                                                    .unwrap_or_else(|| pid.clone());
                                                                            let card_name =
                                                                                signal(initial_name);
                                                                            let card_saved =
                                                                                signal(false);
                                                                            view()
                                                                                .mt_1()
                                                                                .p_2()
                                                                                .gap_1()
                                                                                .rounded_md()
                                                                                .bg(rgb(0xf2faf7))
                                                                                .border_1()
                                                                                .border_color(rgb(
                                                                                    0xbce0d4,
                                                                                ))
                                                                                .child(
                                                                                    text(i18n::tr(locale, "plugins.mounted_banner"))
                                                                                        .text_size(px(10.5))
                                                                                        .font_weight(
                                                                                            FontWeight::MEDIUM,
                                                                                        )
                                                                                        .text_color(rgb(
                                                                                            pages::MINT,
                                                                                        )),
                                                                                )
                                                                                .child(
                                                                                    view()
                                                                                        .flex_row()
                                                                                        .items_center()
                                                                                        .gap_2()
                                                                                        .child(
                                                                                            input()
                                                                                                .value(move || card_name.get())
                                                                                                .on_change(move |v: &str| {
                                                                                                    card_name.set(v.to_owned());
                                                                                                    card_saved.set(false);
                                                                                                })
                                                                                                .flex_1()
                                                                                                .h(px(26.0))
                                                                                                .px_2()
                                                                                                .rounded_md()
                                                                                                .bg(rgb(0xffffff))
                                                                                                .border_1()
                                                                                                .border_color(rgb(0xd4e2dd))
                                                                                                .text_size(px(11.0)),
                                                                                        )
                                                                                        .child(
                                                                                            button()
                                                                                                .on_press({
                                                                                                    let pid = pid.clone();
                                                                                                    move || {
                                                                                                        let next = card_name.get();
                                                                                                        if mapping::rename_behavior(&pid, &next).is_ok() {
                                                                                                            card_saved.set(true);
                                                                                                            plugin_ver.set(plugin_ver.get() + 1);
                                                                                                        }
                                                                                                    }
                                                                                                })
                                                                                                .child(
                                                                                                    view()
                                                                                                        .px_2()
                                                                                                        .py_1()
                                                                                                        .rounded_md()
                                                                                                        .bg(rgb(pages::MINT))
                                                                                                        .child(
                                                                                                            text(move || {
                                                                                                                if card_saved.get() {
                                                                                                                    i18n::tr(locale, "plugins.name_confirmed")
                                                                                                                } else {
                                                                                                                    i18n::tr(locale, "plugins.confirm_name")
                                                                                                                }
                                                                                                            })
                                                                                                            .text_size(px(10.5))
                                                                                                            .text_color(rgb(0xffffff)),
                                                                                                        ),
                                                                                                ),
                                                                                        ),
                                                                                )
                                                                        }
                                                                    },
                                                                ))
                                                        })
                                                        .collect::<Vec<_>>(),
                                                )
                                                .child(when(
                                                    move || sending.get(),
                                                    move || {
                                                        view()
                                                            .p_2()
                                                            .rounded_md()
                                                            .bg(rgb(0xf4f9f7))
                                                            .border_1()
                                                            .border_color(rgb(0xd4e8e1))
                                                            .child(
                                                                text(move || {
                                                                    let st = stage_text.get();
                                                                    if st.is_empty() {
                                                                        i18n::tr(locale, "plugins.ai_thinking")
                                                                    } else {
                                                                        format!("⏳ {st}")
                                                                    }
                                                                })
                                                                .text_size(px(11.0))
                                                                .text_color(rgb(pages::MINT)),
                                                            )
                                                    },
                                                ))
                                        })),
                                    )
                                    .child(when(
                                        move || !chat_error.get().is_empty(),
                                        move || {
                                            view()
                                                .p_2()
                                                .rounded_md()
                                                .bg(rgb(0xfdf2f2))
                                                .child(
                                                    text(move || chat_error.get())
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(0xb91c1c)),
                                                )
                                        },
                                    ))
                                    .child(
                                        // Unified auto-growing multiline composer card (default 2 lines)
                                        view()
                                            .rounded_xl()
                                            .bg(rgb(0xffffff))
                                            .border_1()
                                            .border_color(rgb(0xcfdcd7))
                                            .p_2()
                                            .gap_1()
                                            .child(
                                                input()
                                                    .value(move || composer.get())
                                                    .placeholder(move || i18n::tr(locale, "plugins.input_placeholder"))
                                                    .multiline(true)
                                                    .on_change(move |v: &str| {
                                                        composer.set(v.to_owned());
                                                    })
                                                    .w_full()
                                                    .min_h(px(44.0))
                                                    .max_h(px(136.0))
                                                    .px_2()
                                                    .py_1()
                                                    .text_size(px(12.5))
                                                    .border(px(0.0)),
                                            )
                                            .child(
                                                view()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_between()
                                                    .px_1()
                                                    .pt_1()
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(
                                                                text(move || i18n::tr(locale, "plugins.memory_limit"))
                                                                    .text_size(px(10.0))
                                                                    .text_color(rgb(0x9aa9a3)),
                                                            )
                                                            .child(
                                                                button()
                                                                    .on_press(move || {
                                                                        log_drawer_open.set(true)
                                                                    })
                                                                    .child(
                                                                        view()
                                                                            .px_2()
                                                                            .py(px(1.5))
                                                                            .rounded_sm()
                                                                            .bg(rgb(0xf0f4f2))
                                                                            .child(
                                                                                text(move || i18n::tr(locale, "plugins.diag_log_btn"))
                                                                                    .text_size(px(
                                                                                        9.5,
                                                                                    ))
                                                                                    .text_color(rgb(
                                                                                        pages::MUTED,
                                                                                    )),
                                                                            ),
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        button()
                                                            .disabled(move || {
                                                                sending.get()
                                                                    || composer.get().trim().is_empty()
                                                            })
                                                            .on_press(move || {
                                                                send_btn(composer.get());
                                                            })
                                                            .child(
                                                                view()
                                                                    .w(px(28.0))
                                                                    .h(px(28.0))
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .rounded_full()
                                                                    .bg(move || {
                                                                        rgb(if sending.get()
                                                                            || composer
                                                                                .get()
                                                                                .trim()
                                                                                .is_empty()
                                                                        {
                                                                            0xc5d3ce
                                                                        } else {
                                                                            pages::MINT
                                                                        })
                                                                    })
                                                                    .child(
                                                                        text(move || {
                                                                            if sending.get() {
                                                                                "…"
                                                                            } else {
                                                                                "→"
                                                                            }
                                                                        })
                                                                        .text_size(px(14.0))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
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
        .child(when(
            move || show_base.get(),
            move || {
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap_3()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                button()
                                    .on_press(move || {
                                        show_base.set(false);
                                        base_ver.set(base_ver.get() + 1);
                                    })
                                    .child(
                                        pages::control().child(
                                            text(move || i18n::tr(locale, "plugins.back_to_plugins")).text_size(px(12.0)),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        scroll()
                            .flex_1()
                            .min_h(px(0.0))
                            .child(base_mapping_view(locale, model, dirty_state, notice)),
                    )
            },
        ))
}

fn starter_chip(
    locale: Signal<Locale>,
    key: &'static str,
    on_send: impl Fn(String) + 'static,
) -> impl IntoElement {
    button()
        .group()
        .on_press(move || on_send(i18n::tr(locale, key)))
        .child(
            view()
                .px_3()
                .py_1()
                .rounded_full()
                .bg(rgb(0xedf7f4))
                .border_1()
                .border_color(rgb(0xc8e4dc))
                .group_hover(|s| s.bg(rgb(pages::MINT)).border_color(rgb(pages::MINT)))
                .group_active(|s| s.bg(rgb(0x178a74)))
                .child(
                    text(move || i18n::tr(locale, key))
                        .text_size(px(11.0))
                        .text_color(rgb(pages::MINT))
                        .group_hover(|s| s.text_color(rgb(0xffffff))),
                ),
        )
}

fn base_mapping_view(
    locale: Signal<Locale>,
    model: Signal<ViewState>,
    dirty_state: Signal<bool>,
    notice: Signal<String>,
) -> impl IntoElement {
    let (config, warning) = mapping::load();
    let saved = signal(config.clone());
    let draft = signal(config);
    let selected = signal("l1".to_owned());
    notice.set(warning);
    let recording = signal(false);
    let recorder = element_ref();
    let binding_list = element_ref();
    effect(move || {
        let _ = selected.get();
        binding_list.scroll_to(Point::new(px(0.0), px(0.0)), false);
    });
    let testing = signal(false);
    let preview = signal((110.0f32, 45.0f32));
    let diagram_width = signal(470.0f32);
    let speed = signal(draft.get().speed.to_string());
    let deadzone = signal(draft.get().deadzone.to_string());
    let scroll_speed = signal(draft.get().scroll_speed.to_string());
    let dirty = move || {
        draft.get() != saved.get()
            || speed.get() != saved.get().speed.to_string()
            || deadzone.get() != saved.get().deadzone.to_string()
            || scroll_speed.get() != saved.get().scroll_speed.to_string()
    };
    effect(move || dirty_state.set(dirty()));
    effect(move || mapping::pause(recording.get() || testing.get() || dirty()));
    cleanup(move || {
        mapping::pause(false);
        dirty_state.set(false);
    });
    set_interval(std::time::Duration::from_millis(16), move || {
        if testing.get() {
            let state = model.get();
            let zone = deadzone
                .get()
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite() && (0.05..=0.5).contains(value))
                .unwrap_or(draft.get().deadzone);
            let (dx, dy) = mapping::velocity(state.axes[0], state.axes[1], zone);
            let test_speed = speed
                .get()
                .parse::<f32>()
                .ok()
                .filter(|value| value.is_finite() && (100.0..=3000.0).contains(value))
                .unwrap_or(900.0);
            let multiplier = mapping::speed_multiplier(&draft.get(), state.triggers) as f32;
            let (x, y) = preview.get();
            preview.set((
                (x + dx as f32 * test_speed * multiplier * 0.016).clamp(5.0, 215.0),
                (y + dy as f32 * test_speed * multiplier * 0.016).clamp(5.0, 85.0),
            ));
        }
    });
    let uri = format!(
        "data:image/webp;base64,{}",
        base64::engine::general_purpose::STANDARD
            .encode(include_bytes!("../assets/controller.webp"))
    );
    view()
        .element_ref(&recorder)
        .focusable(true)
        .on_blur(move || recording.set(false))
        .gap_4()
        .text_color(rgb(pages::INK))
        .capture_keys(move || {
            if recording.get() {
                KeyCapture::All
            } else {
                KeyCapture::None
            }
        })
        .on_key_down(move |event: &KeyEvent| {
            if !recording.get() || event.repeat {
                return;
            }
            let code = event.code.to_string();
            if mapping::key_code(&code).is_none() {
                notice.set(i18n::t("mapping.err_normal_key").into());
                return;
            }
            let mut modifiers = Vec::new();
            if event.modifiers.cmd {
                modifiers.push("cmd".into());
            }
            if event.modifiers.ctrl {
                modifiers.push("ctrl".into());
            }
            if event.modifiers.alt {
                modifiers.push("alt".into());
            }
            if event.modifiers.shift {
                modifiers.push("shift".into());
            }
            let shortcut = Shortcut {
                key: code,
                modifiers,
            };
            let action = if matches!(
                selected_action(&draft.get(), &selected.get()),
                Action::Hold(_)
            ) {
                Action::Hold(shortcut)
            } else {
                Action::Shortcut(shortcut)
            };
            set_action(draft, selected, action);
            recording.set(false);
            notice.set(i18n::t("mapping.shortcut_recorded").into());
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(move || i18n::tr(locale, "mapping.title"))
                        .text_size(px(33.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    view()
                        .flex_row()
                        .gap_2()
                        .child(small_button_tr(
                            locale,
                            "mapping.restore_defaults",
                            move || {
                                draft.set(Config::default());
                                speed.set("900".into());
                                deadzone.set("0.15".into());
                                scroll_speed.set("650".into());
                                notice.set(i18n::t("mapping.defaults_loaded").into());
                            },
                        ))
                        .child(small_button_tr(locale, "mapping.discard", move || {
                            let config = saved.get();
                            speed.set(config.speed.to_string());
                            deadzone.set(config.deadzone.to_string());
                            scroll_speed.set(config.scroll_speed.to_string());
                            draft.set(config);
                            recording.set(false);
                            testing.set(false);
                            notice.set(String::new());
                        }))
                        .child(small_button_tr(locale, "plugins.save", move || {
                            let mut config = draft.get();
                            let (Ok(speed_value), Ok(deadzone_value), Ok(scroll_value)) = (
                                speed.get().parse(),
                                deadzone.get().parse(),
                                scroll_speed.get().parse(),
                            ) else {
                                notice.set(i18n::t("mapping.err_invalid_numbers").into());
                                return;
                            };
                            config.speed = speed_value;
                            config.deadzone = deadzone_value;
                            config.scroll_speed = scroll_value;
                            match mapping::save(config.clone()) {
                                Ok(()) => {
                                    speed.set(config.speed.to_string());
                                    deadzone.set(config.deadzone.to_string());
                                    scroll_speed.set(config.scroll_speed.to_string());
                                    saved.set(config.clone());
                                    draft.set(config);
                                    notice.set(i18n::t("mapping.saved_notice").into());
                                }
                                Err(error) => notice.set(error.to_string()),
                            }
                        })),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(
                    switch()
                        .checked(move || saved.get().enabled)
                        .on_change(move |enabled: &bool| {
                            let mut config = saved.get();
                            config.enabled = *enabled;
                            match mapping::save(config.clone()) {
                                Ok(()) => {
                                    saved.set(config);
                                    let mut pending = draft.get();
                                    pending.enabled = *enabled;
                                    draft.set(pending);
                                    notice.set(if dirty() {
                                        i18n::t("mapping.toggle_saved_dirty").into()
                                    } else {
                                        String::new()
                                    });
                                }
                                Err(error) => notice.set(error.to_string()),
                            }
                        })
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .p_3()
                        .rounded_lg()
                        .bg(move || {
                            rgb(if saved.get().enabled {
                                0xe0f0ed
                            } else {
                                0xe8ecea
                            })
                        })
                        .track_style(|style| {
                            style
                                .w(px(52.0))
                                .p(px(3.0))
                                .rounded_full()
                                .bg(rgb(0x889b94))
                                .checked(|style| style.bg(rgb(pages::MINT)))
                        })
                        .thumb_style(|style| {
                            style
                                .size(px(24.0))
                                .rounded_full()
                                .bg(rgb(0xffffff))
                                .shadow_sm()
                                .checked(|style| style.translate_x(px(22.0)))
                        })
                        .child(
                            text(move || {
                                if saved.get().enabled {
                                    i18n::tr(locale, "mapping.enabled")
                                } else {
                                    i18n::tr(locale, "mapping.disabled")
                                }
                            })
                            .font_weight(FontWeight::SEMIBOLD),
                        ),
                )
                .child(
                    text(move || {
                        if dirty() {
                            i18n::tr(locale, "mapping.editing_paused")
                        } else {
                            i18n::tr(locale, "mapping.config_saved")
                        }
                    })
                    .text_color(rgb(pages::MUTED))
                    .text_size(px(12.0)),
                ),
        )
        .child(
            view()
                .flex_row()
                .gap_5()
                .child(
                    view()
                        .flex_1()
                        .gap_3()
                        .on_layout(move |bounds: &Bounds<Points>| {
                            let width = bounds.size.width.0.max(470.0);
                            if diagram_width.get() != width {
                                diagram_width.set(width);
                            }
                        })
                        .child(
                            text(move || i18n::tr(locale, "mapping.select_input_hint"))
                                .text_color(rgb(pages::MUTED)),
                        )
                        .child(
                            scroll().w_full().child(
                                view()
                                    .relative()
                                    .w(move || px(diagram_width.get()))
                                    .h(px(300.0))
                                    .child(
                                        image(ImageSrc::from(uri))
                                            .absolute()
                                            .left(px(0.0))
                                            .top(px(65.0))
                                            .w(px(470.0))
                                            .h(px(235.0)),
                                    )
                                    .child(
                                        canvas(move || {
                                            let current = selected.get();
                                            let mut painter = Painter::new()
                                                .stroke_style(rgb(pages::MINT))
                                                .line_width(1.5);
                                            if let Some((_, x, y)) =
                                                HOTSPOTS.iter().find(|(id, _, _)| {
                                                    *id == match current.as_str() {
                                                        "l3" => "left_stick",
                                                        "r3" => "right_stick",
                                                        other => other,
                                                    }
                                                })
                                            {
                                                painter = painter
                                                    .begin_path()
                                                    .move_to(*x, *y)
                                                    .line_to(diagram_width.get() - 24.0, *y)
                                                    .line_to(diagram_width.get() - 1.0, 17.0)
                                                    .stroke();
                                            }
                                            painter
                                        })
                                        .absolute()
                                        .w_full()
                                        .h_full(),
                                    )
                                    .children(HOTSPOTS.iter().map(|&(id, x, y)| {
                                        button()
                                            .absolute()
                                            .left(px(x - 15.0))
                                            .top(px(y - 15.0))
                                            .on_press(move || {
                                                selected.set(id.into());
                                                recording.set(false);
                                            })
                                            .child(
                                                view()
                                                    .w(px(30.0))
                                                    .h(px(30.0))
                                                    .rounded_full()
                                                    .border(px(2.0))
                                                    .border_color(move || {
                                                        rgb(if selected.get() == id {
                                                            pages::MINT
                                                        } else {
                                                            0x99b5ab
                                                        })
                                                    })
                                                    .bg(move || {
                                                        if model
                                                            .get()
                                                            .held
                                                            .iter()
                                                            .any(|key| key.eq_ignore_ascii_case(id))
                                                        {
                                                            rgba(0x21ad8955)
                                                        } else {
                                                            rgba(0x00000000)
                                                        }
                                                    })
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        text(match id {
                                                            "l1" => "L1",
                                                            "r1" => "R1",
                                                            "l2" => "L2",
                                                            "r2" => "R2",
                                                            "left_stick" => "L",
                                                            "right_stick" => "R",
                                                            _ => "",
                                                        })
                                                        .text_size(px(10.0)),
                                                    ),
                                            )
                                    })),
                            ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(small_button_tr(locale, "mapping.l3_press", move || {
                                    selected.set("l3".into())
                                }))
                                .child(small_button_tr(locale, "mapping.r3_press", move || {
                                    selected.set("r3".into())
                                })),
                        )
                        .child(
                            text(move || i18n::tr(locale, "mapping.default_hint"))
                                .text_size(px(12.0))
                                .text_color(rgb(pages::MUTED)),
                        )
                        .child(pages::rule())
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(small_button_tr(locale, "mapping.test_pointer", move || {
                                    testing.set(!testing.get());
                                    recording.set(false);
                                }))
                                .child(
                                    text(move || {
                                        if testing.get() {
                                            i18n::tr(locale, "mapping.testing_paused")
                                        } else {
                                            i18n::tr(locale, "mapping.left_stick_test_hint")
                                        }
                                    })
                                    .text_size(px(12.0)),
                                ),
                        )
                        .child(
                            canvas(move || {
                                let (x, y) = preview.get();
                                Painter::new()
                                    .fill_style(rgb(0xe0f0ed))
                                    .fill_rect(0.0, 0.0, 220.0, 90.0)
                                    .fill_style(rgb(pages::MINT))
                                    .begin_path()
                                    .arc(x, y, px(4.0), 0.0, std::f32::consts::TAU)
                                    .fill()
                            })
                            .w(px(220.0))
                            .h(px(90.0)),
                        ),
                )
                .child(
                    view()
                        .w(px(310.0))
                        .flex_none()
                        .gap_2()
                        .child(
                            text(move || i18n::tr(locale, "mapping.input_and_action"))
                                .text_size(px(18.0))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(
                            scroll()
                                .element_ref(&binding_list)
                                .h(px(260.0))
                                .child(dynamic(move || {
                                    let _ = locale.get();
                                    view().gap_1().children(
                                        {
                                            let mut inputs = mapping::INPUTS.to_vec();
                                            inputs.sort_by_key(|(id, _)| {
                                                if *id == selected.get() { 0 } else { 1 }
                                            });
                                            inputs
                                        }
                                        .into_iter()
                                        .map(
                                            |(id, _label)| {
                                                button()
                                                    .on_press(move || {
                                                        selected.set(id.into());
                                                        recording.set(false);
                                                    })
                                                    .child(
                                                        view()
                                                            .flex_row()
                                                            .justify_between()
                                                            .items_center()
                                                            .gap_2()
                                                            .p_2()
                                                            .rounded_md()
                                                            .bg(move || {
                                                                rgb(if selected.get() == id {
                                                                    0xe0f0ed
                                                                } else {
                                                                    pages::SURFACE
                                                                })
                                                            })
                                                            .child(
                                                                text(move || {
                                                                    let _ = locale.get();
                                                                    mapping::input_label(id)
                                                                })
                                                                .text_size(px(12.0)),
                                                            )
                                                            .child(
                                                                text(move || {
                                                                    selected_action(
                                                                        &draft.get(),
                                                                        id,
                                                                    )
                                                                    .label()
                                                                })
                                                                .text_size(px(12.0))
                                                                .text_color(rgb(pages::MINT)),
                                                            ),
                                                    )
                                            },
                                        ),
                                    )
                                })),
                        )
                        .child(pages::rule())
                        .child(
                            text(move || {
                                let _ = locale.get();
                                mapping::input_label(&selected.get())
                            })
                            .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(
                            view().flex_row().flex_wrap().gap_2().children(
                                [
                                    ("mapping.action_none", Action::None),
                                    (
                                        "mapping.action_shortcut",
                                        Action::Shortcut(Shortcut {
                                            key: "Space".into(),
                                            modifiers: vec![],
                                        }),
                                    ),
                                    (
                                        "mapping.action_hold",
                                        Action::Hold(Shortcut {
                                            key: "Space".into(),
                                            modifiers: vec![],
                                        }),
                                    ),
                                    ("mapping.action_app_switcher", Action::AppSwitcher),
                                    ("mapping.action_mouse_left", Action::MouseHold),
                                    ("mapping.action_mouse_right", Action::RightMouseHold),
                                    ("mapping.action_pointer", Action::Pointer),
                                    ("mapping.action_scroll", Action::Scroll),
                                    ("mapping.action_faster", Action::Faster),
                                    ("mapping.action_slower", Action::Slower),
                                ]
                                .into_iter()
                                .map(|(key, action)| {
                                    button()
                                        .on_press(move || {
                                            let input = selected.get();
                                            let analog = input.ends_with("_stick");
                                            let valid = match &action {
                                                Action::Pointer | Action::Scroll => analog,
                                                Action::Faster | Action::Slower => {
                                                    input == "l2" || input == "r2"
                                                }
                                                Action::None => true,
                                                _ => !analog,
                                            };
                                            if !valid {
                                                notice.set(
                                                    i18n::t("mapping.err_select_matching_action")
                                                        .into(),
                                                );
                                                return;
                                            }
                                            set_action(draft, selected, action.clone());
                                            recording.set(false);
                                        })
                                        .child(pages::control().child(
                                            text(move || i18n::tr(locale, key)).text_size(px(11.0)),
                                        ))
                                }),
                            ),
                        )
                        .child(
                            view().flex_row().gap_2().children(
                                [
                                    ("mapping.hold_cmd", "cmd"),
                                    ("mapping.hold_ctrl", "ctrl"),
                                    ("mapping.hold_shift", "shift"),
                                    ("mapping.hold_alt", "alt"),
                                ]
                                .into_iter()
                                .map(|(label_key, key)| {
                                    small_button_tr(locale, label_key, move || {
                                        if selected.get().ends_with("_stick") {
                                            return;
                                        }
                                        set_action(
                                            draft,
                                            selected,
                                            Action::Hold(Shortcut {
                                                key: key.into(),
                                                modifiers: vec![],
                                            }),
                                        );
                                    })
                                }),
                            ),
                        )
                        .child(
                            text(move || {
                                let _ = locale.get();
                                selected_action(&draft.get(), &selected.get()).label()
                            })
                            .text_color(rgb(pages::MINT)),
                        )
                        .child(
                            view()
                                .flex_row()
                                .gap_2()
                                .child(small_button_tr(
                                    locale,
                                    "mapping.record_shortcut",
                                    move || {
                                        if selected.get().ends_with("_stick") {
                                            notice.set(i18n::t("mapping.err_stick_action").into());
                                            return;
                                        }
                                        recording.set(true);
                                        recorder.focus();
                                        testing.set(false);
                                        notice.set(i18n::t("mapping.record_prompt").into());
                                    },
                                ))
                                .child(small_button_tr(
                                    locale,
                                    "mapping.cancel_record",
                                    move || recording.set(false),
                                )),
                        )
                        .child(
                            text(move || {
                                if recording.get() {
                                    i18n::tr(locale, "mapping.waiting_key")
                                } else {
                                    String::new()
                                }
                            })
                            .text_color(rgb(pages::MINT)),
                        ),
                ),
        )
        .child(pages::rule())
        .child(
            view()
                .flex_row()
                .gap_4()
                .child(
                    view()
                        .flex_1()
                        .gap_1()
                        .child(
                            text(move || i18n::tr(locale, "mapping.pointer_speed"))
                                .text_size(px(12.0)),
                        )
                        .child(
                            input()
                                .value(move || speed.get())
                                .on_change(move |value: &str| speed.set(value.into()))
                                .w_full(),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .gap_1()
                        .child(
                            text(move || i18n::tr(locale, "mapping.center_deadzone"))
                                .text_size(px(12.0)),
                        )
                        .child(
                            input()
                                .value(move || deadzone.get())
                                .on_change(move |value: &str| deadzone.set(value.into()))
                                .w_full(),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .gap_1()
                        .child(
                            text(move || i18n::tr(locale, "mapping.scroll_speed"))
                                .text_size(px(12.0)),
                        )
                        .child(
                            input()
                                .value(move || scroll_speed.get())
                                .on_change(move |value: &str| scroll_speed.set(value.into()))
                                .w_full(),
                        ),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(text(move || i18n::tr(locale, "mapping.invert_scroll")).text_size(px(12.0)))
                .child(mini_switch(
                    move || i18n::tr(locale, "mapping.invert_scroll").to_owned(),
                    move || draft.get().reverse_scroll,
                    move |&on| {
                        let mut config = draft.get();
                        config.reverse_scroll = on;
                        draft.set(config);
                    },
                )),
        )
        .child(behavior_panel(locale))
        .child(
            text(move || notice.get())
                .text_size(px(12.0))
                .text_color(rgb(pages::MUTED)),
        )
}

fn behavior_panel(locale: Signal<Locale>) -> impl IntoElement {
    let snapshots = signal(mapping::behavior_status());
    let feedback = signal(String::new());
    set_interval(std::time::Duration::from_millis(500), move || {
        snapshots.set(mapping::behavior_status());
    });
    view()
        .gap_3()
        .child(pages::rule())
        .child(
            text(move || i18n::tr(locale, "mapping.runtime_title"))
                .text_size(px(20.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            text(move || i18n::tr(locale, "mapping.runtime_desc"))
                .text_size(px(12.0))
                .text_color(rgb(pages::MUTED)),
        )
        .child(
            view()
                .flex_row()
                .gap_2()
                .child(small_button_tr(
                    locale,
                    "mapping.install_examples",
                    move || {
                        feedback.set(
                            match crate::behaviors::install_examples()
                                .and_then(|_| mapping::reload_behaviors())
                            {
                                Ok(()) => i18n::t("mapping.examples_installed").into(),
                                Err(error) => error.to_string(),
                            },
                        );
                    },
                ))
                .child(small_button_tr(locale, "mapping.reload", move || {
                    feedback.set(match mapping::reload_behaviors() {
                        Ok(()) => i18n::t("mapping.reloaded").into(),
                        Err(error) => error.to_string(),
                    });
                }))
                .child(small_button_tr(locale, "mapping.open_dir", move || {
                    let _ = std::fs::create_dir_all(crate::behaviors::directory());
                    let _ = std::process::Command::new("/usr/bin/open")
                        .arg(crate::behaviors::directory())
                        .spawn();
                })),
        )
        .child(dynamic(move || {
            let _ = locale.get();
            view()
                .gap_2()
                .children(snapshots.get().0.into_iter().map(|snapshot| {
                    let id = snapshot.id.clone();
                    let active = snapshot.status == wave_behavior::Status::Active;
                    let status = match &snapshot.status {
                        wave_behavior::Status::Disabled => {
                            i18n::tr(locale, "mapping.status_disabled")
                        }
                        wave_behavior::Status::Active => i18n::tr(locale, "mapping.status_active"),
                        wave_behavior::Status::Faulted(error) => {
                            i18n::tfr(locale, "mapping.status_faulted", &[("err", error)])
                        }
                    };
                    view()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .p_2()
                        .rounded_md()
                        .bg(rgb(0xe0f0ed))
                        .child(
                            view()
                                .flex_1()
                                .gap_1()
                                .child(text(snapshot.name).font_weight(FontWeight::SEMIBOLD))
                                .child(
                                    text(status)
                                        .text_size(px(12.0))
                                        .text_color(rgb(pages::MUTED)),
                                ),
                        )
                        .child(
                            switch()
                                .checked(active)
                                .on_change(move |enabled: &bool| {
                                    feedback.set(match mapping::enable_behavior(&id, *enabled) {
                                        Ok(()) => String::new(),
                                        Err(error) => error.to_string(),
                                    });
                                    snapshots.set(mapping::behavior_status());
                                })
                                .track_style(|s| {
                                    s.w(px(44.0))
                                        .p(px(2.0))
                                        .rounded_full()
                                        .bg(rgb(0x889b94))
                                        .checked(|s| s.bg(rgb(pages::MINT)))
                                })
                                .thumb_style(|s| {
                                    s.size(px(20.0))
                                        .rounded_full()
                                        .bg(rgb(0xffffff))
                                        .checked(|s| s.translate_x(px(20.0)))
                                })
                                .child(
                                    text(move || i18n::tr(locale, "mapping.overrides_basic"))
                                        .text_size(px(12.0)),
                                ),
                        )
                }))
        }))
        .child(
            text(move || snapshots.get().1)
                .text_size(px(12.0))
                .text_color(rgb(pages::MUTED)),
        )
        .child(
            text(move || feedback.get())
                .text_size(px(12.0))
                .text_color(rgb(pages::MUTED)),
        )
}
