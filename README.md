<p align="center">
  <img src="assets/exbuddy-logo-512.png" width="108" alt="EXBuddy Logo" />
</p>

<h1 align="center">EXBuddy</h1>

<p align="center">
  纯净重写的 Windows 原生 <strong>EVE Online</strong> 多开管家、可视化配置工作台、实时 DPS 浮窗与本地 MCP 中转枢纽（v0.1.0）。
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-v0.1.0-d9a640" alt="version" />
  <img src="https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-blue" alt="platform" />
  <img src="https://img.shields.io/badge/UI-Rust%20%2B%20GPUI%20(zero%20WebView)-5fbf77" alt="UI" />
  <img src="https://img.shields.io/badge/license-GPL--3.0--or--later-green" alt="license" />
</p>

---

## 核心功能

- **账号槽位与 DWM 实时缩略图**：一个 EVE 账号 ID 归组旗下最多 3 个角色，换角色自动落在同一槽位；0px 无缝磁吸、右键拖动/缩放、鼠标侧键（`Mouse4/5@game`）与循环热键切窗、战斗受击边框闪烁提醒。
- **实时 DPS / HPS / 电容曲线浮窗**：极低占用的原生 Win32 分层窗口（零额外 GPU SwapChain），支持角色缩略图底部数字/迷你波形叠加；**无 EVE 运行或非 EVE 前台时默认自动隐藏**。
- **中文输入法修复与光标跟随**：纯公开 Windows IME 接口（`WM_IME_SETCONTEXT` / `WM_IME_CONTROL`），零注入解决候选框不显示与跟随光标位置问题。
- **性能调度与 WASAPI 音量跟随**：前后台自动音量衰减、EcoQoS 效率模式、非侵入式显卡驱动限帧（退出自动还原）。
- **EVE 配置工作台（100% 覆盖 `.dat` 与 `core_public__.yaml`）**：
  - 交互式桌面布局画布（通知栏气泡、伤害/系统浮动消息、锁定目标锚点、船体 HUD 安全区、常驻核心窗 / 按需临时窗分层管理、叠加 EXBuddy 参考浮窗）；
  - **大团战多总览分窗引擎**（真实解析/写回 `tabsByWindowInstanceID` + `overview_1..N`，支持最多 20 标签 / 十几个独立总览窗、一键大团战 10 窗专盯目标模板、画布多列自动铺排与 ESI 实体中文词典同步）；
  - 分辨率 / UI 缩放 / 10 项单维度画质 / 镜头操控 / 全局音量 / 游戏内快捷键录入与冲突检测 / “不再提示”弹窗静默；
  - **独立 EVE 配置方案库**（与 EXBuddy 外壳槽位预设松耦合）、进程安全锁、自动统一快照备份（`.dat` + `.yaml`）与 `blue-marshal` 回编校验。
- **频道互通与一键复制**：全部非私聊公共频道默认自动采集与跨号互通；自动扫描历史 `Chatlogs` 文件头汇总已加入/未加入角色，一键复制频道名给小号加入，加密频道支持本地密码备忘。
- **统一日志、SDE 词库与本地 MCP 网关**：多编码增量采集写入 UTF-8 JSONL（严格排除私聊），内置 Streamable HTTP MCP（**26 个工具 + 6 个资源**）与 WebSocket 事件流（默认仅绑定 `127.0.0.1` + Bearer Token，外部 Agent 写设置默认锁定）。

## EVE EULA 合规承诺

- **零注入 / 零读内存**：仅使用公开 Windows DWM、IME、WASAPI、显卡驱动与文件系统 API。
- **零输入广播**：每次切窗均为单次合法前台焦点切换，绝不模拟键盘或鼠标连发。
- **隐私优先**：严格排除私聊频道日志，MCP 仅本地回环监听且不对外泄露明文频道密码。

## 从源码构建（Windows x64）

```powershell
# 运行全部单元测试
cargo test --workspace

# 静态检查
cargo clippy --workspace --all-targets -- -D warnings

# 编译 Debug / Release
cargo build --workspace --release
```

## 开发者与支持（ISK 捐赠）

- **开发者**：[elwina](https://github.com/elwina)
- **所属组织**：[EX-CT](https://github.com/EX-CT)
- **EVE 游戏内角色名**：**`Vardal`**

如果你觉得 **EXBuddy** 对你的多开体验有帮助，欢迎在 EVE 游戏内搜索角色 **`Vardal`** 捐赠 ISK 支持持续开发与维护！o7

## 参考与致谢

- [eve-o-preview](https://github.com/deletexiumu/eve-o-preview)
- [wangym5106/eve-ime-fix](https://github.com/wangym5106/eve-ime-fix)
- [PyEveLiveDPS](https://github.com/ArtificialQualia/PyEveLiveDPS)
- EVE-O Setting Manager & CCP ESI API

## 开源协议

本项目基于 **GNU General Public License v3.0 or later ([GPL-3.0-or-later](LICENSE))** 开源（强传染性 Copyleft 协议：任何基于本项目修改并分发的衍生作品，必须以相同 GPLv3 协议公开源代码）。
