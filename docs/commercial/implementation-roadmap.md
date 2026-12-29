# StadiaWave 商业化正式实施路线图与拆包手册（Implementation Roadmap）

> **文档状态**：`PoC-1 ~ PoC-4 全部真机验收通过，正式进入多线并行工程交付阶段`（2026-12-13）  
> **关联文档**：[poc-plan.md](./poc-plan.md) · [poc-progress.md](./poc-progress.md)  
> **定位说明**：本文档供产品总监 / 项目总监直接拆包，**每条 Workstream 均可直接复制文末 Kickoff Prompt 开启一个独立的新智能体会话并行实施**。

---

## 1. PoC 阶段总结复盘（2026-12-13）

一天之内跑通 4 项定生死的关键技术验证，并完成首台硬件防伪样机（`#001 · MAC 84:c7:bb:57:c1:74`）的真实熔丝烧录与全链路试玩：

| 验证项 | 验证核心问题 | 实测结果与关键数据 | 已沉淀资产 |
| :--- | :--- | :--- | :--- |
| **PoC-1** | Mode 1 单手柄常驻 Vendor HID `0xFF00` 与双 UAC 2.0 音频共存 | ✅ **macOS 全通**：Gamepad API + WebHID 17 键（`Assistant`/`Capture`/`Stadia`）+ 震动 + 立体声 + PTT 麦克风全部并发，`isr_gaps=0, rb_drops=0`；启动后内部高速 SRAM 仍余 **`227,835 B`**；同步完成仓库 License 切换为 **`PolyForm Noncommercial 1.0.0`** | `esp32s3/commercial-PoC-1/`、`LICENSE` |
| **PoC-2** | ESP32-S3 `eFuse HMAC_UP` 物理防伪与擦除生存能力 | ✅ **真机熔丝全通**：001 号样机烧录 `BLOCK_KEY0`（读保护锁死），`idf.py erase-flash` 擦除重刷后密钥依然存在，WebHID `0xF0` Challenge-Response `mode=1` 验签 100% 通过，篡改 Nonce 负向拦截 100% 通过 | `esp32s3/commercial-PoC-2/`（`hw_attest.{h,c}` + `provision_efuse.py`） |
| **PoC-3** | NSH `0.9.0` `.nshpkg` 沙盒签名与双轨权益门控 | ✅ **三环全通**：`nsh publish/verify` 签发 `obs-deck-1.nshpkg`；Rust `TrustStore::verify` 验签、篡改 1 字节拒载、`TrustStore::accept` 防回滚全通；现场连接 001 号样机通过 `--entitlement hardware` 完成 `eFuse HMAC_UP` 验签自动放行 | `esp32s3/commercial-PoC-3/`（`plugin/` + `host-verifier/`） |
| **PoC-4** | 官方 Web 游戏双通道音频体验原型 | ✅ **实景试玩全通**：戴手柄 3.5mm 耳机精准区分左右声道线索（1600 分），按住 `Assistant` 喊 `"Stadia Save Me!"` 触发 **100% 复活（1945 ms 含说话时长，100% 护盾）**，`Capture` 键一键生成高光战报 PNG | `esp32s3/commercial-PoC-4/`（`index.html`） |

---

## 2. 必须传递给后续所有工程会话的 5 条铁血避坑经验

1. **ESP32-S3 USB 5 IN 端点红线与模式让渡**：
   - DWC2 OTG 含 `EP0` 最多只有 **5 个 IN 端点**（`0x81, 0x82, 0x83, 0x84`）。
   - Mode 1 单手柄（DS4 `bcdDevice 0x0102` / XInput `bcdDevice 0x0117`）下 `EP 0x84` 分配给常驻 `0xFF00`；一旦开启双人模式（Dual P1+P2），`0x84` 必须自动让渡给 P2 手柄。
