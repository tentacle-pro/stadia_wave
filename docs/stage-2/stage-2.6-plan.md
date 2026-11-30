# Stage 2.6：AI 辅助按键编排插件系统（“让 AI 帮你编排聪明的按键组合”）技术方案

> **核心理念**：用**自然语言对话 + 即时热挂载插件**替代传统重型无限画布。  
> **核心契约**：**1 个对话 Session = 1 个插件**；不持久化聊天记录，**插件自身（名称、描述、源码）+ 全局已启用插件注册表**即为唯一真相源；单次运行期强行保留**最近 5 个对话回合**（滑动窗口硬截断）。

---

## 1. 按键三层领地（预置固化 vs 自由开放）

所有插件与 AI 助手均严格遵守三层优先级契约：

| 层级 | 名称 | 范围与规则 |
| :--- | :--- | :--- |
| **Layer 0** | **系统保留键**（不可抢占） | `Stadia`（硬件电源/组合）、`Assistant`（语音 PTT；录音与草稿态下的 `A` 粘贴 / `B` 丢弃或取消） |
| **Layer 1** | **默认基础操控层**（最低优先级，可开关/微调） | 左摇杆鼠标移动、右摇杆滚轮、L2/R2 精准降速、基础鼠标点击（`mapping.rs` 现有底座） |
| **Layer 2** | **AI 编排插件层**（Cordis 风格热插拔，高优先级） | 支持单键、组合键、长按/双击、多状态机、定时节拍（`Tick`）、**前台 App 作用域过滤**与**触觉震动反馈**；支持按住某键作为临时功能层（Shift Layer）扩展数十个不冲突入口 |

---

## 2. 确定性插件底座增强（`crates/behavior` + `apps/companion`）

基于现有 `crates/behavior`（`Broker` + `Definition` + Rhai 沙盒 + 按键租约隔离 + 异常熔断 + `on_cancel`），在 Stage 2.6 补齐以下能力：

1. **插件元信息扩展（`Definition`）**：
   - `description: String`：一句话用途说明（展示在左侧插件列表，并作为 AI 上下文核心字段）；
   - `app_filter: Vec<String>`（可选）：前台应用名白名单（留空 = 全局生效；如 `["Cursor", "Code"]` = 仅在指定 IDE 生效）；
   - `source_summary`：自动提取占用的按键集合（`inputs`）用于 UI 胶囊展示与冲突检测。
2. **新增核心动作与未来预留（`Action`）**：
   - `Rumble { left: u8, right: u8, duration_ms: u16 }`：触觉反馈，状态切换/多步触发时直接通过 `Command::Rumble` 驱动手柄震动，离座盲操极佳；
   - `OpenUrl { url: String }` / `CopyText { text: String }`：安全白名单内的系统轻量联动；
   - `EmitIntent { name: String, payload: String }`（架构预留）：100Hz 确定性内核只毫秒级抛出意图，不阻塞输入循环，为后续 Stage 3+ 接入视觉识别 / Computer-Use / System-1 判定模型（Jev）留好异步总线口子。
3. **全局冲突检测器（`conflict_report`）**：
   - 扫描所有已启用插件的 `inputs` + `app_filter` + `priority`；
   - 自动识别：
     - 抢占 Layer 0 保留键（硬拦截，拒绝挂载）；
     - 同优先级、无互斥 `app_filter` 的按键重叠（标黄/标红警告，并把冲突明细直接喂给 AI 协助避让）。
4. **插件持久化与热挂载**：
   - 每个插件以独立 JSON 文件存放在应用数据目录 `plugins/<id>.json`（不再把聊天历史落盘）；
   - 挂载/更新/卸载/启停均实时热同步到 `mapping.rs` 的 `Broker`，毫秒级生效，无需重启 App。

---

## 3. 设置页扩展：「AI 编排模型」区块

沿用设置页既有的双列卡片 + `•••` 弹窗 + Keychain 密钥加密风格，在「设置」页中新增 **「AI 编排模型」** 区块，并按未来三模态规划展示：

1. **文本型（可用 · 负责对话编排与插件代码生成）**
   - 内置常用 OpenAI 兼容服务商预设（双列卡片）：
     - **DeepSeek**（`deepseek-chat` / `deepseek-reasoner`）
     - **OpenAI**（`gpt-5.4-mini` / `gpt-4.1-mini`）
     - **智谱 GLM**（`glm-4.7` / `glm-4-plus`）
     - **自定义 OpenAI 兼容服务**（支持中转站、Ollama、vLLM 等）
   - 统一走 OpenAI Chat Completions (`/v1/chat/completions`) + 标准 `tools`（Function Calling）协议，Keychain 加密保存 API Key，弹窗支持「检查连通」与「保存并启用」。
2. **视觉型 · Computer-Use（灰显预留 · 即将支持）**
   - 卡片灰显占位 + 简短说明：「识别屏幕元素并执行跨应用视觉操控（规划中）」。
