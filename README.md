# Typort

**极简、原生、纯 Rust 的 Markdown 编辑器** —— 对标 Typora 的沉浸式实时预览（Live Preview），基于 GPUI 直接渲染，零 WebView / Electron / Node 运行时。

[![CI](https://github.com/j9kkk/typort/actions/workflows/ci.yml/badge.svg)](https://github.com/j9kkk/typort/actions/workflows/ci.yml)
[![Release](https://github.com/j9kkk/typort/actions/workflows/release.yml/badge.svg)](https://github.com/j9kkk/typort/releases)
[![Rust](https://img.shields.io/badge/Rust-2024%20edition-orange?logo=rust)](https://github.com/j9kkk/typort)
[![GPUI](https://img.shields.io/badge/GPUI-0.3-4B8BBE)](https://github.com/j9kkk/typort)

Typort 以纯文本 Markdown 为唯一真相源（Single Source of Truth），在编辑画布中直接完成「所见即所得式」实时排版：光标离开语法后自动折叠标记，光标或选区进入时立即展开原始语法；`Mod+/` 在实时预览与源码模式之间瞬时切换，光标偏移与滚动位置保持不变。全部界面与排版由 Rust + `gpui 0.3` 原生绘制，不使用任何 WebView。

> 当前版本 **v0.1.0**：里程碑 **M1 + M2 已完成**，M3 / M4 规划中（详见 [docs/ROADMAP.md](docs/ROADMAP.md)）。

---

## 核心特性

### 原生渲染与实时编辑

- **纯 Rust + GPUI 原生 UI**：零 WebView / 零 Electron / 零 Node，单可执行文件交付。
- **沉浸式实时预览**：标题 `H1–H6`、段落、引用、无序 / 有序 / 任务列表、围栏代码块、分隔线；行内粗体、斜体、删除线、行内代码、链接。光标 / 选区离开语法范围时折叠标记并应用对应排版样式，进入时展开原始 Markdown。
- **`Mod+/` 源码模式**：O(1) 视图切换，源码视图带行号与 Markdown 语法着色，并保留光标偏移与滚动锚点；`syntect` 为围栏代码块提供按语言标签的语法高亮（纯 Rust `fancy-regex`，按需懒加载）。
- **中文 IME 完整支持**：GPUI `EntityInputHandler` 与 UTF-8 字节 / UTF-16 偏移双向映射，组合输入期间不误触发自动补全、不触发自动保存，中文 / Emoji 输入不会错位或截断字符。

### 文件与沉浸写作

- **左侧边栏**（`Mod+Shift+L`）：
  - **文件**：工作区 Markdown 文件树（可折叠目录）与扁平文章列表一键切换；
  - **大纲**：当前文档 H1–H6 实时大纲，随视口高亮当前章节，点击跳转；
  - **搜索**：跨文件工作区搜索（支持 `Aa` 大小写切换，最多展示 100 条命中），点击或回车打开命中位置；
  - 侧边栏宽度可拖拽调整（默认 240px，范围 200–360px）。
- **工作区文件夹**：`Mod+Shift+O` 选择文件夹作为工作区根目录；文件对话框筛选 `md` / `markdown` / `mdown` / `mkd`，另存为未写扩展名时自动补 `.md`。
- **专注模式**（`F8`）：淡化非当前段落（不透明度 0.35）。
- **打字机模式**（`F9`）：当前块保持在视口垂直中线。
- **禅模式**（`Mod+Shift+Enter`）：隐藏标题栏、侧边栏与底栏，仅保留居中编辑画布；`Esc` 退出。
- **文件持久化**：同目录临时文件 + `fsync` + `rename` 原子写入；打开既有文件时保留原本的 `CRLF` / `LF` 行尾，新建文档默认 `LF`；已关联路径的文档在停止编辑 1.5 秒后自动保存，标题栏显示未保存脏标记圆点，`Source Code` 芯片指示当前处于源码模式。
- **智能编辑与右键菜单**：列表 / 引用回车自动续写（有序列表自动递增、任务列表续写 `[ ]`），空列表项回车退出块；`Tab` / `Shift+Tab` 对行或选区缩进 / 反缩进；括号、引号、反引号等成对符号自动补全与对称删除；画布右键提供常用格式、剪贴板与视图切换操作。
- **撤销 / 重做**：事务级历史，500ms 内连续键入自动合并；每段 IME 组合输入作为独立撤销单元。
- **状态栏**：实时字数（CJK 每字计 1 词，英文按空白分词）、选区字数、详情浮层（字数 / 字符数 / 不含空格 / 行数 / 预计阅读时长，按 300 词/分钟向上取整）、侧边栏 / 源码模式 / 主题切换入口与写入模式徽标。
- **亮 / 暗双主题**：内置 `Github Light` 与 `Night Dark`，通过 `View → Toggle Light/Dark Theme` 或命令面板「切换主题」切换。

### 查找、跳转与命令

- **文档内查找替换**（`Mod+F` / `Mod+H`）：悬浮查找条，支持 `Aa` 大小写、`ab` 整词、`.*` 正则选项，以及单条替换与全部替换（整批替换为单个可撤销事务）；正则错误在条内提示。
- **工作区搜索**（`Mod+Shift+F`）：自动展开侧边栏并聚焦「搜索」标签。
- **快速打开**（`Mod+P`）：对当前工作区 Markdown 文件路径做模糊子序列匹配。
- **命令面板**（`Mod+Shift+P`，或在面板输入框键入 `>` 前缀进入命令模式）：提供 13 个高频命令，包括切换源码模式、专注 / 打字机 / 禅模式、切换侧边栏、切换主题、新建 / 打开文件、打开文件夹、保存、**复制崩溃日志路径**、**检查更新**、**安装更新**。支持 `↑` / `↓` 选择、`Enter` 执行、`Esc` 关闭。
- **系统菜单**：`File` / `Edit` / `Format` / `View`（macOS 另有 `Typort` 菜单），低频命令收进菜单与命令面板，主界面不设冗余工具栏。

### 在线升级与崩溃诊断

- **应用内在线直接升级**：启动时静默检查 GitHub Releases，也可从 `File → Check for Updates…` 或命令面板「检查更新」手动触发。发现新版本后底栏显示 `发现新版本 vX · 立即升级`，点击徽标或 `File → Install Update` 即可下载对应平台资产，用 `SHA256SUMS.txt` 校验 SHA-256 后解压，在当前可执行文件旁写入 `<exe>.new`、将旧版重命名为 `<exe>.old`、完成替换并启动新版本；任一步失败自动回滚，下次启动自动清理残留 `.old` 备份。
- **崩溃日志落盘**：全局 panic hook 将带 UTC 时间戳、版本、目标平台、panic 位置、消息与回溯的报告追加到平台日志文件，超过 2 MiB 时轮转为 `crash.log.1`。命令面板提供「复制崩溃日志路径」一键复制路径到剪贴板。

> 尚未实现（M3 / M4 规划中）：GFM 表格可视化编辑、图片内联与粘贴落盘、LaTeX 数学公式、YAML Front Matter、多标签 / 多窗口、Mermaid 图表、自定义主题与设置面板、HTML / PDF 导出、安装包（`.dmg` / 安装器 / AppImage）。详见 [docs/ROADMAP.md](docs/ROADMAP.md)。

---

## 安装与更新

### 从 GitHub Releases 下载

前往 [Releases](https://github.com/j9kkk/typort/releases) 下载对应平台压缩包（当前每个资产内均为根目录下的单个可执行文件）：

| 平台 | 架构 | Release 资产 | 包内可执行文件 |
|---|---|---|---|
| Windows | x64 | `typort-windows-x64.zip` | `typort.exe` |
| macOS | Apple Silicon (`arm64`) | `typort-macos-arm64.tar.gz` | `typort` |
| Linux | x64 | `typort-linux-x64.tar.gz` | `typort` |

解压后直接运行即可：

```bash
# macOS (Apple Silicon)
tar -xzf typort-macos-arm64.tar.gz
chmod +x typort

# Linux (x64)
tar -xzf typort-linux-x64.tar.gz
chmod +x typort
```

Windows 解压 `typort-windows-x64.zip` 后运行 `typort.exe`。

> **macOS 未签名提示**：当前 Release 产物未做 Apple 代码签名与公证。首次打开如被 Gatekeeper 拦截，可右键可执行文件选择「打开」，或在终端执行 `xattr -dr com.apple.quarantine ./typort`。
>
> **便携运行**：Typort 无需安装。应用内在线升级会在可执行文件同目录写入 `<exe>.new` / `<exe>.old`，请将可执行文件放在当前用户可写的目录中（例如用户主目录下的工具目录），否则在线升级会失败并保留原程序。
>
> **Linux 依赖**：预编译产物运行需系统具备 X11 / Wayland / OpenGL / Vulkan 等桌面图形库；构建依赖清单见 [docs/BUILD_ENV.md](docs/BUILD_ENV.md) 与 [`.github/workflows/ci.yml`](.github/workflows/ci.yml)。

### 校验 SHA256SUMS.txt

每个 Release 同时附带 `SHA256SUMS.txt`（每行格式为 `<64位小写十六进制 SHA-256>  <文件名>`），覆盖上述三个平台资产：

```bash
# Linux：一次性校验三个资产（需三个文件与 SHA256SUMS.txt 位于同一目录）
sha256sum -c SHA256SUMS.txt

# macOS：校验当前平台资产
grep 'typort-macos-arm64.tar.gz' SHA256SUMS.txt | shasum -a 256 -c -

# Windows PowerShell：生成本地摘要并对照 SHA256SUMS.txt
Get-FileHash .\typort-windows-x64.zip -Algorithm SHA256
```

### 应用内检查与安装更新

1. 启动时应用会静默检查一次更新（失败或无新版本不打扰）。
2. 手动检查：`File → Check for Updates…`，或在命令面板（`Mod+Shift+P`）执行「检查更新」。无新版本会短暂提示 `已是最新版本 vX`。
3. 发现新版本：底栏出现可点击徽标 `发现新版本 vX · 立即升级`。点击徽标，或选择 `File → Install Update` / 命令面板「安装更新」，应用将自动完成下载、SHA-256 校验、解压、原地替换与重启；替换失败会自动回滚到旧版本。
4. 在线升级依赖 GitHub Releases 中存在与版本标签一致的 Release（标签 `v<semver>`，需与 `Cargo.toml` 中 `[workspace.package].version` 一致）及对应平台资产、`SHA256SUMS.txt`。特殊网络 / 私有镜像场景可通过环境变量 `TYPORT_UPDATE_API_URL` 覆盖 Release API 地址，`TYPORT_GITHUB_TOKEN` 提供可选 Bearer Token。

---

## 常用快捷键

> `Mod` 在 macOS 上为 `Cmd`，在 Windows / Linux 上为 `Ctrl`。编辑区快捷键需画布拥有焦点；文件、侧边栏与面板快捷键全局生效。

### 文件与工作区

| 操作 | macOS | Windows / Linux |
|---|---|---|
| 新建文档 | `Cmd+N` | `Ctrl+N` |
| 打开文件 | `Cmd+O` | `Ctrl+O` |
| 保存 | `Cmd+S` | `Ctrl+S` |
| 另存为 | `Cmd+Shift+S` | `Ctrl+Shift+S` |
| 打开文件夹（工作区） | `Cmd+Shift+O` | `Ctrl+Shift+O` |
| 切换侧边栏（文件 / 大纲 / 搜索） | `Cmd+Shift+L` | `Ctrl+Shift+L` |
| 工作区搜索 | `Cmd+Shift+F` | `Ctrl+Shift+F` |
| 快速打开文件 | `Cmd+P` | `Ctrl+P` |
| 命令面板 | `Cmd+Shift+P` | `Ctrl+Shift+P` |
| 退出 | `Cmd+Q` | `File → Quit`（无专用快捷键） |

### 视图与写作模式

| 操作 | 快捷键 |
|---|---|
| 切换实时预览 / 源码模式 | `Mod+/` |
| 切换专注模式 | `F8` |
| 切换打字机模式 | `F9` |
| 切换禅模式 | `Mod+Shift+Enter` |
| 关闭当前浮层 / 退出禅模式 / 关闭右键菜单 | `Esc` |
| 切换亮 / 暗主题 | 无快捷键（`View → Toggle Light/Dark Theme` 或命令面板「切换主题」） |

### 编辑与格式

| 操作 | macOS | Windows / Linux |
|---|---|---|
| 撤销 | `Cmd+Z` | `Ctrl+Z` |
| 重做 | `Cmd+Shift+Z` | `Ctrl+Shift+Z`，另支持 `Ctrl+Y` |
| 全选 | `Cmd+A` | `Ctrl+A` |
| 查找 | `Cmd+F` | `Ctrl+F` |
| 查找并替换 | `Cmd+H` ¹ | `Ctrl+H` |
| 粗体 | `Cmd+B` | `Ctrl+B` |
| 斜体 | `Cmd+I` | `Ctrl+I` |
| 插入链接 | `Cmd+K` | `Ctrl+K` |
| 正文段落 | `Cmd+0` | `Ctrl+0` |
| 标题 1–6 级 | `Cmd+1` … `Cmd+6` | `Ctrl+1` … `Ctrl+6` |
| 缩进 / 反缩进（列表或选中行） | `Tab` / `Shift+Tab` | `Tab` / `Shift+Tab` |

¹ macOS 的 `Cmd+H` 同时是系统「隐藏」快捷键，可能被系统优先拦截；如未弹出查找替换条，请使用 `Edit → Replace…` 菜单。

查找条内：`Enter` 下一个匹配，`Shift+Enter` 上一个匹配；替换输入框内 `Enter` 替换当前匹配。命令面板：`↑` / `↓` 选择，`Enter` 确认。

---

## 问题反馈与崩溃日志

遇到崩溃或闪退时，请附带崩溃日志与复现步骤提交 [GitHub Issue](https://github.com/j9kkk/typort/issues)。

**日志路径**（文件名均为 `crash.log`）：

| 平台 | 路径 |
|---|---|
| Windows | `%LOCALAPPDATA%\Typort\logs\crash.log` |
| macOS | `~/Library/Application Support/Typort/logs/crash.log` |
| Linux | `$XDG_DATA_HOME/typort/logs/crash.log`，未设置 `XDG_DATA_HOME` 时为 `~/.local/share/typort/logs/crash.log` |

若对应环境变量缺失或平台目录不可用，回退到系统临时目录下的 `typort-logs/crash.log`。日志超过 2 MiB 时会轮转为 `crash.log.1`，历史旧日志会被覆盖。

**快速定位路径**：在应用内打开命令面板（`Mod+Shift+P`），执行「复制崩溃日志路径」，路径会写入剪贴板（底栏同时提示 `崩溃日志路径已复制：…`）。

每条崩溃记录包含 UTC 时间戳、Typort 版本号、目标平台（OS / 架构）、panic 位置（`文件:行:列`）、panic 消息以及 Rust 回溯信息。

---

## 从源码构建与测试

要求 Rust 稳定版工具链（Edition 2024）与 Cargo，Linux 还需安装原生图形开发库（X11 / Wayland / fontconfig / FreeType / libclang / Vulkan / OpenGL 等，完整列表见 [`.github/workflows/ci.yml`](.github/workflows/ci.yml) 与 [docs/BUILD_ENV.md](docs/BUILD_ENV.md)）。

```bash
# 格式检查与静态检查
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings

# 全工作区测试（typort-core / typort-theme 为纯无头单测）
cargo test --workspace

# 构建 release 二进制（Windows 产物为 target/release/typort.exe）
cargo build --release -p typort-app
```

- 在受限 Linux 构建主机上的容器化编译约定（资源限制、镜像与依赖补齐）见 [docs/BUILD_ENV.md](docs/BUILD_ENV.md)。
- 工作区结构：`typort-core`（纯 Rust 文档引擎与测试）、`typort-theme`（全局语义主题 Token）、`typort-editor`（GPUI 编辑画布）、`typort-app`（桌面壳、侧边栏、查找替换、命令面板、在线升级与崩溃日志）。详见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)。

命令行启动时传入文件路径可直接打开该文档：

```bash
typort path/to/note.md
```

---

## 文档与路线图

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) — 架构设计原则、crate 边界、核心数据结构契约与平台适配契约
- [docs/ROADMAP.md](docs/ROADMAP.md) — M1–M4 分期路线图与验收标准（**M1 + M2 已完成，M3 / M4 规划中**）
- [docs/BUILD_ENV.md](docs/BUILD_ENV.md) — 受限 Linux 主机的容器化编译与验证分层说明
