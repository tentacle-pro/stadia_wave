# Stage 2 技术方案与实施计划：Companion Remote 遥控模式与直连重构

> **锚定目标**：依托已达成的 Stage 1 `ESP32-S3-N16R8` 物理无线适配器，彻底淘汰早期 `Stadiacast + 路由器 DNS + Wave Bridge` 转发链路；让 `Stadia Wave Companion`（NSH `0.9.0` 纯 Rust 跨平台桌面端）通过物理 USB 直连适配器，在 **Gamepad（游戏手柄）** 与 **Remote（专属遥控器）** 之间一键无感切换，衔接按键编排、行为运行时与 Vibe Coding 语音工作流。

---

## 1. 产品三态架构（硬件 + 桌面端统一视角）

ESP32-S3 适配器根据供电/枚举环境与 Companion 指令，处于以下 3 种互斥模式之一：

| 模式 | 触发条件 | USB 外设形态 | NVS 持久化 | 核心用途 |
| :--- | :--- | :--- | :---: | :--- |
| **Mode 1：Gamepad（默认）** | 接入电脑/主机 USB | macOS/Linux：`DS4 HID (054C:09CC)` + 双 UAC 2.0<br>Windows：`XInput (1209:57A1)` + 0-EP WinUSB + 双 UAC 2.0 | 仅手动 DS4↔XInput 组合键写 NVS | 不开 Companion 即插即用玩游戏 |
| **Mode 2：Remote（遥控）** | 在 Companion UI 点击切换 | `Stadia Wave Remote (1209:57A2)`：`Vendor HID (0xFF00)` + 双 UAC 2.0 | **不持久化**（方案 A） | 专供 Companion 通讯，系统不当手柄，零误触后台游戏 |
| **Mode 3：Smart Home Hub（预留）** | 接入纯充电头（无 USB 主机枚举）或显式切换 | 无 USB 主机连接（独立 Wi-Fi STA） | **持久化** | 将来作为智能家居离线/云端语音中控 |

### 退出与异常回退策略（方案 A）
- **不持久化到 NVS**：`Gamepad → Remote` 切换仅保存在 ESP32-S3 RAM 中。
- **正常退出 Companion**：Companion 退出前发送 `CMD_RETURN_GAMEPAD`，适配器立即软断开 250ms 并恢复默认 Gamepad 模式。
- **异常闪退 / 断电**：不做心跳超时自动踢出；重新插拔 USB 或再次启动 Companion 即可恢复一致状态。
- **模式开关归属分离**：
  - `DS4 ↔ Xbox 360 XInput` 切换开关留在**手柄组合键**（`L1 + R1 + Options + Menu` 长按 3 秒）；
  - `Gamepad ↔ Remote` 切换开关放在 **Companion 界面**。

---

## 2. Remote 模式 USB 描述符与端点预算

Remote 模式复用 ESP32-S3 已验证的 **4 IN / 3 OUT** 硬件端点上限（≤ 5 IN），完全免驱兼容 macOS、Windows 10/11、Linux：

- **Device Descriptor**：
  - `idVendor = 0x1209`、`idProduct = 0x57A2`（与 XInput `57A1`、DS4 `054C:09CC` 严格区分，杜绝 OS 驱动缓存冲突）
  - `bDeviceClass = 0xEF / 0x02 / 0x01`（IAD 复合设备）
  - `iProduct = "Stadia Wave Remote"`
- **Interface 0 — Vendor-Defined HID（专供 Companion）**：
  - `bInterfaceClass = 0x03 (HID)`、`Usage Page = 0xFF00 (Vendor Defined)`、`Usage = 0x01`
  - **不会被 macOS `GameController.framework`、Windows `xusb22.sys` 或浏览器 Gamepad API 当作游戏手柄**
  - `EP 0x81` Interrupt IN（64B, 5ms）：ESP32 → Companion 全量状态上报
  - `EP 0x01` Interrupt OUT（64B, 5ms）：Companion → ESP32 控制指令