2. **消除音频 `catchup` 的内部 SRAM 布局（已测出 `227KB` 富余）**：
   - 将 `s_mic_ring`（16KB）移入内部 SRAM 后，`isr_gaps` 归零但按麦期间 `opus_spk_tx` 编码仍偶发 `enc=15.7ms`（因 48KB 编码器栈仍在 PSRAM 上，与 `rtc_endpoint.c` 每 20ms 两次 `malloc/free` 争抢总线）。
   - **正式合入时必须一并做完**：将 `opus_spk_tx` 48KB 栈迁入内部 SRAM（`xTaskCreatePinnedToCore`），把 `rtc_endpoint.c` 收发缓冲改为静态分配，将编码耗时压回 `<10ms` 实现全天候零 `catchup`。
3. **浏览器 `getUserMedia` 必须关掉 Chrome 音频前处理**：
   - 在任何 Web 游戏或 Web 端使用 `StadiaWave Mic` 时，**务必显式设置 `{ echoCancellation: false, noiseSuppression: false, autoGainControl: false }`**，否则 Chrome 的 AEC 会导致同一浏览器内的音乐/游戏输出音频间隔性卡顿。
4. **生产安全红线（绝对不能合入生产固件）**：
   - **生产固件必须移除 `SWAV_CMD_ATTEST_SET_MOCK_KEY (0x0E)` 与 RAM Mock 分支**，线上权益系统只认 `HW_ATTEST_MODE_EFUSE_HW (1)`。
   - 严禁把产线 `devices_db.json` 和 NSH 签名私钥 `*.secret` 提交进任何 Git 仓库。
5. **Web 游戏语音复活延迟优化（`1945ms` → `< 500ms`）**：
   - Chrome `webkitSpeechRecognition` 受说话句长与云端往返影响通常在 `1.5s ~ 2.0s`。正式版 `play.builderclub.io` 应支持 **语音预热（Game Over 前提前挂起流）** 或接入 **轻量端侧关键词检测（WASM KWS / VAD + 能量阈值双判定）**，实现喊出瞬间 `< 500ms` 爆炸复活。

---

## 3. 五大并行工程工作流（Workstreams A ~ E）

建议按 **`A & B（硬件底座） → C（软件变现） ↔ E（引爆内容） → D（商业承接）`** 的节奏启动，其中 `A/B` 可立刻并发，`C/D/E` 可高度并行。

### Workstream A：生产固件 v2.0 正式合入与双平台收口（✅ 已实施完成）
- **作用域**：`esp32s3/stage-1_firmware/` + `crates/adapter/` + `docs/esp32-modes-and-protocol.md`
- **依赖**：无（基于 PoC-1、PoC-2 成果直接合入主线）
- **核心交付与验收**：
  1. 合入 Mode 1 单手柄常驻 Vendor HID `0xFF00`（`EP 0x04 / 0x84`，变化 100Hz 瞬发 + 静止 20Hz 心跳），并补齐 **Windows 10/11 真机实测**（验证 `XInput + hidusb.sys` 免驱与 Chrome WebHID 读取 `Assistant`/`Capture`/震动）。
  2. 完成内部 SRAM 全量优化（`s_mic_ring`、`opus_spk_tx` 栈、静态缓冲 `rtc_endpoint.c`），5 分钟连续全双工高压测试 `Audio glitch 5s` 报 `catchup=0, rb_drops=0, isr_gaps=0`。
  3. 正式合入生产版 `hw_attest.{h,c}`（**剥离 `0x0E` Mock 后门**，仅保留 `eFuse HMAC_UP` 硬件计算）。
  4. `crates/adapter` 新增官方硬件 Challenge-Response 探测接口，供 Companion 与固件向导调用；同步更新 `docs/esp32-modes-and-protocol.md`。

