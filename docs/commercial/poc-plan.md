# StadiaWave 商业化与生态关键技术验证设计文档（Commercial PoC Plan）

> **文档状态**：`方案待审阅`（2026-12-13）  
> **关联看板**：[poc-progress.md](./poc-progress.md)  
> **实施原则**：本阶段仅验证 4 项核心技术假设（PoC），代码独立存放在 `esp32s3/commercial-PoC-{1..4}`，**全部验证通过后再拆分正式工程计划交给独立会话实施**。

---

## 1. 背景与商业化架构总览

StadiaWave 正从“个人开源硬核项目”演进为 **`builderclub.io`（硬件创客精品买手站 + 软硬结合商业体）的 001 号标杆产品**，商业护城河由以下 4 层构成：

1. **源码许可分层（防商业白嫖）**：
   - 在 **PoC-1 提交代码时同步切换仓库 License**，由 `Apache-2.0` 切换为 **`PolyForm Noncommercial 1.0.0`**（个人 DIY 非商业免费，任何商业预装售卖硬件必须获得商业授权）；
   - 后续公共插件 SDK / 接口定义可单独采用宽松协议（Apache-2.0/MIT）鼓励社区生态；
   - 定制 PCB、工业外壳 3D 图纸、商业插件包（OBS 控制台、演讲路演包等）完全私有闭源。
2. **硬件级防伪与官方身份（eFuse HMAC）**：
   - 官方成品适配器在出厂工装环节写入 `ESP32-S3 eFuse HMAC_UP` 硬件读保护私钥（重刷固件不丢失、不可提取），用于向 `Wave Companion` 与 `builderclub.io` 证明正版硬件身份并自动解锁官方权益。
3. **沙盒签名插件变现（NSH `nshpkg`）**：
   - 基于 NSH 的 `nshpkg` 沙盒签名机制，实现双轨变现：**官方硬件买断送权益** + **DIY 玩家单独付费购买插件 License**。
4. **零安装 Web 游戏飞轮（常驻 WebHID + 双 UAC 2.0 音频）**：
   - 在 Gamepad 模式（Mode 1）下常驻 Vendor HID `0xFF00` 接口，使浏览器无需安装 `Wave Companion` 即可通过 `Gamepad API + WebHID + Web Audio` 完整驱动 Stadia 手柄的 `Assistant`、`Capture`、震动、PTT 麦克风与 48kHz 真立体声耳返，打造病毒式传播的官方 Web 游戏（如 `"Stadia Save Me!"` 语音复活 + 立体声线索解谜）。

---

## 2. 四个关键技术验证（PoC）详细设计

### PoC-1：Mode 1 常驻 Vendor HID `0xFF00` + Chrome WebHID 实测（含 License 切换）

- **代码目录**：`esp32s3/commercial-PoC-1/`（固件验证分支/补丁 + 本地静态 WebHID 测试页）
- **同步行政项**：在本 PoC 提交时，同步将仓库根目录 `LICENSE` 与 `README.md` / `README_zh.md` 徽章切换为 `PolyForm Noncommercial 1.0.0`。

#### 2.1 硬件端点规划（严守 ESP32-S3 5 IN 端点红线）

根据 `Stage-2_PoC-2`（[hardware-hid-poc.md](../stage-2/hardware-hid-poc.md)）的硬件实测结论，ESP32-S3 DWC2 OTG 最多支持 **5 个 IN 端点（含 EP0）**，即非零可用 IN 端点仅有 `0x81`、`0x82`、`0x83`、`0x84`。

| 模式 | `0x81` / `0x01` | `0x82` / `0x02` | `0x83` | `0x84` / `0x04` | 是否合规 |
| :--- | :--- | :--- | :--- | :--- | :---: |
| **Mode 1 单手柄（DS4 / XInput）** | Gamepad P1 HID / XInput | UAC 2.0 Mic IN / Spk OUT | UAC 2.0 Spk Async FB | **常驻 Vendor HID `0xFF00`（本次新增）** | ✅ 5 IN |
| **Mode 1 双手柄（Dual P1+P2）** | Gamepad P1 | UAC 2.0 Mic / Spk | UAC 2.0 Spk FB | Gamepad P2（`0xFF00` 让渡，不启用常驻 WebHID） | ✅ 5 IN |
| **Mode 2 Remote** | Vendor HID `0xFF00` | UAC 2.0 Mic / Spk | UAC 2.0 Spk FB | 硬件键鼠 HID (`0x84` IN) | ✅ 5 IN |

