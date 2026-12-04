use anyhow::Result;
use serde_json::{Value, json};
use wave_behavior::Definition;

use crate::{llm, mapping};

/// Hard sliding window: keep at most the latest 5 user+assistant turns (10 messages) in memory.
/// Never persisted to disk — restarting the app starts a clean chat grounded in the plugin itself.
pub const MAX_TURNS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatRole {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub text: String,
    pub mounted_plugin_id: Option<String>,
}

/// Enforce the 5-turn sliding window on an in-memory conversation buffer.
pub fn trim_history(history: &mut Vec<ChatMessage>) {
    let max_messages = MAX_TURNS * 2;
    if history.len() > max_messages {
        let drop_count = history.len() - max_messages;
        history.drain(..drop_count);
    }
}

#[derive(Clone, Debug)]
pub struct OrchestratorReply {
    pub text: String,
    pub mounted_plugin_id: Option<String>,
}

fn platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else {
        "Linux"
    }
}

pub fn build_system_prompt(target_plugin_id: Option<&str>) -> String {
    let all_defs = mapping::behavior_definitions();
    let conflicts = mapping::behavior_conflicts();

    let registry_summary: Vec<Value> = all_defs
        .iter()
        .map(|d| {
            json!({
                "id": d.id,
                "name": d.name,
                "description": d.description,
                "enabled": d.enabled,
                "priority": d.priority,
                "inputs": d.inputs,
                "app_filter": d.app_filter
            })
        })
        .collect();

    let current_plugin_section = match target_plugin_id.and_then(mapping::behavior_definition) {
        Some(def) => format!(
            "## 当前会话绑定的插件（你的编辑目标，含最新标题、启用状态、描述与代码实现）\n```json\n{}\n```",
            serde_json::to_string_pretty(&def).unwrap_or_default()
        ),
        None => "## 当前会话状态\n这是一个「未命名插件」新建草稿会话。\n- **严禁抢先创建或命名**：如果用户只是打招呼、闲聊，或需求尚未明确，请先自然对话沟通、确认具体按键与动作，**不要**调用 `validate_and_mount_plugin`。\n- 只有在需求讨论清楚、准备交付可执行代码时，再起一个简洁直观的中文名称与干净的 ID（小写字母/数字/连字符，如 `window-switcher`），调用 `validate_and_mount_plugin` 热挂载生效，并在回复中请用户确认或按需修改名称。".into(),
    };

    format!(
        r#"你是 StadiaWave Companion 的「按键插件编排助手」，帮助用户用自然语言编写、调试并热挂载 Google Stadia 手柄插件（让 AI 帮你编排聪明的按键组合）。

## 当前运行环境
- 操作系统：{}
- 可用输入（`inputs` 必须从中声明）：`a`, `b`, `x`, `y`, `l1`, `r1`, `l2`, `r2`, `l3`, `r3`, `dpad_left`, `dpad_right`, `dpad_up`, `dpad_down`, `left_stick`, `right_stick`, `menu`, `options`, `capture`
- **系统保留键（严禁占用）**：`stadia`、`assistant`（用于语音输入 PTT 与系统控制）
- 修饰键（`modifiers`）：`cmd`（macOS Command / Windows Win / Linux Super）、`ctrl`、`alt`（macOS Option / Windows&Linux Alt）、`shift`
- **跨平台提示**：Rhai 脚本可通过 `event.os`（值为 `"macos"` / `"windows"` / `"linux"`）区分系统；例如切换应用在 macOS 用 `cmd + Tab`，在 Windows/Linux 用 `alt + Tab`。
- 常用键名（`key`）：`KeyA`..`KeyZ`、`Digit0`..`Digit9`、`Tab`、`Enter`、`Escape`、`Space`、`Backspace`、`ArrowLeft`、`ArrowRight`、`ArrowUp`、`ArrowDown`、`BracketLeft`、`BracketRight`、`Minus`、`Equal`、`Command`、`Control`、`Option`、`Shift`

## 插件 Schema（`wave_behavior::Definition`）
```json
{{
  "version": 1,
  "id": "my-plugin-id",
  "name": "中文短名称",
  "description": "一句话说明功能与按键用法",
  "enabled": true,
  "priority": 100,
  "app_filter": [],
  "inputs": ["l1", "dpad_left"],
  "program": {{
    "type": "rules",
    "rules": [
      {{
        "on": {{ "type": "press", "input": "dpad_left" }},
        "all_held": ["l1"],
        "actions": [
          {{ "type": "key_tap", "key": "ArrowLeft", "modifiers": ["cmd"] }},
          {{ "type": "rumble", "left": 80, "right": 80, "duration_ms": 60 }}
        ]
      }}
    ]
  }},
  "on_cancel": [{{ "type": "release_all" }}]
}}
```
- `program` 也可以是 Rhai 脚本（适合多状态切换、摇杆/扳机、定时节拍）：
  `{{ "type": "script", "source": "fn on_event(event, state) {{ ... return #{{ handled: true, actions: [...], state: state }}; }}" }}`
  其中 `event` 含 `axes`（`[lx, ly, rx, ry]`，范围 `-32768..32767`）、`triggers`（`[l2, r2]`，范围 `0..255`）、`pressed`、`released`、`held`、`kind`（`"input"`/`"tick"`）、`time_ms`、`os`、`frontmost_app`。
- 支持的 `actions`：`key_down`, `key_up`, `key_tap`, `mouse_down` (`left`/`right`), `mouse_up`, `release_all`, `move` (`x`,`y`), `scroll` (`x`,`y`), `rumble` (`left`,`right`,`duration_ms`<=2000), `open_url` (`url`), `copy_text` (`text`), `emit_intent` (`name`,`payload`)。
- 若插件只针对特定软件（如 Cursor、Chrome、Keynote），请设置 `app_filter: ["Cursor"]`，能极大减少全局按键冲突。
- 若使用 `key_down` / `mouse_down`，务必在 `on_cancel` 中放入 `{{ "type": "release_all" }}`。

## 全局已安装插件注册表（只读，务必检查按键冲突与功能重复）
```json
{}
```
当前冲突列表：{}

{}

## 工作原则
1. 先站在全局审视按键是否与已有已启用插件冲突；若冲突，优先通过调整组合键、设置 `app_filter` 或告知用户来化解。
2. 每次生成或修改插件后，**必须调用 `validate_and_mount_plugin` 工具**完成静态校验并热挂载；若工具返回编译/校验错误，请直接自我修正并重新调用，直到挂载成功。
3. 回复简洁、友好，明确告诉用户「按哪几个键测试」以及触觉/按键反馈。
"#,
        platform_name(),
        serde_json::to_string_pretty(&registry_summary).unwrap_or_else(|_| "[]".into()),
        serde_json::to_string(&conflicts).unwrap_or_else(|_| "[]".into()),
        current_plugin_section
    )
}

fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "list_plugins",
                "description": "列出当前所有已安装的按键插件及全局按键冲突报告",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "validate_and_mount_plugin",
                "description": "校验、编译并立即热挂载一个 Stadia 手柄插件（保存到本地并立刻生效）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "definition": {
                            "type": "object",
                            "description": "完整的 wave_behavior::Definition JSON 对象"
                        }
                    },
                    "required": ["definition"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "toggle_plugin",
                "description": "启用或停用指定 ID 的插件",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "id": { "type": "string" },
                        "enabled": { "type": "boolean" }
                    },
                    "required": ["id", "enabled"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "inspect_recent_input",
                "description": "查看当前前台应用名以及最近 20 条手柄按键事件与命中插件日志，用于排查为什么按键没生效",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
    ]
}

fn execute_tool(name: &str, arguments: &str, mounted_id: &mut Option<String>) -> Value {
    let args: Value = serde_json::from_str(arguments).unwrap_or_else(|_| json!({}));
    match name {
        "list_plugins" => {
            let defs = mapping::behavior_definitions();
            let conflicts = mapping::behavior_conflicts();
            json!({ "plugins": defs, "conflicts": conflicts })
        }
        "validate_and_mount_plugin" => {
            let Some(def_val) = args.get("definition").cloned() else {
                return json!({ "ok": false, "error": "缺少 definition 字段" });
            };
            let def: Definition = match serde_json::from_value(def_val) {
                Ok(d) => d,
                Err(err) => {
                    return json!({
                        "ok": false,
                        "error": format!("Definition JSON 格式不合法：{err}")
                    });
                }
            };
            let id = def.id.clone();
            let pname = def.name.clone();
            match mapping::install_and_save_behavior(def) {
                Ok(conflicts) => {
                    *mounted_id = Some(id.clone());
                    json!({
                        "ok": true,
                        "id": id,
                        "name": pname,
                        "conflicts": conflicts
                    })
                }
                Err(err) => json!({
                    "ok": false,
                    "error": format!("插件校验或编译失败：{err:#}")
                }),
            }
        }
        "toggle_plugin" => {
            let id = args.get("id").and_then(Value::as_str).unwrap_or("");
            let enabled = args.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            match mapping::enable_behavior(id, enabled) {
                Ok(()) => json!({ "ok": true, "id": id, "enabled": enabled }),
                Err(err) => json!({ "ok": false, "error": format!("{err:#}") }),
            }
        }
        "inspect_recent_input" => {
            json!({
                "frontmost_app": mapping::frontmost_app(),
                "recent_inputs": mapping::recent_inputs()
            })
        }
        other => json!({ "ok": false, "error": format!("未知工具：{other}") }),
    }
}