> **可直接复制的新会话 Kickoff Prompt（Workstream A）**：
> ```text
> 请作为固件与 USB 驱动工程会话，先阅读 docs/commercial/implementation-roadmap.md 的 Workstream A 与第 2 节避坑清单，再参考 esp32s3/commercial-PoC-1 和 esp32s3/commercial-PoC-2 的已验证实现，完成以下任务：
> 1. 将 Mode 1 单手柄常驻 Vendor HID 0xFF00（变化 100Hz + 空闲 20Hz）与内部 SRAM 零 catchup 优化（s_mic_ring、opus_spk_tx 栈、rtc_endpoint 静态缓冲）合入 esp32s3/stage-1_firmware；
> 2. 合入生产级 hw_attest（仅保留物理 eFuse HMAC_UP，移除 0x0E Mock 后门）；
> 3. 在 crates/adapter 中新增 Challenge-Response 验签原语；
> 4. 编译固件与 cargo check/test 全通后停下来，列出 macOS + Windows 10/11 真机验收清单。
> ```

---

### Workstream B：产线批量烧录工装 & `builderclub.io` 硬件防伪发证后端（✅ 已实施完成）
- **作用域**：产线烧录工具（升级 [esp32s3/commercial-PoC-2/tools/provision_efuse.py](../../esp32s3/commercial-PoC-2/tools/provision_efuse.py)）+ 共享核心库 [crates/entitlement](../../crates/entitlement/) + `builderclub.io` Auth/Attestation API [services/attest-server](../../services/attest-server/)（详见 [workstream-b-provisioning-and-attest.md](./workstream-b-provisioning-and-attest.md)）
- **依赖**：Workstream A 生产固件二进制产出（已完成 `hw_attest_resp_t` `batch_id[8]` 最小扩展）

#### 3.B.1 四把核心密钥物理隔离规范（严禁混用）

统一存放在本机 `~/.config/stadiawave/`（目录 `chmod 700`，私钥 `chmod 600`，**严禁提交进任何 Git 仓库**）：

| # | 文件路径 / 名称 | 算法类型 | 存放位置 | 核心职责 | 安全红线 |
| :-: | :--- | :---: | :--- | :--- | :--- |
| 1 | **`~/.config/stadiawave/update.secret`** *(已有)* | Ed25519（非对称） | 本机发版环境 / CI Secrets | 签名 NSH 桌面端 App 自动更新包（`latest.json` / `.nshpkg`） | 仅用于 App 发版升级 |
| 2 | **`~/.config/stadiawave/builderclub-root.secret`** | Ed25519（非对称） | **离线冷备份**（加密 U 盘 / 个人密码库） | 仅用于签发 NSH Release Key 证书（`nsh certify`）和插件吊销列表（`nsh revoke`） | **绝不上产线电脑、绝不上后端服务器**；App 端仅内置其公钥 `builderclub-root.pub` |
| 3 | **`~/.config/stadiawave/hw-master.secret`（`K_master`）** | 32B 对称主密钥（HMAC-KDF） | **创始人离线冷备** + **`builderclub.io` 后端 Secrets** | 用于按批次派生代工厂子密钥 `K_batch`，以及在后端两级实时重算 `K_device` 验签 | **绝不直接交给代工厂、绝不进客户端 App**；后端零硬件密钥库 |
| 4 | **`~/.config/stadiawave/entitlement-issuer.secret`** | Ed25519（非对称） | **`builderclub.io` 后端 Secrets** | 为通过硬件验签或已购插件的用户签发离线 `Entitlement Token` | 严禁泄露；App 端仅内置其公钥 `entitlement-issuer.pub` 用于断网离线验签 |

**本机标准生成命令参考**：

```bash
mkdir -p ~/.config/stadiawave && chmod 700 ~/.config/stadiawave
nsh keygen ~/.config/stadiawave/builderclub-root
openssl rand -hex 32 > ~/.config/stadiawave/hw-master.secret
nsh keygen ~/.config/stadiawave/entitlement-issuer
chmod 600 ~/.config/stadiawave/*.secret
```

> **工程兼容备忘**：对于 PoC-2 期间已用纯随机 `K_device` 烧录的测试样机（`001 号 · MAC 84:c7:bb:57:c1:74`），后端需在验签链路中保留一条「创始测试机兜底白名单」记录，赋予其正式正版硬件权益。

