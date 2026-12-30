# EXBuddy 总体目标与规划方案（Master Plan）

> 状态：**已定稿（2026-12-28）**  
> 仓库定位：纯净从零重写的 Windows 原生 EVE Online 多开全家桶 + 面向外部 AI Agents / Web 端的本地数据与配置中转枢纽（Hub）。

---

## 一、核心定位与设计原则

**一句话定位**：  
**EXBuddy** 是一款纯净、克制的 **Windows 原生 EVE Online 多开管家**，同时也是连接 EVE 客户端与未来 **AI Agents / Web 端** 的 **本地数据与交互中转枢纽（Hub）**。

**五条核心原则**：
1. **纯净从零重写**：100% 纯 Rust 原生技术栈，**无 WebView**、无历史代码包袱、无 GPL 传染。
2. **严格遵守 EVE EULA 安全红线**：零进程注入、零读取游戏内存、零自动键盘/鼠标输入广播；所有能力只基于公开 Win32 / DWM / WASAPI / 显卡驱动配置 API、日志文件只读采集、客户端离线 `.dat` 管理与系统剪贴板。回复翻译采用「译文进剪贴板 + 一键切回游戏，玩家手动 `Ctrl+V` + `Enter` 发送」。
3. **本体极度克制，重能力外置**：本体只把“多开预览切换、像素对齐、设置同步、统一日志采集、轻量提醒与展示”做到极致；深度战斗复盘、大模型翻译、战术分析全部交由外部 Agent / Web 端通过 **MCP / 本地 WebSocket 事件总线** 完成。
4. **EXFA 同系暗金视觉与品牌统一**：默认延续 `EXFA` 暗金战术驾驶舱风格（`#0b0807` 黑曜底 + `#14100d` 面板 + `#d9a640` 琥珀金，三栏高密度布局、`3px` 锐利圆角、极细边框），显式锁定中文回退字体栈（`Microsoft YaHei UI` → `Microsoft YaHei` → `Noto Sans SC` → `PingFang SC`）；采用 **EXBuddy 专属姊妹金结徽章**（源自集团四环金结、结合多开四角视口框与中转节点元素，与 EXFA 同系且一眼可区分）。
5. **双服一等支持**：原生兼容 **欧服（Tranquility）** 与 **国服（Serenity 晨曦）** 的路径、日志编码与多语言文本格式。

---

## 二、总体技术架构（四层解耦）

```text
┌────────────────────────────────────────────────────────────────────────────┐
│                   Layer 4：外部生态（AI Agents / Web 端）                    │
│     [ 战斗复盘 Agent ]      [ 实时翻译与回复 Agent ]      [ 战术预警 Agent ]   │
└────────────────────────────────────▲───────────────────────────────────────┘
                                     │  MCP Server (Streamable HTTP / stdio)
                                     │  + Local WebSocket Event Bus
                                     │  + 统一标准化数据文件夹 (JSONL / SQLite)
┌────────────────────────────────────▼───────────────────────────────────────┐
│                    Layer 3：中转枢纽层 (exbuddy-bridge)                      │
│   · MCP Tools & Resources     · 双向事件推送网关     · 统一文件导出与索引      │
└────────────────────────────────────▲───────────────────────────────────────┘
                                     │  内部类型安全事件总线 (Channels)
┌────────────────────────────────────▼───────────────────────────────────────┐
│                    Layer 2：纯净业务内核 (exbuddy-core)                      │
│  [账号槽位与多开编排]  [像素布局引擎]  [设置同步引擎]  [统一日志清洗]  [浮窗路由] │
└──────────────────▲─────────────────────────────────────────▲───────────────┘
                   │                                         │
┌──────────────────▼──────────────────────┐  ┌───────────────▼───────────────┐
│    Layer 1A：主界面与交互浮窗层           │  │    Layer 1B：Win32 极速原生层   │
│    GPUI Kit (longbridge/gpui-kit 1.2)   │  │    windows-rs + DWM + D2D     │
│  · DirectX GPU 渲染 + DirectWrite 字体   │  │  · 无焦点 DWM 实时缩略图窗口    │
│  · 主控制台 / 设置管家 / 枢纽状态面板     │  │  · Direct2D 高清文字与闪烁叠层  │
│  · 通用透明消息浮窗 & 回复输入条          │  │  · 全局热键 / 鼠标侧键 / 托盘   │
└─────────────────────────────────────────┘  └───────────────────────────────┘
```

