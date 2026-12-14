# Stage-1 Firmware Guidelines (`esp32s3/stage-1_firmware/AGENTS.md`)

> ESP32-S3-N16R8（ESP-IDF v6.1.1）无线适配器固件（Mode 1 稳定版），禁止随意破坏已验证的硬件实时性与双平台免驱兼容性。

## 1. 硬件与 RTOS 铁律（踩坑总结）

1. **禁止修改 `managed_components/`**：所有 TinyUSB / UAC / Opus 定制必须收敛在 `main/` 下，否则多机同步编译会失败。
2. **USB 端点预算红线**：ESP32-S3 DWC2 OTG 最多支持 5 个 IN 端点（含 EP0）。Mode 1 单手柄已占满 5 IN（EP0 + P1 Gamepad IN + UAC Mic IN + UAC Feedback IN + 常驻 Vendor `0xFF00` `0x84`；双人模式 `0x84` 让渡给 P2），**严禁再挂载 CDC-ACM**；串口日志走 `UART0 (CH343)`。
3. **USB 全栈同核绑定 Core 1**：`usb_phy`、`tusb_init()`、`TinyUSB`、`usb_hid_task`、`audio_spk_tx_task` 必须同在 **Core 1**，防止双核并发读写 `DWC2 DIEPEMPMSK` 导致 HID 死锁（`ready=0`）。
4. **PSRAM 栈与 NVS/Flash 安全**：
   - 任何会触发 Flash/NVS 写入的任务（如 `usb_hid_task` 处理手动模式切换保存 NVS）**栈必须位于内部 SRAM**，否则触发 `esp_task_stack_is_sane_cache_disabled()` 断言崩溃。
   - `opus_mic_rx` 解码栈（20KB）、`s_mic_ring`（16KB）、`opus_spk_tx` 编码栈（48KB，内部不足时兜底 PSRAM）与编解码工作缓冲放内部 SRAM；`s_spk_ring`（32KB）与 `https_conn`（8KB）放 PSRAM，`rtc_endpoint.c` 热路径收发缓冲采用静态分配，避免 Core 0/1 争抢 PSRAM 总线导致 PTT 时立体声卡顿与 `catchup`。
5. **UAC 2.0 音频架构**：直接通过 `usb_bridge.c` 的 TinyUSB 回调 + 无锁 SPSC 环形缓冲 + 阻尼异步反馈（`err/32`）驱动双独立 Audio Function（`StadiaWave Headphone` + `StadiaWave Mic`），禁止退回 `usb_device_uac` 单缓冲任务模式。

## 2. 编译与文档更新

```sh
cd esp32s3/stage-1_firmware
source ../prepare_runtime.sh
idf.py build
```

修改硬件行为、USB 描述符、配网策略或音频参数后，必须同步更新 [README.md](README.md) 与 [docs/stage-1/progress.md](../../docs/stage-1/progress.md)。
