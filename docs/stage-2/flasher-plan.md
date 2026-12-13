# Stage 2.5：内置 Stadia Controller 官方固件刷写模块（`crates/flasher`）技术方案

> **核心目标**：在 `Wave Companion` 中内置跨平台（macOS / Windows / Linux）的 Stadia 手柄官方固件刷写向导，支持 **Wi-Fi 稳定版（Gotham `282115`）↔ 蓝牙版（Bruce `337784`）** 自由互刷，彻底摆脱对 Chrome WebUSB 网页与未公开构建（`316382`）的依赖。  
> **硬件前提**：刷机必须由 **Stadia 手柄通过 USB 数据线直连电脑**（不经过 ESP32-S3 适配器）。

---

## 1. 版权合规与镜像获取策略

Google 的 OTA 固件（`ota.282115` / `ota.337784`）与 NXP flashloader 均为专有闭源二进制，**严禁提交进本开源仓库或打入 App 安装包**。

`crates/flasher` 采用**双源加载 + 强制哈希校验**机制：
1. **一键拉取社区镜像**：
   - 内置已知可信镜像清单（指向社区归档源如 `StadiaMemories/firmware` 与 `luigimannoni/stadia-controller-flasher`，附带精确字节长度与 SHA-256 校验值）；
   - 下载先尝试已有的 GitHub 归档，再依次经过 `gh-proxy.com` 和 `ghfast.top` 请求相同文件。请求失败、响应体不完整或校验失败时继续尝试下一来源。
   - 通过校验的文件缓存在本机应用数据目录（`ProjectDirs::cache_dir()/firmware/`），下次复用无需重下。向导的手动下载按钮也复用该流程，按用户选择的位置保存 `.bin`。
2. **导入本地 `.bin` 文件**：
   - 支持用户手动选择本地固件文件（应对网络受限或自定义版本需求）；
   - 同样强制执行 OTA 头部结构与 reset handler 地址范围校验，拒绝非 Stadia 合法固件。

---

## 2. 刷写协议与状态机（1:1 复刻 `luigimannoni/stadia-controller-flasher`）

复用 workspace 现有纯 Rust 跨平台 USB 依赖（`hidapi` + `nusb`），完整实现 NXP i.MX RT 刷写状态机：

```text
[Step 0: 前置准备提示]
   │  提醒：直连电脑 USB 数据线、电量充足（建议 ≥20%）、全程勿拔线
   ▼
[Step 1: Verify · 正常 HID 模式 (18D1:9400)]
   │  读取：序列号、硬件版本(PVT/DVT)、当前 Build 号(≤320480=Wi-Fi, >320480=蓝牙)、电量(如可读)
   │  硬护栏：拒绝 91–94 / DVT(95–97) / 电量 <10%
   ▼
[Step 2: Unlock · 进入 NXP SDP (1FC9:0135)]
   │  官方按键指引：拔线关机(长按 Stadia 4s) → 按住 Menu(☰) 插入 USB(灯不亮) → 同时按 Menu+Assistant+A+Y
   │  检测到 1FC9:0135 → 通过 NXP SDP 协议将 flashloader 写入 RAM 并跳转执行
   ▼
[Step 3: Flash · NXP mboot (15A2:0073)]
   │  配置 16MB W25Q128 Flash → 解析镜像 reset handler 匹配目标分区：
   │    - Application A: 0x60040000
   │    - Application B: 0x60840000
   │  擦除目标分区 → 分块写入并校验进度 → 设置 bootable 标志 → 触发重启
   ▼
[Step 4: 完成与衔接]
      提示拔线、长按 Stadia 4s 开机；
      若刷入 Wi-Fi 固件：提示「首次开机注册后需关机重启一次」，并提供一键打开「BLE 配网向导」入口。
```

---

## 3. 防变砖安全护栏（全盘借鉴官方与社区刷机页文案）

1. **硬件与序列号拦截**：
   - 序列号前缀 `91–94` 直接拒绝；
   - 序列号前缀 `95–97`（DVT 工程机，无对应 Gotham 镜像）直接拒绝；
2. **电量保护**：
   - 直连 `18D1:9400` 阶段若能读到电量且 `< 10%`，硬拦截拒绝刷写；
   - 无法读到或尚未进入直连时，在向导首页明确提示用户确保电量 `≥ 20%` 并使用**数据线（非纯充电线）**；
3. **镜像完整性与分区安全**：
   - 下载/导入后强制校验 SHA-256（社区镜像）与 OTA 头部、reset handler 合法性；
   - 严格按镜像自身 reset handler 决定写入 A/B 分区，绝不硬编码覆盖错误地址；
4. **异常恢复指引（全程可见）**：
   - 若中途断线、报错或卡在 `1FC9:0135` / `15A2:0073` 状态，界面明确引导：**拔掉 USB 线 → 长按 Stadia 键 10 秒硬复位 → 重新从第 1 步开始**。

---

## 4. 模块架构与分期实施计划

- **新增独立 crate**：`crates/flasher`（`wave-flasher`，纯 Rust 100% 跨平台，严禁引入 macOS/Windows 专属 UI 依赖）
  - `src/catalog.rs`：固件清单、SHA-256 校验、OTA 头部与 reset handler 解析
  - `src/probe.rs`：`18D1:9400` 直连设备识别、序列号/Build 号/电量读取与安全闸门
  - `src/sdp.rs`：NXP Serial Download Protocol（`1FC9:0135`）上传 flashloader
  - `src/mboot.rs`：NXP mboot（`15A2:0073`）FlexSPI 配置、分区擦写与重启
  - `src/lib.rs`：统一状态机与进度回调流（供 `Wave Companion` UI 与 CLI 测试共用）

### 里程碑拆分
- [x] **Phase 1（只读验证与镜像解析）**：对照 `luigimannoni/stadia-controller-flasher` 源码完成 `crates/flasher` 骨架、镜像下载/SHA-256/OTA 头部解析及 `18D1:9400` 只读探测（带 CLI 与单元测试，零写入风险；已实测解析真实官方 `282115` 与 `337784` 镜像）
- [x] **Phase 2（NXP SDP + mboot 写入引擎）**：实现 `1FC9:0135` flashloader 加载与 `15A2:0073` 分区擦写引擎（含 MCU/Winbond/Giga Flash 识别、GPR 启动标志与 `wave-flasher flash` CLI，7/7 单测通过、0 警告）
- [x] **Phase 3（Companion 向导 UI 集成）**：在 `Wave Companion` 概览页「Stadia 手柄」下方接入 5 步刷机向导（[flasher_modal.rs](../../apps/companion/src/flasher_modal.rs)，含蓝牙模式无麦/无耳机/无自定义功能提示、系统原生文件选择对话框导入 `.bin`、动态占位符、自动 USB Verify、官方 `Options(•••)` 四键解锁实时侦测、进度条、GitHub 无法直连手动下载兜底、10 秒硬复位救砖指引及刷完 Wi-Fi 一键直达 BLE 配网向导；已通过真机刷写验证）
