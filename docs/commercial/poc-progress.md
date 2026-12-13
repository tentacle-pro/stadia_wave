# StadiaWave 商业化 PoC 进度追踪看板

> **当前状态**：`文档已起草，待总监审阅拍板后启动 PoC-1`（2026-12-13）  
> **设计文档**：[poc-plan.md](./poc-plan.md)  
> **实施纪律**：所有关键技术验证（PoC-1 ~ PoC-4）全部通过并复盘后，再拆分正式工程实施计划交由独立会话执行。

---

## 1. 关键技术验证（PoC）总览

| 编号 | 代码目录 | 验证目标 | 状态 | 需总监配合 / 当前结论 |
| :--- | :--- | :--- | :---: | :--- |
| **PoC-1** | `esp32s3/commercial-PoC-1` | Mode 1 常驻 Vendor HID `0xFF00`（`EP 0x84/0x04`）+ Chrome WebHID 读 `Assistant`/`Capture` 与震动 + 双 UAC 音频共存；**同步切换仓库 License 为 `PolyForm Noncommercial 1.0.0`** | `待启动` | 待审阅方案后开工；实测需真机插拔 + Chrome（macOS / Windows）验收 |
| **PoC-2** | `esp32s3/commercial-PoC-2` | ESP32-S3 `eFuse HMAC_UP` 硬件防伪闭环（产线烧录 → Challenge-Response 验签 → 重刷固件不丢密钥） | `未开始` | 虚拟 eFuse 验证完成后，物理烧录前需总监指定 1 片测试板二次确认 |
| **PoC-3** | `esp32s3/commercial-PoC-3` | NSH `nshpkg` 沙盒签名插件加载 + 权益门控（官方硬件认证 OR 付费 License Token） | `未开始` | 待 PoC-2 确定权益数据结构后启动 |
| **PoC-4** | `esp32s3/commercial-PoC-4` | Web 游戏音频双通道原型（48kHz 立体声耳机线索 + 按住 `Assistant` 喊 `"Stadia Save Me!"` 语音复活） | `未开始` | 依赖 PoC-1 WebHID 通道；需总监戴 3.5mm 耳机实测体感与识别延迟 |

---

## 2. 阶段里程碑

- [x] **M0**：确立商业化四层护城河架构（License 分层、eFuse 防伪、`nshpkg` 插件变现、`builderclub.io` 精品买手站 + 官方 Web 游戏引流）并起草 [poc-plan.md](./poc-plan.md) 与本看板
- [ ] **M1（PoC-1）**：完成 Mode 1 常驻 Vendor HID `0xFF00` 验证、Chrome WebHID 测试页真机通过，并同步提交仓库 License 切换
- [ ] **M2（PoC-2）**：完成 `eFuse HMAC_UP` 虚拟与单板物理真机防伪验签闭环
- [ ] **M3（PoC-3）**：完成 NSH `nshpkg` 签名插件动态加载与双轨权益门控验证
- [ ] **M4（PoC-4）**：完成官方 Web 游戏核心机制（立体声线索 + `"Stadia Save Me!"` 语音复活）端到端体感验收
- [ ] **M5（结项拆包）**：4 项 PoC 全部通过后，输出正式工程实施计划（Firmware 正式合入、产线工装、Companion `nshpkg` 商店、`builderclub.io` 商城与官方 Web 游戏立项）并分发给独立会话执行

---

## 3. 决策与变更日志

- **2026-12-13**：
  - 确立 `builderclub.io` 作为统一商业域名，定位升级为「硬件创客精品买手站 + 个人作品商品化体系服务 + 深度原创内容（SEO/GEO）驱动」，以 StadiaWave 为 001 号标杆产品。
  - 确定仓库 License 在 PoC-1 提交代码时同步切换为 `PolyForm Noncommercial 1.0.0`。
  - 核对 ESP32-S3 端点红线（含 EP0 共 5 IN 端点）：确认 Mode 1 单手柄模式下 `EP 0x84` 空闲，可直接分配给常驻 Vendor HID `0xFF00`；双人模式开启时 `0x84` 让渡给 P2 手柄。
  - 完成 PoC 总设计文档 [poc-plan.md](./poc-plan.md) 与本进度看板初版。
