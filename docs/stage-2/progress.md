# Stage 2 开发进度追踪看板（已结项）

> **当前状态**：**Stage 2 已正式结项**，下一阶段进入 **Stage 2.5（[flasher-plan.md](./flasher-plan.md)）**。  
> **锚定目标**：为 ESP32-S3 适配器新增 **Remote 遥控模式（Vendor HID `0xFF00` + 双 UAC 2.0）**，并在 `Stadia Wave Companion`（NSH `0.9.0`）中实现 USB 直连与「Gamepad ↔ Remote」一键切换，彻底取代 `Wave Bridge + Stadiacast`，无缝衔接按键编排与 Vibe Coding 语音工作流。
>
> 详细技术方案见同目录 [plan.md](./plan.md)。

---

## 1. 关键技术验证（PoC）进度

| 编号 | 范围 | 验证内容 | 状态 | 关键结论 / 阻塞点 |
| :--- | :--- | :--- | :---: | :--- |
| **Stage-2_PoC-1** | `stage-1_firmware` + `esp32s3/stage-2_PoC-1` (`hidapi` + `nusb`) | DS4/XInput → Remote (`1209:57A2`) 唤切、17 键全量上报（含 Assistant/Capture）、震动下行、麦控切换、切回 Gamepad、双 UAC 音频共存 | `已通过` | 真机一次测试通过：无感切入 `1209:57A2`、100Hz 17 键与遥测、震动/麦控下行、退出自动切回 Gamepad 全部正常 |
| **Stage-2_PoC-2** | `stage-1_firmware` (Remote) + `crates/adapter` + `apps/companion` | Remote 模式双 HID 接口隔离（Interface 0 纯 Vendor `0xFF00` + Interface 5 `EP 0x84` Keyboard/Mouse），验证「去 macOS 辅助功能权限」与硬件级摇杆鼠标手感（详见 [hardware-hid-poc.md](./hardware-hid-poc.md)） | `已通过并合入` | 全链路真机通过：零辅助功能权限遥控、双 UAC 2.0 并发、「新键盘向导」仅首次弹出一次；已完成右摇杆防窜调优、移除概览页权限提示并精简 `macos-permissions.md` |

---

## 2. 正式实施里程碑

- [x] **Step 1**：完成 `Stage-2_PoC-1`（ESP32-S3 Remote 模式描述符 + 64B 协议 + 唤切通道 + Rust CLI 真机验证通过）
- [x] **Step 2**：实现跨平台 USB 驱动 crate `crates/adapter`（`hidapi` + `nusb` 发现与模式切换、100Hz 事件流、震动/麦控、本地 `cpal` `Stadia Wave Mic` 16kHz WAV 录音采集）
- [x] **Step 3**：`Wave Companion`（NSH）接入硬件直连与概览页「手柄模式 ↔ 遥控模式」切换开关（退出自动切回 Gamepad，不写 NVS）；移除独立「诊断」页，手柄测试入口放至概览页（`hardwaretester.com/gamepad`），ASR 测试迁至「设置」页
- [x] **Step 4**：衔接语音工作流（macOS 默认集成开源 **VoxtMini** 外部触发 + `--deliver clipboard` 回传草稿至 Stadia Wave 浮窗 `A 粘贴 / B 丢弃`；跨平台保留 OpenAI 兼容上传）与按键编排引擎（`mapping.rs` / `crates/behavior`），解除对旧 `wave-bridge` / `stadiacast` 强依赖
- [x] **Step 5（Stage 2 收尾）**：macOS 真机全链路验证通过（Remote 切换、VoxtMini 语音闭环、手柄模式 1Hz 遥测、非独占 IOKit 防崩溃、1020×520 概览页与 BLE 配网向导）；完成设置页 ASR 完整架构（macOS 顶部 VoxtMini 推荐卡 + 全平台 7 张双列远程服务卡片：豆包 / 阿里云百炼 / Google Gemini 流式 WebSocket + OpenAI / 阶跃星辰 / 智谱 GLM-ASR / 小米 MiMo 上传 + 折叠高级区）；清理 `scripts/package-macos.sh` 与 `collect-macos-licenses.py` 移除旧版 `wave-bridge` / `stadiacast` 打包依赖并验证 `--release --locked` 构建与许可证收集通过
- [x] **Stage 2.5**：新增独立模块 `crates/flasher`（Stadia 手柄 USB 直连 Wi-Fi `282115` ↔ 蓝牙 `337784` 固件互刷引擎 + `Wave Companion` 概览页 5 步可视化刷机向导，已真机刷写验证通过，详见 [flasher-plan.md](./flasher-plan.md)）
- [ ] **Stage 2.6**：AI 辅助按键编排插件系统（“让 AI 帮你编排聪明的按键组合”：1 Session = 1 插件 + 5 回合滑动窗口 + 设置页文本型 LLM 与视觉/判定型预留 + 热挂载与全局冲突检测，详见 [stage-2.6-plan.md](./stage-2.6-plan.md)）

