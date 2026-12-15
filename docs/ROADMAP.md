# Typort 分期路线图与验收标准（ROADMAP.md）

> 对标 Typora 的 1:1 分期实施计划：先跑通 **M1 沉浸式单文实时编辑垂直切片**，经 Windows/macOS 实机验收通过后再进入下一里程碑。

---

## M1：核心垂直切片（沉浸式单文实时编辑 MVP）

**目标**：打开一个 `.md` 文件，即可获得 Typora 标志性的无分屏实时预览、光标进入显标、`Mod+/` 瞬切源码、中文 IME 输入、文件读写与亮/暗双主题。

| 批次 | 任务模块 | 核心交付 | 验收标准（DoD） |
|---|---|---|---|
| **M1-1** | 工程底座与跨平台 CI | Cargo Workspace（4 crates）、`typort-theme`（Github Light / Night Dark 全局 Token）、`.github/workflows/ci.yml`（macOS/Windows/Linux 三端） | `cargo check --workspace` 与 `cargo test -p typort-theme` 全绿；CI 工作流校验通过 |
| **M1-2** | `typort-core` 文档引擎 | `TextBuffer(Rope)`、Undo/Redo 事务、Markdown 块+行内解析、Active-Token 折叠投影与 `OffsetMap` 双向映射、大纲与中英字数统计、原子文件 I/O | 单元测试 ≥ 30 个覆盖所有 M1 语法块、行内显隐边界、UTF-8/CJK 坐标映射、CRLF/LF 保留与 Undo/Redo 合并，全部通过 |
| **M1-3** | `typort-editor` 实时画布 | GPUI `EditorView`（Live Preview 变高虚拟列表 + Source Code 模式）、M1 全量块/行内渲染、`syntect` 代码块高亮、GPUI `EntityInputHandler`（键盘/鼠标/选区/中文 IME）、基础格式快捷键（`Mod+B/I/K/1..6/0`） | 实时输入 `# 标题`、`**粗体**`、`[链接](url)`、列表、引用、代码块时失焦隐藏标记、光标移入展开；`Mod+/` 瞬切源码并保持光标偏移；中文 IME 组合输入无乱码/漂移 |
| **M1-4** | `typort-app` 极简窗口壳与闭环 | `WorkspaceView`（极简标题栏 + 正文画布 + 底部状态栏）、Windows/macOS 标题栏与快捷键适配、新建/打开/保存/另存为/自动保存、主题切换、底栏字数统计与模式切换按钮 | Windows 与 macOS 均能编译启动并打开/编辑/保存真实 `.md` 文件；空闲内存与冷启动纳入实测记录；无工具栏冗余按钮 |

---

## M2：工作区导航与沉浸写作模式

**目标**：补齐 Typora 日常长文写作与多文件管理的核心体验。

1. **左侧边栏（`Mod+Shift+L`）**：文件树/文章列表视图切换 + 实时 H1–H6 大纲（滚动联动高亮、点击平滑跳转）。
2. **沉浸式写作模式**：专注模式（`F8` 淡化非当前段）、打字机模式（`F9` 锁定视口垂直中线）、禅模式（`Mod+Shift+Enter` 隐藏全部壳层）。
3. **搜索与快速跳转**：文档内查找替换（`Mod+F` / `Mod+H`，支持正则/大小写/整词）、工作区全局搜索（`Mod+Shift+F`）、快速打开文件（`Mod+P`）、命令面板（`Mod+Shift+P`）。
4. **智能键位与菜单**：成对符号自动补全、列表/引用回车续行与 `Tab`/`Shift+Tab` 升降级、`Backspace` 智能退块、右键上下文菜单。

---

## M3：富块级交互与多媒体

**目标**：覆盖 Typora 高频专业写作块。

1. **GFM 表格可视化编辑器**：网格渲染、`Tab`/`Shift+Tab` 跳格、悬浮工具条调对齐与增删行列，底层实时写回标准管道表。
2. **图片内联与资源管理**：本地/相对路径图片内联渲染、粘贴/拖拽图片自动落盘 `./assets/` 并插入 Markdown 链接。
3. **LaTeX 数学公式（纯 Rust）**：行内 `$...$` 与块级 `$$...$$` 失焦渲染为矢量/纹理缓存，聚焦回退源码编辑。
4. **文档扩展与多标签**：YAML Front Matter 卡片、脚注/高亮/上下标、多标签页与多窗口、外部文件变更热重载（`notify`）。

---

## M4：图表、主题定制、导出与发布

**目标**：达到可公开分发的 1.0 桌面端发行版质量。

1. **Mermaid 轻量纯 Rust 渲染**：覆盖 Flowchart / Sequence / State，失焦渲染、聚焦编辑源码。
2. **自定义主题与偏好设置**：用户主题文件（TOML）热加载、极简设置面板（字体/字号/行宽/自动保存/图片目录规则）。
3. **导出能力**：原生导出单文件 HTML 与带书签 PDF（可选桥接系统 `pandoc` 支持 Docx/EPUB）。
4. **性能压测与发版流水线**：10 万字文档滚动帧率、内存 < 35 MB、冷启动 < 150 ms 回归基准；macOS `.dmg`、Windows 安装包/便携版、Linux AppImage 自动构建发布。