- **为什么拆分 Layer 1A（GPUI Kit）+ Layer 1B（原生 Win32 DWM）？**  
  主控制台、设置管家、监控面板和透明浮窗使用 **GPUI Kit**（GPU 加速渲染 + DirectWrite 原生中文 ClearType）；而多开实时缩略图窗口必须绑定到轻量顶层无焦点 `WS_POPUP` 窗口并配合 `DwmRegisterThumbnail` + Direct2D，确保 20 开场景下极低 CPU/GPU 与显存开销。

---

## 三、八大核心能力域（定稿清单）

### 1. 「账号槽位（Slot）」模型 + DWM 预览 + 像素级拼接 + 登录态辅助
- **账号槽位一等模型**：以账号槽位（Slot 1 / Slot 2 / Slot 3...）为核心单位，把同一个账号下的最多 3 个角色关联到同一个槽位。无论登录哪个角色，还是处于「未登录选人界面」，都稳稳落在同一个槽位坐标、尺寸、高亮配色、循环顺序与直达热键上。
- **登录阶段辅助**：多个未登录客户端按槽位/顺序排列，支持专属登录窗循环热键。
- **DWM 实时缩略图与 Direct2D 叠层**：无焦点、不进任务栏/Alt+Tab、可选置顶，只捕获游戏客户区；高清中文字体绘制角色名/槽位号、活动高亮边框、悬停放大（9 锚点）与透明度。
- **像素级对齐与拼接**：`0px` 零间距磁吸 + 对齐参考线；一键横排 / 竖排 / M×N 网格无缝拼接；精确 `X / Y / W / H` 数值输入；多选成组移动；同步缩放全部缩略图；布局锁定；支持真实 EVE 游戏主窗口的像素级摆放预设。
- **热键与切换**：点击即切（升级式防失效前景激活）、`Ctrl+点击` 最小化、多循环组（前进/后退/临时跳过）、槽位/角色直达热键、鼠标中键/侧键、`@global` / `@game` 作用域、可选切换时自动最小化非活动客户端。
- **多显示器与混合 DPI 容错**：监听拔插显示器、分辨率与缩放变更，自动匹配对应屏幕拓扑，提供「一键拉回可见屏」急救。
- **明确不做**：不提供老版 EVE-O Preview 配置单向导入。

### 2. 中文输入法修复与候选框跟随（必做核心模块）
- **第一层修复（必显示）**：遵循官方已确认合规的纯进程外机制（参考 `wangym5106/eve-ime-fix`），检测前台 EVE 窗口后向 `ImmGetDefaultIMEWnd` 返回的默认 IME 窗口补发 `WM_IME_SETCONTEXT` (`wParam = 1`, `lParam = 0xC000_000F`)，让微软拼音、五笔、微信、搜狗、QQ、小狼毫等所有中文输入法正常弹出候选框。
- **第二层增强（光标跟随，可选开关）**：记录 EVE 客户端内的最后一次单击坐标（排除拖拽转视角），通过公开 `WM_IME_CONTROL` 将候选框移到输入框旁边。

### 3. EVE 设置管家 & 联合预设体系（Preset 1 / 2 / 3 / 4...）
- **双端联合预设**：每套命名预设同时关联：
  1. EXBuddy 侧：账号槽位坐标、缩略图尺寸、真实游戏窗口目标矩形、热键、频道订阅。
  2. EVE 游戏内侧（`.dat`）：游戏内各窗口（总览、本地、舰船 HUD、无人机、物品栏等）的像素坐标与大小、画质/土豆模式特效开关、快捷键、音频、静默弹窗。
- **安全读写与精细同步**：自动扫描欧服（Tranquility）/ 国服（Serenity）/ 测试服 `%LOCALAPPDATA%\CCP\EVE` 目录，ESI 自动识别角色名与头像；写入前强制检测进程占用（运行中拦截写入）；每次同步前自动增量备份并支持一键回滚；支持全量克隆与基于 `blue-marshal` 的按模块精细同步；管理用户自有总览 YAML（绝不夹带任何第三方私货总览）。
- **对 MCP 完整开放**：外部 Agent 可读取屏幕拓扑、槽位分布、EVE 客户端窗口坐标和 `.dat` 结构，计算并生成/修改多套联合预设（经自动备份与写权限确认后应用）。

### 4. 频道管理、频道同步与跨号逻辑互通
- **游戏内频道清单与同步**：维护常用频道清单与备注；加密频道密码备忘加密存储在 **Windows 凭据管理器**（首次进频道一键复制，不注入游戏）；同步主号频道列表与聊天窗标签页排布到同组其他号。
- **跨号频道聚合与逻辑互通**：汇总全部在线角色的 `Chatlogs`（严格过滤私聊），按路由规则统一清洗、去重；大号有权限进的高权限预警/联盟频道，只要大号在线，切到小号前台也能在 EXBuddy 通用浮窗里实时看到聚合消息。