---

## 3. 决策与变更日志

- **基础遥控与语音浮窗**：首次运行默认启用基础遥控。改用左摇杆选择和取消应用切换，更新 Y 与 R1 组合键，并新增独立的垂直滚动反转开关。macOS 和 Windows 的语音浮窗跟随前台窗口所在屏。

- **更新检查**：Companion 应用与适配器固件的自动、手动检查分别共用同一进行中状态，避免并发请求覆盖结果。手动检查线程启动失败时会释放检查状态并记录可重试的错误。

- **2026-12-28**：
  - 落地 Workstream C 阶段 1（`Presenter Pro v1.1` 商业插件宿主底座 + 私有仓库，详见 [presenter-pro-spec.md](../commercial/presenter-pro-spec.md)）：
    - 在 `apps/companion` 接入 `nsh-package 0.9.0` `TrustStore`（内置 `builderclub-root.pub` 防篡改/防回滚）与双轨 Entitlement Gate（`commercial_plugins.rs`：正版适配器永久全免 + 离线 SWR Token 缓存；社区版走完整门控并以 `community_promo` 限免运行，预留 `SWAV_STRIPE_ENABLED` 开关无发版切售）；
    - 升级为「基础遥控常驻 + 增强/覆盖叠加层」模型：切换 `基础遥控 ↔ 演讲和路演` 自动释放 `key-lease` + 手柄短震确认 + 托盘菜单 1 秒快捷单选切换；`Presenter Pro` 仅拦截 `L1`（彻底屏蔽 `AppSwitcher`）、`L1 + B/A/X/Y`、`Capture`（短按当前页播放 / 长按从头播放+计时；Keynote 从头播放先发 `⌥+⌘+P`，1 秒后后台补发 `Home`）与 `Menu`（短按计时启停 / 长按重置，保留 `Options` 给基础遥控），其余按键无缝透传「基础遥控」；
    - `L1 + A / X / Y` 检测到前台是 Keynote 或 PowerPoint 时先发 `Esc` 退出全屏（延时 150ms 异步切换），规避全屏讲稿挡住 VLC / 网页 / 应用；移除 `L1 + B` 自动暂停逻辑（不发 `Space` 或播放器 AppleScript），避免播完停在最后一帧的视频被误重播；
    - 新增 macOS 原生全局透明点击穿透发光红点激光笔与高亮划框悬浮层（`laser_overlay.rs`：`NSPanel` 非激活窗口 + `CGShieldingWindowLevel() + 1/+2` 穿透 Keynote 全屏屏蔽层 + 后台光标隐藏 `SetsCursorInBackground` + 仅首次显示调用 `orderFrontRegardless()` 消除掉帧），按住 `L1` + 左摇杆瞄准红点（禁用 `L2` 加速），再按住 `L2` + 左摇杆拉出高亮圆角红框，松开即消失；
    - 打通商业 `.nshpkg` 云端鉴权分发链路：`services/attest-server` 新增 `GET /api/v1/plugins/catalog` 与 `GET /api/v1/plugins/{slug}/download`（按 `official_hardware / paid_license / community_promo / locked` 严格门控，无权益 HTTP 403 不泄露包体），`commercial_plugins.rs` 接入启动与验签后后台静默同步、SHA-256 + `TrustStore` 验签防回滚与原子安装；
    - 改造 `mapping_page.rs` 移除顶部实时按键测试区（改为标题栏共用「按键图解」按钮），将 `pages::controller_quick_guide` 升级为包含背部 `L2/R2` 扳机、`L1/R1`、十字键、`ABXY`、左右摇杆 `L3/R3` 与中间 5 键的纯静态全按键标注图；并将 `Tabs` 与 `Presenter Pro` 面板从整块 `model` 拆分为 `active_profile` / `official_entitlement` 细粒度信号，彻底解决手柄 `X` 键点击切换页签因重绘丢事件的问题；
    - 私有仓库 `/Users/dio/workspace/stadiawave-plugins-pro` 同步发布签名 `presenter-pro-7.nshpkg` 与 `nsh test` 自动化测试。
  - 打磨 `Presenter Pro v1.3.1`（build 8）：
    - 将高亮拉框快捷键由 `L1 + L2 + 左摇杆` 调整为 `L1 + 左摇杆 + X`，区分短按 `L1 + X`（`< 220ms` 无摇杆位移 = 打开演示网页）与推摇杆/长按（拉红框，松开 `X` 清除红框并保持激光红点不灭，全程屏蔽基础遥控左键透传）；并移除计时器卡片的独立「激光笔」按钮；
    - 修复浏览器作为主讲稿（如 Google Slides）时切出未退全屏与回切误开 Chrome Profile B 的问题：将 `PresentationApp::Browser` 加入切出前自动 `Esc` 白名单（250ms 延迟）；`browser_tab_match_key` 归一化 Google Slides/Docs/Sheets/Forms（按 `/d/<ID>`）与 Figma URL，macOS 标签页复用加入 `is not running` 守卫与 `System Events` `AXRaise` 精确置顶原窗口，并将 `L1 + B` 浏览器切换移至后台线程避免阻塞输入环。
  - **2026-12-29**：商业插件分发链路正式上线 `https://api.builderclub.io`：在 `~/workspace/builderclub-api` 新增私有 R2 桶 `builderclub-plugins`、`GET /api/v1/plugins/catalog` 与 `GET /api/v1/plugins/:slug/download`（兼容 `roadshow-pro`，默认直出权益更新为 `obs-deck-pro,presenter-pro`），新增 `stadiawave-plugins-pro/scripts/publish_to_r2.sh` 并发布签名 `presenter-pro-8.nshpkg`（v1.3.1 build 8），线上拉取、SHA-256 与根公钥 `nsh verify` 全链路验收通过。
  - **2026-12-29（Windows 原生适配）**：补齐 `Presenter Pro` 在 Windows 11 的全套原生系统集成（零新增第三方 crate）：`desktop.rs` 实现 Win32 `frontmost_target()`（`GetForegroundWindow` + `QueryFullProcessImageNameW`）；`laser_overlay.rs` 新增独立 Win32 消息循环线程与 `UpdateLayeredWindow` 双分层穿透发光红点/圆角红框（含纯 Rust 预乘 BGRA 软渲染与单测）；`presenter.rs` 接入 `GetOpenFileNameW` 文件选择、动态浏览器与开始菜单 `.lnk` 扫描、无黑框 `ShellExecuteW` 启动及 `EnumWindows` + `AttachThreadInput` 前景置顶（支持 PowerPoint/WPS/Google Slides/Figma 窗口复用）。已在 macOS 与 Parallels `Windows 11`（`x86_64-pc-windows-msvc`）双端验证通过。

