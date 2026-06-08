# codex-light

> OpenAI Codex CLI 桌面状态指示灯，把会话状态做成屏幕角落的一个红绿灯小窗口。

## 这是啥

Codex CLI 用着用着，你不知道它在思考还是答完了在等你，得切回 terminal 看。这个工具把状态做成一个 64×64 的悬浮红绿灯：

| 灯 | 含义 | 语音提示 |
|---|---|---|
| 🟡 黄 | Codex 在思考/执行（运行中） | "让我想想" |
| 🔴 红 | 真权限对话框出现，等你授权 | "你看一下" |
| 🟢 绿 | 答完了 | "好啦" |

整个程序约 4.5 MB，**单 exe 可执行，不需要 Node.js / Python / 任何外部运行时**（Windows 自带 WebView2 即可）。

## 特点

- ⚡ 体积小：单 exe ~4.5 MB
- 🎯 状态精准：通过 Codex 原生 hook 系统驱动，`PermissionRequest` 真权限框时变红（不会因为内部权限检查频繁闪烁）
- 🪟 始终置顶 + 跨工作区可见
- 🖱️ 左键拖到任意位置（含副屏），位置自动记忆，副屏拔了自动回主屏
- 🔇 静音可控、深/浅主题、单灯/三灯样式可切
- 📊 使用统计：托盘菜单看今天/本周的 token 用量（直接读 `~/.codex/sessions/`）
- 🪟 跨平台 hook 命令：bash + `command_windows` 双写，Windows 上不依赖 Git Bash

## 安装

### 方式一：下载预编译版（推荐）

去 [Releases](../../releases) 下载最新的 `Codex红绿灯.exe`，双击运行。Windows 11 自带 WebView2，零依赖。

### 方式二：从源码构建

需要：
- [Rust toolchain](https://rustup.rs/)
- [Visual Studio Build Tools 2022](https://visualstudio.microsoft.com/visual-cpp-build-tools/) 的 "C++ 桌面开发" 工作负载
- [Node.js 20+](https://nodejs.org/)

```bash
git clone https://github.com/<your-username>/codex-light.git
cd codex-light
npm install
.\build-portable.bat
```

产物：`src-tauri/target/release/codex-traffic-light.exe`

## 使用 ⚠️ 必读

跟 Claude Code 不一样，**Codex 的 hook 首次必须手动信任**才会生效。完整步骤：

1. 双击 `Codex红绿灯.exe`，窗口出现在右上角，程序自动写 `~/.codex/hooks.json`
2. **打开（或重启）Codex CLI**：在 terminal 跑 `codex`
3. **在 Codex 里输入 `/hooks`**，看到一个表格：

   ```
   Event              Installed  Active  Review
   UserPromptSubmit         1        0        1   ← 需要信任
   PreToolUse               1        0        1   ← 需要信任
   PostToolUse              1        0        1   ← 需要信任
   PermissionRequest        1        0        1   ← 需要信任
   Stop                     1        0        1   ← 需要信任
   ```

4. **逐条选 Trust**（5 条都要），完成后 `Active = Installed` 才会触发红绿灯
5. 给 Codex 发 prompt 测试 → 灯应该开始变色 + 播放语音

> Codex 用哈希记住信任。**改了 hook 命令或重新打包过 exe，每次都要重新 Trust 一遍**。

## 嫌每次信任麻烦

升级到 Codex 0.131+ 启动加旗子绕过：

```bash
codex update
codex --dangerously-bypass-hook-trust
```

或者用启动脚本：

```bat
@echo off
codex --dangerously-bypass-hook-trust %*
```

## Hook 详情

工具往 `~/.codex/hooks.json` 注入 5 条，每条都带 `command_windows` 字段（Windows 上 Codex 走 cmd 而非 bash，绕开 WSL bash 把 `$HOME` 解析到 Linux 子系统的问题）：

| 事件 | matcher | 写入颜色 | 何时触发 |
|---|---|---|---|
| `UserPromptSubmit` | — | yellow | 你刚提交 prompt |
| `PreToolUse` | `.*` | yellow | Codex 即将调任意工具 |
| `PostToolUse` | `.*` | yellow | 任意工具执行完 |
| `PermissionRequest` | `.*` | red | 真的弹权限对话框时 |
| `Stop` | — | green | Codex 答完 |

Rust 后端 300ms 轮询 `~/.codex/codex_traffic_light_state`，变化时刷新窗口 + 播放语音。

如果你已经有自定义 hook，工具**只追加不覆盖**——检测到该事件已有红绿灯相关 hook 就跳过。

想完全重写：托盘菜单 → "重新写入配置"（清旧的红绿灯 hook 再加新的，然后**记得到 `/hooks` 重新 Trust**）。

## 改语音

文案 / 声线在 `gen-tts.mjs`：

```js
const lines = {
  red:    "你看一下",
  yellow: "让我想想",
  green:  "好啦",
};
```

跑 `node gen-tts.mjs` 重新生成 3 个 MP3 → `.\build-portable.bat` 烧进新 exe。

## 技术栈

- [**Tauri 2**](https://tauri.app/) — 跨平台桌面壳，比 Electron 小一个数量级
- **Rust** — 后端 / hook 注入 / 状态轮询 / 系统托盘 / 音频
- **TypeScript + Vite** — 前端（< 200 行原生 TS，无框架）
- **rodio** — MP3 解码 + 跨平台音频输出
- **Edge TTS** — 生成阶段用，合成中文语音

## 项目结构

```
codex-light/
├── src/                # 前端 (TS + CSS)
├── src-tauri/          # Rust 后端
│   ├── src/main.rs
│   ├── icons/          # 应用图标
│   ├── sounds/         # 嵌入的 MP3
│   └── tauri.conf.json
├── public/             # 静态资源 (dog.gif)
├── ico.png             # 图标源
├── gen-tts.mjs         # 语音生成脚本
├── 官方hook.md         # Codex hook 官方文档（参考用）
└── build-portable.bat  # 一键打包脚本
```

## 跨平台支持

| 平台 | 状态 |
|---|---|
| Windows 11 | ✅ 主测试平台（用 `command_windows` 字段，不依赖 bash） |
| macOS | 🧪 代码层面支持，未实测 |
| Linux | 🧪 同上 |

## 故障排查

| 现象 | 原因 | 怎么办 |
|---|---|---|
| 灯不动 | hooks 还没信任 | 跑 `/hooks` 完成 Trust |
| `/hooks` 没看到红绿灯条目 | Codex 启动早于 hooks.json 写入 | 退 Codex 重开 |
| 启动 Codex 警告 "hooks need review" | 这就是引导信任 | 跑 `/hooks` 信任即可 |
| 改了 exe 重新启动后又要 Trust | hook 命令哈希变了 | 这是 Codex 的安全机制，重新 Trust 一次 |
| 想强制刷新 hooks 配置 | 升级或改了内容 | 托盘 → "重新写入配置" → `/hooks` 重新 Trust |

## 鸣谢

灵感来自 [Claude-Code-Traffic-Light-Prompt](https://github.com/freed85-xiaozai/Claude-Code-Traffic-Light-Prompt) by 张顽心（Electron 版 Claude 红绿灯）。本项目是 Codex CLI 适配 + Tauri 2 重写版本。

## License

[MIT](LICENSE)
