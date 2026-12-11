# macOS 权限说明

> **现行架构结论（Stage-2_PoC-2 已正式合入）**：在搭配 ESP32-S3 无线适配器使用 **Remote 遥控模式** 时，`StadiaWave Companion` 在 macOS 上**不再需要任何「设备控制和数据访问（辅助功能）」、「输入监控」、「本地网络」或第三方驱动扩展权限**，插上即可零门槛使用。

---

## 1. 为什么不再需要「辅助功能 / 输入监控」权限？

`StadiaWave Companion` 采用「**软件负责语义大脑、ESP32 硬件负责物理手脚**」的混合架构（详见 [stage-2/hardware-hid-poc.md](./stage-2/hardware-hid-poc.md)）：

- **前台应用识别与剪贴板**：Companion 使用 `NSWorkspace.frontmostApplication` 获取前台 App、使用 `NSPasteboard` 写入语音转写文本——这两项均为 macOS 常规无权限 API。
- **键鼠控制与语音粘贴**：ESP32-S3 在 Remote 模式下采用**双 HID 接口物理隔离**：
  - **Interface 0（`EP 0x01 / 0x81`）**：纯 Vendor `0xFF00` 通道，不含键鼠 Usage，macOS 零权限放行 `hidapi` 读写；
  - **Interface 5（`EP 0x84`）**：独立标准 USB Keyboard + Mouse 接口，由 macOS 内核直接接管为真实物理键鼠（Companion 不打开此接口）。
  - 语音转写上屏流程为「Companion 写剪贴板 → 通知 ESP32 → 硬件敲击 `Cmd + V`」，全程零辅助功能权限。
- **DS4 → Remote 唤切**：`crates/adapter/src/macos_hid.rs` 通过精准 `{ VendorID: 0x054C, ProductID: 0x09CC }` 匹配字典直接向 DS4 手柄发 Feature `0xF0`，绝不触碰系统键盘，避免触发 `0xE00002E2`（TCC 拦截）。

---

## 2. 仍可能涉及的极简系统提示

| 项目 | 触发场景 | 说明 |
| :--- | :--- | :--- |
| **麦克风权限** | 仅当在「设置」页选用远程 ASR（非 VoxtMini），由 Companion 直接采集 `StadiaWave Mic` 时 | 首次按住 Assistant 录音时系统自动弹窗询问，允许即可；使用 macOS 默认推荐的 **VoxtMini** 外部托管采麦时，由 VoxtMini 负责采麦。 |
| **「新键盘向导」提示** | **仅首次**将适配器切入遥控模式时 | 因 macOS 首次识别到自定义 VID/PID（`1209:57A2`）的标准 USB 键盘接口而弹出；直接点击左上角关闭即可，不影响使用，**第二次及后续切入不再弹出**。 |

---

## 3. 历史权限已彻底废弃

早期基于 `wave-bridge` + `stadiacast` 软件转发与 `CGEventPost` 软件注入阶段所需的以下权限均已随 Stage 2 硬件直连与 `Stage-2_PoC-2` 硬件 HID 落地而移除：

- ~~设备控制和数据访问（辅助功能 / Accessibility）~~
- ~~输入监控（Input Monitoring）~~
- ~~本地网络（Local Network）~~
- ~~OpenJoystickDriver 驱动扩展（Driver Extension）~~

ASR 浮窗定位会复用已有的辅助功能授权读取焦点窗口。未授权时使用系统返回的前台应用可见窗口列表，定位不到窗口时使用主屏。定位过程不会请求新的权限。