#### 3.B.2 代工厂量产防内鬼架构：两级派生（`K_master` → `K_batch` → `K_device`）与配额吊销

为避免将来大批量委托芯片原厂 / 代工厂执行一体化烧录时泄露 `K_master`，采用**两级派生 + 批次配额封顶**机制：

1. **按单派发批次子密钥 `K_batch`**：每下一笔代工订单（例如 A 厂批次 `batch_id = "FA2604"`，下单 `1,000` 台），创始人在本地用 `K_master` 算出该批次专属密钥，**仅将 `(K_batch, "FA2604")` 交给该厂烧录工装**：
   $$K_{\text{batch}} = \text{HMAC-SHA256}(K_{\text{master}},\ \text{"stadiawave-batch-v1:"} \parallel \text{batch\_id})$$
2. **代工厂离线烧录芯片**：
   - 工装用 `K_batch` 派生一机一密并烧入硬件读保护槽位 `BLOCK_KEY0 (HMAC_UP)`：
     $$K_{\text{device}} = \text{HMAC-SHA256}(K_{\text{batch}},\ \text{"stadiawave-dev-v1:"} \parallel \text{chip\_mac})$$
   - 同时将 8 字节明文 `batch_id`（如 `"FA2604\0\0"`）写入 ESP32-S3 空闲的 **`eFuse BLOCK_USR_DATA`**（一次写入、重刷固件不丢失）。
3. **后端验签、防偷产与一键吊销**：
   - 芯片验签响应携带 `(chip_mac, batch_id, device_hmac)`（若 `batch_id` 为空，则按直接 `K_master` 派生或 `001 号` 兜底白名单处理）；
   - **配额封顶抓偷产**：后端台账记录 `FA2604` 配额为 `1000`。一旦该批次激活的不同 `chip_mac` 超过 `1000`，第 `1001` 台自动拦截并触发偷产告警；
   - **精准冻结黑货**：若发现某批次密钥泄露或工厂违规私产，后端一键冻结该 `batch_id` 的**新设备激活**（已售出的合法激活用户继续走 90 天滚动刷新不受影响，所有未登记黑货彻底作废），而 `K_master` 与其他工厂批次毫发无损。

#### 3.B.3 权益动态刷新与离线缓存机制（Stale-While-Revalidate）

1. **插上瞬间 0ms 离线放行**：Companion 检测到适配器插入（读出 `chip_mac`）→ 立即使用内置 `entitlement-issuer.pub` 校验本地缓存的 `Entitlement Token`（包含 `mac`、权益插件列表 `["obs-deck-pro", "roadshow-pack", ...]`、`issued_at`、**90 天滚动 `expires_at`**）→ 验签通过直接解锁插件，发布会/飞行等无网环境照常可用。
2. **后台静默联网热更新**：放行的同时，Companion 在后台静默向 `builderclub.io` 发起一次 Challenge-Response（按「每次插拔 / 每 24 小时」节流，UI 保留手动「刷新权益」按钮）。
3. **动态增减即时生效**：后端按 `K_master` 两级派生验证硬件真伪后，查询轻量的**无密钥设备元数据表**（`mac → sku / batch_id / revoked`）+ 订单权益，签发最新列表的 `Entitlement Token` 返回 → App 验签覆盖本地缓存，自动续期 90 天并即时热解锁新空投或新购买的插件包。