### 5. 多开性能调度、三卡非侵入限帧与 WASAPI 音量跟随
- **非侵入驱动级限帧（NVIDIA / AMD / Intel 全兼容）**：通过显卡驱动公开接口对 EVE 生效安全帧率上限（NVIDIA/Intel 针对 `exefile.exe`；AMD 明确提示全局影响）；开启前自动记录原值，关闭或优雅退出时自动还原。
- **多开资源负载监控与 A/B 对比**：基于 Windows PDH 性能计数器实时采集各客户端 CPU / GPU / 内存曲线，支持限帧前后对比并暴露给 MCP。
- **后台进程智能调度（可选）**：基于 Windows 原生 EcoQoS / 进程优先级 / CPU 亲和性，前台满血优先、后台降优先级或绑定能效核（E-Core）。
- **WASAPI 智能音量跟随**：按 PID 精准控音，前台客户端正常发声，后台客户端自动静音或降至自定义百分比（如 15%）。

### 6. 统一日志采集、内置轻量 SDE 词库与轻量战斗提醒
- **战斗日志（`Gamelogs`）采集与导出**：实时解析承伤、输出、未命中、远程维修、电子战与星系切换，标准化落盘为 UTF-8 JSONL（按会话导出），供外部 Agent 深度复盘。
- **轻量受击提醒**：受击时对应槽位缩略图触发边框/底色闪烁 + 可选提示音（可设最小伤害阈值、是否含未命中）。
- **聊天日志（`Chatlogs`）统一输出目录**：清洗编码与格式差异，写入统一文件夹（总流 + 按频道归档），排除私聊。
- **内置轻量 SDE 静态词库**：星系、星域、舰船、常用装备中英官方名与玩家行话对照表，随上下文注入给外部翻译/分析 Agent。

### 7. MCP Server & 双向中转枢纽（`exbuddy-bridge`）
- **向外提供（EXBuddy → Agent / Web）**：在线槽位/角色与前台状态、星系、资源负载、屏幕拓扑、结构化战斗记录/会话导出、统一聊天消息流（附带 SDE 术语注释）、读取/创建/修改联合预设（带自动备份与安全开关）、合法切窗。
- **向内接收（Agent / Web → EXBuddy）**：推送消息卡片到透明浮窗（译文流、预警流、战术提示）、远程触发指定槽位缩略图闪烁/提示音、推送待发送回复译文到回复条与系统剪贴板。
- **安全护栏**：默认仅监听 `127.0.0.1` + 访问 Token + 写操作独立总开关（允许/禁止 Agent 修改 EVE 设置或切换窗口）。

### 8. 通用透明浮窗、回复中转条 & 环境自检中心（Environment）
- **通用透明无焦点浮窗（GPUI Kit）**：不耦合特定大模型，高清展示外部 Agent 推流；支持像素吸附、字号/透明度调节、滚轮翻阅与回底提示。
- **回复中转条**：快捷键唤起输入中文 → 附带当前频道上下文 + SDE 术语发给外部翻译 Agent → 回传译文与回译核对并写入剪贴板 → 一键切回游戏，手动 `Ctrl+V` + `Enter` 发送。
- **环境自检中心（Environment）**：一键体检 + 红黄绿灯 + 修复指引：UAC 权限一致性、多屏 DPI 与窗口模式建议、EVE 日志目录及实际写入活跃度、EVE `.dat` 目录与进程锁定状态、显卡驱动限帧状态、EXBuddy 统一数据目录可写性、MCP 端口与外部 Agent 在线状态。

---

## 四、统一数据落盘目录规划

默认位于 `%LOCALAPPDATA%\EXBuddy\`（支持用户在设置中改为自定义目录）：

```text
EXBuddy/
├── config.json                  # 全局设置、多套 Preset、账号槽位、热键与频道订阅规则
├── state.json                   # 运行时状态缓存（角色位置、上次快照等）
├── unified/                     # 【核心对外统一目录】标准化 UTF-8，外部程序可直接读取
│   ├── chat/
│   │   ├── latest.jsonl         # 实时聊天总流
│   │   └── by-channel/          # 按频道归档（local.jsonl, corp.jsonl, intel.jsonl ...）
│   └── combat/
│       ├── latest.jsonl         # 实时战斗事件总流
│       └── sessions/            # 按日期/会话归档的战斗日志导出包
├── backups/
│   ├── eve-settings/            # EVE Settings Manager 每次同步前的自动快照备份
│   └── overview/                # 用户自有总览 YAML 备份
└── logs/                        # EXBuddy 自身运行与诊断日志
```

---

## 五、Rust Workspace 工程结构

```text
d:\AIWorkspace\EXBuddy\
├── Cargo.toml                   # Workspace 根配置 (edition 2024)
├── docs/
│   └── MASTER_PLAN.md           # 本规划总纲
└── crates/
    ├── exbuddy-core/            # 纯逻辑：模型、配置读写与隔离、路径、诊断报告、布局/像素磁吸
    ├── exbuddy-win32/           # Windows 原生层：DPI、单实例、托盘、进程/UAC、显示器、环境探测、Shell
    ├── exbuddy-logs/            # Gamelogs + Chatlogs 多编码实时采集、清洗、SDE 词库（M4）
    ├── exbuddy-settings/        # EVE Settings Manager、备份回滚、blue-marshal 同步、频道管理（M3）
    ├── exbuddy-bridge/          # MCP Server (Streamable HTTP / stdio) + Local WebSocket（M5）
    ├── exbuddy-ui/              # GPUI Kit 主控台、槽位/预设编辑器、环境自检、透明浮窗（M1~M5）
    └── exbuddy-app/             # 主程序入口 exbuddy.exe：装配各层与线程协调
