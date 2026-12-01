# Stage-2_PoC-2：ESP32-S3 硬件 HID 键鼠（去辅助功能权限）关键技术验证

> **文档状态**：`已通过并正式合入主线`（2026-12-01）  
> **关联看板**：[progress.md](./progress.md)  
> **涉及范围**：`esp32s3/stage-1_firmware`（仅 Remote 模式）、`crates/adapter`、`apps/companion`

---

## 1. 前因与背景

### 1.1 问题提出

当前 `StadiaWave Companion` 在 Remote 遥控模式下，采用「**ESP32 上报 Vendor HID 事件 → Companion 申请 macOS 辅助功能（Accessibility / 设备控制和数据访问）权限 → `CGEventPost` 软件注入键鼠**」的链路。

该方案在语义编排（剪贴板粘贴、脚本执行、前台 App 感知）上非常灵活，但在产品体验上存在两个明显痛点：

1. **上手路径多了一道权限墙**：macOS 用户必须手动前往「系统设置 → 隐私与安全性 → 辅助功能」勾选授权；开发调试或版本更新重签名后往往还需重新开关。
2. **软件注入的系统级限制**：`CGEventPost` 在密码框（Secure Input）、系统权限弹窗、锁屏界面及部分特权窗口中会被系统拦截；摇杆模拟鼠标时也无法走 macOS 原生 IOHID 硬件鼠标加速管线。

### 1.2 代码审计发现

对 `apps/companion/src/desktop.rs` 做完逐函数审计后，发现一个关键事实：

| 函数 | 实际调用的系统能力 | 是否需要辅助功能权限 |
| :--- | :--- | :---: |
| `frontmost_target()` | `NSWorkspace.frontmostApplication` | **否** |
| `copy(text)` | `NSPasteboard.generalPasteboard` | **否** |
| `mapping_key(...)` | `CGEventPost` 键盘事件 | 是 |
| `mapping_mouse_button(...)` | `CGEventPost` 鼠标按键 | 是 |
| `mapping_move(...)` | `CGEventPost` 鼠标位移 | 是 |
| `mapping_scroll(...)` | `CGEventPost` 滚轮事件 | 是 |
| `Target::paste_if_frontmost(...)` | 写剪贴板 + `CGEventPost(Cmd+V)` | 仅 `Cmd+V` 需要 |

**结论**：`Wave Companion` 并没有使用 Accessibility 读取窗口控件树或选中文本——**100% 的辅助功能权限需求，全部只来自「发键盘、发鼠标」**。

### 1.3 架构设想（软硬混合架构）

将「语义大脑」与「物理手脚」解耦：

- **Companion 负责大脑**：录音、ASR 转写、写入系统剪贴板、识别前台 App、执行按键编排逻辑与脚本；
- **ESP32-S3 负责手脚**：在 Remote 模式下同时枚举标准 **USB HID Keyboard + Mouse**，接收 Companion 下发的键鼠报文后以**真实物理 USB 键鼠**身份发给操作系统。
  - 例如语音转写上屏：`desktop::copy(text)` 写入剪贴板（免权限）→ 下发硬件 `Cmd+V` 给 ESP32 → 物理键盘敲出 `Cmd+V` 完成粘贴。

如果验证通过，`Wave Companion` 在插入适配器切入 Remote 模式后，**无需任何 macOS 辅助功能权限**即可完成全量按键编排、摇杆鼠标和语音转写粘贴。

---

## 2. 技术方案与协议设计

### 2.1 USB 描述符改造（双 HID 接口隔离，严守 5 IN 端点红线）

ESP32-S3 DWC2 OTG 最多支持 5 个 IN 端点（含 EP0）。在实测中发现了一个关键的 macOS 内核约束：

