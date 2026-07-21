# codex-light

> OpenAI Codex CLI 桌面状态指示灯，把会话状态做成屏幕角落的一个红绿灯小窗口。多开会话时，一盏灯就是一个会话。

## 这是啥

Codex CLI 用着用着，你不知道它在思考还是答完了在等你，得切回 terminal 看。这个工具把状态做成一个悬浮红绿灯：

| 灯 | 含义 | 语音提示 |
|---|---|---|
| 🟡 黄 | Codex 在思考/执行（运行中，hover 看正在跑什么） | "让我想想" |
| 🔴 红 | 真权限对话框出现，等你授权 | "点下授权" |
| 🟢 绿 | 答完了 | "好啦" |
| ⚪ 灰 | 疑似卡死（黄灯超 30 分钟无 hook 心跳；Codex 部分工具无心跳，长任务可能误报） | — |

整个程序约 4.5 MB，**单 exe 可执行，不需要 Node.js / Python / 任何外部运行时**（Windows 自带 WebView2 即可）。

## 特点

- 🚦 **多会话支持**：同时开 N 个 Codex，就有 N 盏灯，各显各的状态；hover 看会话名，右键灯泡跳回它所在的 VS Code / 终端窗口
- 🔔 **红灯超时升级**：红灯持续 2 / 5 分钟各重播一次语音，人走开也不错过
- 📱 **手机推送**：红灯 5 分钟没人管就推到手机，Bark / ntfy / Server酱 通用 URL 模板；默认内容不含会话名和路径，不经第三方泄露信息
- 🎯 状态精准：Codex 原生 hook 系统驱动，按 `session_id` 分会话互不覆盖；`PermissionRequest` 真权限框时才变红
- 🖲️ 托盘图标右下角有状态角标（红闪/黄呼吸/绿常亮），悬浮灯被全屏应用挡住时也能瞄一眼
- 📊 **使用统计窗口**：近 7 天逐日 token 柱状图 / 模型分布 / 会话排行 / 今日时间线 / 红绿灯计数（数据来自 `~/.codex/sessions/` 的 token_count 事件，跨文件去重）
- ⚡ 体积小：单 exe ~4.5 MB
- 🪟 始终置顶、可拖拽（位置记忆、副屏拔了自动回主屏）、深/浅主题、横/竖屏、三档尺寸
- 🪟 跨平台 hook：bash 脚本 + PowerShell 脚本双写（`command` / `command_windows`），Windows 上不依赖 Git Bash

## 安装

### 方式一：下载预编译版（推荐）

去 [Releases](../../releases) 下载最新的 `Codex红绿灯.exe`，双击运行。Windows 11 自带 WebView2，零依赖。

### 方式二：从源码构建

