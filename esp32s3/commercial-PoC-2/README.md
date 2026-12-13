# Commercial PoC-2: ESP32-S3 `eFuse HMAC_UP` 硬件防伪闭环

本目录为独立关键技术验证工程（基于 PoC-1 复制并增加 `hw_attest` 模块），验证 **ESP32-S3 `eFuse HMAC_UP` 硬件防伪** 全链路：
- `tools/provision_efuse.py`：产线工装烧录与 `devices_db.json` 记录工具（默认 `--dry-run` 零物理损耗）；
- `main/hw_attest.{h,c}`：读取芯片唯一 MAC，调用 `esp_hmac_calculate(HMAC_KEY0, ...)` 计算挑战签名（物理槽位未烧录时支持零损耗 RAM Mock 模式演练，且响应体严格区分 `EFUSE_HW=1` 与 `MOCK_SW=2`）；
- `0xF0` Feature Report 协议复用：
  - `SWAV + 0x0D + slot(1B) + nonce(32B)`：触发硬件 HMAC 签名，随后通过 `GET_REPORT(0xF0)` 读取 63B 响应；
  - `SWAV + 0x0E + enable(1B) + key(32B)`：设置/清除零损耗演练用 RAM Mock 密钥；
- `webhid-attest/index.html`：浏览器端免装驱动防伪验签控制台（支持正向验签与篡改 Nonce 负向拦截测试）。

详细设计与验收标准见 [docs/commercial/poc-plan.md](../../docs/commercial/poc-plan.md)。

## 1. 编译与烧录

```bash
source esp32s3/prepare_runtime.sh
cd esp32s3/commercial-PoC-2
idf.py build
idf.py flash
```

## 2. 阶段 A：零损耗演练（不烧物理 eFuse）

```bash
python3 -m http.server 8766 -d esp32s3/commercial-PoC-2/webhid-attest
```

在 Chrome 打开 `http://localhost:8766`：
1. 点击 **「1. 连接适配器 (0xFF00)」**；
2. 点击 **「2A. 注入 RAM Mock 密钥（零损耗）」**；
3. 点击 **「3. 发起 Challenge-Response 验签」** -> 应显示 `PASS (Mock Drill)` 且读取到真实芯片 MAC；
4. 点击 **「4. 篡改 Nonce 负向测试」** -> 应显示 `REJECTED (符合预期)`。

## 3. 阶段 B：物理 eFuse 单板真机烧录（⚠️ 不可逆，仅限指定测试板）

> ⚠️ **警告**：`--burn` 会永久写入选定测试板的 `BLOCK_KEY0` 并开启硬件读保护，密钥永久不可读出、重刷固件不会丢失。

```bash
source esp32s3/prepare_runtime.sh
python3 esp32s3/commercial-PoC-2/tools/provision_efuse.py --burn --port /dev/cu.usbserial-XXX --slot 0 --confirm-irreversible
```

随后验证：
1. 运行 `python -m espefuse --chip esp32s3 -p /dev/cu.usbserial-XXX summary`，确认 `BLOCK_KEY0` 显示 `HMAC_UP` 且读保护生效；
2. 在 WebHID 验签台点击 **「2B. 清除 Mock」**，填入 `tools/devices_db.json` 中的 `key_hex`，点击 **「3. 发起 Challenge-Response 验签」** -> 应显示 `1 · Hardware eFuse HMAC_UP` 与 `PASS · 正版硬件身份确认`；
3. 彻底擦除 Flash（`idf.py erase-flash && idf.py flash`）后再次验签，应依然 100% 通过。