- **核心交付与验收**：
  1. 一体化产线烧录 CLI：支持两种模式——① 创始人/小批直烧（`K_master`），② 代工厂受限烧录（仅传入 `K_batch` + `batch_id`）；插上一片空白 ESP32-S3 → 自动烧录官方固件 v2.0 → 读 `chip_mac` → 派生 `K_device` → 烧写 `BLOCK_KEY0 (HMAC_UP)` + 写 `BLOCK_USR_DATA (batch_id)` → 立刻通过 USB HID `0xF0` 跑一次自检验签 → 登记无密钥批次台账并打印序列号标签（贴盒内卡片）。
  2. `builderclub.io` 验签与发证服务：提供 `POST /api/v1/attest/challenge`、`POST /api/v1/attest/verify`（支持 `batch_id` 两级 KDF 验签 + `001 号` 遗留测试机兜底白名单 + 批次配额封顶与冻结开关 + Ed25519 90 天滚动 `Entitlement Token` 签发，严禁存储批量设备私钥）。

> **可直接复制的新会话 Kickoff Prompt（Workstream B）**：
> ```text
> 请阅读 docs/commercial/implementation-roadmap.md 的 Workstream B（含 3.B.1 四把密钥隔离规范、3.B.2 两级派生 K_batch 防内鬼与配额吊销、3.B.3 SWR 权益刷新机制）以及 esp32s3/commercial-PoC-2/tools/provision_efuse.py，设计和实现 StadiaWave 官方产线一体化烧录与防伪发证系统：
> 1. 将 provision_efuse.py 升级为量产工装脚本：支持传入 K_BATCH + BATCH_ID 进行两级派生烧录（同时将 batch_id 写入 eFuse BLOCK_USR_DATA，并支持创始人直烧模式）、固件+eFuse 一键烧录、USB HID 0xF0 上电回环自检，并输出无密钥批次台账；
> 2. 如固件侧需要随 0xF0 响应携带 BLOCK_USR_DATA 中的 batch_id（当前 63B hw_attest_resp_t 还有 17B reserved），请明确说明其最小改动；
> 3. 构建轻量防伪发证后端（Rust/Axum 或 Cloudflare Workers + D1）：用 K_MASTER 实时两级派生验签（零硬件密钥存储，保留 001 号样机 84:c7:bb:57:c1:74 兜底白名单）、校验批次配额上限与冻结状态，并用独立的 entitlement-issuer.secret（绝不复用 builderclub-root.secret 或 update.secret）签发含 90 天有效期与插件列表的 Ed25519 Entitlement Token，支持客户端 Stale-While-Revalidate 静默刷新并附带完整集成测试。
> ```

---

### Workstream C：`Wave Companion` `nshpkg` 商业插件宿主 + 两大旗舰私有插件包（🚧 阶段 1 迭代中：底座 + `Presenter Pro v1.1`）
- **作用域**：`apps/companion/`（开源底座：集成插件加载器、基础遥控常驻 + 场景增强/覆盖层与权益校验接口）+ **私有仓库 `stadiawave-plugins-pro`**（闭源商业插件：`Presenter Pro v1.1` 叠加覆盖模型 + `L1 + B/A/X/Y` 四槽位定向切换，待真机体验后再推进 `OBS Deck Pro`；详细规格见 [presenter-pro-spec.md](./presenter-pro-spec.md)）
- **依赖**：Workstream A（✅ 已完成，硬件验签原语）、Workstream B（✅ 已完成，`crates/entitlement`、`services/attest-server` 及 App 内正版/社区版图标区分）

#### 3.C.1 互斥场景插件激活模型（Active Profile Radio Model）

将「基础遥控」「OBS Deck Pro」「Presenter Pro」设计为**两层所有权边界**，避免按键冲突与直播/路演现场误触：

1. **全局底座层（不互斥，永远由 Companion 托管）**：适配器连接/断连、正版/社区版身份校验与图标展示、设备模式管理。
2. **互斥场景层（Radio 单选，同一时间仅 1 个激活）**：
   - **`基础遥控`**（内置开源）：挂载原有的自定义按键映射、AI 编排规则与 Vibe Coding 语音；
   - **`OBS Deck Pro`**（私有 `.nshpkg`）：激活后独占全部 17 个按键（含场景切换、`Y` 键切镜及按需接管 `Assistant`/`Capture`）；
   - **`Presenter Pro`**（私有 `.nshpkg`）：激活后独占全部 17 个按键（含 `Y` 键联动本机播放器播放产品视频后切回 PPT 等复杂流程）。
