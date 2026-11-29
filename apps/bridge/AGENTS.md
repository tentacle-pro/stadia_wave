# Wave Bridge Guidelines (`apps/bridge/AGENTS.md`)

> 后台桥接与服务进程（`wave-bridge`），负责管理手柄后端输入/音频源，并通过本机 Unix Socket 或远程 mDNS + WSS（SPAKE2 配对）向 `wave-companion` 推送事件与接收控制指令。

## 1. 模块清单（`src/`）

- `main.rs`：CLI 参数解析、Unix Socket / WSS 服务、SPAKE2 8 位码配对、单连接接管状态机、配置目录管理
- `stadiacast.rs`：早期托管 `stadiacast` 子进程（通过局域网 DNS/WebRTC 接入 Stadia 手柄）

## 2. Stage 2 演进约束

- 在 Stage 2 中，`wave-bridge`（或 `wave-companion` 直连模式）需兼容 **Stage 1 ESP32-S3 物理无线适配器**（即系统原生 HID 手柄 + UAC 2.0 `StadiaWave Mic` / `StadiaWave Headphone` 音频设备），逐步降低对外部 `stadiacast` 二进制与路由器 DNS 配置的强依赖。
- 任何配对协议、WSS 消息格式或连接状态机变更，必须同步更新 [crates/protocol](../../crates/protocol/) 与 [docs/bridge-pairing.md](../../docs/bridge-pairing.md)、[docs/architecture.md](../../docs/architecture.md)。