- **2026-12-08**：
  - 概览页遥控模式「麦克风」行改造为系统输入设备下拉选择框（`nsh_base::select()`），默认仍为 `Stadia Wave Mic`，支持实时枚举并选择系统内其他外接麦克风（如 DJI Mic Mini 等）持久化托管给 `VoxtMini`（`voxtmini-ctl --device`）以及本地 `cpal` 流式/上传录音使用，插拔外设自动热刷新列表。
  - 落地「随口录 → Obsidian 今日日记」语音闭环：
    - 依托 VoxtMini PR #166 合并后的 `voxtmini-ctl focus --json` 与 `trigger start --json` 焦点快照能力，在不新增 macOS 辅助功能权限的前提下精准判定前台是否有可编辑输入焦点；
    - 新增 [obsidian.rs](../../apps/companion/src/obsidian.rs) 封装官方 `obsidian-cli`（`vaults` 多库探测与 `daily:append`，支持目标 `vault`、标题区块 `heading`、`- HH:mm ` 时间戳前缀及不存在当日日记时自动 `daily` 创建重试）；
    - 在 [network.rs](../../apps/companion/src/network.rs) 与 [dictation.rs](../../apps/companion/src/dictation.rs) 实现 `VoiceIntent` 路由：单按 `Assistant` 自动按焦点分流（无焦点则路由 Obsidian 今日日记，且按 `A` 确认粘贴前若已失焦也会自动兜底），`L2 + Assistant` 无视当前焦点强制写入今日日记；
    - 升级 [lib.rs](../../apps/companion/src/lib.rs) 语音确认浮窗：保持 `focusable = false` 绝不抢占前台焦点，顶部标明目标落点（`粘贴 → <App>` / `Obsidian · <Vault>`）、实时字号调节按钮 `A- / A+`（14–36 px 持久化）与右上角 `✕` 关闭按钮；底栏采用彩色圆形手柄按键徽章 `A`（确认，写入 Obsidian 后短震反馈）、`B`（丢弃）、`Y`（临时切换落点），并放行方向键、摇杆与 `X`（左键）供前台编辑器调整光标位置；
    - 在 [pages.rs](../../apps/companion/src/pages.rs) 设置页新增「Obsidian 随口录」配置区（总开关、Vault 探测与快捷选择、标题区块与时间戳开关）及中英文双语词条。

