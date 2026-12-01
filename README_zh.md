<div align="center">

# StadiaWave

**用一块 ESP32-S3 开发板唤醒你的 Google Stadia 手柄——零改机、双平台免驱的无线全功能手柄（按键 / 双震动 / 48kHz 真立体声耳机 / PTT 麦克风），更可一键变身跨平台桌面遥控器与语音 Vibe Coding 终端。**

[English](README.md) | [简体中文](README_zh.md)

[![License](https://img.shields.io/badge/License-Apache--2.0-blue.svg)](LICENSE)
[![Firmware](https://img.shields.io/badge/ESP32--S3-ESP--IDF%20v6.1.1-E7352C.svg)](esp32s3/stage-1_firmware/README.md)
[![Desktop](https://img.shields.io/badge/Companion-Rust%201.97%20%7C%20NSH%200.6-orange.svg)](docs/stage-2/plan.md)
[![Platforms](https://img.shields.io/badge/Platform-macOS%20%7C%20Windows%2010%2F11%20%7C%20Linux-lightgrey.svg)](#三态全景架构)

</div>

<!-- ![StadiaWave 封面概念图](docs/assets/hero-banner.png) -->
> 📷 **配图占位 — `docs/assets/hero-banner.png`** *（封面概念图 / 实拍合成图，建议 16:9，约 1600×900）*  
> **画面建议**：干净的桌面场景或精致概念图，呈现插着 3.5mm 有线耳机的 Google Stadia 手柄 + 插在电脑上的小巧 ESP32-S3 接收器，并用简洁视觉标签点出三大卖点：**「免驱无线手柄」**、**「48kHz 立体声 + PTT 麦」**、**「语音 Vibe Coding」**。

---

StadiaWave 是一个**硬件 + 桌面端一体化的两阶段开源项目**，**ESP32-S3 无线接收器固件**（`esp32s3/stage-1_firmware`）与 **macOS / Windows / Linux 三端桌面应用 `StadiaWave Companion`**（Rust Workspace）全部托管在本仓库中：

- **Stage 1（v1.0 稳定版）**：用一块常见的 `ESP32-S3-N16R8` 开发板打造**即插即用的物理无线接收器**——不改手柄原厂固件、不折腾路由器 DNS、电脑端零虚拟驱动，完整复活手柄四大核心硬件能力。
- **Stage 2 & 2.5（已完成）**：推出纯 Rust 打造的跨平台桌面端 **StadiaWave Companion**，通过物理 USB 直连接收器，一键切换至 **Remote 遥控模式** 解锁全量 17 键编排与 **语音 Vibe Coding 工作流**，并内置 **Stadia 官方固件互刷向导**（Wi-Fi ↔ 蓝牙自由切换）。

---

## 为什么是 StadiaWave？

Google 官方当年放出的蓝牙固件虽然救活了手柄的基本按键，却在无线模式下永久阉割了 **3.5mm 耳机孔** 与 **机身内置麦克风**；而早期纯软件 Wi-Fi 转发方案又必须折腾路由器 DHCP/DNS 与电脑端虚拟驱动，上手门槛极高。

StadiaWave 将整套离线云端信令与音视频链路下沉到一颗 ESP32-S3 USB 接收器里，让手柄真正做到**开箱即用、功能不缩水**：

| 能力对比 | Google 官方蓝牙模式 | 早期软件 Wi-Fi 转发方案 | **StadiaWave（ESP32-S3 + Companion）** |
| :--- | :---: | :---: | :---: |
| 手柄固件要求（零改机） | 需刷官方蓝牙版 | 原厂 Wi-Fi 版 | **原厂 Wi-Fi 版** *（内置 Wi-Fi ↔ 蓝牙互刷向导）* |
| 路由器 DNS / DHCP 折腾 | 不需要 | 必须配置 | **不需要（板载独立 SoftAP + 一键 BLE 配网）** |
| 第三方虚拟驱动（`ViGEmBus` / `BlackHole`） | 不需要 | 必须安装 | **不需要（原生 USB DS4 / XInput + 双 UAC 2.0）** |
| 按键、摇杆、线性扳机与双马达震动 | 支持 | 支持 | **支持（macOS 原生 DS4 & Windows 原生 XInput）** |
| 无线 3.5mm 真立体声耳机 | ❌ 不支持 | 配置繁琐 | **✅ 48kHz 2ch 真立体声 UAC 2.0** |
| 无线内置 PTT 麦克风 | ❌ 不支持 | 配置繁琐 | **✅ `Assistant` 键标准 PTT UAC 2.0 麦克风** |
| 桌面遥控与语音 Vibe Coding | ❌ | 有限支持 | **✅ 专属 Remote 遥控模式（不误触后台游戏）** |

> 好奇为什么不直接给 Stadia 手柄刷第三方自定义固件？详见深度分析：[为什么无法通过刷自定义固件实现语音 Vibe Coding](docs/why-not-custom-controller-firmware.md)。

---

## 三态全景架构

根据供电环境与 Companion 桌面端指令，ESP32-S3 接收器会在以下 3 种互斥形态之间无缝切换：

```mermaid
flowchart LR
    Controller["Google Stadia 手柄<br/>(原厂 Wi-Fi 固件 282115)"]
    ESP32["ESP32-S3-N16R8 无线适配器<br/>SoftAP + DNS/HTTPS + WebRTC/SRTP + 双核 Opus"]

    Controller <-->|"Wi-Fi 直连 (SoftAP)<br/>按键 · 震动 · 48kHz 全双工音频"| ESP32

    ESP32 -->|"Mode 1: Gamepad（默认免驱）"| M1["macOS/Linux: DS4 HID (054C:09CC)<br/>Windows: 自动 XInput (1209:57A1)<br/>+ 双独立 UAC 2.0 音频"]
    ESP32 -->|"Mode 2: Remote（Companion 一键切换）"| M2["Vendor HID 0xFF00 (1209:57A2)<br/>+ 双独立 UAC 2.0 音频<br/>(按键编排 · Rhai 脚本 · 语音 ASR)"]
    ESP32 -.->|"Mode 3: 独立供电（规划中）"| M3["Smart Home Hub 智能家居中控<br/>(接纯充电头 · 独立 Wi-Fi STA)"]
```

<!-- ![三态全景概念示意图](docs/assets/three-modes-diagram.png) -->
> 📷 **配图占位 — `docs/assets/three-modes-diagram.png`** *（概念示意图，建议 16:9，约 1600×900）*  
> **画面建议**：用三栏信息图直观展示三种形态的切换与使用场景：① **Gamepad 模式**（插电脑/主机玩游戏、戴 3.5mm 耳机）；② **Remote 模式**（在 Companion 中切换，离座语音写代码 + 遥控桌面）；③ **Smart Home Hub（远期）**（插在充电头上作为桌面智能家居语音遥控器）。

| 模式 | 触发方式 | USB 外设形态 | 是否写 NVS 持久化 | 核心用途 |
| :--- | :--- | :--- | :---: | :--- |
| **Mode 1 · Gamepad** *（默认）* | 插入任意 Mac / PC | macOS / Linux：`DS4 HID (054C:09CC)` + 双 UAC 2.0<br>Windows 10/11：`XInput (1209:57A1)` + 双 UAC 2.0 | 仅手动 DS4↔XInput 组合键写 NVS | 不开 Companion 即插即用玩游戏、听耳机、用麦克风 |
| **Mode 2 · Remote** | 在 `Wave Companion` 一键切换 | `StadiaWave Remote (1209:57A2)`：Vendor HID (`0xFF00`) + 双 UAC 2.0 | **不持久化（仅驻留 RAM）** | 专供 Companion 通讯与语音 Vibe Coding；系统不当手柄，零误触后台游戏 |
| **Mode 3 · Smart Home Hub** *（规划中）* | 接入纯充电头或显式切换 | 独立 Wi-Fi STA（无 USB 主机） | 持久化 | 离线/云端智能家居语音中控 |

> **安全的退出回退机制**：Remote 模式不会写入 NVS。正常退出 `Wave Companion` 时，适配器会在约 250ms 内自动软重枚举回默认 Gamepad 模式；即便意外闪退或断电，重新插拔 USB 或再次打开 Companion 即可恢复一致状态。

---

## Stage 1：ESP32-S3 无线接收器（`v1.0 稳定版`）

仅需一块 `ESP32-S3-N16R8` 开发板，即可将原厂 Wi-Fi 固件的 Stadia 手柄变成全功能免驱无线外设：

- **零改机离线云端模拟 & 一键 BLE 配网**：
  - 内置一机一密 SoftAP（MAC 唯一 SSID `StadiaWave-XXXX` + 硬件 RNG 随机 8 位易读密码持久化 NVS）、通配符 DNS (`:53`)、SNTP (`:123`)、GTS 三级证书链 HTTPS 信令与 Clearcut SNI 秒拒。
  - 手柄长按 **`Y + Stadia`** 进入橙灯配网后，短按开发板 **`BOOT` (`GPIO0`)** 键即可自动完成 BLE 扫描、Window `1a` 读取与 RSA PKCS#1 v1.5 加密写网。
- **双平台免驱 USB 复合设备（`StadiaWave Adapter`）**：
  - **macOS / Linux / 浏览器**：默认枚举为 Sony DualShock 4 v2 HID (`054C:09CC`) + 双独立 UAC 2.0 音频设备（`StadiaWave Headphone` & `StadiaWave Mic`）。
  - **Windows 10/11**：自动检测系统 `0xEE` MS OS String Descriptor 并软重枚举为复合 Xbox 360 XInput（`1209:57A1` + `MSFT100` / `XUSB10`），由系统原生 `xusb22.sys`（手柄 + 双震动）与 `usbaudio2.sys`（立体声耳机 + 麦克风）免驱接管。
  - **手动防误触切换**：同时长按 **`L1 + R1 + Options (...) + Menu (=)` 3 秒**，手柄短震提示后即可在 DS4 ↔ XInput 间手动切换并持久化至 NVS。
- **双核零爆音全双工音频**：
  - **耳机下行（`StadiaWave Headphone`）**：48kHz 2ch 真立体声，ISR 直写无锁 SPSC 环形缓冲 + 阻尼异步反馈锁相 + Core 1 Opus 编码（`64kbps`）+ WMM `AC_VO` 语音队列，支持系统音量滑块（`-50dB..0dB`）与静音。
  - **麦克风上行（`StadiaWave Mic`）**：Core 0 独立 Opus 解码 + 默认 `+12dB` 拾音增益（支持 `-12dB..+24dB` 系统滑块调节）；**标准 PTT 模式**——开机默认静音、白灯常亮，按住 **`Assistant`** 键开麦并自动静音前 3 帧消除硬件咔嗒声，松开即停。
  - **真机压测指标**：240MHz 下全双工立体声编码 + 麦克风解码仅占 Core 1 **39.0%**（`7.79ms / 20ms`），实测稳定 **50fps 零丢帧**。

<!-- ![ESP32-S3 硬件接线实物照片](docs/assets/hardware-setup.jpg) -->
> 📷 **配图占位 — `docs/assets/hardware-setup.jpg`** *（实物照片，建议 4:3 或 16:9，约 1400×900）*  
> **画面建议**：`ESP32-S3-N16R8` 双 USB 口开发板与 Stadia 手柄同框近景实拍，并用醒目标注箭头标出三个关键位置：① **USB-OTG 口**（接电脑跑手柄与音频）、② **UART 口**（仅用于烧录和看日志）、③ **`BOOT` (`GPIO0`) 键**（一键 BLE 配网触发键）。

---

## Stage 2 & 2.5：StadiaWave Companion 桌面端

`StadiaWave Companion` 是基于 **Rust（`1.97`，edition `2024`）+ NSH `0.7.2`** 构建的轻量化跨平台原生桌面客户端。它通过物理 USB 直连 ESP32-S3 适配器（彻底告别早期 `wave-bridge` 与 `stadiacast` 转发链路），解锁三大核心工作流：

<!-- ![StadiaWave Companion 概览页截图](docs/assets/companion-overview.png) -->
> 📷 **配图占位 — `docs/assets/companion-overview.png`** *（软件截图，原生窗口比例约 1020×520）*  
> **画面建议**：截取 `Wave Companion` 概览主界面，清晰展示「左电脑 — 中间适配器 — 右手柄」的连接拓扑、实时电量与 3.5mm 耳机插拔遥测，以及中央醒目的 **「手柄模式 ↔ 遥控模式」** 一键切换卡片。

### 1. 语音 Vibe Coding（离座 Man-in-the-Loop 确认流）
让你靠在椅背上用自然语言写代码、提需求，同时杜绝语音误识别盲打进终端的风险：
1. 在目标 IDE 或终端放好光标，按住手柄 **`Assistant`** 键说话，松手结束。
2. Companion 直接采集 `StadiaWave Mic` 16kHz 音频（或在 macOS 上联动开源 **VoxtMini** 完成识别与大模型纠错），弹出确认浮窗展示草稿。
3. 按手柄 **`A`** 键自动粘贴到前台程序，按 **`B`** 键丢弃草稿（录音中途按 `B` 可直接取消）。

- **macOS 本地优先联动**：默认深度集成开源语音工具 **VoxtMini**，直接复用其本地模型管理、个人词典与文本纠错（通过 `voxtmini-ctl --deliver clipboard` 无缝回传草稿，杜绝双浮窗冲突）。
- **全平台内置 7 大远程 ASR 服务**（密钥全部加密保存在系统 Keychain）：
  - **流式 WebSocket**：豆包（SAUC 二进制流）、阿里云百炼（DashScope Inference / Realtime）、Google Gemini Live
  - **音频上传模式**：OpenAI、阶跃星辰、智谱 GLM-ASR、小米 MiMo（同时兼容任意 OpenAI 格式网关）

<!-- ![语音 Vibe Coding 浮窗实景截图](docs/assets/voice-vibe-coding.png) -->
> 📷 **配图占位 — `docs/assets/voice-vibe-coding.png`** *（真实使用场景截图，建议 16:9，约 1600×900）*  
> **画面建议**：背景为正在使用的代码编辑器（如 Cursor / VS Code / 终端），前景悬浮显示 StadiaWave 语音草稿确认浮窗，展示一段刚转写出来的中文/英文编程指令以及 **`A 粘贴 · B 丢弃`** 按键提示。

### 2. 桌面按键映射与 Rhai 行为运行时
进入 Remote 模式后，Stadia 手柄的全部 17 颗按键与双摇杆均可编排为桌面生产力操控器：
- **开箱即用的基础映射**：左摇杆移动指针、右摇杆平滑滚动、`L2`/`R2` 指针与滚轮加减速、`X`/`Y` 鼠标左右键与拖拽、`L1` 应用切换器、十字键切换桌面空间，并支持可视化点击热点录制任意快捷键。
- **沙盒化 Rhai 行为引擎**：支持热加载 JSON + Rhai 脚本规则，内置作用域按键租约管理（断连、异常或语音接管时自动释放所有按住的修饰键，绝不卡键）。

<!-- ![按键映射与 ASR 设置页截图](docs/assets/companion-mapping-asr.png) -->
> 📷 **配图占位 — `docs/assets/companion-mapping-asr.png`** *（软件截图拼图，建议 16:9）*  
> **画面建议**：左右双图拼合——左侧展示「按键映射」页（手柄热点图 + 快捷键录制 / 行为列表）；右侧展示「设置」页（顶部 macOS VoxtMini 推荐卡 + 双列 7 张远程 ASR 服务卡片与 `流式` / `上传` 标签）。

### 3. 内置 Stadia 官方固件互刷向导（`Stage 2.5`）
如果你的 Stadia 手柄之前已经刷成了官方蓝牙模式，想刷回 Wi-Fi 模式来用 StadiaWave——或者以后随时想切回蓝牙模式：
- `Wave Companion` 内置跨平台 **5 步可视化刷机向导**（`crates/flasher`），只需用 USB 数据线将手柄直连电脑，即可在 **Wi-Fi 稳定版（Gotham `282115`）↔ 蓝牙版（Bruce `337784`）** 之间自由互刷，无需依赖 Chrome WebUSB。
- **合规且安全防变砖**：不打包任何 Google 专有固件二进制；支持按需拉取社区可信镜像或导入本地 `.bin`，强制执行 **SHA-256 哈希校验**、**硬件序列号/DVT 工程机拦截** 与 **低电量（<10%）硬保护**。

<!-- ![内置官方固件互刷向导截图](docs/assets/companion-flasher.png) -->
> 📷 **配图占位 — `docs/assets/companion-flasher.png`** *（软件截图，原生窗口比例约 1020×520）*  
> **画面建议**：截取 `Wave Companion` 内的 5 步 Stadia 固件刷写向导界面（检测手柄 → 解锁 NXP SDP → 擦写进度 → 完成衔接），清晰体现 Wi-Fi `282115` ↔ 蓝牙 `337784` 选择与安全护栏提示。

---

## 快速上手

> 本仓库同时包含 **ESP32-S3 接收器固件**（`esp32s3/stage-1_firmware`）与 **macOS / Windows / Linux 三端桌面应用**（`apps/companion` 与 `crates/*`）。

### 路线 A：仅使用硬件无线接收器（Stage 1，即插即用）

1. **硬件准备**：
   - 处于 **原厂 Wi-Fi 固件（`282115`）** 的 Google Stadia 手柄*（若当前为蓝牙版，可先用路线 B 内置刷机向导一键刷回）*。
   - 一块 **`ESP32-S3-N16R8`** 双 USB 口开发板（16MB Flash / 8MB Octal PSRAM）。
2. **烧录固件**：
   - **方式一：网页一键刷机（推荐，免装工具链）**：使用 **Chrome / Edge** 打开 [**StadiaWave 网页刷机工具**](https://tentacle-pro.github.io/stadia_wave/)，按住 **`BOOT`（`GPIO0`）** 键不放插入电脑 USB 口，点击 **连接并刷写固件** 即可（保留 NVS 配网配置）。
   - **方式二：源码编译烧录**（需 ESP-IDF v6.1.1）：
     ```bash
     cd esp32s3/stage-1_firmware
     source ../prepare_runtime.sh
     idf.py build
     idf.py -p /dev/cu.usbmodemXXXX flash monitor
     ```
3. **接线与一键配网**：
   - 将开发板的 **USB-OTG 口** 接入 Mac 或 Windows 电脑（UART 口仅用于烧录和查看串口日志）。
   - 手柄长按 **`Y + Stadia`** 进入橙灯闪烁配网状态。
   - 短按开发板上的 **`BOOT`（`GPIO0`）** 键，几秒后手柄自动完成 BLE 配网并连入接收器 SoftAP，白灯常亮即可直接开玩、听立体声耳机和按住 `Assistant` 开麦。

### 路线 B：启用 Companion 桌面端、语音 Vibe Coding 与刷机向导（Stage 2 + 2.5）

需要 **Rust 1.97**（仓库根目录已通过 `rust-toolchain.toml` 自动锁定版本）。

- **macOS 开发运行（签名 `.app` 包，避免反复授予辅助功能权限）**：
  ```bash
  export APPLE_SIGNING_IDENTITY="Apple Development: Your Name (TEAMID)"
  ./scripts/run-companion.sh
  ```
- **macOS 打包发布版 `.app`**：
  ```bash
  APPLE_SIGNING_IDENTITY="Apple Development: Your Name (TEAMID)" ./scripts/package-macos.sh
  ```
- **源码直接运行（macOS / Windows / Linux）**：
  ```bash
  cargo run -p wave-companion --release
  ```
  > 提示：在 macOS 上直接用 `cargo run` 启动时，辅助功能权限归属启动它的终端而非 `Wave Companion.app`，详见 [macOS 权限归属说明](docs/macos-permissions.md)。

---

## 路线图与当前进度

| 阶段 | 核心范围 | 状态 |
| :--- | :--- | :---: |
| **Stage 1 (`v1.0`)** | ESP32-S3-N16R8 双平台免驱无线接收器（DS4 / 自动 XInput、48kHz 立体声耳机、PTT 麦、双震动、一键 BLE 配网） | ✅ 已完成 |
| **Stage 2** | Remote 遥控模式（`Vendor HID 0xFF00`）、`Wave Companion` USB 直连、VoxtMini + 7 大远程 ASR、按键映射与 Rhai 行为运行时 | ✅ 已完成 |
| **Stage 2.5** | 跨平台内置 Stadia 官方固件互刷向导（Wi-Fi `282115` ↔ 蓝牙 `337784`）与防变砖护栏 | ✅ 已完成 |
| **Stage 2.6** | **AI 辅助按键编排插件系统**——用自然语言对话生成、热挂载 Rhai 按键插件并自动做全局冲突检测（[技术方案](docs/stage-2/stage-2.6-plan.md)） | 🚧 开发中 |
| **Mode 3** | **Smart Home Hub**——接入纯充电头独立 Wi-Fi STA 运行，成为离线/云端智能家居语音中控 | 🔮 规划中 |

---

## 深度技术文档

- **Stage 1 硬件固件**：[Stage 1 固件说明](esp32s3/stage-1_firmware/README.md) · [Stage 1 技术评估](docs/stage-1/plan.md) · [Stage 1 进度看板](docs/stage-1/progress.md)
- **Stage 2 & 2.5 桌面端**：[Stage 2 技术方案](docs/stage-2/plan.md) · [Stage 2 进度看板](docs/stage-2/progress.md) · [Stage 2.5 刷机引擎方案](docs/stage-2/flasher-plan.md) · [Stage 2.6 AI 编排方案](docs/stage-2/stage-2.6-plan.md)
- **专题设计文档**：[为什么不刷手柄自定义固件](docs/why-not-custom-controller-firmware.md) · [ESP32 模式与协议](docs/esp32-modes-and-protocol.md) · [按键映射设计](docs/button-mapping.md) · [行为运行时设计](docs/behavior-runtime.md) · [ASR 服务接入](docs/asr-providers.md) · [macOS 权限说明](docs/macos-permissions.md)

---

## 常见问题（FAQ）

<details>
<summary><strong>1. 我的 Stadia 手柄之前刷成官方蓝牙模式了，还能用 StadiaWave 吗？</strong></summary>

完全可以！打开 **StadiaWave Companion**，用 USB 数据线将手柄直连电脑，使用内置的 **官方固件刷写向导（Stage 2.5）** 即可安全刷回官方 Wi-Fi 固件（`282115`），之后随时也能再刷回蓝牙版（`337784`）。
</details>

<details>
<summary><strong>2. 电脑端需要安装 ViGEmBus、OpenJoystickDriver、BlackHole 或 VB-CABLE 吗？</strong></summary>

全部不需要。ESP32-S3 固件直接模拟标准免驱 USB 复合设备：macOS / Linux 原生走 DualShock 4 HID + UAC 2.0；Windows 10/11 自动走系统自带的 `xusb22.sys`（Xbox 360 XInput）+ `usbaudio2.sys`。
</details>

<details>
<summary><strong>3. 在 Remote 模式下如果 Companion 意外闪退或断电，接收器会卡死吗？</strong></summary>

不会。Remote 模式仅驻留在 ESP32-S3 的 RAM 中，绝不写入 NVS。重新插拔 USB 适配器，或者重新打开 Companion，即可立刻恢复正常的 Gamepad 模式。
</details>

<details>
<summary><strong>4. 为什么不直接给 Stadia 手柄刷第三方自定义固件？</strong></summary>

原厂 Wi-Fi 固件的 BLE 配网不支持注入代理或自定义 DNS，底层协议重度依赖 UDP WebRTC/SRTP，且手柄本身 bootloader 上锁，面向普通用户改造门槛极高。把无线协议栈下沉到一块 ESP32-S3 外部接收器上，既能让手柄保持 100% 原厂状态，又能做到真正零配置即插即用。详见 [为什么无法通过刷自定义固件实现语音 Vibe Coding](docs/why-not-custom-controller-firmware.md)。
</details>

---

## 致谢与开源协议

StadiaWave 离不开以下优秀开源项目与社区贡献的启发与支持：
- [Stadiacast](https://github.com/StadiaMemories) 及社区对 Google Stadia Wi-Fi 协议栈的深入逆向与沉淀
- [luigimannoni/stadia-controller-flasher](https://github.com/luigimannoni/stadia-controller-flasher) 与 [StadiaMemories/firmware](https://github.com/StadiaMemories/firmware) 提供的 NXP SDP/mboot 刷写协议与社区归档
- [ESP-IDF](https://github.com/espressif/esp-idf)、[TinyUSB](https://github.com/hathach/tinyusb)、[Opus](https://opus-codec.org/)、[NSH](https://github.com/nsh-rs) 以及开源语音助手 **VoxtMini**

本项目采用 **Apache License 2.0** 协议开源，详见 [LICENSE](LICENSE)。  
*合规声明：本仓库**不包含、也不分发**任何 Google Stadia 专有闭源固件二进制或 NXP flashloader 文件。*
