# Stage 2 开发进度追踪看板

> **锚定目标**：为 ESP32-S3 适配器新增 **Remote 遥控模式（Vendor HID `0xFF00` + 双 UAC 2.0）**，并在 `StadiaWave Companion`（NSH `0.6.0`）中实现 USB 直连与「Gamepad ↔ Remote」一键切换，彻底取代 `Wave Bridge + Stadiacast`，无缝衔接按键编排与 Vibe Coding 语音工作流。  
> 详细技术方案见同目录 [plan.md](./plan.md)。

---

## 1. 关键技术验证（PoC）进度

| 编号 | 范围 | 验证内容 | 状态 | 关键结论 / 阻塞点 |
| :--- | :--- | :--- | :---: | :--- |
| **Stage-2_PoC-1** | `stage-1_firmware` + `esp32s3/stage-2_PoC-1` (`hidapi` + `nusb`) | DS4/XInput → Remote (`1209:57A2`) 唤切、17 键全量上报（含 Assistant/Capture）、震动下行、麦控切换、切回 Gamepad、双 UAC 音频共存 | `已通过` | 真机一次测试通过：无感切入 `1209:57A2`、100Hz 17 键与遥测、震动/麦控下行、退出自动切回 Gamepad 全部正常 |

---

## 2. 正式实施里程碑

- [x] **Step 1**：完成 `Stage-2_PoC-1`（ESP32-S3 Remote 模式描述符 + 64B 协议 + 唤切通道 + Rust CLI 真机验证通过）
- [x] **Step 2**：实现跨平台 USB 驱动 crate `crates/adapter`（`hidapi` + `nusb` 发现与模式切换、100Hz 事件流、震动/麦控、本地 `cpal` `StadiaWave Mic` 16kHz WAV 录音采集）
- [x] **Step 3**：`Wave Companion`（NSH）接入硬件直连与概览页「手柄模式 ↔ 遥控模式」切换开关（退出自动切回 Gamepad，不写 NVS）；移除独立「诊断」页，手柄测试入口放至概览页（`hardwaretester.com/gamepad`），ASR 测试迁至「设置」页
- [x] **Step 4**：衔接现有 ASR 语音草稿流（`asr.rs` / `dictation.rs`）与按键编排引擎（`mapping.rs` / `crates/behavior`），解除 `wave-companion` 对旧 `wave-bridge` / `stadiacast` / `local_bridge` 的强依赖
- [ ] **Step 5**：macOS 与 Windows 真机联调验证（启动 `Wave Companion` 实测模式切换、按键编排与语音转写草稿流）

---

## 3. 决策与变更日志

- **2026-11-29**：
  - 确立三态产品架构：接充电头预留「智能家居语音中控」（持久化 NVS）；接电脑默认「Gamepad 免驱模式」；打开 Companion 后可一键切换为「Remote 遥控模式」（不持久化 NVS，方案 A：正常退出切回 Gamepad，异常闪退重新插拔或重启 Companion 恢复）。
  - 确立 Remote 模式采用 **Vendor HID（`0xFF00`, `1209:57A2`）+ 双 UAC 2.0**；macOS 走 DS4 Feature Report `0xF0` 唤切，Windows XInput 模式通过 Interface 5（0 端点 WinUSB）唤切。
  - 确认彻底淘汰远程/本地软件转发实体（`wave-bridge` / `stadiacast`），由 `Wave Companion` 直接对接硬件适配器。