需要：
- [Rust toolchain](https://rustup.rs/)
- [Visual Studio Build Tools 2022](https://visualstudio.microsoft.com/visual-cpp-build-tools/) 的 "C++ 桌面开发" 工作负载
- [Node.js 20+](https://nodejs.org/)

```bash
git clone https://github.com/97614261/codex-light.git
cd codex-light
npm install
node gen-tts.mjs        # 生成语音 mp3（编译期 include_bytes 需要）
.\build-portable.bat
```

产物：`src-tauri/target/release/codex-traffic-light.exe`

## 使用（⚠️ 首次必须信任 Hooks）

1. 双击 `Codex红绿灯.exe`，红绿灯出现在屏幕右上角；首次启动自动写入 `~/.codex/codex_light_hook.sh(.ps1)` 两个脚本，并往 `~/.codex/hooks.json` 注入 5 条 hooks（旧版 echo 式配置自动升级）
2. **打开 Codex CLI，输入 `/hooks`，把红绿灯相关条目逐条 Trust**——Codex 对非托管 hook 按哈希记录信任，不信任就不会执行，灯也不会动。以后每次"重新写入配置"后都要重新信任一次
3. 跟 Codex 聊天就能看到灯色变化 + 听到语音；多开几个终端，灯泡会跟着变多

**单会话**：经典红绿灯（或齿轮面板切成单灯样式）。
**多会话**：一盏灯 = 一个会话，全部常亮各显各色；hover 灯泡看「会话名（路径）— 状态」，**右键灯泡**把该会话所在的编辑器/终端窗口拉到前台。

**齿轮面板**（灯壳右下角 ⚙）：静音、深/浅主题、横/竖屏、尺寸（小/中/大）。

**托盘右键菜单**：
- 活动会话列表——每项显示会话名（取自会话的首条用户消息），悬停展开：状态、路径、打开所在窗口、移除灯泡
- 测试灯效（红→黄→绿走一遍）、切换单灯/三灯样式
- 配置三件套：查看路径 / 重新写入 / 复制手动配置
- 手机推送设置、使用统计（独立窗口）、重置窗口位置、使用说明、退出

## Hook 详情

首次启动写入两个脚本（从 hook 的 stdin JSON 里抽 `session_id` / `cwd` / `tool_name`，按会话写 `~/.codex/codex_lights/<session_id>`）：

- `~/.codex/codex_light_hook.sh` — macOS / Linux / Git Bash（`command` 字段）
- `~/.codex/codex_light_hook.ps1` — Windows（`command_windows` 字段，经 cmd 调 PowerShell）

注入 `~/.codex/hooks.json` 的 5 条 hooks：

| 事件 | matcher | 写入状态 |
|---|---|---|
| `UserPromptSubmit` | — | yellow |
| `PreToolUse` | `.*` | yellow |
| `PostToolUse` | `.*` | yellow |
| `PermissionRequest` | `.*` | red:perm（等你授权）* |
| `Stop` | — | green |

\* PermissionRequest 在"是否真弹窗问你"确定之前就触发，自动放行时会闪一下假红。这是 Codex 机制——精确的"正在问用户"信号只在 app-server 事件流里、不落盘，任何外部程序都无法从文件精确区分。三层应对：① hook 脚本读 `permission_mode`，全自动模式（bypassPermissions）直接写黄；② 红灯防抖——持续不满 3 秒的红先当黄，滤掉偶发的信任命令自动放行；③ **托盘"自动审批模式"开关**——纯自动审批、从不手动授权的用户勾上它，授权红灯彻底不出现（这才是该场景的正解，防抖只是手动审批用户的轻量平滑）。

Rust 后端 300ms 轮询 `codex_lights/` 目录：
- **聚合规则红 > 黄 > 绿**——主状态回答的是"有没有哪个 Codex 需要我"，声音和统计按聚合色触发（全部完成才响"好啦"）
- 会话退出：新版 Codex 会触发 **SessionEnd** hook，关终端灯泡立即消失；该事件尚未在你的 Codex 版本发布时（`/hooks` 里只列出 5 条），靠超时兜底——**完成（绿灯）2 小时后自动清掉**，其余状态 24 小时；卡死的灯泡也可在托盘手动移除
- 兼容旧版单文件状态（未升级的 hooks / 托盘测试灯效）

如果你已经有自定义 hook，工具**只追加不覆盖**；想彻底重写用托盘的"重新写入配置"（之后记得 `/hooks` 重新信任）。

### 什么时候需要重新信任

hook 命令内容一变，旧信任就作废（Codex 按哈希记录）。只有两种情况会变：**升级红绿灯新版本**、**点了"重新写入配置"**。日常使用、重启、多开会话都不需要。

### 灯不动？按顺序排查

1. Codex 里跑 `/hooks`，确认 5 条红绿灯 hook 都是 **Trusted** 状态（升级后哈希变了会回到待审查，重新信任即可）
2. 给 Codex 发句话，看 `~/.codex/codex_lights/` 里有没有出现以会话 id 命名的文件——没有 = hook 没执行，回到第 1 步
3. 还不行：托盘 → "重新写入配置" → 再 `/hooks` 信任一次
4. 依旧不行：托盘 → "查看配置路径" 打开 hooks.json 提 issue

## 手机推送

不需要内网穿透——是电脑主动往外发一个 HTTPS 请求给推送服务，再由系统级通道送达手机。

托盘 → 「手机推送设置」打开设置窗口：

- **总开关** + **推送地址**：一个 URL 通吃 Bark / ntfy / Server酱——含 `{title}`/`{content}` 占位符走 GET 替换，不含则整条内容 POST 到该地址

  ```
  Bark (iPhone)：  https://api.day.app/你的Key/{title}/{content}
  ntfy (通用)：    https://ntfy.sh/你的随机topic/publish?title={title}&message={content}
  Server酱(微信)： https://sctapi.ftqq.com/你的SendKey.send?title={title}&desp={content}
  ```

- **推送时机**四选（可多选，默认全关）：红灯超 5 分钟没人处理 / 变红立即推 / 完成时推 / 开始运行时推，每项可自定义文案
- **隐私**：默认推送只说"有会话在等你介入"，不含会话名和项目路径；勾选后才附会话名
- 「发送测试」一键验证链路

配置存在 `~/.codex/codex_light_push.json`。

## 使用统计

托盘 → 使用统计，独立窗口显示：

- 今日调用 / 输入 / 输出 / 缓存命中率四张卡片
- 近 7 天逐日输出 tokens 柱状图（hover 看明细）
- 今日时间线色带（红=等你、黄=运行、绿=空闲）
- 会话排行（近 7 天按输出前 8 名）与模型分布（费用估算需在 `src/stats.ts` 顶部 `PRICES` 表填入 OpenAI 单价）
- 今日红绿灯：等待次数 / 完成次数 / 平均等待时长

数据现扫 `~/.codex/sessions/**/*.jsonl` 的 `token_count` 事件，按"时间戳+输入+输出"跨文件去重（resume 复制的历史不重复计）。只统计本机 Codex CLI 的用量。

## 改语音

文案 / 声线在 `gen-tts.mjs`，跑 `node gen-tts.mjs` 重新生成 MP3 → `.\build-portable.bat` 烧进新 exe。

## 技术栈

- [**Tauri 2**](https://tauri.app/) — 跨平台桌面壳，比 Electron 小一个数量级
- **Rust** — hook 注入 / 多会话轮询聚合 / 会话标题解析 / 托盘 / 音频 / 窗口定位（windows-sys）
- **TypeScript + Vite** — 前端原生 TS 无框架；多页构建（主窗口 + 统计 + 推送设置）
- **rodio** — MP3 解码 + 跨平台音频输出
- **Edge TTS** — 仅生成阶段用，合成中文语音

## 项目结构

```
codex-light/
├── src/                # 前端 (TS + CSS)
│   ├── main.ts         # 主窗口：灯泡渲染 / 多会话 / 设置面板
│   ├── stats.ts        # 使用统计窗口
│   ├── push.ts         # 手机推送设置窗口
│   ├── tauri-api.ts    # IPC shim
│   └── styles/         # index.css + stats.css + push.css
├── src-tauri/          # Rust 后端
│   ├── src/main.rs
│   ├── capabilities/   # 窗口权限（main + stats + push）
│   ├── icons/          # 应用图标
│   ├── sounds/         # 嵌入的 MP3 语音
│   ├── tauri.conf.json
│   └── Cargo.toml
├── public/             # 静态资源 (dog.gif 等)
├── index.html          # 主窗口入口
├── stats.html          # 统计窗口入口
├── push.html           # 推送设置窗口入口
├── gen-tts.mjs         # 重新生成中文语音的脚本
└── build-portable.bat  # 一键打包脚本
```

## 跨平台支持

| 平台 | 状态 |
|---|---|
| Windows 11 | ✅ 主测试平台（hook 走 PowerShell，不依赖 Git Bash） |
| macOS | 🧪 代码层面支持（窗口定位为 Windows 专属，其余功能可用），未实测 |
| Linux | 🧪 同上 |

## License

[MIT](LICENSE)