3. **切换护栏与快捷入口**：
   - 切换激活场景时**必须自动清空/释放上一场景持有的硬件键鼠租约（scoped key-lease）**，防止卡键，并触发**手柄短震**确认切换成功；
   - 在系统菜单栏托盘提供快捷单选列表，无需打开主窗口即可 1 秒在 `基础遥控 / OBS Deck Pro / Presenter Pro` 之间切换。

#### 3.C.2 商业权益分级与“假免费、真门控”限免策略

- **正版适配器（Official Hardware）**：**永久免费解锁全部商业插件包**（UI 展示官方正版徽章与永久全免标识）。
- **社区版 DIY 设备（Community DIY）**：正式商业模式为线上购买，**现阶段「限时免费体验（`community_promo`）」**，待接入 Stripe 支付系统后正式切换售卖。
- **工程红线（严禁跳过门控）**：限免期**绝不在代码里关闭或绕过 Entitlement Gate**；社区版同样走完整的 `.nshpkg` 签名验真与权益门控链路——通过后端/策略签发带期限的 `community_promo` 权益凭证，并在插件卡片显著标注「限时免费体验中（正式版需购买 · 官方正版硬件永久全免）」。未来接入 Stripe 时只需关闭 `promo` 开关并开启订单发证，**客户端零紧急发版即可无缝开售**。

- **核心交付与验收**：
  1. `Wave Companion` 开源端：内嵌 `nsh-package 0.9.0` `TrustStore`（信任 `builderclub-root.pub`）、复用 `crates/entitlement` 完成本地离线 `Entitlement Token` 校验与双轨门控（`OfficialHardware` 永久全免 / `PaidLicense` 已购 / `CommunityPromo` 限免体验 / 无权益拦截）；落地「互斥场景单选切换 + 释放 key-lease + 短震确认 + 托盘快捷切换」。
  2. **旗舰插件 #1 · `OBS Deck Pro`（私有 `.nshpkg`）**：手柄秒变无线 Stream Deck——*具体交互与功能细节在 Workstream C 独立会话中与总监对齐拍板后再编码*。
  3. **旗舰插件 #2 · `Presenter Pro`（私有 `.nshpkg`）**：无线演讲与路演遥控（支持如 `Y` 键播视频回 PPT 等独占编排）——*具体交互与功能细节在 Workstream C 独立会话中与总监对齐拍板后再编码*。

> **可直接复制的新会话 Kickoff Prompt（Workstream C）**：
> ```text
> 请阅读 docs/commercial/implementation-roadmap.md 的 Workstream C（含 3.C.1 互斥场景插件激活模型与 3.C.2 “假免费、真门控”限免策略）、crates/entitlement 以及 esp32s3/commercial-PoC-3。Workstream A 与 B 已全部完成（App 已具备正版/社区版图标区分）。请分阶段推进以下工作：
> 1. 先与我对齐 OBS Deck Pro 与 Presenter Pro 两款商业插件的具体功能细节、按键分配与沙盒权限声明，确认后再动手；
> 2. 在 apps/companion 中接入 nsh-package 0.9.0 TrustStore、双轨 Entitlement Gate（正版适配器永久免费解锁全部商业插件；社区版走完整门控并以 community_promo 限免态运行，预留未来切换 Stripe 付费开关，UI 明确区分正版/限免标识），以及「基础遥控 / OBS Deck Pro / Presenter Pro」互斥单选切换（切换时自动释放 key-lease + 短震确认 + 托盘菜单快捷切换），保持 cargo check / clippy / test 全绿；
> 3. 在私有仓库 stadiawave-plugins-pro 实现上述两款 .nshpkg 商业插件及自动化测试，确保门控与无权益引导 builderclub.io/store 链路完整可用。
> ```

---