- **Interface 1~4 — 双独立 UAC 2.0 Audio Function（保持不变）**：
  - `Stadia Wave Headphone`（`EP 0x02` OUT + `EP 0x83` Feedback IN，48kHz 2ch 真立体声）
  - `Stadia Wave Mic`（`EP 0x82` IN，48kHz 1ch，默认 +12dB 增益，Companion 可按需采集音频送入 ASR）

---

## 3. Gamepad → Remote 跨平台唤切通道

要让 Companion 在适配器处于 **Gamepad 模式** 时一键把它切入 **Remote 模式**，双平台采用零额外端点的方案：

1. **macOS / Linux（DS4 HID 模式）**：
   - Companion 通过 `hidapi` 打开 `Stadia Wave Adapter`（`054C:09CC` + `iProduct == "Stadia Wave Adapter"`），下发自定义 **HID Feature Report `0xF0`**（携带魔数 `"SWAV"` + `CMD_ENTER_REMOTE`）。
   - ESP32 收到后软断开 250ms，以 `1209:57A2`（Remote 模式）重新枚举。
2. **Windows（XInput 模式 `1209:57A1`）**：
   - 因 Windows 下 `xusb22.sys` 独占 Interface 0，我们在 XInput 配置描述符末尾增加 **Interface 5：0 端点 Vendor 控制接口**（`bNumEndpoints = 0`，MS OS 1.0 Extended Compat ID 声明 `MI_05 -> "WINUSB"`）。
   - **消耗 0 个硬件端点、0 字节 TX FIFO**；Windows 版 Companion 通过标准 `WinUSB` / `nusb` 向 Interface 5 发送一条 EP0 Vendor Control Transfer 即可触发切入 Remote 模式。
3. **切回 Gamepad**：
   - 在 Remote 模式下，macOS 与 Windows 统一通过 `hidapi` 向 Interface 0（`1209:57A2`）下发 `CMD_RETURN_GAMEPAD` 即可。

---

## 4. Remote 模式 64 字节二进制协议（v1）

### 4.1 上行报告：ESP32 → Companion（Input Report ID `0x10`，64 字节，100Hz / 边沿实时）

| 字节偏移 | 字段 | 类型 | 说明 |
| :--- | :--- | :--- | :--- |
| `0` | `report_id` | `u8` | 固定 `0x10` |
| `1` | `proto_ver` | `u8` | 协议版本 `0x01` |
| `2` | `seq` | `u8` | 递增帧序号（0..255） |
| `3` | `flags` | `u8` | `bit0`: 手柄已连接；`bit1`: 耳机插入；`bit2`: 麦克风开启；`bit3`: 充电中；`bit4`: GameSession(震动)就绪 |
| `4..7` | `buttons` | `u32 LE` | 完整 32-bit Stadia 原始按键位图（含 `Assistant` bit10、`Capture` bit11、`Stadia` bit16、A/B/X/Y、L1/R1/L3/R3、D-pad、Options/Menu） |
| `8..9` | `lx` | `i16 LE` | 左摇杆 X（`-32768..32767`） |
| `10..11` | `ly` | `i16 LE` | 左摇杆 Y（`-32768..32767`） |
| `12..13` | `rx` | `i16 LE` | 右摇杆 X（`-32768..32767`） |
| `14..15` | `ry` | `i16 LE` | 右摇杆 Y（`-32768..32767`） |
| `16` | `l2` | `u8` | 左扳机线性值（`0..255`） |
| `17` | `r2` | `u8` | 右扳机线性值（`0..255`） |
| `18` | `battery_pct` | `u8` | 电量百分比（`0..100`，未知为 `0xFF`） |
| `19` | `gamepad_mode` | `u8` | 底层回退模式（`0=DS4, 1=XInput`） |
| `20..63` | `reserved` | `u8[44]` | 补零预留（后续扩展固件版本、Wi-Fi RSSI、配网状态） |

### 4.2 下行指令：Companion → ESP32（Output Report ID `0x20` 或 Feature Report `0xF0`，64 字节）