- **2026-12-04**：
  - 新增 macOS 构建前置自检 [scripts/macos-preflight.sh](../../scripts/macos-preflight.sh)，由 [scripts/run-companion.sh](../../scripts/run-companion.sh) 与 [scripts/package-macos.sh](../../scripts/package-macos.sh) 在编译前调用：依次校验 macOS 平台、Rust 版本（pin `1.97`）、Xcode/CLT 的 `macOS SDK`、`libclang.dylib`，以及 `#include <CoreAudio/CoreAudio.h>` 的 clang 编译探测，随后再校验签名身份。此前新机器缺 SDK 时只会看到 `coreaudio-sys` 的 bindgen panic（`failed to run custom build command` / exit 101），现在直接给出 `xcode-select --install`、`sudo xcodebuild -license accept`、`rustup update` 等对应修复命令。
  - 重新解析并提交 `Cargo.lock`（仅 lock 文件，+45/−119，无 manifest/源码改动）：升级 27 个传递依赖（`rustls 0.23.48`、`http 1.6.0`、`jiff 1.1.0`、`anstyle` 系列等），移除已无引用的 `windows-sys 0.60.2` / `windows-targets 0.53.5` 子树；消除过期 lock 导致构建脚本（如 `coreaudio-sys`）复用陈旧指纹产物而偶发 panic 的隐患，`cargo check --workspace --all-targets --locked` 通过。
  - 完成 `Wave Companion` 中英文双语界面与标准 i18n 架构：新增 [i18n.rs](../../apps/companion/src/i18n.rs) 与独立语言资源文件 [en.json](../../apps/companion/locales/en.json)、[zh-Hans.json](../../apps/companion/locales/zh-Hans.json)（通过 `key_parity_and_placeholders_match` 单测强校验词条与占位符一致性，后续扩展其他语种只需新增 `Locale` 枚举变体与对应 JSON 文件）；默认语言设为英文（`en`），并通过 `Storage` 持久化偏好。
  - 在左侧主导航下方、「版本号 / 检查更新」上方增加 `EN / 中文` 切换控件，支持界面（导航、概览、插件与 AI 编排、按键映射、设置、关于、托盘菜单、语音浮窗、诊断日志抽屉、软件/固件更新弹窗、手柄刷写向导）以及各 ASR/LLM/网络/听写提示与报错信息的实时无重启切换。

