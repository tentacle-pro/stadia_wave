# StadiaWave Stage-1 Firmware (`ESP32-S3-N16R8`)

Google Stadia 手柄无线接收器固件（Mode 1 物理硬件版）：无需修改手柄原厂固件、无需电脑端安装任何第三方虚拟驱动，即插即用在 **macOS** 与 **Windows 10/11** 上完整承载 **按键/摇杆/线性扳机、双马达震动、48kHz 真立体声 3.5mm 耳机、Assistant 键 PTT 麦克风** 四大功能。

---

## 核心特性

- **零改机离线云端模拟**：
  - ESP32-S3 内置 SoftAP（MAC 唯一 SSID `StadiaWave-XXXX` + 硬件 RNG 随机 8 位密码持久化 NVS）、通配符 DNS `:53`、SNTP `:123`、GTS 三级证书链 HTTPS 信令与 `/gmsg` 长轮询、Clearcut `play.googleapis.com` SNI 秒拒。
  - 一键 BLE 配网：手柄长按 `Y + Stadia` 进入配网模式后，短按开发板 `BOOT`（`GPIO0`）自动完成 Window `1a` 读取、gzip 解压与 RSA PKCS#1 v1.5 凭证写入。
- **双平台免驱 USB 复合设备（`StadiaWave Adapter`）**：
  - **macOS / Linux / 浏览器**：默认枚举为 Sony DualShock 4 v2 HID（`054C:09CC`, `bcdDevice 0x0102`）+ 双独立 UAC 2.0 音频设备 + **单手柄常驻 Vendor HID `0xFF00`（Interface 5, `EP 0x04/0x84`，变化 100Hz + 空闲 20Hz）**。
  - **Windows 10/11**：自动检测 `0xEE` MS OS String Descriptor 并软重枚举为复合 XInput（`1209:57A1`, `bcdDevice 0x0117` + `MSFT100` / `XUSB10`），由 `usbccgp.sys` 自动挂载原生 `xusb22.sys`（Xbox 360 手柄 + 震动）、`usbaudio2.sys`（立体声耳机 + 麦克风）、`winusb.sys`（Interface 5 控制通道）与 **`hidusb.sys`（Interface 6 常驻 Vendor HID `0xFF00`）**；双人模式下 `EP 0x84` 自动让渡给 P2 手柄。
  - **手动防误触切换**：同时长按 **`L1 + R1 + Options(...) + Menu(=)` 3 秒**，手柄短震提示后在 DS4 ↔ XInput 之间切换并持久化至 NVS。
- **双核零爆音全双工音频**：
  - **耳机下行（`StadiaWave Headphone`）**：48kHz 2ch 真立体声，ISR 直写无锁 SPSC 环形缓冲 + 阻尼异步反馈锁相 + Core 1 Opus 编码（48KB 栈与编解码缓冲驻留内部 SRAM）+ WMM `AC_VO` 语音队列 + `rtc_endpoint.c` 静态零 `malloc` 热路径缓冲，支持系统音量滑块（`-50dB..0dB`）与静音。
  - **麦克风上行（`StadiaWave Mic`）**：Core 0 独立 Opus 解码 + `s_mic_ring`（16KB）内部 SRAM + 默认 `+12dB` 拾音增益（支持 `-12dB..+24dB` 系统音量滑块与静音）；**标准 PTT 模式**（开机默认静音、白灯常亮，按住 `Assistant` 键开麦并自动静音前 3 帧硬件咔嗒声，松开即停）。
- **生产级物理防伪验签（`hw_attest`）**：
  - 仅支持 ESP32-S3 物理 **eFuse `HMAC_UP`**（`BLOCK_KEY0..5`），生产固件已剥离测试 Mock 后门；支持 HID Feature Report `0xF0`（`0x0D`）与 WinUSB `0x57`（`0x000C`/`0x000D`）Challenge-Response 验签，并在 63B 响应的 `46..53` 字节携带 `BLOCK_USR_DATA` 中的 8 字节 `batch_id`（全 0 表示直烧或早期样机）。

---

## 目录结构（`main/`）

| 文件 | 职责 |
| :--- | :--- |
| [main.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/main.c) | 启动编排与 `GPIO0` BOOT 键一键配网监听 |
| [wifi_ap.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/wifi_ap.c) | SoftAP（`StadiaWave-XXXX` + NVS 随机 8 位密码、`WIFI_PS_NONE`） |
| [dns_sntp.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/dns_sntp.c) | 通配符 DNS `:53` 与 SNTP `:123` |
| [ble_provisioner.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/ble_provisioner.c) | NimBLE GATT 客户端 + RSA PKCS#1 v1.5 自动配网 |
| [https_server.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/https_server.c) | 多任务并发 HTTPS 服务器（GTS 证书链 + Clearcut SNI 拦截） |
| [session_signaling.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/session_signaling.c) | Stadia Protobuf 信令与 WebRTC SDP/ICE 协商 |
| [rtc_endpoint.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/rtc_endpoint.c) | Display Link UDP `:40000`（ICE-lite STUN + DTLS 1.2 + SRTP + WireHeader2） |
| [display_rpc.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/display_rpc.c) | Display RPC 状态机、PTT 麦克风控制与实时手柄输入解码 |
| [game_session.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/game_session.c) | GameSession UDP `:40002` + 双马达震动反馈看门狗 |
| [usb_descriptors.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/usb_descriptors.c) | DS4 HID / XInput 双模 + Mode 1 常驻 `0xFF00` + 独立 UAC 2.0 耳机/麦克风描述符 |
| [usb_bridge.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/usb_bridge.c) | TinyUSB Core 1 引擎、XInput 类驱动、无锁 SPSC 音视频桥接、HID/WinUSB 控制 |
| [hw_attest.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/hw_attest.c) | 生产级物理 eFuse `HMAC_UP` Challenge-Response 硬件防伪计算 |

---

## 编译与烧录

```bash
cd esp32s3/stage-1_firmware
source ../prepare_runtime.sh
idf.py build
idf.py -p /dev/cu.usbmodem11101 flash monitor
```

> 硬件连接注意：ESP32-S3-N16R8 双口开发板需将 **USB-OTG 口** 接入目标主机（macOS/Windows）承载复合手柄与音频设备，**UART (CH343) 口** 用于烧录与串口日志查看。
