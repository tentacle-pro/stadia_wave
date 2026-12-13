# StadiaWave 商业化 PoC 进度追踪看板

> **当前状态**：`全部 4 项关键技术验证（PoC-1 ~ PoC-4）已真机验收通过！正式实施拆包计划已归档至 implementation-roadmap.md`（2026-12-13）  
> **设计文档**：[poc-plan.md](./poc-plan.md)  
> **实施纪律**：所有关键技术验证（PoC-1 ~ PoC-4）全部通过并复盘后，再拆分正式工程实施计划交由独立会话执行。

---

## 1. 关键技术验证（PoC）总览

| 编号 | 代码目录 | 验证目标 | 状态 | 需总监配合 / 当前结论 |
| :--- | :--- | :--- | :---: | :--- |
| **PoC-1** | `esp32s3/commercial-PoC-1` | Mode 1 常驻 Vendor HID `0xFF00`（`EP 0x84/0x04`）+ Chrome WebHID 读 `Assistant`/`Capture` 与震动 + 双 UAC 音频共存；**同步切换仓库 License 为 `PolyForm Noncommercial 1.0.0`** | `已通过 (macOS)` | macOS 真机全项通过（WebHID `Assistant`/`Capture`/震动 + Gamepad API 并发 + 双 UAC 2.0 `isr_gaps=0` 听感流畅）；Windows 10/11 待补测；已记录正式合入时需优化 `opus_spk_tx` 零 catchup |
| **PoC-2** | `esp32s3/commercial-PoC-2` | ESP32-S3 `eFuse HMAC_UP` 硬件防伪闭环（产线烧录 → Challenge-Response 验签 → 重刷固件不丢密钥） | `已通过（物理 eFuse 真机全通）` | 001 号样机（MAC `84:c7:bb:57:c1:74`）完成物理 `BLOCK_KEY0` (`HMAC_UP`) 烧录、读保护与擦除重刷验证，`mode=1` 硬件验签 100% 通过 |
| **PoC-3** | `esp32s3/commercial-PoC-3` | NSH `nshpkg` 沙盒签名插件加载 + 权益门控（官方硬件认证 OR 付费 License Token） | `已通过（三环真机全通）` | 001 号样机（`84:c7:bb:57:c1:74`，`054C:09CC` `0xFF00`）实测 `--entitlement hardware` 通过 `eFuse HMAC_UP (slot=0)` 验签并放行插件；`none` 拦截、`paid-token` 放行、篡改包拒载全通 |
| **PoC-4** | `esp32s3/commercial-PoC-4` | Web 游戏音频双通道原型（48kHz 立体声耳机线索 + 按住 `Assistant` 喊 `"Stadia Save Me!"` 语音复活） | `已通过（真机实景试玩全通）` | 戴 3.5mm 耳机实景全通：立体声左右耳定位精准（1600 分）、`"Stadia save me"` 复活成功率 100%（最快 1945ms 含说话时长，100% 音量护盾）、`Capture` 战报 PNG 生成正常、全程音频流畅 |

---

## 2. 阶段里程碑

- [x] **M0**：确立商业化四层护城河架构（License 分层、eFuse 防伪、`nshpkg` 插件变现、`builderclub.io` 精品买手站 + 官方 Web 游戏引流）并起草 [poc-plan.md](./poc-plan.md) 与本看板
- [x] **M1（PoC-1）**：完成 Mode 1 常驻 Vendor HID `0xFF00` 验证、Chrome WebHID 测试页真机通过，并同步提交仓库 License 切换
- [x] **M2（PoC-2）**：完成 `eFuse HMAC_UP` 虚拟与单板物理真机防伪验签闭环
- [x] **M3（PoC-3）**：完成 NSH `nshpkg` 签名插件动态加载与双轨权益门控验证
- [x] **M4（PoC-4）**：完成官方 Web 游戏核心机制（立体声线索 + `"Stadia Save Me!"` 语音复活）端到端体感验收
- [x] **M5（结项拆包）**：4 项 PoC 全部通过后，输出正式工程实施计划（Firmware 正式合入、产线工装、Companion `nshpkg` 商店、`builderclub.io` 商城与官方 Web 游戏立项）并分发给独立会话执行

---

## 3. 决策与变更日志

