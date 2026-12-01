# StadiaWave Repository Guidelines (`AGENTS.md`)

> 本文件为 StadiaWave 仓库根级开发规范。所有子目录的 `AGENTS.md` 均继承本文件约定，并在各自范围内补充具体约束。

## 1. 项目总览与两阶段架构

- **Stage 1（已完成 v1.0 稳定版）**：[esp32s3/stage-1_firmware](esp32s3/stage-1_firmware/)
  - 基于 `ESP32-S3-N16R8`（ESP-IDF v6.1.1）的物理无线接收器（Mode 1）。
  - 无需修改 Stadia 手柄原厂固件，通过 USB-OTG 复合设备免驱向 macOS（DS4 HID + 双 UAC 2.0）与 Windows 10/11（MS OS 1.0 `XUSB10` XInput + 双 UAC 2.0）提供：**按键/摇杆/线性扳机、双马达震动、48kHz 真立体声耳机、Assistant 键 PTT 麦克风**。
- **Stage 2（桌面客户端与 Remote 遥控模式）**：[apps/companion](apps/companion/)、`crates/`（详见 [docs/stage-2/plan.md](docs/stage-2/plan.md)）
  - 基于 Rust Workspace（Rust `1.97`，`edition = "2024"`）构建 `StadiaWave Companion` 桌面客户端（NSH `0.7.2` 框架），通过物理 USB 直连 ESP32-S3 适配器，支持在界面一键将适配器从默认 Gamepad 切入 **Remote 遥控模式（Vendor HID `0xFF00` + 双 UAC 2.0，不持久化 NVS）**，承接全量 17 键事件编排、脚本化行为、ASR 语音转写与 Vibe Coding 工作流。
  - 原 `apps/bridge` 与 `stadiacast` 为早期无硬件阶段的软件转发原型，Stage 2 演进中不再依赖此类转发实体。

## 2. 文档同步铁律（必做）

每次修改代码、协议、构建脚本或功能行为后，**必须同步更新对应文档**，禁止代码与文档长期脱节：

- **ESP32-S3 Stage 1 固件**：更新 [docs/stage-1/progress.md](docs/stage-1/progress.md) 与 [esp32s3/stage-1_firmware/README.md](esp32s3/stage-1_firmware/README.md)。
- **Stage 2 遥控模式与 Companion 改造**：更新 [docs/stage-2/plan.md](docs/stage-2/plan.md) 与 [docs/stage-2/progress.md](docs/stage-2/progress.md)。
- **产品与交互设计**：更新 [docs/product.md](docs/product.md)、[docs/button-mapping.md](docs/button-mapping.md)。
- **系统架构与通信协议**：更新 [docs/architecture.md](docs/architecture.md)、[docs/behavior-runtime.md](docs/behavior-runtime.md)。
- **ASR / macOS 权限 / 配对**：分别更新 [docs/asr-providers.md](docs/asr-providers.md)、[docs/macos-permissions.md](docs/macos-permissions.md)、[docs/bridge-pairing.md](docs/bridge-pairing.md)。

## 3. 全局验证命令

- Rust Workspace：
  ```sh
  cargo fmt --all --check
  cargo check --workspace --all-targets
  cargo clippy --workspace --all-targets -- -D warnings
  ```
- ESP32-S3 固件：见 [esp32s3/stage-1_firmware/AGENTS.md](esp32s3/stage-1_firmware/AGENTS.md)。
