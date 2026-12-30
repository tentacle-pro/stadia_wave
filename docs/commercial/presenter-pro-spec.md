# Presenter Pro 商业插件详细设计规格（v1.1）

> **插件 ID**：`io.builderclub.stadiawave.presenter-pro`  
> **所属仓库**：私有仓库 `stadiawave-plugins-pro/plugins/presenter-pro`（开源宿主集成于 `stadia_wave/apps/companion`）  
> **状态**：v1.1 叠加覆盖模型定稿（2026-12-28）  
> **关联文档**：[implementation-roadmap.md](./implementation-roadmap.md)（Workstream C）

---

## 1. 产品定位与架构模型

- **定位区分**：
  - **`Presenter Pro`（演讲和路演）**：偏重「**在观众的注视下顺畅地操控**」（演讲者视角）。
  - **`OBS Deck Pro`（后续迭代）**：偏重「**只让观众看到该看的**」（导播视角）。
- **核心架构：常驻底座 + 叠加覆盖（Overlay on Basic Remote）**：
  - **「基础遥控」始终在底层生效**，演讲者无需重新记忆翻页、退出全屏、鼠标点击与切桌面等肌肉记忆；
  - 切换到 `演讲和路演 / Presenter Pro` 时，仅精准拦截并覆盖 **3 处按键**：
    1. **`L1`**：彻底屏蔽基础遥控的通用 `AppSwitcher`（避免台上误按 `L1` 弹出 `Cmd+Tab` 暴露凌乱桌面），改为仅响应 **`L1 + B / A / X / Y`** 四个定向槽位；
    2. **`Capture`**：短按（`< 450ms`）= **从当前页开始播放**，长按（`>= 450ms`）= **从头开始播放并自动启动倒计时**；
    3. **`Menu`**：短按（`< 450ms`）= **倒计时启停**，长按（`>= 450ms`）= **倒计时重置**（保留 `Options` 给基础遥控，方便临时调整 Keynote 等应用设置）。
  - 其余按键（十字键 `← / ↑` 向前翻、`→ / ↓` 向后翻、`B` 退出全屏 `Esc`、`Options` 打开应用设置、左摇杆 + `X` 鼠标点击、`R1 + 右摇杆` 切换虚拟桌面等）**100% 无缝透传给「基础遥控」**。
  - 切换 `基础遥控 ↔ Presenter Pro` 时自动释放两边的 `key-lease`（防卡键）并触发**手柄短震**确认；系统菜单栏托盘同步提供 1 秒快捷单选切换。

---

## 2. 商业权益门控与 UI 展示

严格遵循 Workstream C「假免费、真门控」策略：

| 设备 / 权益状态 | 门控结果 | 页签名称与徽章图标 | Hover 说明文案 |
| :--- | :--- | :--- | :--- |
| **正版适配器**（`eFuse HMAC_UP` 验签或有效离线 `Entitlement Token`） | `OfficialHardware` 永久免费放行 | `演讲和路演` / `Presenter Pro` + **正版权益 / `Official`**（翡翠绿勋章图标） | 官方正版硬件 · 永久免费解锁全部商业插件 |
| **社区版 DIY 设备（限免期，`SWAV_STRIPE_ENABLED=false`）** | `CommunityPromo` 走完整签名与门控链路放行 | `演讲和路演` / `Presenter Pro` + **限免 / `Free Now`**（暖琥珀色星芒图标） | 限时免费体验中（正式版需购买 · 官方正版硬件永久全免） |
| **社区版 DIY 设备（已购 Stripe License Token）** | `PaidLicense` 放行 | 已购授权徽章（青色勾选圆标） | 已通过付费授权解锁本商业插件 |
| **无权益（Stripe 开启且未购买）** | `Locked` 拦截覆盖按键（基础遥控保持可用） | 锁定图标（`未解锁` / `Locked`） | 未解锁 · 前往 `builderclub.io/store` 购买插件或官方正版适配器 |