| 字节偏移 | 字段 | 类型 | 说明 |
| :--- | :--- | :--- | :--- |
| `0` | `report_id` | `u8` | `0x20`（Remote Output）或 `0xF0`（DS4 模式唤切 Feature） |
| `1..4` | `magic` | `char[4]` | 固定 `"SWAV"`（防止误触） |
| `5` | `cmd` | `u8` | `0x01`: 切入 Remote 模式（不写 NVS）<br>`0x02`: 切回 Gamepad 模式<br>`0x03`: 触发震动（`arg0=left`, `arg1=right`, `arg2..3=duration_ms LE`）<br>`0x04`: 控制麦克风（`arg0`: `0=关, 1=开, 2=恢复手柄PTT自动控制`）<br>`0x05`: 触发 BLE 配网扫描<br>`0x06`: 预留（持久化切换 Smart Home Hub 模式） |
| `6..63` | `args` | `u8[58]` | 指令参数区 |

---

## 5. 关键技术验证（PoC）与实施里程碑

### 关键技术验证：`Stage-2_PoC-1`（先验证再动大手术）
在改造 `apps/companion` 完整 UI 之前，先建立最小验证闭环：
- **目标**：验证 ESP32-S3 固件与 Rust CLI（`hidapi`）之间：
  1. macOS 下从 DS4 模式发 Feature Report `0xF0` → 250ms 软重枚举进入 `1209:57A2`（`Stadia Wave Remote`）→ 浏览器 `hardwaretester.com/gamepad` 确认**看不到手柄**，且 `Stadia Wave Headphone` / `Stadia Wave Mic` 依然正常；
  2. Rust `hidapi` 以 100Hz 稳定读取全部 17 键（重点验证 `Assistant` / `Capture` / `Stadia` 零延迟边沿 + 电量 + 耳机状态）并下发 `0x20` 震动指令驱动真机手柄震动；
  3. 发送 `CMD_RETURN_GAMEPAD` 后 250ms 丝滑切回 DS4 手柄模式；
  4. Windows 11 下验证 XInput 模式新增 0-EP WinUSB Interface 5 不影响 `xusb22.sys` 与 `usbaudio2.sys`，且可正常触发切入 Remote 模式。

### 正式实施里程碑
- **Step 1（`Stage-2_PoC-1`）**：ESP32-S3 新增 Remote 模式描述符 + 64B 双向协议 + 唤切通道，配合最小 Rust CLI 验证 macOS / Windows 切换、全量按键读取与震动。
- **Step 2（`crates/adapter` 硬件驱动层）**：在 Workspace 中新增跨平台纯 Rust crate（封装 `hidapi` 设备发现、自动/手动模式切换、100Hz 原始事件流、震动与麦克风控制，以及直接采集 `Stadia Wave Mic` 音频流）。
- **Step 3（`Wave Companion` 接入与模式开关）**：在 NSH 概览页增加「连接 Stadia Wave Adapter」与「手柄模式 ↔ 遥控模式」一键开关（正常退出自动切回 Gamepad），取代旧版 `Wave Bridge` 连接入口。
- **Step 4（衔接既有能力）**：把新的 Remote 原始事件流（含 `Assistant` 键精准边沿 + 本地 `Stadia Wave Mic` 录音）无缝对接到现有 `dictation.rs` / `asr.rs`（Qwen3-ASR / OpenAI 语音草稿粘贴）、`mapping.rs` 与 `crates/behavior` 编排引擎。
- **Step 5（清理与跨平台打包）**：归档或移除不再需要的 `apps/bridge` 与 `stadiacast` 强依赖，完成 macOS 签名打包与 Windows 编译验证。

### 更新检查调度

Companion 应用与适配器固件各自只允许一项更新检查在途。自动检查遇到正在运行的手动检查时跳过本轮。手动检查线程启动失败时恢复可重试状态。

## 基础遥控默认预设与浮窗定位

基础遥控随首次运行配置启用，并在 Remote 手柄中立后接管输入。基础映射配置升级到 v3，保留用户启停、滚动设置与自定义绑定。语音浮窗打开时按前台窗口选择屏幕。

