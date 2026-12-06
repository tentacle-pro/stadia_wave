# Stage 3 Plan: 单适配器 1 拖 2（双 Stadia 手柄无线并发）

## 设计约束与产品决策
1. **统一手柄协议**：双柄模式下统一为 **双 DS4**（macOS / Linux 默认）或 **双 Xbox 360**（Windows 默认），不混搭，避免单 USB `VID:PID` 驱动冲突。
2. **音频托底策略**：仅 **P1（Slot 0）** 绑定 UAC 2.0 耳机与麦克风；P2（Slot 1）即使插入 3.5mm 耳机也保持静音，节省 ESP32-S3 双路 Opus 编解码与 SRTP 空口开销，确保双柄 100Hz 操控零抖动。
3. **动态暴露 P2（零幽灵手柄）**：默认保持单手柄 USB 描述符；仅当第 2 只手柄实际连接时，适配器执行 250ms 软重枚举暴露 P1 + P2（断线可保持或按需切回）。
4. **物理区分 1P / 2P**：P1 上线轻震 1 下，P2 上线轻震 2 下；Companion 提供「震一下找手柄」与「一键互换 P1/P2」。
5. **遥控模式唯一生效手柄**：切入 Remote 模式时仅允许 1 只手柄操控键鼠与语音（默认 P1），支持在 Companion 指定或通过按下手柄 `Stadia` 键无缝接管。

## ESP32-S3 USB 硬件端点预算（满编 5/5 IN 端点）
- `EP0 IN/OUT`：控制传输（含 MS OS 1.0 与 `SWAV` 控制）
- `0x81 / 0x01`：Gamepad P1（DS4 HID 或 Xbox 360 XInput）
- `0x02`：UAC 2.0 耳机 OUT（路由至 P1）
- `0x82`：UAC 2.0 麦克风 IN（来自 P1）
- `0x83`：UAC 2.0 耳机同步反馈 IN
- `0x84 / 0x04`：Gamepad P2（DS4 HID 或 Xbox 360 XInput）
- **总计**：激活 IN 端点 = 5（达到 ESP32-S3 物理上限），OUT 端点 = 4。

---

## Phase 1：固件侧 1 拖 2 底座（`esp32s3/stage-1_firmware`）

### 1.1 双槽位管理与信令分流
- [ ] `session_signaling.h/.c`：引入 `STADIA_MAX_SLOTS = 2`，将全局信令状态重构为 `slot[2]` 数组。
  - Slot 0（P1）本地 UDP 端口：`RTC = 40000`、`GAME = 40002`
  - Slot 1（P2）本地 UDP 端口：`RTC = 40004`、`GAME = 40006`
  - 根据客户端 IPv4（`https_server.c` 通过 `getpeername()` 获取）自动分配/复用槽位；支持 `session_signaling_on_sta_disconnected(ip)`。
- [ ] `https_server.c`：提取每个 HTTPS 连接的对端 IPv4，映射为 `slot` 后传入 `session_signaling_handle_*`。
- [ ] `wifi_ap.c`：记录 `MAC ↔ IP` 映射，断线时通知释放对应槽位；确认 SoftAP `max_connection >= 4`。

### 1.2 多槽位 WebRTC / Display RPC / Game Session
- [ ] `rtc_endpoint.h/.c`：重构为 `rtc_slot_t s_slots[2]`，各自绑定 `40000` / `40004` 端口、独立 DTLS/SRTP 会话与收发任务；仅 `slot 0` 启用 Opus 音频收发。
- [ ] `display_rpc.h/.c`：重构为 `display_slot_t s_slots[2]`，回调签名升级为 `display_rpc_input_cb_t(uint8_t slot, const stadia_controller_input_t *input)`；仅 `slot 0` 处理麦克风 PTT。
- [ ] `game_session.h/.c`：重构为 `game_slot_t s_slots[2]`，各自绑定 `40002` / `40006` 端口，独立输入解包与 `game_session_set_rumble(slot, left, right)`；上线时 P1 震 1 下、P2 震 2 下。

### 1.3 USB 动态双柄描述符与震动/遥控分流
- [ ] `usb_descriptors.h/.c`：
  - 新增 `usb_descriptors_set_dual(bool dual)` / `usb_descriptors_is_dual()`。
  - 新增 `desc_configuration_ds4_dual`（Interface 0 = P1 HID，Interface 1..4 = UAC，Interface 5 = P2 HID `0x84`/`0x04`）。
  - 新增 `desc_configuration_xinput_dual`（Interface 0 = P1 XInput，Interface 1..4 = UAC，Interface 5 = P2 XInput `0x84`/`0x04`，Interface 6 = 0-EP WinUSB Control `MI_06`）。
  - 双柄 XInput 模式升级 `bcdDevice` 为 `0x0116`，MS OS 1.0 Extended Compat ID 声明 `MI_00 -> XUSB10`、`MI_05 -> XUSB10`、`MI_06 -> WINUSB`，Extended Properties 为 `MI_06` 写入 `DeviceInterfaceGUIDs`。
- [ ] `usb_bridge.c`：
  - 维护 `s_slot_input[2]` 与逻辑槽位映射（支持互换 P1/P2）；
  - P2 连上时自动触发软重枚举切入双柄描述符；
  - 双柄 XInput/DS4 独立发送输入报告、独立接收震动 OUT 回调；
  - 遥控模式下仅转发 `s_active_remote_slot`（默认 0）的输入，另一只手柄按 `Stadia` 键可接管；
  - `SWAV` 63B 遥测升级 `proto_ver = 2`（向后兼容前 9 字节），补充 P2 在线/电量/耳机状态、`dual_active`、`active_remote_slot`，新增 `CMD_RUMBLE_SLOT`、`CMD_SWAP_SLOTS`、`CMD_SET_REMOTE_SLOT`。

### 1.4 固件编译验证
- [ ] `idf.py build` 零错误通过，检查 RAM/Flash 余量。

---

## Phase 2：`crates/adapter` 与 Companion 双柄 UI

### 2.1 `crates/adapter` 协议 v2 适配
- [ ] WinUSB 控制接口探测同时兼容 `MI_05`（单柄 XInput）与 `MI_06`（双柄 XInput）。
- [ ] 解析 `SWAV v2` 双柄遥测（P1 / P2 独立状态、电量、`dual_active`、`active_remote_slot`）。
- [ ] 暴露 `rumble_slot(slot, left, right, ms)`、`swap_slots()`、`set_remote_slot(slot)` API。

### 2.2 Companion UI 升级
- [ ] 概览页右侧展示 P1 / P2 双槽位状态（在线/电量/震一下找手柄/互换 P1-P2/添加第 2 只手柄配网）。
- [ ] 遥控模式卡片显示当前「生效手柄：P1 / P2」并提供一键切换按钮。
- [ ] 中英文语言包与单元测试全绿。

---

## Phase 3：双真机验证与发版
- [ ] macOS 双 DS4 + Windows 双 Xbox 360 + 遥控模式唯一主控切换实测。
- [ ] 发布 `firmware-v0.2.0` 与 `app-v0.2.0`。
