# Wave Bridge Guidelines (`apps/bridge/AGENTS.md`) [Legacy]

> 早期无硬件接收器阶段的后台软件转发进程（`wave-bridge`，托管 `stadiacast` + Unix Socket / WSS + SPAKE2）。

## 当前定位

- 随着 Stage 1 ESP32-S3 物理无线适配器达成稳定版，Stage 2 已确立由 `Wave Companion` 通过 USB（Remote Vendor HID + UAC 2.0）**直接与硬件适配器通讯**，不再需要本地或远程软件转发实体（详见 [docs/stage-2/plan.md](../../docs/stage-2/plan.md)）。
- 本目录仅作为历史参考与过渡兼容保留，**不再新增核心功能**；后续在 Stage 2 Step 5 评估归档或移除。
