# Shared Crates Guidelines (`crates/AGENTS.md`)

> 存放跨应用共享的纯 Rust 核心库，必须保持 **100% 平台无关**，禁止引入 `objc2-*`、Win32 API 或特定桌面运行时依赖。

## 1. Crate 清单

- **`crates/adapter` (`wave-adapter`)**：
  - `src/lib.rs`、`src/audio.rs`：跨平台 ESP32-S3 USB 适配器驱动（`hidapi` + `nusb` 发现、DS4 Feature `0xF0` / Windows WinUSB 唤切、100Hz Remote 17 键与遥测上报、震动与麦控下行）及基于 `cpal` 的本地 `StadiaWave Mic` 16kHz WAV 录音采集。
- **`crates/protocol` (`wave-protocol`)**：
  - `src/lib.rs`、`src/pairing.rs`：Bridge ↔ Companion 之间的 WSS 消息协议、状态同步结构与 SPAKE2 配对数据结构。
  - 修改协议字段时必须保持版本兼容或同步更新 `apps/bridge`、`apps/companion` 与 [docs/architecture.md](../docs/architecture.md)。
- **`crates/behavior` (`wave-behavior`)**：
  - `src/lib.rs`、`src/broker.rs`、`src/script.rs`、`src/tests.rs`：按键组合/长短按/摇杆阈值/脚本化行为编排状态机与单元测试。
  - 所有核心编排规则必须补充单元测试并在修改后运行 `cargo test -p wave-behavior`，同时同步更新 [docs/behavior-runtime.md](../docs/behavior-runtime.md)。
