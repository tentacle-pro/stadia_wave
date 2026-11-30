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
- [x] **Step 4**：衔接语音工作流（macOS 默认集成开源 **VoxtMini** 外部触发 + `--deliver clipboard` 回传草稿至 StadiaWave 浮窗 `A 粘贴 / B 丢弃`；跨平台保留 OpenAI 兼容上传）与按键编排引擎（`mapping.rs` / `crates/behavior`），解除对旧 `wave-bridge` / `stadiacast` 强依赖
- [ ] **Step 5**：macOS 真机联调 VoxtMini 语音闭环，以及后续多语音动作映射（转录 / 翻译 / 润色）与 Windows 平台联调

---

## 3. 决策与变更日志

- **2026-11-30**：
  - 确立「三模式语音架构」：外部托管采麦（macOS 首选 **VoxtMini**，借助 `voxtmini-ctl` 复用其模型管理、词典与大模型纠错）、上传音频文件（全平台 OpenAI 兼容服务）、实时流式传输（二期按需扩展）。
  - 解决离座 Man-in-the-Loop 交互与双浮窗防冲突：录音阶段由 VoxtMini 展示录音态（支持按 `B` 调 `cancel` 中途取消），传 `--deliver clipboard` 禁止 VoxtMini 自动盲打，松手后通过 `stop --wait --json` 取回纠错文本并弹出 StadiaWave `A 粘贴 · B 丢弃` 确认浮窗。
  - 完成 `Wave Companion` `1020 × 520` 精致化重构：全局精调 macOS 原生字号层级、新增去底透明产品图（`adapter.png` / `macbook.png`）、中央「StadiaWave 适配器」浮起卡片 + 分段切换胶囊、`nsh_base::tooltip` `ⓘ` 悬停提示、一屏零滚动概览页；并同步打通手柄模式 1Hz 遥测（ESP32 固件 Feature `0xF0` & WinUSB `0x57/0x02` + `crates/adapter`）。

- **2026-11-29**：
  - 确立三态产品架构：接充电头预留「智能家居语音中控」（持久化 NVS）；接电脑默认「Gamepad 免驱模式」；打开 Companion 后可一键切换为「Remote 遥控模式」（不持久化 NVS，方案 A：正常退出切回 Gamepad，异常闪退重新插拔或重启 Companion 恢复）。
  - 确立 Remote 模式采用 **Vendor HID（`0xFF00`, `1209:57A2`）+ 双 UAC 2.0**；macOS 走 DS4 Feature Report `0xF0` 唤切，Windows XInput 模式通过 Interface 5（0 端点 WinUSB）唤切。
  - 确认彻底淘汰远程/本地软件转发实体（`wave-bridge` / `stadiacast`），由 `Wave Companion` 直接对接硬件适配器。
