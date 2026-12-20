# Shared Crates Guidelines (`crates/AGENTS.md`)

> 存放跨应用共享的纯 Rust 核心库，必须保持 **100% 平台无关**，禁止引入 `objc2-*`、Win32 API 或特定桌面运行时依赖。

## 1. Crate 清单

- **`crates/adapter` (`wave-adapter`)**：
  - `src/lib.rs`、`src/audio.rs`、`src/macos_hid.rs`：跨平台 ESP32-S3 USB 适配器驱动（`hidapi` + `nusb` 发现、macOS 非独占 IOKit DS4 Feature `0xF0`、Windows WinUSB 唤切/遥测/配网、100Hz Remote 17 键上报）及基于 `cpal` 的本地 `StadiaWave Mic` 16kHz WAV 录音与系统默认输出查询。
- **`crates/flasher` (`wave-flasher`，规划中 / Stage 2.5)**：
  - 独立跨平台 Stadia Controller USB 直连官方固件刷写引擎（`18D1:9400` 探测与安全闸门、NXP SDP `1FC9:0135`、mboot `15A2:0073`、社区镜像拉取/本地 `.bin` 导入与 SHA-256 校验，绝不打包专有 `.bin`），详见 [docs/stage-2/flasher-plan.md](../docs/stage-2/flasher-plan.md)。
- **`crates/protocol` (`wave-protocol`)**：
  - `src/lib.rs`、`src/pairing.rs`：共享状态与消息结构定义。
  - 修改协议字段时必须保持版本兼容或同步更新 `apps/companion` 与 [docs/architecture.md](../docs/architecture.md)。
- **`crates/behavior` (`wave-behavior`)**：
  - `src/lib.rs`、`src/broker.rs`、`src/script.rs`、`src/tests.rs`：按键组合/长短按/摇杆阈值/脚本化行为编排状态机与单元测试。
  - 所有核心编排规则必须补充单元测试并在修改后运行 `cargo test -p wave-behavior`，同时同步更新 [docs/behavior-runtime.md](../docs/behavior-runtime.md)。
- **`crates/entitlement` (`wave-entitlement`)**：
  - `src/kdf.rs`、`src/keys.rs`、`src/token.rs`、`src/api.rs`、`src/swr.rs`：纯 Rust 两级硬件防伪 KDF（`K_master -> K_batch -> K_device`）、四把密钥隔离校验、Ed25519 90 天 `Entitlement Token` 编解码以及客户端 Stale-While-Revalidate (SWR) 离线缓存/静默刷新引擎。