```

---

## 六、全周期里程碑路线图（M1 → M5）

| 里程碑 | 阶段名称 | 状态 | 核心交付目标 |
| --- | --- | --- | --- |
| **M1** | **底座、字体与环境自检** | **已完成** | Rust Workspace + GPUI Kit 主控台、EXFA 暗金视觉与品牌徽章、高清 DirectWrite 中文字体、明暗主题切换、单实例托盘、统一数据目录、多 Preset + 账号槽位基础编辑器、完整的「环境自检中心」。 |
| **M2** | **槽位多开、像素拼接与输入法** | **已完成** | 账号槽位运行时绑定、登录态辅助、DWM 实时缩略图 + 分层 GDI 叠层、`0px` 像素磁吸/一键网格拼接/精确步进微调、热键循环组与鼠标侧键、多屏容错、中文输入法修复与光标跟随。 |
| **M3** | **设置管家、频道同步与性能控音** | **已完成** | EVE Settings Manager（`.dat` 安全备份/回滚、进程锁、全量克隆 + `blue-marshal` 精细同步、副号土豆画质、自有总览 YAML、ESI 角色名解析、频道清单与凭据管理器密码备忘）、NVIDIA/AMD/Intel 驱动限帧 + 负载监控 + 后台 EcoQoS 调度、WASAPI 音量跟随。 |
| **M4** | **统一日志采集、SDE 词库与轻提醒** | **已完成** | `Gamelogs` / `Chatlogs` 多编码（UTF-16LE/UTF-8）实时增量采集、统一标准化落盘目录（`unified/chat` & `unified/combat` JSONL）、跨号频道聚合去重与排除私聊、内置轻量 SDE 术语匹配器、缩略图轻量受击闪烁。 |
| **M5** | **MCP 双向中转枢纽与通用浮窗** | **已完成** | 内置 Streamable HTTP MCP Server（11 个工具、Bearer Token 鉴权、写/切窗权限护栏）+ 本地 WebSocket 事件流、GPUI Kit 通用透明浮窗与回复中转条（剪贴板 + 一键回游戏，100% 合规），完成 EXBuddy ↔ 外部 Agent / Web 端的完整闭环。 |

### 已落盘 Crate 与核心模块清单

- `exbuddy-core`: `paths.rs`, `config.rs`, `config_store.rs`, `diagnostics.rs`, `layout.rs`, `slot_binder.rs`, `hotkeys.rs`
- `exbuddy-win32`: `dpi.rs`, `single_instance.rs`, `process.rs`, `screens.rs`, `eve_paths.rs`, `shell.rs`, `tray.rs`, `activation.rs`, `ime_fix.rs`, `dwm_thumbnail.rs`, `hotkeys_win.rs`, `clipboard.rs`, `credentials.rs`, `audio.rs`, `perf.rs`, `frame_cap.rs`
- `exbuddy-settings`: `scanner.rs`, `esi.rs`, `backup.rs`, `sync.rs`, `overview.rs`, `channels.rs`
- `exbuddy-logs`: `decoder.rs`, `sde.rs`, `gamelogs.rs`, `chatlogs.rs`, `collector.rs`
- `exbuddy-bridge`: `schema.rs`, `mcp.rs`, `ws_bus.rs`, `server.rs`
- `exbuddy-ui`: `assets.rs`, `theme.rs`, `components.rs`, `app_view.rs`, `overlay_view.rs`, `pages/{environment,slots_presets,sections}.rs`
- `exbuddy-app`: `main.rs`（含 `--frame-cap-helper` 隔离子进程入口、全模块线程协调与退出安全还原）
