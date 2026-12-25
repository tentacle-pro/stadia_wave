# Workstream B：StadiaWave 官方产线烧录与防伪发证系统

> **状态**：`已实现并通过自动化验证`（2026-12-14）  
> **覆盖范围**：固件 `hw_attest` `batch_id` 最小扩展 + `provision_efuse.py` 量产工装 + `crates/entitlement` (`wave-entitlement`) + `services/attest-server` (`builderclub-attest-server`)

---

## 1. 四把核心密钥物理隔离规范（3.B.1）

| # | 密钥文件 | 算法 | 部署位置 | 用途 | 隔离校验 |
| :-: | :--- | :---: | :--- | :--- | :--- |
| 1 | `~/.config/stadiawave/update.secret` | Ed25519 | 本机发版 / CI | App 更新包签名 | 启动期禁止被 `attest-server` 复用 |
| 2 | `~/.config/stadiawave/builderclub-root.secret` | Ed25519 | **离线冷备** | `nsh certify` / `nsh revoke` | 启动期禁止被 `attest-server` 复用 |
| 3 | `~/.config/stadiawave/hw-master.secret` (`K_master`) | 32B 对称密钥 | 创始人冷备 + `attest-server` Secrets | 两级派生 `K_batch` 与实时验签 | 不进 Git、不上代工厂、不进客户端 |
| 4 | `~/.config/stadiawave/entitlement-issuer.secret` | Ed25519 | `attest-server` Secrets | 签发 90 天滚动 `Entitlement Token` | `ServerConfig::validate_key_isolation()` 强制校验不与 root/update 重合 |

---

## 2. 两级派生规范与跨语言黄金向量（3.B.2）

- **MAC 规范化**：小写冒号分隔 17 字符 ASCII，如 `84:c7:bb:57:c1:74`。
- **批次号规范化**：1..=8 位大写 ASCII，正则 `^[A-Z0-9][A-Z0-9_-]{0,7}$`（如 `FA2604`）。
- **一级派生**：
  $$K_{\text{batch}} = \text{HMAC-SHA256}(K_{\text{master}},\ \text{"stadiawave-batch-v1:"} \parallel \text{batch\_id})$$
- **二级派生（代工厂模式）**：
  $$K_{\text{device}} = \text{HMAC-SHA256}(K_{\text{batch}},\ \text{"stadiawave-dev-v1:"} \parallel \text{chip\_mac})$$
- **直烧派生（创始人直烧且无 `batch_id`）**：
  $$K_{\text{device}} = \text{HMAC-SHA256}(K_{\text{master}},\ \text{"stadiawave-dev-v1:"} \parallel \text{chip\_mac})$$
- **黄金测试向量**（`crates/entitlement/src/kdf.rs` 与 `esp32s3/commercial-PoC-2/tools/test_provision_efuse.py` 双向锁定）：
  - `K_master = 000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f`
  - `batch_id = "FA2604"`, `chip_mac = "84:c7:bb:57:c1:74"`, `nonce = [0xAB; 32]`
  - `K_batch = 65f67798d53a9c7780132c12266647c06f76ce0354509b9237652f40352faaa2`
  - `K_device (factory) = 022acf0a9a0bea8fa6ec8bfa64202fa8b987f52ad99305e9203941f3e32bc27a`
  - `HMAC (factory) = a35ee2a66f5a433f0d9836ba8270b6fb95ecaeaa78c917a99e6bd4a86f1a94e7`
  - `K_device (direct) = 332778c51f2646a6cf1b666ff6767946b925be208e6326cadaf188ee2fc9f089`
  - `HMAC (direct) = a73a9bc7d5a784cb074ba77cb1cc0fdd84ec18e92a5ba02504d21a5e265bb3b4`

---

## 3. 固件侧最小改动说明

