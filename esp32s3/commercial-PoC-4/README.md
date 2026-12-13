# Commercial PoC-4: Web 游戏双通道音频体验原型

本目录为官方出品级 Web 游戏核心玩法的技术验证原型，直接运行在 001 号样机（PoC-1/PoC-2 固件）之上，验证三大硬件差异化机制：

1. **48kHz 立体声耳机线索解谜**：通过 Web Audio `StereoPannerNode`（硬左/硬右声道）发送声呐线索，戴手柄 3.5mm 耳机精准辨位并用 `D-Left / D-Right` 格挡；
2. **`"Stadia Save Me!"` 语音复活**：Game Over 5 秒倒计时内按住手柄 `Assistant` 键大喊 `"Stadia Save Me!"`，实时检测端到端延迟（目标 ≤ 1.5s）并按音量分贝折算护盾值，自动记录 10 次压测成功率与平均延迟；
3. **`Capture` 键高光战报卡**：按下手柄 `Capture` 键即刻渲染带 `builderclub.io` 品牌的战报 PNG 卡片。

详细设计与验收标准见 [docs/commercial/poc-plan.md](../../docs/commercial/poc-plan.md)。

## 启动与试玩步骤

> 无需重新刷固件！直接使用已刷好 PoC-2 固件的 001 号样机即可（退出 `Wave Companion`）。

```bash
python3 -m http.server 8767 -d esp32s3/commercial-PoC-4
```

在 **Chrome** 打开 `http://localhost:8767`：
1. 将 macOS/Windows 系统音频输出设为 `StadiaWave Headphone`、输入设为 `StadiaWave Mic`，手柄插上 **3.5mm 有线耳机**；
2. 点 **「1. 连接手柄 WebHID (0xFF00)」** 与 **「2. 初始化音频与麦克风」**；
3. 点 **「3. 开始立体声线索关卡」** 试玩 3 轮左右耳辨位，感受双震动反馈；
4. 点 **「立即触发 Game Over（测语音复活）」**，在 5 秒倒计时内按住 **`Assistant`** 大喊 **`"Stadia Save Me!"`**，连测数次观察右表端到端延迟与触发率；
5. 按下手柄 **`Capture`** 键，查看生成的战报卡片。