### 页面布局规范（v1.1）
- `系统保留（固定）` 卡片与 **`Tabs` 切换栏固定在滚动区之外**，滚动区仅承载各 Tab 内部内容。
- **不在 Presenter Pro 页签顶部显示冗余横幅行**；限免/正版状态信息收敛到 Tab 徽章的 Hover Tooltip 中（未来正式开售时，社区版页签内容默认锁定并引导「试用 / 购买」）。
- 槽位配置区顶部采用直观的 **`L1 +` ABXY 菱形键位图**（点击 `B / A / X / Y` 切换下方对应配置面板）。
- 底部映射速查区仅展示 Presenter Pro 覆盖的 3 条规则，并用一行小字注明其余按键继承「基础遥控」。

---

## 3. 四大定向 `L1 + ABXY` 槽位规格

| 组合键 | 功能 | 配置项与行为 |
| :--- | :--- | :--- |
| **`L1 + B`** | **回到主讲稿** | 1. **不自动暂停播放器**（避免播完停在最后一帧的视频因误发 `Space` 重新播放；如需暂停可回到播放器用左摇杆 + `X` 点击画面）；<br>2. 主讲稿应用下拉框：`Keynote`（仅 macOS）/ `PowerPoint` / 动态扫描的本机已装浏览器列表；<br>3. 选 Keynote/PPT：可指定本地文件（未打开时自动打开，已打开时直接置顶）；<br>4. 选浏览器：可填写讲稿 URL（macOS 对 Chrome/Safari/Arc/Edge/Brave 通过 AppleScript **优先切换已有匹配标签页而非新开**），并支持**演示开始快捷键配置**（预设 `全屏 ⌃⌘F / F11`、`Google Slides ⌘⇧↩ / Ctrl+F5` 或 `自定义` 修饰键 + 按键）。 |
| **`L1 + A`** | **播放本地视频** | 使用系统默认播放器；**必须指定本机视频文件，未指定时按下无效**。若前台为 Keynote、PowerPoint 或浏览器，先发 `Esc` 退出全屏（Keynote/PPT 延时 150ms、浏览器延时 250ms）再打开视频，避免被全屏讲稿挡住。暂停可直接使用「基础遥控」左摇杆 + `X` 点击画面。 |
| **`L1 + X`** | **打开指定网页** | 下拉框：`系统默认浏览器` / 本机已装浏览器列表；填写 URL 后支持**一键预热**；按 `L1 + X`（短按无摇杆移动 `< 220ms`）时若前台为 Keynote、PowerPoint 或浏览器先发 `Esc` 退出全屏，并优先复用已打开的匹配标签页。按住 `L1 + X` 并推动左摇杆（或按住 `>= 220ms`）则进入高亮红框拖拽模式，不触发打开网页也不透传左键。 |
| **`L1 + Y`** | **切到指定本机应用** | 从本机已装应用下拉框选择（如 Cursor / VS Code / Figma / 终端 / iPhone 镜像，PC 端与移动端产品演示均适用）；**未指定应用时按下无效**。若前台为 Keynote、PowerPoint 或浏览器先发 `Esc` 退出全屏。 |

---

## 4. 智能播放与全屏快捷键分流（`Capture` 键）

| 前置 / 主讲稿应用 | 短按 `Capture`（从当前页播放） | 长按 `Capture`（从头播放 + 启动计时） | 退出全屏 |
| :--- | :--- | :--- | :--- |
| **PowerPoint (macOS)** | `⌘ + Return` | `⌘ + Shift + Return` | 继承基础遥控 `B`（`Esc`） |
| **PowerPoint (Windows)** | `Shift + F5` | `F5` | 继承基础遥控 `B`（`Esc`） |
| **Keynote (macOS)** | `⌥ + ⌘ + P` | 先发 `⌥ + ⌘ + P` 开始播放，**1 秒后后台异步补发 `Home` 键**跳回第一页（不卡输入线程、不依赖 AppleScript 权限） | 继承基础遥控 `B`（`Esc`） |
| **浏览器 · 全屏预设** | macOS `⌃ + ⌘ + F` / Win `F11` | 同左 + 启动计时 | 继承基础遥控 `B`（`Esc`） |
| **浏览器 · Google Slides 预设** | macOS `⌘ + Shift + Enter` / Win `Ctrl + F5` | 同左 + 启动计时 | 继承基础遥控 `B`（`Esc`） |
| **浏览器 · 自定义** | 使用用户配置的修饰键 + 按键 | 同左 + 启动计时 | 继承基础遥控 `B`（`Esc`） |