- [hw_attest.h](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/hw_attest.h)：保持 `hw_attest_resp_t` 总长度 `63B` 不变，从原 `reserved[17]` 切出 Offset `46..53` 作为 `uint8_t batch_id[8]`，`reserved` 缩减为 `9B`。
- [hw_attest.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/hw_attest.c)：在 `hw_attest_compute()` 读取 `chip_mac` 后增加 3 行调用 `esp_efuse_read_block(EFUSE_BLK_USER_DATA, out->batch_id, 0, HW_ATTEST_BATCH_ID_LEN * 8)`；未烧写 `BLOCK_USR_DATA`（如 001 号样机与直烧设备）自然返回全 `0x00`。
- [usb_bridge.c](file:///Users/dio/workspace/stadia_wave/esp32s3/stage-1_firmware/main/usb_bridge.c) **零改动**：HID Feature `0xF0` 与 WinUSB `0x57/0x000D` 均直接返回完整 `63B` `hw_attest_resp_t`。
- [attest.rs](file:///Users/dio/workspace/stadia_wave/crates/adapter/src/attest.rs)：同步新增 `batch_id: [u8; 8]` 字段与 `batch_id_string()` 方法（向后兼容 46B 旧响应）。

> ⚠️ **ESP32-S3 `BLOCK_USR_DATA` RS 编码约束**：`EFUSE_BLK_USER_DATA` 采用 Reed-Solomon 编码，必须**一次性写入完整 32 字节**（前 8 字节 ASCII 右补 `0x00`，后 24 字节全 `0x00`），不可分两次局部补写。

---

## 4. 产线量产工装 CLI（`provision_efuse.py`）

文件：[esp32s3/commercial-PoC-2/tools/provision_efuse.py](file:///Users/dio/workspace/stadia_wave/esp32s3/commercial-PoC-2/tools/provision_efuse.py)

1. **创始人离线派发批次子密钥 `K_batch`（绝不泄露 `K_master`）**：
   ```bash
   python3 esp32s3/commercial-PoC-2/tools/provision_efuse.py derive-batch \
     --batch-id FA2604 --quota 1000 --factory-name Factory-Alpha \
     --entitlements obs-deck-pro \
     --k-master-file ~/.config/stadiawave/hw-master.secret \
     --out-handoff /tmp/k_batch_FA2604.secret.json \
     --out-backend-json /tmp/batch_register_FA2604.json
   ```
2. **代工厂一键烧录（固件 + `HMAC_UP` + `BLOCK_USR_DATA` + USB HID `0xF0` 回环自检）**：
   ```bash
   source esp32s3/prepare_runtime.sh
   # 默认 --dry-run；真机烧录需显式 --burn --confirm-irreversible
   python3 esp32s3/commercial-PoC-2/tools/provision_efuse.py provision \
     --port /dev/cu.usbserial-10 \
     --k-batch-file /tmp/k_batch_FA2604.secret.json \
     --batch-id FA2604 \
     --flash-firmware \
     --label-csv /tmp/labels_FA2604.csv \
     --burn --confirm-irreversible
   ```
3. **创始人直烧模式**（传入 `--k-master-file`，省略 `--batch-id` 则不烧 `BLOCK_USR_DATA`；默认通过 `--release latest` 从 GitHub Release 拉取最新官方固件并校验 SHA-256，也可指定 `--release firmware-vX.Y.Z`，或改用 `--flash-firmware` 刷本地开发构建）：
   ```bash
   uv run --with esptool --with hidapi esp32s3/commercial-PoC-2/tools/provision_efuse.py provision \
     --port /dev/cu.usbmodem4101 \
     --k-master-file ~/.config/stadiawave/hw-master.secret \
     --release latest --burn --confirm-irreversible
   ```
4. **独立真伪回环自检（`self-test`）**（注意必须使用 **`hidapi`**，不要同时安装冲突的 `hid` 包）：
   ```bash
   uv run --with hidapi esp32s3/commercial-PoC-2/tools/provision_efuse.py self-test \
     --k-master-file ~/.config/stadiawave/hw-master.secret
   ```

---

## 5. `builderclub.io` 防伪发证后端 & SWR 客户端

- **后端服务**：[services/attest-server](file:///Users/dio/workspace/stadia_wave/services/attest-server/)（Rust / Axum，附 SQLite / Cloudflare D1 兼容 DDL [migrations/0001_init.sql](file:///Users/dio/workspace/stadia_wave/services/attest-server/migrations/0001_init.sql)）
  - `POST /api/v1/attest/challenge`：签发一次性 32B 随机 Nonce（默认 120s TTL）。
  - `POST /api/v1/attest/verify`：强制校验 `status=0, mode=1` → 优先匹配 `001` 号样机（`84:c7:bb:57:c1:74`）兜底白名单（仅当无 `batch_id`）→ 否则用 `K_master` 两级实时派生 `K_device` 恒定时间验签 → 校验批次存在性、配额上限（超限自动拦截并记录偷产告警 `overproduction_alerts`）、批次冻结状态（**仅拦截未登记黑货，已激活正版设备继续享 90 天滚动刷新**）与单机吊销 → 签发 `swav1.<payload_b64>.<sig_b64>` 90 天 Ed25519 Entitlement Token。
  - `POST /api/v1/admin/batches`、`POST /api/v1/admin/batches/{batch_id}/freeze`、`PATCH /api/v1/admin/devices/{mac}`、`GET /api/v1/admin/alerts`（Bearer Token 鉴权）。
- **SWR 离线缓存与静默刷新引擎**：[crates/entitlement/src/swr.rs](file:///Users/dio/workspace/stadia_wave/crates/entitlement/src/swr.rs)
  - `SwrEntitlementClient::check_offline`：插上瞬间用内置 `entitlement-issuer.pub` 完成 **0ms 离线放行**。
  - `SwrEntitlementClient::revalidate`：按 24h 节流或手动强制刷新；成功则热更新插件列表与 90 天有效期；断网/服务不可达时保留有效缓存并返回 `StaleFallback`。

---

## 6. 本地端到端联调（`attest-server` + Companion dev app）

Companion 默认请求 **`https://api.builderclub.io`**（可通过 `SWAV_ATTEST_API_URL` 覆盖）；在「概览」页 `Stadia Wave Adapter` 标题旁，已连接适配器时显示奖章 SVG 徽章：**金色**表示后端明确验签通过（官方正版），**银色**表示未通过验签（检测中、超时、断网、非 200 或用户自烧录/未熔丝）。

1. **启动本地防伪发证后端**：
   ```bash
   SWAV_BIND_ADDR=127.0.0.1:8787 \
   SWAV_K_MASTER_FILE=~/.config/stadiawave/hw-master.secret \
   SWAV_ISSUER_SECRET_FILE=~/.config/stadiawave/entitlement-issuer.secret \
   SWAV_FORBIDDEN_ROOT_PUB_FILE=~/.config/stadiawave/builderclub-root.pub \
   SWAV_FORBIDDEN_UPDATE_PUB_FILE=~/.config/stadiawave/update.pub \
   SWAV_ADMIN_TOKEN=dev-admin-token \
   SWAV_LEDGER_PATH=./services/attest-server/data/ledger.json \
   cargo run -p builderclub-attest-server
   ```
   *(若尚未生成 `entitlement-issuer.secret`，可先执行 `nsh keygen ~/.config/stadiawave/entitlement-issuer`；`SWAV_FORBIDDEN_*` 仅测直烧板时可选。)*

2. **打包并以环境变量直启 dev Companion**（避免 `open "$bundle"` 经 LaunchServices 丢失环境变量）：
   ```bash
   WAVE_PACKAGE_ONLY=1 ./scripts/run-companion.sh
   SWAV_ATTEST_API_URL=http://127.0.0.1:8787 \
     "target/debug/Wave Companion.app/Contents/MacOS/wave-companion"
   ```

---

## 7. 上线部署到 `https://api.builderclub.io`（Cloudflare Workers + D1 + R2）

生产防伪发证与多业务网关独立托管在私有仓库 **`tentacle-pro/builderclub-api`**（本地路径 `~/workspace/builderclub-api`，TypeScript + Hono + D1 + R2），与本仓库 `crates/entitlement` / `provision_efuse.py` 共享逐字节一致的 KDF 黄金测试向量，且使用 D1 `challenges` 表原子防重放（适配 Workers 多 isolate）。

```bash
cd ~/workspace/builderclub-api

# 1. 登录 Cloudflare 并创建 D1 数据库，将输出的 database_id 填入 wrangler.toml
wrangler d1 create builderclub-api-db

# 2. 创建社区游戏静态包 R2 Bucket（如暂不启用游戏上传可跳过）
wrangler r2 bucket create builderclub-games

# 3. 执行远程 D1 迁移（0001_init.sql + 0002_games.sql）
pnpm run d1:migrate:remote

# 4. 注入生产 Secrets（严禁写入 wrangler.toml 或提交 Git）
wrangler secret put SWAV_K_MASTER
wrangler secret put SWAV_ISSUER_SECRET
wrangler secret put SWAV_ADMIN_TOKEN
# 可选：四把密钥隔离校验与 001 号样机兜底白名单
wrangler secret put SWAV_FORBIDDEN_ROOT_PUB
wrangler secret put SWAV_FORBIDDEN_UPDATE_PUB
wrangler secret put SWAV_LEGACY_PROTO_001_KEY_HEX

# 5. 取消 wrangler.toml 中 routes 注释（api. / play. / preview. builderclub.io）并部署
pnpm run deploy

# 6. 验证线上健康检查（返回 {"status":"ok","service":"builderclub-api",...}）
curl -sS https://api.builderclub.io/healthz
```

> **安全建议**：在 Cloudflare Dashboard → Zero Trust Access 中为 `api.builderclub.io/admin/*` 配置免费的邮箱 OTP 策略，与 `SWAV_ADMIN_TOKEN` 形成双层防护。部署完成后，Companion **无需修改代码**即可直连 `https://api.builderclub.io` 点亮金色正版奖章。