> **实测踩坑记录（2026-12-01）**：
> 1. `macos_hid.rs` 原先 `IOHIDManagerSetDeviceMatching(mgr, NULL)` 会把系统内置键盘一并纳入匹配，关闭辅助功能后触发 `IOHIDManagerOpen failed: 0xe00002e2`（已改为精准匹配 `{ VendorID, ProductID }` 字典解决）。
> 2. 若将 `Vendor 0xFF00` 与 `Keyboard (0x01/0x06)` 放在**同一个 USB HID 接口（Interface 0）**，macOS 会把整个 `IOHIDDevice` 整体标记为受限键盘设备，导致 `hidapi` 即使只打开 `0xFF00` 仍报 `0xE00002E2 (not permitted)`。

因此最终采用 **双 HID 接口彻底物理隔离**（仅修改 `USB_GAMEPAD_MODE_REMOTE`，**完全不动 DS4 / XInput 稳定版手柄模式**），充分利用第 5 个空闲 IN 端点 `0x84`（`EP0 + 0x81 + 0x82 + 0x83 + 0x84 = 5 IN`）：

| USB 接口 / HID 实例 | 端点 | Usage Page / Usage | Report ID | 负载 | 用途与权限特性 |
| :--- | :--- | :--- | :---: | :---: | :--- |
| **Interface 0 (`inst 0`)** | `0x01` OUT / `0x81` IN | 纯 Vendor `0xFF00 / 0x01` | `0x10` IN / `0x20` OUT / `0xF0` Feature | 63B | 手柄 17 键遥测 + 下行控制；**不含键鼠，macOS 零权限放行** |
| **Interface 5 (`inst 1`)** | `0x84` IN（仅 IN） | Keyboard `0x01 / 0x06` + Mouse `0x01 / 0x02` | `0x02` (8B) / `0x03` (5B) | 8B / 5B | 仅由 OS 内核驱动接管为物理键鼠，Companion 不打开此接口 |

> 附带收益：键鼠输出（`EP 0x84`，200Hz）与手柄遥测（`EP 0x81`，100Hz）走独立端点，完全互不抢占带宽。

### 2.2 下行命令扩展（Report ID `0x20`, Magic `"SWAV"`）

沿用现有 `SWAV` 64 字节 OUT 报文格式（`[0x20, 'S', 'W', 'A', 'V', cmd, args...]`），新增两条指令：

| `cmd` | 宏定义 | 参数字节（`payload[5..]`） | 行为 |
| :---: | :--- | :--- | :--- |
| `0x06` | `SWAV_CMD_HID_KEYBOARD` | `[modifier, k0, k1, k2, k3, k4, k5]`（7 字节） | 排队通过 Core 1 `usb_hid_task` 发送 Report ID `0x02`（8B 键盘报文） |
| `0x07` | `SWAV_CMD_HID_MOUSE` | `[buttons, dx(i8), dy(i8), wheel(i8), pan(i8)]`（5 字节） | 排队通过 Core 1 `usb_hid_task` 发送 Report ID `0x03`（5B 鼠标报文） |

> **Core 1 线程安全约束**：严格遵守 `esp32s3/stage-1_firmware/AGENTS.md`，`tud_hid_set_report_cb` 仅将键鼠状态写入环形队列/脏标记，所有 `tud_hid_report()` 调用均在 **Core 1 的 `usb_hid_task`** 中串行发出，避免并发操作 `DWC2 DIEPEMPMSK` 导致死锁。且在 `usb_hid_task` 中优先消费待发的键鼠报文，再发送周期性 100Hz 遥测（`0x10`），保证键鼠低延迟且不丢包。

### 2.3 Companion 侧改造

1. `crates/adapter`：
   - `RemoteConnection::open` 与 `detect_mode` 增加 `usage_page() == 0xFF00` 过滤；
   - 新增 `send_hid_keyboard(modifiers: u8, keys: [u8; 6])` 与 `send_hid_mouse(buttons: u8, dx: i8, dy: i8, wheel: i8, pan: i8)`。