- **2026-12-01**：
  - 完成 **Stage-2_PoC-2（ESP32-S3 硬件 HID 键鼠 / 去 macOS 辅助功能权限）** 关键技术验证并正式合入（详见 [hardware-hid-poc.md](./hardware-hid-poc.md)）：固件 Remote 模式拆分为双 HID 接口隔离（Interface 0 纯 Vendor `0xFF00` + Interface 5 独立 `EP 0x84` 标准 Keyboard/Mouse，严守 5 IN 端点红线），`macos_hid.rs` 改为精准 VID/PID 匹配规避 `0xE00002E2`，`desktop.rs` 切为硬件键鼠转发与主轴锁定/均匀节拍滚轮；实测零辅助功能权限全链路通过，已移除概览页权限提示行、重写精简 [macos-permissions.md](../macos-permissions.md)，并重制满幅正方形 `Stadia Wave.icns` 消除新版 macOS Dock 灰边，更新概览页长条形 Wasabi 配色适配器产品形象照。
  - 修复 macOS 打包许可证收集：当依赖升级到 `nsh-* 0.7.2`（上游 revision `0c29b5e`）与 `taffy 0.16.1`（revision `d0ab9cf`）后，这些 crate 不再自带许可证文件，`collect-macos-licenses.py` 因找不到文件而中止。已在 `scripts/macos-licenses/` 补充对应 revision 的上游 `LICENSE-APACHE` / `LICENSE` 并在 `sources.json` 按 revision 登记；后续随 stage 2.6 新增依赖又补齐了 `deku_derive 0.18.1`（deku `8b1f5af`）与 `esp-metadata-generated 0.5.3`（esp-hal `b70182e`）的 MIT/Apache 文本，并对发布包内无 LICENSE 的 `parse_int 0.9.0` 按 README 四选一许可登记 README + Cargo.toml + Apache 文本，`package-macos.sh` 的许可证收集阶段恢复通过。
  - 修复 NSH 0.7.2 升级后的启动闪退：window model v2 中应用根组件是**不可见 host**，主机不再自动显示窗口；原代码直接在根上渲染主界面，导致进程存活但「零窗口」，观感即闪退。已将主界面迁移为 `nsh_core::element::desktop::window().id("main").kind(Normal).content(...)`，关窗隐藏、Dock 可见性与托盘「打开 Wave Companion」（改用 `open_window`）等窗口钩子均移入 `content` 闭包内，并在每次 `content` 渲染时重新 clone 非 `Copy` 的图标/命令句柄。（首次跑通后已确认窗口正常出现）

- **2026-11-30**：
  - 确立「三模式语音架构」：外部托管采麦（macOS 首选 **VoxtMini**，借助 `voxtmini-ctl` 复用其模型管理、词典与大模型纠错）、上传音频文件（全平台 OpenAI 兼容服务）、实时流式传输（二期按需扩展）。
  - 解决离座 Man-in-the-Loop 交互与双浮窗防冲突：录音阶段由 VoxtMini 展示录音态（支持按 `B` 调 `cancel` 中途取消），传 `--deliver clipboard` 禁止 VoxtMini 自动盲打，松手后通过 `stop --wait --json` 取回纠错文本并弹出 Stadia Wave `A 粘贴 · B 丢弃` 确认浮窗。
  - 完成 `Wave Companion` `1020 × 635` 精致化重构（macOS 透明标题栏交通灯悬浮、左电脑/中狭长适配器/右手柄拓扑、Type-C 数据线、中央模式切换卡、BLE 配网向导、耳机默认输出检测）与非独占 IOKit DS4 1Hz 遥测（彻底消除 macOS `CFRunLoop` 崩溃与浏览器手柄占用冲突）。
  - 完成设置页 ASR 完整架构与流式通道补齐（对照 VoxtMini）：`crates/adapter` 新增实时 16kHz PCM 分帧流输出，`apps/companion/src/asr_stream.rs` 实现豆包（SAUC 二进制帧）、阿里云百炼（Inference + Realtime 双协议）与 Google Gemini Live 三大 WebSocket 流式客户端，`asr.rs` 补齐小米 MiMo 与全部 7 个远程预设；设置页采用 macOS 顶部 VoxtMini 推荐卡 + 7 张双列卡片（区分 `流式`/`上传` 标签，豆包弹窗支持可选 App ID）+ 折叠 `› 高级` 区。
  - 完成 Stage 2 Step 5 打包清理：`scripts/package-macos.sh` 与 `scripts/collect-macos-licenses.py` 不再构建或捆绑 `wave-bridge`、`stadiacast`、`stadiacast-provision`，`Wave Companion.app` 成为纯自包含的硬件直连客户端。
  - 新增 Stage 2.5 规划 [flasher-plan.md](./flasher-plan.md)：以独立 crate `crates/flasher` 实现 Stadia 手柄直连 USB 官方固件自由互刷（不打包专有 `.bin`，支持社区镜像拉取 + 本地导入 + 强制 SHA-256 与硬件防变砖护栏）。

- **2026-11-29**：
  - 确立三态产品架构：接充电头预留「智能家居语音中控」（持久化 NVS）；接电脑默认「Gamepad 免驱模式」；打开 Companion 后可一键切换为「Remote 遥控模式」（不持久化 NVS，方案 A：正常退出切回 Gamepad，异常闪退重新插拔或重启 Companion 恢复）。
  - 确立 Remote 模式采用 **Vendor HID（`0xFF00`, `1209:57A2`）+ 双 UAC 2.0**；macOS 走 DS4 Feature Report `0xF0` 唤切，Windows XInput 模式通过 Interface 5（0 端点 WinUSB）唤切。
  - 确认彻底淘汰远程/本地软件转发实体（`wave-bridge` / `stadiacast`），由 `Wave Companion` 直接对接硬件适配器。