> **关键约束检查点**：
> 1. **DWC2 TX FIFO RAM 预算**：ESP32-S3 内部共有 1024B（256 words）USB FIFO，需实测新增 `EP 0x84`（64B Interrupt IN）后与 UAC 2.0 48kHz 立体声耳机 + 麦克风并发时是否出现音频爆音或丢帧。
> 2. **Windows MS OS 1.0 / WinUSB 兼容性**：Windows XInput 模式下，原有 `ITF_NUM_GAMEPAD` 绑定 `XUSB10`，新增的 `0xFF00` 接口为标准 HID 类（`bInterfaceClass = 0x03`），应由 Windows 原生 `hidusb.sys` 自动接管，**无需 Zadig / WinUSB 驱动**即可被 Chrome WebHID 直接访问！同时需确认此前用于 XInput 唤切 Remote 的 Interface 5（0 端点 WinUSB）是否可直接统一由该常驻 `0xFF00` HID 接管或与之共存。
> 3. **macOS 零辅助功能权限**：由于该常驻接口纯属 Vendor Page `0xFF00`（不含键鼠 Usage），macOS 内核和 Chrome WebHID 均无需任何辅助功能权限即可直接打开。

#### 2.2 通信报文复用

复用已成熟的 `SWAV` v2 64B 协议（Report ID `0x10` IN 100Hz 上报全量 17 键含 `Assistant` & `Capture`、电池电量与连接状态；Report ID `0x20` OUT 下发双马达震动与麦控指令；Report ID `0xF0` Feature Report 预留给模式切换与 PoC-2 硬件防伪查询）。

#### 2.3 通过标准（Pass Criteria）

1. **macOS Chrome**：不启动 `Wave Companion`，在 WebHID 测试页里点击连接后，能同时通过 `Gamepad API` 读取摇杆/常规按键 + 通过 `WebHID` 精准读取 `Assistant` 和 `Capture` 按键事件 + 从网页下发手柄双马达震动。
2. **Windows 10/11 Chrome**：免装任何驱动，自动枚举为 XInput 手柄 + 双 UAC 2.0 音频 + 原生 HID `0xFF00`，上述 WebHID 测试页全部通过。
3. **音频无回归**：在网页持续以 100Hz 读取 `0xFF00` 并触发震动的同时，连续播放 48kHz 立体声音乐与录制 `StadiaWave Mic`，无爆音、无丢帧、无断连。

---

### PoC-2：ESP32-S3 `eFuse HMAC_UP` 硬件防伪闭环

- **代码目录**：`esp32s3/commercial-PoC-2/`（产线模拟烧录脚本 + 固件 `esp_hmac_calculate` 接入 + 本机验签 CLI）

#### 2.1 技术方案

采用 **`eFuse HMAC_UP` + Challenge-Response 验签**（零额外硬件成本、私钥永不出芯片、重刷固件不丢失）：

1. **产线初始化脚本（`provision.py`）**：
   - 读取芯片出厂唯一 MAC 地址；
   - 生成 32 字节随机密钥 `K_device`，写入本地模拟后台库（`devices.json`，生产环境对应 `builderclub.io` 数据库）；
   - 调用 `espefuse.py burn_key BLOCK_KEY0 <key.bin> HMAC_UP` 烧入 eFuse 并自动锁死读保护。
   - *安全护栏*：开发验证阶段**先用 `CONFIG_EFUSE_VIRTUAL=y`（虚拟 eFuse，零物理损耗）跑通全流程**，最后仅用 1 片专用测试板烧录 1 个物理槽位做真机实测。
2. **USB 验签协议（复用 `0xFF00` Feature Report）**：
   - 主机通过 Feature Report 下发 `CMD_ATTEST_CHALLENGE`（含 32 字节随机 `nonce`）；
   - 固件调用 ESP-IDF `esp_hmac_calculate(HMAC_KEY0, nonce, 32, hmac_out)` 在硬件外设内完成 HMAC-SHA256 计算；
   - 主机读取 Feature Report 响应：`{ chip_mac[6], key_slot, hmac[32] }`；
   - 服务端/本地模拟服务用数据库中该 `chip_mac` 对应的 `K_device` 计算期望 HMAC 并比对，一致则签发 Ed25519 离线的 `Entitlement Token`。

#### 2.2 通过标准（Pass Criteria）

1. 虚拟 eFuse 模式下完成「烧录 → Challenge-Response → 验签通过 → 篡改 nonce 验签失败」全流程。
2. 1 片真机烧录物理 `BLOCK_KEY0` 后：
   - 通过 `espefuse.py summary` 确认该槽位已处于读保护状态（读出全为 `0` / 不可读）；
   - 验签 CLI 100% 校验通过；
   - **彻底擦除 Flash 并重新烧录固件后**，再次验签依然 100% 通过。