---

## 5. 独立倒计时与三段触觉暗号

不强耦合讲稿软件内部计时器，由 Presenter Pro 维护独立演讲倒计时（切去网页或视频 Demo 时同样准时）：
- **无感联动**：长按 `Capture` 从头播放时自动重置并启动倒计时；也可通过 `Menu` 短按暂停/继续、长按重置。
- **三段触觉提醒（手柄震动盲感知）**：
  - 剩余 **5 分钟**（可配置）：短震 2 次
  - 剩余 **1 分钟**（可配置）：短震 3 次
  - **超时**：每 1 分钟长震 1 次

---

## 6. 覆盖映射速查（精简 3 条）

| 按键 | 功能 |
| :--- | :--- |
| `L1 + B / A / X / Y` | 定向回到主讲稿 / 播本地视频 / 开指定网页 / 切本机应用（切出 Keynote / PowerPoint / 浏览器前自动发 `Esc` 退出全屏；浏览器标签页复用归一化 Google Slides / Figma URL 并通过 `AXRaise` 精确置顶原 Profile 窗口） |
| `L1 + 左摇杆` | 按住显示全局透明点击穿透红点激光笔（覆盖全屏 Keynote，隐藏系统光标，禁用 `L2` 加速） |
| `L1 + 左摇杆 + X` | 按住从红点锚点拖拽发光圆角高亮红框，松开 `X` 清除红框并保持红点（短按 `L1 + X` 无摇杆拖拽打开网页，全程屏蔽左键透传） |
| `Capture` | 短按：当前页播放 · 长按：从头播放并启动倒计时 |
| `Menu` | 短按：计时器启停 · 长按：计时器重置 |

> 其余按键（方向键翻页、`B` 退出全屏、`Options` 设置、左摇杆 + `X` 鼠标点击、`R1 + 摇杆` 切换虚拟桌面等）无缝继承「基础遥控」。

---

## 7. 全局透明点击穿透红点激光笔与高亮划框（v1.3，macOS & Windows 原生双实现）

- **macOS 原生双悬浮层**（`apps/companion/src/laser_overlay.rs`）：
  - 红点激光笔（`CGShieldingWindowLevel() + 2`）穿透 Keynote / PowerPoint 全屏屏蔽层实时显示；
  - 发光圆角高亮红框（`CGShieldingWindowLevel() + 1`）按住 `L1 + 左摇杆 + X` 从红点处拉出，松开 `X` 立即清除并保持激光红点不灭（与短按 `L1 + X` 打开网页严格区分）；
  - 激光笔由按住 `L1` 触发（已移除计时器卡片中的独立「激光笔」开关按钮），激活期间通过 `SetsCursorInBackground` + 成对 `CGDisplayHideCursor` / `CGDisplayShowCursor` 隐藏后台系统光标，松手 / 切 Tab / 退出时强制恢复。
- **Windows 原生 Win32 双分层穿透窗**（`apps/companion/src/laser_overlay.rs`）：
  - 独立 Win32 消息循环线程创建两个 `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` 窗口，纯 Rust 预乘 BGRA 软渲染发光红点与圆角红框并通过 `UpdateLayeredWindow` 绘制；
  - 跟随 `GetCursorPos()` 原生适配多屏与 DPI 缩放，不篡改全局系统光标避免异常退出残留。