## 基础遥控预设 v4

A 换行，R1 + A 发送 Enter，Y 模拟 Mac 键盘上的 Delete，R1 + Y 模拟 Fn + Delete。R1 + 十字键切换页签，R1 + 右摇杆按主轴触发桌面快捷键，触发后回中才可再次触发。详见 [按键映射](../button-mapping.md)。

## 基础遥控独立开关

进入遥控模式后基础遥控生效。每个 R1 组合键可独立启停，右摇杆行提供垂直反转开关，Options 默认发送 Command + 逗号。

修复 macOS 插件页 ChatBot 输入区被排除为语音粘贴目标的问题，并将 R1 + A、R1 + X、R1 + Y 移到对应单键下方。

基础遥控新增 R1 + B（Command + Q），显示在 B 键下方并可独立开关。

## Companion 模式偏好

Companion 新增模式偏好记忆。用户选择遥控后，后续启动与适配器重连时自动尝试接管；正常退出仍将适配器切回手柄模式。

插件聊天区移除「快速开始」和灵感按钮，从输入框开始对话。基础遥控配置 v7 将 Y 对应到 Mac 键盘 Delete，将 R1 + Y 对应到 Fn + Delete。

修复在线更新成功后停在「正在重启应用」的问题。安装线程将重启请求交给界面运行时，新版本从安装器返回的路径启动，浮层支持重试重启。

基础遥控按运行平台选择预设。Windows 提供系统设置、文件资源管理器、截图、窗口切换和虚拟桌面操作。关闭窗口、窗口贴靠和复制粘贴作为独立开关，默认关闭。macOS 沿用原有映射。

新增 Parallels 本地 Windows 原生打包入口。macOS 可用 `release.sh --dry-run --macos-only` 单独准备发布包；Windows 构建验证应用图标和更新 ZIP，并使用随包 ICO 创建安装后的快捷方式。

Companion 的 Rust 依赖升级到 NSH 0.9.0，解决 Parallels 使用新版 CLI 打包时的版本冲突，并补齐 macOS 打包使用的上游许可证。macOS 发布脚本关闭 NSH `runner` 构建配置的符号剥离，避免编译时找不到 Rust 过程宏。

在 ARM Windows 上，ARM64 NSH 搭配 x64 Rust 可产生架构混搭的包。脚本在编译前拦截不匹配的工具链，并核对应用 EXE、随包的 `dxcompiler.dll` 和更新 ZIP 的架构标识。

Windows 应用、桌面快捷方式和 NSIS 安装器使用统一的透明圆角图标。

macOS 一键发版接入 Parallels。`scripts/package-windows-parallels.sh` 先核对共享仓库、工具链和架构，再调用 Windows 打包脚本并读取该次构建的产物。Windows 失败时发布流程中止。

修复 macOS 发布试跑读取已配置的 Apple 公证凭据并提交产物的问题。`--dry-run` 保留本地签名和打包，跳过 `.app` 与 DMG 的公证及 stapling。正式发布为每次公证生成唯一的临时回执文件，避免中断后遗留的回执阻塞后续发布。

Windows 直跑 `package-windows.cmd` 时会根据 Rust 目标架构选择 NSH。`PATH` 仅有 ARM64 NSH 时，x64 构建可以复用共享仓库中已有的 x64 NSH 和运行库。Windows 临时构建目录也会复制 `attest-server` 的 Cargo 清单和源码，供 Cargo 加载工作区。Windows PowerShell 5 会在向更新 ZIP 加入引导视频前显式加载压缩程序集。

修复原生 Windows NSIS 安装器找不到应用文件的问题。安装脚本进入产物目录后按相对路径收集文件；生成安装包失败时，Windows 打包脚本保留已验证的应用 EXE 和更新 ZIP。

Companion 固件下载加入 `gh-proxy.com` 和 `ghfast.top` 两级回退，覆盖手柄向导的自动下载和手动保存，以及适配器固件的版本查询、清单和分片下载。读取或校验失败会继续尝试下一来源。