---

### PoC-3：NSH `nshpkg` 沙盒签名插件 + 权益门控（Entitlement Gate）

- **代码目录**：`esp32s3/commercial-PoC-3/`（最小签名 `nshpkg` 插件包源码 + 签名/打包脚本 + Companion 加载验证记录）

#### 2.1 技术方案

基于 NSH 官方 `nshpkg`（`https://nsh.dev/docs/nshpkg/`）沙盒签名插件机制，验证商业插件分发与权益拦截链路：

1. **插件形态**：构建一个极简演示插件（例如 `obs-poc-plugin.nshpkg`），监听 Stadia 手柄 `Capture` 键事件，触发一个可视化反馈或本地模拟动作。
2. **双层校验模型**：
   - **完整性层（`nshpkg` 原生能力）**：Companion 仅信任官方公钥签名的 `nshpkg` 包，篡改任意字节拒绝加载。
   - **商业权益层（Entitlement Gate）**：Companion 在启动/激活插件时注入当前的权益状态（`OfficialHardware(mac)` 或 `PaidLicense(token)` 或 `FreeDIY`）。无有效权益时，插件进入试玩/锁死提示态并引导至 `builderclub.io`；有权益时完整放行。

#### 2.2 通过标准（Pass Criteria）

1. 成功打包、签名并由 Companion 从本地/HTTP 动态下载启用一个 `nshpkg` 沙盒插件。
2. 篡改插件包签名后，加载器严格拦截并报错。
3. 模拟切换「无权益（DIY 免费） / 正版硬件权益 / 付费 Token 权益」三种状态，插件行为准确对应拦截与放行。

---

### PoC-4：Web 游戏双通道音频体验原型（立体声线索 + `"Stadia Save Me!"` 语音复活）

- **代码目录**：`esp32s3/commercial-PoC-4/`（单页纯前端 HTML/JS 原型，直接衔接 PoC-1 的 WebHID）

#### 2.1 技术方案

在浏览器内验证官方 Web 游戏最核心的两大硬件差异化玩法：

1. **立体声耳机线索音频（Stereo Audio Clues）**：
   - 利用 Web Audio API（`StereoPannerNode` / 双声道分离音源）与 `audioEl.setSinkId()`（引导选中 `StadiaWave Headphone`），验证左耳/右耳独立声道线索的清晰度与实时空间定位感。
2. **Game Over 语音复活（`"Stadia Save Me!"`）**：
   - 触发模拟 Game Over（3 秒倒计时），玩家按住手柄 `Assistant` 键（由 PoC-1 的 WebHID 精准捕获按下/松开）并喊出 `"Stadia Save Me!"`；
   - 浏览器通过 `getUserMedia` 采集 `StadiaWave Mic` 音频流，测试两种端侧/轻量识别方案的延迟与准确率（Chrome 原生 `Web Speech API` vs 轻量本地关键词检测 / 云端流式端点），并记录音量分贝用于联动“喊声越大护盾越厚”的节目效果。

#### 2.2 通过标准（Pass Criteria）

1. 戴上手柄 3.5mm 耳机，能明确分辨左/右耳独立线索音频，且同时按住 `Assistant` 说话时耳机音频不卡顿、不爆音（验证双 UAC 2.0 全双工在 Chrome 下的稳定性）。
2. 从按下 `Assistant` 喊出 `"Stadia Save Me!"` 到页面触发“复活特效 + 手柄强震动反馈”，端到端延迟 **≤ 1.5 秒**，连续测试 10 次触发成功率 **≥ 90%**。

---

## 3. 总监配合与停顿决策点

每项 PoC 推进过程中，遇到以下节点我会主动停下来明确告知如何配合：

1. **PoC-1 真机联调**：需要你插上 ESP32-S3 开发板与 Stadia 手柄，在 macOS（以及如有条件在 Windows）的 Chrome 中打开测试页，实测 `Assistant` / `Capture` 键值、震动与耳机/麦克风音频是否无爆音。
2. **PoC-2 物理 eFuse 烧录前确认**：虚拟 eFuse 通过后，在执行**不可逆的物理 eFuse 烧录**前必须停下来由你指定哪一片测试板并二次确认。
3. **PoC-3 权益策略拍板**：确认 DIY 免费用户的试用/提示交互形态，以及 `nshpkg` 签名公钥的保管方式。
4. **PoC-4 实景试玩体感**：需要你亲自戴上手柄 3.5mm 耳机体验立体声线索和大喊 `"Stadia Save Me!"` 的触发手感与延迟，确认是否达到“直播节目效果”标准。