- **2026-12-13**：
  - 确立 `builderclub.io` 作为统一商业域名，定位升级为「硬件创客精品买手站 + 个人作品商品化体系服务 + 深度原创内容（SEO/GEO）驱动」，以 StadiaWave 为 001 号标杆产品。
  - 确定仓库 License 在 PoC-1 提交代码时同步切换为 `PolyForm Noncommercial 1.0.0`。
  - 核对 ESP32-S3 端点红线（含 EP0 共 5 IN 端点）：确认 Mode 1 单手柄模式下 `EP 0x84` 空闲，可直接分配给常驻 Vendor HID `0xFF00`；双人模式开启时 `0x84` 让渡给 P2 手柄。
  - 完成 PoC 总设计文档 [poc-plan.md](./poc-plan.md) 与本进度看板初版。
  - 完成 **PoC-1 真机验收（macOS）**：
    - 验证 Mode 1 单手柄（DS4 `bcdDevice 0x0102`）常驻 Vendor HID `0xFF00`（`EP 0x04 / 0x84`）在零 Companion 安装下，Chrome WebHID 读取 `Assistant`/`Capture`/`Stadia` 与 17 键、下发双马达震动、以及标准 Gamepad API 并发全部正常。
    - 真机排雷收获 3 项关键优化并已落地验证：① 浏览器 `getUserMedia` 必须关闭 `echoCancellation / noiseSuppression / autoGainControl` 避免同浏览器音频干扰；② `usb_hid_task` 降为 `prio 3` 且常驻 `0xFF00` 改为「变化 100Hz 瞬发 + 静止 20Hz 心跳」；③ 将 `s_mic_ring`（16KB）与编解码收发缓冲迁入内部高速 SRAM，消除 1ms Mic ISR 的 PSRAM 争抢，实现 YouTube 立体声播放 + 按住 `Assistant` 说话听感流畅（`isr_gaps=0, rb_drops=0`）。
    - 留存正式合入优化项：实测启动后 `free_internal=227835B`（内部高速 SRAM 余量充裕），合入 `stage-1_firmware` 时可将 `opus_spk_tx` 48KB 栈（及 32KB `s_spk_ring`）直接迁回内部 SRAM，并将 `rtc_endpoint.c` 每 20ms 的 `malloc/free` 改静态缓冲，把按麦期间 `enc` 从 ~15.7ms 压回 <10ms 实现零 `catchup`。
  - 完成 **PoC-2 施工与编译验证**：在 `esp32s3/commercial-PoC-2` 新增 `hw_attest` 模块（支持物理 `eFuse HMAC_UP` 硬件计算与零损耗 RAM Mock 演练双路径，严格通过 `mode` 字段区分）、复用 `0xF0` Feature Report 承载 `SWAV_CMD_ATTEST_CHALLENGE (0x0D)` 与 `SWAV_CMD_ATTEST_SET_MOCK_KEY (0x0E)`、编写 `tools/provision_efuse.py` 产线脚本（默认 `--dry-run`）与 Chrome WebHID 防伪验签台 `webhid-attest/index.html`。`idf.py build` 一次通过，等待总监实测并确认物理烧录测试板。
  - 完成 **PoC-2 真机物理验收**：001 号测试样机（`84:c7:bb:57:c1:74`）先后通过零损耗 Mock 演练（含篡改 Nonce 负向拦截）与不可逆物理 `BLOCK_KEY0` (`HMAC_UP`) 烧录、`espefuse summary` 读保护验证、擦除重刷不丢密钥及 `mode=1` 官方物理硬件 Challenge-Response 验签全通。
  - 完成 **PoC-3 施工与自动化验证**：基于 NSH `0.9.0` 在 `esp32s3/commercial-PoC-3` 构建并签发 `obs-deck-1.nshpkg`（`io.builderclub.stadiawave.obs-deck`），`nsh test` 与 `nsh verify` 通过；独立 Rust 宿主 `host-verifier` 验证 `TrustStore::verify`、篡改 1 字节拒载、`TrustStore::accept` 防回滚以及 `none` 拦截 / `paid-token` 放行全部通过，等待总监插上 001 号样机实测 `--entitlement hardware`。
  - 完成 **PoC-3 真机硬件权益验收**：001 号样机（`84:c7:bb:57:c1:74`）通过 Mode 1 常驻 `0xFF00` 接口（`054C:09CC`）完成 `eFuse HMAC_UP (slot=0)` Challenge-Response 验签并触发插件自动放行，`nshpkg` 双轨商业闭环全通。
  - 完成 **PoC-4 原型构建**：在 `esp32s3/commercial-PoC-4` 完成单页可玩 Web 游戏原型 `index.html`（集成 `WebHID 0xFF00`、`StereoPannerNode` 左右耳线索战、5s Game Over 倒计时按住 `Assistant` 喊 `"Stadia Save Me!"` 语音复活、实时延迟/成功率压测台及 `Capture` 键 PNG 战报卡），等待总监戴 3.5mm 耳机实景试玩验收。
  - 完成 **PoC-4 真机实景试玩验收 & 全阶段结项拆包**：戴手柄 3.5mm 耳机全链路跑通 48kHz 立体声辨位（1600 分）、`"Stadia save me"` 100% 语音复活触发（1945ms 含说话时长、100% 护盾）与 `Capture` 战报卡片导出。至此 4 项关键技术验证 100% 通过，正式输出 5 路并行工程实施路线图 [implementation-roadmap.md](./implementation-roadmap.md)。