### Workstream D：`builderclub.io` 精品硬件买手站 & SEO/GEO 内容体系
- **作用域**：`builderclub.io` 独立电商与内容站（独立 Web 仓库，基于 Shopify Headless / Next.js + Stripe / 微信支付宝收单）
- **依赖**：Workstream B（硬件激活与会员体系对齐）
- **核心交付与验收**：
  1. **工业级买手站主页与详情页**：以 `StadiaWave Adapter` 为 SKU #001（含“官方成品适配器”与“官方适配器 + 精选 Stadia 手柄 + OBS/路演插件礼盒”两个梯度 SKU），重点展示工业外壳质感、48kHz 实测指标、1 年质保与在线 OTA 体系。
  2. **开箱激活与 DIY 购买双入口**：支持输入盒内序列号（或直接拉起 Companion 本地激活）绑定 `builderclub.io` 账号；同时提供 `$9.9-$19.9` 纯 `nshpkg` 插件购买页服务 DIY 玩家。
  3. **创客选品合作页 + SEO/GEO 原创技术专栏**：上线《How We Emulated Stadia Cloud on a $5 ESP32-S3》、《Always-On WebHID + Dual UAC 2.0 Without Drivers》等硬核深度长文，抢占 Google 与 AI 搜索引流入口。

> **可直接复制的新会话 Kickoff Prompt（Workstream D）**：
> ```text
> 请阅读 docs/commercial/implementation-roadmap.md 的 Workstream D，为 builderclub.io 设计并搭建独立电商与内容站 MVP：
> 1. 工业级品牌视觉体系（对标 Teenage Engineering / Framework 的极简硬件美学）；
> 2. StadiaWave SKU #001 商业落地页、创客精品买手选品展示区、与 nshpkg 商业插件商店；
> 3. 硬件序列号激活绑定页 + 2 篇高权威中英文 SEO/GEO 技术解析文章模板。
> ```

---

### Workstream E：首发官方出品级 Web 游戏（`play.builderclub.io`）& 主播/演讲者种子计划
- **作用域**：`play.builderclub.io` 独立 Web 游戏仓库（基于 PoC-4 升级）
- **依赖**：Workstream A（正式版固件 WebHID 支持）
- **核心交付与验收**：
  1. 将 PoC-4 升级为画面精致、音效饱满的正式首发小游戏（**《SONIC RESCUE》** 或 **语音咒语 Roguelike**）：
     - 无适配器也可用键盘+普通麦试玩基础模式；**插上 StadiaWave 立刻亮起“硬件完全体徽章”，解锁真立体声盲听关卡、双马达心跳震动与无延迟 `Assistant / Capture` 联动**。
  2. **语音复活优化**：加入端侧快速音量峰值+短词 KWS 预检，把 `"Stadia Save Me!"` 触发压到 `< 500ms`，并支持生成带 `play.builderclub.io` 二维码与声音波形的 10 秒 GIF/PNG 战报图一键分享。
  3. **主播/演讲者传播礼盒**：准备首批 20 套种子评测盒（¥50 新手柄 + 定制外壳适配器 + `OBS Deck Pro` / `Roadshow Pro` 激活卡），定向寄送 B站/YouTube 游戏主播与科技演讲博主发起 `"Stadia Save Me!"` 挑战赛。

> **可直接复制的新会话 Kickoff Prompt（Workstream E）**：
> ```text
> 请阅读 docs/commercial/implementation-roadmap.md 的 Workstream E 与 esp32s3/commercial-PoC-4/index.html，基于 PoC-4 原型打造面向全球玩家与直播主的正式版 Web 游戏（play.builderclub.io）：
> 1. 升级视觉表现、多层声场（Web Audio 3D/双耳定位）关卡与“键盘试玩 -> 插上 StadiaWave 解锁完全体”转化漏斗；
> 2. 结合端侧 VAD/KWS 优化 "Stadia Save Me!" 语音复活延迟至 500ms 级别；
> 3. 完善 Capture 键高光战报卡导出与全球排行榜接入。
> ```