2. `apps/companion`：
   - `network.rs`：`Command` 新增 `HidKeyboard` / `HidMouse`，Remote 连接建立时标记硬件 HID 就绪并在断开时清除；每次 `mapping::input` 后立即 drain 发送队列以降低延迟；
   - `desktop.rs`：
     - 新增 macOS 虚拟键码（CGKeyCode）→ USB HID Usage ID（Page `0x07`）映射表；
     - 当硬件 HID 激活时，`authorized()` 返回 `true`；`mapping_key` / `mapping_mouse_button` / `mapping_move` / `mapping_scroll` 与 `Target::paste_if_frontmost` 全部走 ESP32 硬件 HID；
     - 当适配器未处于 Remote 模式时，保留原 `CGEventPost` / `AXIsProcessTrusted` 路径作为回退。

---

## 3. 风险点与真机验证清单

刷入新固件并关闭 macOS「系统设置 → 隐私与安全性 → 辅助功能」中的 `Wave Companion` 开关后，逐项实测：

- [x] **枚举与兼容性**：切入 Remote 模式后，macOS 正常识别 `StadiaWave Remote`（12 Mb/s）、纯 Vendor `0xFF00` 与独立 Keyboard+Mouse HID 接口，彻底绕过 `0xE00002E2` 拦截。
- [x] **macOS 键盘设置助理观察**：仅首次切入 Remote 模式弹一次「键盘设置助理」，关闭后不影响使用；**第二次及后续切入不再弹出**。
- [x] **零权限按键编排与摇杆鼠标手感**：关闭 macOS 辅助功能权限后遥控成功，摇杆鼠标手感顺滑；右摇杆硬件滚轮加入主轴锁定、换向清零、`40 px / detent` 亚刻度累加器与 `≥ 22ms` 均匀发包节拍，彻底消除按住 R2 减速键时的周期性往前窜跳。
- [x] **双 UAC 2.0 音频并发稳定性**：Remote 模式下耳机播放与麦克风录音在 5 IN 端点满配下均工作正常。
- [x] **零权限语音转写上屏**：按住 Assistant 说话 → 松手出草稿 → 按 `A` 粘贴（「写剪贴板 + ESP32 硬件 `Cmd+V`」）真机验证通过。
- [x] **退出恢复与 UI 收尾**：切回手柄模式与再次切入遥控模式切换正常；已移除「概览」页冗余的「辅助功能权限」提示行，并同步修复 `StadiaWave.icns` 满幅正方形 Dock 图标灰边问题。

---

## 4. 验证结果与最终结论（已落袋为安）

### 4.1 真机结论（2026-12-01，全部通过并正式转正）

1. **架构完全成立，正式实现「零 macOS 辅助功能权限」**：
   - 通过 `macos_hid.rs` 精准 VID/PID 匹配 + 固件双 HID 接口物理隔离（Interface 0 纯 `0xFF00` + Interface 5 独立 `EP 0x84` Keyboard/Mouse），在不开启 macOS「辅助功能」和「输入监控」的前提下，完整跑通 DS4 → Remote 唤切、硬件键鼠控制、语音转写硬件 `Cmd+V` 粘贴与双 UAC 2.0 音频并发。
2. **手感与体验打磨到位**：
   - 摇杆鼠标走 macOS 原生 IOHID 管线，手感顺滑且可穿透系统弹窗/特权界面；
   - 右摇杆硬件滚轮通过主轴锁定 + `40 px/格` 亚刻度累加器 + `22ms` 最小间隔限流，常速与 R2 减速挡位均平稳无窜跳；
   - macOS「新键盘向导」仅首次出现一次，关闭后再次切入遥控模式不再弹出。
3. **同步收尾已完成**：
   - 已移除「概览」页「辅助功能权限」提示行，并将 [macos-permissions.md](../macos-permissions.md)、[esp32-modes-and-protocol.md](../esp32-modes-and-protocol.md) 与 [progress.md](./progress.md) 全部同步更新。
