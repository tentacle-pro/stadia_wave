# Commercial PoC-1: Mode 1 常驻 Vendor HID (`0xFF00`) + Chrome WebHID 验证

本目录为独立关键技术验证工程（基于 `stage-1_firmware` 复制并改造，不污染主线稳定固件），验证 **Mode 1 单手柄模式（DS4 / XInput）下常驻 Vendor HID `0xFF00`（`EP 0x04 OUT / 0x84 IN`）**，使浏览器无需安装 `Wave Companion` 即可同时使用：
- **标准 Gamepad API**（摇杆、常规游戏按键）
- **WebHID `0xFF00`**（读取全量 17 键含 `Assistant`、`Capture`、`Stadia` + 100Hz 遥测 + 下发双马达震动）
- **双 UAC 2.0 音频**（48kHz 立体声耳机 + PTT 麦克风并发无爆音）

详细设计与验收标准见 [docs/commercial/poc-plan.md](../../docs/commercial/poc-plan.md)。

## 1. 编译与烧录

```bash
source ../prepare_runtime.sh
cd esp32s3/commercial-PoC-1
idf.py set-target esp32s3
idf.py build
idf.py flash monitor
```

## 2. 启动本地 Chrome WebHID 验证页

> WebHID 要求 `localhost` 或 `https://` 安全上下文，不能直接双击 `file://` 打开。

```bash
python3 -m http.server 8765 -d esp32s3/commercial-PoC-1/webhid-test
```

然后在 **Chrome / Edge** 打开 `http://localhost:8765`：
1. 点击 **「1. 连接 WebHID (0xFF00)」**，选择 `StadiaWave Adapter`；
2. 按下手柄 `Assistant`、`Capture`、`Stadia` 与常规按键，观察右侧 WebHID 与左侧 Gamepad API 是否同时响应；
3. 点击 **「轻震 200ms」/「强震 400ms」**，验证网页直发手柄震动；
4. 开启 **立体声左右耳测试音** 与 **麦克风电平监测**，边听边按 `Assistant` 说话并触发震动，确认无爆音、无丢帧。