- **平滑跟手**：仅在从隐藏切为显示时执行一次置顶显示，移动帧只更新坐标/尺寸并由 100Hz 手柄轮询同步驱动，消除全屏合成层掉帧。
- **Windows 完整原生系统集成**（`desktop.rs` / `presenter.rs`）：
  - `frontmost_target()` 通过 `GetForegroundWindow` + `QueryFullProcessImageNameW` 识别 `POWERPNT.EXE` / `wpp.exe` / `chrome.exe` / `msedge.exe` 等前台进程，完整打通 `Capture` 快捷键与切出前自动 `Esc`；
  - `pick_local_file()` 接入原生 `GetOpenFileNameW`；
  - `installed_browsers()` / `installed_apps()` 动态扫描本机已装浏览器与开始菜单 `.lnk`（自动过滤 Uninstall/README 等噪音项）；
  - 应用/文件/网页切换全面采用 `ShellExecuteW`（彻底消除 `cmd /C` 黑框闪烁）与 `EnumWindows` + `SW_RESTORE` + `AttachThreadInput` 突破 Foreground Lock，并在浏览器切回 Google Slides / Figma 时优先按窗口标题置顶已有窗口。

## 8. 商业 `.nshpkg` 云端鉴权分发链路（v1.3，已上线 `api.builderclub.io`）

- **生产后端（`~/workspace/builderclub-api`，Cloudflare Workers + 私有 R2 `builderclub-plugins`）**：
  - `GET /api/v1/plugins/catalog`：读取 R2 `catalog.json`，按 Bearer Token / `SWAV_STRIPE_ENABLED` / `SWAV_COMMUNITY_PROMO` 返回权益态与下载入口（限免期签发真实 7 天 `swav1.*` `SW-COMMUNITY-PROMO` Token，兼容旧权益名 `roadshow-pro`）。
  - `GET /api/v1/plugins/{slug}/download`：严格鉴权放行（`official_hardware` / `paid_license` / `community_promo`），从私有 R2 流式返回 `.nshpkg`；`SWAV_STRIPE_ENABLED=1` 且无权益时直接返回 **HTTP 403**，绝不下发包体，并引导 `https://builderclub.io/store`。
  - 默认直出硬件权益 `SWAV_DIRECT_ENTITLEMENTS` 已统一为 `obs-deck-pro,presenter-pro`。
  - 本地参考服务 `services/attest-server` 保持同协议，用于离线集成测试与本地联调。
- **客户端（`apps/companion/src/commercial_plugins.rs`）**：启动及正版硬件验签成功后在后台静默同步云端 `.nshpkg` → 校验 SHA-256 → `nsh-package 0.9.0` `TrustStore` 验签防回滚 → 原子替换安装，断网时无感回退本地缓存。
- **一键发布插件包到生产 R2**：
  ```sh
  cd ~/workspace/stadiawave-plugins-pro
  bash scripts/build_and_sign.sh presenter-pro --install
  bash scripts/publish_to_r2.sh presenter-pro
  ```
- **本地联调示例**：
  ```sh
  SWAV_K_MASTER_FILE=~/.config/stadiawave/hw-master.secret \
  SWAV_ISSUER_SECRET_FILE=~/.config/stadiawave/entitlement-issuer.secret \
  SWAV_PLUGINS_DIR=../stadiawave-plugins-pro/dist \
  cargo run -p builderclub-attest-server

  SWAV_ATTEST_API_URL=http://127.0.0.1:8787 bash scripts/run-companion.sh
  ```

---

## 9. 沙盒权限声明（`.nshpkg` Manifest）

- `input_lease`：仅拦截声明的 `L1` 组合、`Capture`、`Menu`（切换场景自动释放）
- `input_emit`：仅限受控白名单键码（`Return`、`Esc`、`Home`、`F5`、`F11`、自定义演示快捷键），禁止任意文本注入
- `media_bridge`：仅限调用宿主受控的本机应用/文件/浏览器标签页切换原语（禁止任意 Shell 命令）
- `haptics`：手柄震动反馈（切场景确认、倒计时三段提醒）
- `storage`：仅插件私有命名空间（保存 4 槽位配置、主讲稿快捷键偏好、计时配置）
- **明确不申请**：任意外网访问（仅允许跳转 `https://builderclub.io/store`）、全局文件系统扫描、麦克风原始音频流。
