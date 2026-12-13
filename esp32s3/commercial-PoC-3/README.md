# Commercial PoC-3: NSH `nshpkg` 沙盒签名插件 + 双轨权益门控

本目录为独立关键技术验证工程（不纳入根 Workspace），验证 **NSH `0.9.0` `.nshpkg` 沙盒签名插件** 与 **双轨商业权益门控（官方物理防伪硬件 OR DIY 付费 License Token）** 的完整闭环：

- `plugin/`：基于 `nsh init --template ts` 构建的最小商业插件 `OBS Deck Pro (PoC-3)`（含 `nsh test` 自动化测试）；
- `scripts/build_and_sign.sh`：双层密钥签名流水线（离线 `builderclub-root` 根密钥 → `nsh certify` 签发 `obs-release` 证书 → `nsh publish` 打出 `.nshpkg` → `nsh verify` 验签）；
- `host-verifier/`：独立 Rust 验证宿主（基于 `nsh-package 0.9.0` + `hidapi`）：
  1. `TrustStore::verify` 校验官方根公钥、证书链与哈希完整性；
  2. 篡改包体 1 字节负向拦截测试；
  3. `TrustStore::accept` 防回滚版本号持久化；
  4. 三轨 **Entitlement Gate** 演示（`none` 拦截 / `paid-token` 放行 / `hardware` 现场连 001 号样机 `0xFF00` 物理 eFuse 验签放行）。

详细设计与验收标准见 [docs/commercial/poc-plan.md](../../docs/commercial/poc-plan.md)。

## 1. 打包、签名与基础测试

```bash
cd esp32s3/commercial-PoC-3/plugin && nsh test
cd .. && bash scripts/build_and_sign.sh
```

## 2. 运行 Rust 宿主验证（三种权益模式）

```bash
cd esp32s3/commercial-PoC-3/host-verifier

# 1) DIY 免费用户（无权益 -> 拦截并引导 builderclub.io/store）
cargo run -- --entitlement none

# 2) DIY 付费用户（持有签名 License Token -> 放行）
cargo run -- --entitlement paid-token

# 3) 官方硬件用户（插上 001 号物理 eFuse 样机 -> 现场 Challenge-Response 验签放行）
cargo run -- --entitlement hardware
```