/// Check whether enabling `plugin_id` would conflict with any currently enabled
/// Layer 2 plugin (or active Layer 1 base binding when global).
pub fn check_enable_conflicts(plugin_id: &str) -> Vec<String> {
    let mut defs = mapping::behavior_definitions();
    let mut target_inputs = std::collections::BTreeSet::new();
    let mut target_global = true;
    for d in &mut defs {
        if d.id == plugin_id {
            d.enabled = true;
            target_inputs = d.inputs.clone();
            target_global = d.app_filter.is_empty();
        }
    }
    let mut reasons: Vec<String> = wave_behavior::detect_conflicts(defs.iter())
        .into_iter()
        .filter(|c| c.plugin_a == plugin_id || c.plugin_b == plugin_id)
        .map(|c| c.message)
        .collect();

    // Also check active Layer 1 base mapping if the plugin is global
    if target_global {
        let (cfg, _) = mapping::load();
        if cfg.enabled {
            let overlap: Vec<String> = target_inputs
                .iter()
                .filter(|k| {
                    cfg.bindings
                        .get(*k)
                        .is_some_and(|a| !matches!(a, mapping::Action::None))
                })
                .cloned()
                .collect();
            if !overlap.is_empty() {
                reasons.push(crate::i18n::tf(
                    "orchestrator.conflict_layer1",
                    &[("keys", &overlap.join(", "))],
                ));
            }
        }
    }
    reasons
}

/// Run one conversational turn with up to 4 automatic tool-calling iterations
/// (allowing the model to self-heal validation/compile errors and hot-mount).
pub async fn run_turn(
    target: &llm::LlmTarget,
    target_plugin_id: Option<&str>,
    history: &[ChatMessage],
    user_input: &str,
    mut on_stage: impl FnMut(&str),
) -> Result<OrchestratorReply> {
    let provider_label =
        llm::provider_by_id(&target.provider).localized_label(crate::i18n::current_locale());
    let tools = tool_definitions();

    let mut messages = vec![json!({
        "role": "system",
        "content": build_system_prompt(target_plugin_id)
    })];
    // Respect 5-turn sliding window
    let start = history.len().saturating_sub(MAX_TURNS * 2);
    for msg in &history[start..] {
        messages.push(json!({
            "role": match msg.role {
                ChatRole::User => "user",
                ChatRole::Assistant => "assistant",
            },
            "content": msg.text
        }));
    }
    messages.push(json!({
        "role": "user",
        "content": user_input
    }));

    let mut mounted_plugin_id: Option<String> = None;
    let mut final_text = String::new();

    for round in 0..4 {
        on_stage(&crate::i18n::tf(
            "orchestrator.stage_requesting",
            &[
                ("provider", provider_label),
                ("model", &target.model),
                ("turn", &(round + 1).to_string()),
            ],
        ));
        let resp = llm::chat_with_tools(target, &messages, &tools).await?;
        if resp.tool_calls.is_empty() {
            final_text = resp.content;
            break;
        }
        messages.push(resp.raw_assistant_message);
        for call in resp.tool_calls {
            on_stage(&crate::i18n::tf(
                "orchestrator.stage_tool",
                &[("tool", &call.name)],
            ));
            crate::diag_log::push(
                "TOOL",
                format!(
                    "call {} args={}",
                    call.name,
                    call.arguments.chars().take(240).collect::<String>()
                ),
            );
            let result = execute_tool(&call.name, &call.arguments, &mut mounted_plugin_id);
            crate::diag_log::push(
                "TOOL",
                format!(
                    "result {} -> {}",
                    call.name,
                    result.to_string().chars().take(240).collect::<String>()
                ),
            );
            messages.push(json!({
                "role": "tool",
                "tool_call_id": call.id,
                "content": result.to_string()
            }));
        }
        if !resp.content.is_empty() {
            final_text = resp.content;
        }
    }

    if final_text.is_empty() {
        final_text = if mounted_plugin_id.is_some() {
            crate::i18n::t("orchestrator.done_mounted").into()
        } else {
            crate::i18n::t("orchestrator.done_generic").into()
        };
    }

    Ok(OrchestratorReply {
        text: final_text,
        mounted_plugin_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliding_window_caps_history_at_five_turns() {
        let mut hist = Vec::new();
        for i in 0..8 {
            hist.push(ChatMessage {
                role: ChatRole::User,
                text: format!("u{i}"),
                mounted_plugin_id: None,
            });
            hist.push(ChatMessage {
                role: ChatRole::Assistant,
                text: format!("a{i}"),
                mounted_plugin_id: None,
            });
            trim_history(&mut hist);
        }
        assert_eq!(hist.len(), MAX_TURNS * 2);
        assert_eq!(hist[0].text, "u3");
        assert_eq!(hist.last().unwrap().text, "a7");
    }
}