3. **判定型 · System-1 / Jev（灰显预留 · 即将支持）**
   - 卡片灰显占位 + 简短说明：「低延迟快思考状态判定与多步决策（规划中）」。

---

## 4. AI 编排 Agent 协议与 5 回合滑动窗口

### 4.1 极简上下文构造（每次请求动态拼装）
```text
[System Prompt]
  1. 角色设定：StadiaWave 手柄插件编排专家（熟悉 macOS/Windows/Linux 快捷键与操作原理、Rhai 脚本与 `crates/behavior` Schema）
  2. 硬约束：Layer 0 保留键不可占用；脚本必须 100Hz 确定性无死循环；所有按下的修饰键必须在 on_cancel 或释放路径归还
  3. 全局已启用插件注册表（只读）：[{ id, name, description, enabled, priority, inputs, app_filter }]
  4. 当前 Session 绑定的目标插件完整定义（JSON + Rhai 源码；若新建则为空）
  5. 当前平台（macOS / Windows / Linux）与最近手柄按键诊断摘要（按需）

[Messages]
  仅保留内存中的最近 5 个对话回合（最多 10 条 user/assistant 消息），超出自动从头部丢弃；重启 App 自动清空。
```

### 4.2 确定性 Tool 闭环
AI 通过标准 Tool Calling 直接操作运行时，做到「边聊边按、即刻验证」：
- `list_plugins()`：查询全局插件与按键占用、冲突表；
- `validate_and_mount_plugin(definition)`：经 `crates/behavior` 静态校验（Schema + Rhai 编译 + Layer 0 拦截 + 冲突扫描），通过则立刻热挂载并落盘 `plugins/<id>.json`；若校验失败，将精确报错直接返回给 AI 自动自我修正；
- `toggle_plugin(id, enabled)` / `delete_plugin(id)`：启停或卸载插件；
- `inspect_recent_input()`：返回最近 20 条手柄按键事件、命中插件与当前前台应用名，方便用户说“刚才按了没反应”时 AI 秒级排障。

---

## 5. 「编排」页双栏交互设计（适配 `1020 × 520`）

将现有「编排」页升级为左右双栏工作台（原有基础键鼠微调保留在左栏底部折叠入口或弹窗，不丢能力）：

- **左栏（~240px · 插件列表）**：
  - 顶部标题「插件」+ 副标题「让 AI 帮你编排聪明的按键组合」+ `+ 新建` 按钮；
  - 插件卡片列表：每项展示名称、启停 `Switch`、占用按键小标签、冲突红/黄点；点击某插件即切入该插件的专属对话 Session；
  - 底部提供「基础键鼠设置」快捷按钮（弹出或切入原有的摇杆速度/死区/基础按键配置）。
- **右栏（主区 · 插件对话与实时测试）**：
  - **顶部实时监测条**：按下手柄任意按键即时高亮按键名 + 当前命中的插件名 + 当前前台 App（并可点击查看/折叠当前插件源码）；
  - **对话流主体**：用户自然语言提需求 → AI 调用工具校验并热挂载 → 展示带「已热挂载 ✓」「回退上一版」「查看代码」的插件变更卡片 → 仅保留最近 5 回合；
  - **底部输入框**：支持打字或直接用 Stadia 手柄 `Assistant` 语音输入（嘴炮编排手柄，自己编排自己！）。

---

## 6. 分期实施里程碑（分步推进、每步可测）

- [x] **Phase 1（底座增强 + 冲突检测 + 震动/App 作用域）**
  - 升级 `crates/behavior`：`Definition` 增加 `description` / `app_filter`，`Action` 增加 `Rumble` / `OpenUrl` / `CopyText` / 预留 `EmitIntent`，新增全局冲突检测器与单测（13/13 通过）；
  - `apps/companion` 升级 `mapping.rs`（`behaviors/<id>.json` 热挂载与删除 API、前台 App 350ms 刷新、震动指令回传 `network.rs`、最近 20 条按键环形日志）。
- [x] **Phase 2（设置页「AI 编排模型」区块）**
  - 在 `apps/companion` 新增 `llm.rs`（DeepSeek / OpenAI / 智谱 GLM / 自定义 OpenAI 兼容预设、Keychain 密钥存储、Tool-Calling 客户端与连通性测试）；
  - 在 `pages.rs` 设置页新增「AI 编排模型」区块（文本型双列卡片 + `•••` 弹窗，视觉型与判定型灰显占位）。
- [x] **Phase 3（AI 编排 Agent 与 Tool-Calling 闭环）**
  - 新增 `apps/companion/src/orchestrator.rs`：System Prompt 拼装（含平台知识 + 全局插件注册表 + 当前插件定义）、5 回合滑动窗口硬截断、4 项确定性 Tool Calling 自动执行与校验报错自愈循环 + 单元测试。
- [x] **Phase 4（「编排」页双栏对话工作台）**
  - 改造 `mapping_page.rs` 为「左栏插件列表 + 启停开关 + 冲突标记 + 右栏实时监测条与 AI 对话工作台」（保留原有基础键鼠设置入口）；待真机端到端对话编排验收。