## 基础遥控预设 v4

A 换行，R1 + A 发送 Enter，Y 模拟 Mac 键盘上的 Delete，R1 + Y 模拟 Fn + Delete。R1 + 十字键切换页签，R1 + 右摇杆按主轴触发桌面快捷键，触发后回中才可再次触发。详见 [按键映射](../button-mapping.md)。

## 基础遥控独立开关

进入遥控模式后基础遥控生效。每个 R1 组合键可独立启停，右摇杆行提供垂直反转开关，Options 默认发送 Command + 逗号。

macOS 的 Companion ChatBot 输入区通过 NSH 焦点事件登记为应用内语音粘贴目标。按 A 确认时仍需原输入区持有焦点，强制日记意图继续走 Obsidian。

基础遥控新增 R1 + B（Command + Q），显示在 B 键下方并可独立开关。

## Companion 模式偏好

由 Companion 持久化最近一次手动选择的模式，USB 工作线程发现适配器后恢复遥控偏好。适配器默认模式和 NVS 协议沿用既有实现。模式切换通过概览页提供。

插件聊天区移除「快速开始」和灵感按钮，从输入框开始对话。基础遥控配置 v7 将 Y 对应到 Mac 键盘 Delete，将 R1 + Y 对应到 Fn + Delete。

在线更新安装线程发布待重启状态。根组件消费状态并安排从安装后的路径启动新版本，然后请求正常退出。重启失败时可从更新浮层单独重试。

基础遥控按运行平台选择预设。Windows 提供系统设置、文件资源管理器、截图、窗口切换和虚拟桌面操作。关闭窗口、窗口贴靠和复制粘贴作为独立开关，默认关闭。macOS 沿用原有映射。

Companion 支持从 Parallels 的共享仓库运行 `scripts/package-windows.cmd`，在 Windows 磁盘原生构建并验证 EXE 嵌入图标。临时构建目录包含 `attest-server` 的 Cargo 清单和源码，供工作区解析。Windows 生成的 ZIP 和 NSIS 安装包写回共享目录，供本地双平台发版使用。

Companion 的 NSH CLI 和 Rust 组件统一使用 0.9.0。macOS 发布脚本对 NSH 的 `runner` 构建配置关闭符号剥离。Windows 发布兜底流程从目标 Tag 的 Cargo.toml 选择匹配的 CLI。

Windows 本地打包先保存已验证的 EXE 与更新 ZIP，再生成 NSIS 安装包。NSIS 从产物目录读取相对路径，以支持 Windows 和 macOS 上的编译器。

ARM Windows 可以通过 x64 版 NSH 和 Rust 工具链生成 x64 安装包。打包脚本核对工具链、应用 EXE、DirectX 编译器和更新 ZIP 命名的架构。

当 x64 和 ARM64 NSH 并存时，Windows 打包选用 `PATH` 中与 Rust 目标架构匹配的 CLI。也可复用共享仓库内按版本和架构存放的 NSH，或指定 `STADIA_WINDOWS_NSH_BIN`。应用和安装器使用带透明圆角的 Windows 专用图标。

macOS 的 `scripts/release.sh app` 通过 `prlctl` 调用 Parallels 内的 Windows 原生构建，以同一次发布的 macOS 和 Windows 归档生成签名更新清单。Windows 内仍可单独运行 `scripts/package-windows.cmd`。

`scripts/release.sh --dry-run` 用于本地测试。配置了签名证书时仍生成签名的 macOS 应用和 DMG，Apple 公证只在正式发布时按配置执行。

手柄官方固件、NXP 刷写组件和适配器固件在 Companion 内共用 GitHub 下载回退。原站失败后依次尝试 `gh-proxy.com` 和 `ghfast.top`。适配器升级沿用清单的分片大小与 SHA-256 校验，发布 API 提供清单摘要时也校验清单本身。

`ghfast.top` 已验证可提供 Raw 固件和 Release 附件，但对 GitHub 的版本列表 API 返回 403。首次查询适配器版本需要 GitHub 或 `gh-proxy.com` 的版本列表响应。
