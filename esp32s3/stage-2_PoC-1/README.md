# Stage-2_PoC-1：Remote 模式 HID 验证 CLI

用于验证 ESP32-S3 适配器 **Remote 遥控模式（`1209:57A2`, Vendor HID `0xFF00`）** 的全链路联调工具，支持 macOS（DS4 Feature `0xF0` 唤切）与 Windows（XInput WinUSB Interface 5 控制传输唤切）。

## 运行方式

```bash
cd esp32s3/stage-2_PoC-1
cargo run
```

常用参数：
- `--rumble-on-connect`：切入 Remote 模式后立刻触发一次 250ms 震动测试。
- `--no-return`：退出 CLI 时不发送 `CMD_RETURN_GAMEPAD`（用于测试保持在 Remote 模式）。
- `--return-only`：若适配器当前处于 Remote 模式，直接发送回退指令切回手柄模式并退出。

## 交互指令

运行后在终端输入并回车：
- `r`：发送 300ms 震动脉冲（`200 / 200`）
- `m0` / `m1` / `m2`：切换手柄麦克风模式（`0=强制关 / 1=强制开 / 2=自动 PTT`）
- `ble`：触发 BLE 配网广播
- `q` 或 `Ctrl+C`：发送 `CMD_RETURN_GAMEPAD` 切回手柄模式并退出
