# Typort 架构与模块契约（ARCHITECTURE.md）

> **定位**：对标 Typora 的极简原生 Markdown 编辑器，追求沉浸式无缝实时编辑（WYSIWYM）与极小资源占用。  
> **技术栈**：纯 Rust + 原生 `gpui 0.3`（零 WebView / 零 Electron / 零 Node 运行时）。  
> **首发主力平台**：Windows 与 macOS（Linux 同步纳入 CI 编译与测试）。

---

## 1. 核心设计原则与硬红线

1. **单一纯文本真相源（Single Source of Truth）**：磁盘文件始终为标准纯 Markdown（CommonMark + GFM）。编辑器内部以 `ropey::Rope` 作为唯一文档真相源，所有编辑与 Undo/Redo 直接作用于文本事务，**零 AST 往返序列化失真**。
2. **无缝实时预览（Active-Token Concealment）**：无双栏分屏预览；失焦时折叠 Markdown 语法标记并应用排版样式，光标/选区落入块前缀或行内语法范围时瞬时展开原始标记；`Mod+/` 切换源码模式为 O(1) 视图切换，天然保留光标偏移与滚动位置。
3. **极小资源占用（性能基线）**：
   - 严禁引入 Chromium / WebView / Node / Electron。
   - M3 数学公式与 M4 Mermaid 图表采用纯 Rust 渲染转 SVG/位图纹理缓存（`resvg` → GPUI `RenderImage`）。
   - 目标基线：空闲常驻内存 **< 35 MB**、冷启动 **< 150 ms**、10 万字长文档 60/120fps 流畅滚动。
4. **全局统一视觉规范**：焦点环、边框（`1px`）、圆角、字阶、对比度全部由 `typort-theme::ThemeTokens` 统一定义，禁止组件级私有样式变体；主界面无冗余工具栏，低频操作统一收进系统菜单、右键菜单与命令面板。

---

## 2. Cargo Workspace 目录契约

所有并行与串行开发卡必须严格遵守以下 crate 边界与依赖方向（禁止反向依赖）：

```text
typort/
├── Cargo.toml                      # Workspace 根配置，统一锁定依赖版本
├── Cargo.lock                      # 锁定依赖版本快照
├── README.md                       # 项目简介、安装升级、快捷键与排障文档
├── assets/
│   └── icons/                      # 品牌图标集（三端程序图标 + 应用内 PNG，编译期内嵌、零运行时外部路径）
│       ├── typort.svg              # 矢量源（Logo 母版）
│       ├── typort.ico              # Windows 多分辨率图标（16/24/32/48/64/128/256），由 build.rs 编入 .exe
│       ├── typort.icns             # macOS 图标集（.app 打包用）
│       ├── typort-16.png           # 16×16 位图
│       ├── typort-32.png           # 32×32 位图（标题栏 16×16 图标的内嵌源）
│       ├── typort-256.png          # 256×256 位图（关于弹窗 48×48 图标的内嵌源）
│       └── typort-1024.png         # 1024×1024 母版位图
├── docs/
│   ├── ARCHITECTURE.md             # 本架构与接口契约
│   ├── BUILD_ENV.md                # 受限构建主机的容器化编译与验证分层
│   ├── ICON_DESIGN.md              # 品牌图标设计规格与导出尺寸
│   └── ROADMAP.md                  # M1-M4 分期路线图与验收标准
├── crates/
│   ├── typort-core/                # 纯 Rust 核心引擎（零 gpui 依赖，100% 无头单测）
│   │   ├── src/
│   │   │   ├── lib.rs              # 公共导出
│   │   │   ├── buffer.rs           # TextBuffer(Rope) + Selection + EditOp + UTF-8/UTF-16 转换
│   │   │   ├── history.rs          # 事务级 Undo/Redo 栈（连续键入自动合并）
│   │   │   ├── parser.rs           # 增量 Markdown 解析（块级 + 行内 AST）
│   │   │   ├── projection.rs       # BlockProjection + Active-Token 折叠 + OffsetMap 双向映射
│   │   │   ├── outline.rs          # H1-H6 大纲提取 + 中英混排字数/阅读时长统计
│   │   │   ├── io.rs               # 文件读写（UTF-8、CRLF/LF 保留、原子写入）
│   │   │   ├── search.rs           # 文档内查找替换（大小写/整词/正则、单事务全部替换）
│   │   │   ├── smart_edit.rs       # 列表/引用续行与退块、Tab 升降级、成对符号补全
│   │   │   └── workspace_fs.rs     # Markdown 工作区文件树扫描与跨文件搜索
│   │   └── tests/
│   │       ├── core_engine.rs      # M1 文档核心引擎无头测试
│   │       ├── m2_core.rs          # M2 搜索、工作区与智能编辑无头测试
│   │       └── smart_fence.rs      # 反引号成对补全与围栏代码块 Enter/Backspace/光标映射回归
│   ├── typort-theme/               # 全局语义色板与排版 Token（仅轻量基础类型，可被 UI 消费）
│   │   ├── src/
│   │   │   ├── lib.rs              # ThemeMode, ThemeTokens, TypographyTokens, SpacingTokens
│   │   │   ├── github_light.rs     # 对标 Typora Github 亮色主题
│   │   │   └── night_dark.rs       # 对标 Typora Night 暗色主题
│   │   └── tests/
│   │       └── theme_tokens.rs     # 主题 Token 与对比度/焦点环不变量测试
│   ├── typort-editor/              # GPUI 编辑画布（依赖 typort-core + typort-theme + gpui）
│   │   ├── src/
│   │   │   ├── lib.rs              # 公共导出
│   │   │   ├── view.rs             # EditorView（ViewMode::Live | ViewMode::Source）+ 虚拟列表 + 写作模式/搜索高亮
│   │   │   ├── block_render.rs     # 块级 Live Preview 渲染器（Heading/Para/Quote/List/Code/Hr）+ 专注模式淡化
│   │   │   ├── code_block.rs       # 围栏代码块渲染（独立顶部信息条 CodeBlockHeader + 软换行代码体）
│   │   │   ├── source_render.rs    # 源码模式渲染器（行号 + Markdown 语法着色）
│   │   │   ├── wrapped_row.rs      # 软换行行元素 RowElement（shape_text + LayoutCache + 光标/命中几何）
│   │   │   ├── wrapped_text.rs     # 软换行文本布局（VisualLine → WrappedLine/WrappedTextLine 字节-坐标映射）
│   │   │   ├── highlight.rs        # 代码块高亮（syntect OnceLock 单例缓存）
│   │   │   ├── input.rs            # GPUI EntityInputHandler（中文 IME、选区、鼠标命中、UTF-8/UTF-16 转换）
│   │   │   ├── actions.rs          # GPUI Actions 定义与平台键位（ToggleSourceMode/Format/Undo/Redo/Focus/Typewriter 等）
│   │   │   ├── format_cmds.rs      # 段落/格式命令的纯 Rust 编辑计划（不依赖 GPUI，可从缓冲区与 AST 推导）
│   │   │   └── context_menu.rs     # 画布右键上下文菜单（格式、剪贴板、源码/专注/打字机模式）
│   │   └── tests/
│   │       ├── editor_logic.rs     # 编辑器纯逻辑测试
│   │       ├── editor_fence.rs     # 围栏代码块输入路径回归（issue #5）
│   │       ├── format_cmds.rs      # 段落/格式/剪贴板命令的编辑计划测试
│   │       ├── wrap_layout.rs      # 软换行宽度与代码块信息条契约集成测试
│   │       └── wrapped_text_layout.rs # 软换行纯逻辑测试（字节/坐标映射、CJK 断行、行高、装饰文本段）
│   └── typort-app/                 # 桌面入口二进制（依赖 typort-editor + typort-theme + typort-core + assets/icons）
│       ├── build.rs                # 仅 Windows 目标：winresource 将 assets/icons/typort.ico 编入 .exe 资源表
│       └── src/
│           ├── main.rs             # gpui_platform::application() 启动、系统菜单与全局键位绑定
│           ├── workspace.rs        # WorkspaceView（标题栏 + 侧边栏 + 编辑区 + 底栏 + 浮层与文档状态）
│           ├── workspace_menu.rs   # 菜单栏事件转发与菜单/帮助/更新动作处理（workspace 子模块）
│           ├── titlebar.rs         # 极简标题栏（Windows/macOS 原生窗口控制适配、品牌图标位、脏标记、源码模式芯片）
│           ├── app_icon.rs         # 内嵌品牌图标（include_bytes! 32/256 PNG）+ render_brand_icon(size)
│           ├── about_dialog.rs     # 「关于 Typort」弹窗（48×48 品牌图标、版本/仓库/日志目录/检查更新）
│           ├── menu_spec.rs        # 中文菜单单一真相源（macOS 原生菜单与 Windows/Linux 下拉共用的静态规格）
│           ├── menu_native.rs      # 由 menu_spec 生成的 GPUI 原生系统菜单适配
│           ├── menu_route.rs       # 菜单命令的焦点路由分类（编辑器自持命令先归位焦点再派发）
│           ├── menu_bar.rs         # Windows/Linux 标题栏内菜单栏与下拉面板状态机/渲染
│           ├── menu_spec_tests.rs  # 菜单规格与 GPUI 菜单映射测试
│           ├── menu_bar_tests.rs   # 菜单栏下拉状态机测试
│           ├── menu_native_tests.rs # 原生菜单适配测试
│           ├── help_docs.rs        # 内置中文帮助手册（Markdown 虚拟文档，无磁盘路径）
│           ├── recent_files.rs     # 「文件 → 最近文件」持久化存储（recent_files.toml）
│           ├── recent_files/
│           │   └── parser.rs       # recent_files.toml 顶层 files 数组的严格 TOML 解析
│           ├── statusbar.rs        # 极简底栏（源码切换、字数/选区统计浮层、写作模式徽标、更新徽标）
│           ├── file_ops.rs         # rfd 文件弹窗、新建/打开/保存/另存为、1.5s 防抖自动保存
│           ├── sidebar.rs          # 左侧边栏（文件树/文章列表、实时大纲、工作区搜索、拖拽调宽）
│           ├── find_bar.rs         # 悬浮查找替换条状态机与渲染（Aa/ab/.*、单条/全部替换）
│           ├── palette.rs          # 快速打开与命令面板（模糊子序列匹配、13 个内置命令）
│           ├── text_field.rs       # 基于 GPUI ElementInputHandler 的通用单行输入域（含 IME）
│           ├── crash_log.rs        # 全局 panic hook、平台日志路径解析、2 MiB 轮转落盘
│           ├── updater.rs          # GitHub Release 解析、semver 比较、SHA256SUMS 校验与状态模型
│           └── updater/
│               ├── archive.rs      # zip / tar.gz 二进制提取与摘要校验
│               ├── install.rs      # 网络请求（ureq + rustls）、原地替换、回滚与重启
│               ├── tests.rs        # 更新器纯逻辑单测
│               └── tests_install.rs # 替换/回滚/提取/HTTP 契约单测
└── .github/workflows/
    ├── ci.yml                      # macOS / Windows / Linux 三端 check + test + build
    └── release.yml                 # tag 触发的三端 Release 构建、资产打包、SHA256SUMS.txt 与发布
```

**依赖有向无环图**：
`typort-app` → `typort-editor` → (`typort-core`, `typort-theme`)。`typort-core` 不依赖任何 GUI crate。
`typort-app` 另外在编译期内嵌 `assets/icons/`：`app_icon.rs` 用 `include_bytes!` 内嵌 32/256 PNG（标题栏 16×16 与关于弹窗 48×48），`build.rs` 仅在 Windows 目标下用 `winresource` 把 `typort.ico` 编入 `.exe` 资源表（其余目标零额外依赖）。运行时不存在任何外部图标路径依赖。

---

## 3. 核心依赖选型（Workspace 锁定）

| 用途 | Crate | 说明 |
|---|---|---|
| GPU UI 框架 | `gpui = "0.3"` + `gpui_platform = "0.3"` | macOS 启用 `font-kit`；Linux 启用 `wayland`/`x11`；Windows 使用默认 Win32 + DirectWrite |
| 文本缓冲 | `ropey = "1"` | O(log N) 插入/删除/行列定位，支撑 10 万字大文档 |
| Markdown 解析 | `pulldown-cmark` 或 `tree-sitter` + `tree-sitter-md` | 详见 §4.2 契约：对外只暴露 `typort-core::parser` 统一结构，M1 保证精确 byte offset 块级/行内增量刷新 |
| 代码块语法高亮 | `syntect = "5"`（`default-fancy` 或 `default-onig` 按编译简洁度优先纯 Rust `fancy-regex`） | 零 C 编译依赖，启动通过 `OnceLock` 懒加载默认语法集 |
| 原生文件对话框 | `rfd = "0.15"` | 跨 Windows / macOS / Linux 原生系统弹窗 |
| 剪贴板 | `arboard = "3"` | 纯文本剪贴板 + M3 图片粘贴基础 |
| 配置与主题序列化 | `serde = "1"`, `toml = "0.8"` | 主题与用户偏好持久化 |

> 选型说明：代码块高亮在 M1 优先采用纯 Rust `syntect`（关闭 `onig` C 绑定，启用 `fancy-regex`），避免 Windows/macOS/Linux 三端交叉编译 C 依赖踩坑；Markdown 解析同样对外封装在 `typort-core::parser`，以精确字节偏移（`Range<usize>`）为准。

---

## 4. `typort-core` 跨模块数据结构契约

以下公共类型名称、字段语义与方法签名是 `typort-core` 与 `typort-editor` / `typort-app` 的对接契约，改动前需同步更新本文档：

### 4.1 缓冲与选区（`buffer.rs` & `history.rs`）

```rust
pub type ByteOffset = usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: ByteOffset,
    pub head: ByteOffset,
}

impl Selection {
    pub fn collapsed(offset: ByteOffset) -> Self;
    pub fn range(&self) -> std::ops::Range<ByteOffset>;
    pub fn is_collapsed(&self) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditOp {
    pub range: std::ops::Range<ByteOffset>,
    pub inserted: String,
}
```

- `TextBuffer` 必须提供：
  - `from_str(&str) -> Self`, `text(&self) -> String`, `len_bytes(&self) -> usize`, `len_lines(&self) -> usize`
  - `line_range(&self, line_idx: usize) -> Range<ByteOffset>`
  - `byte_to_line(&self, offset: ByteOffset) -> usize`
  - `byte_to_utf16(&self, offset: ByteOffset) -> usize` 与 `utf16_to_byte(&self, utf16: usize) -> ByteOffset`（供 GPUI `EntityInputHandler` / Windows & macOS IME 使用）
  - `apply_edit(&mut self, op: EditOp) -> EditOp`（返回逆操作用于 Undo）
  - `undo(&mut self) -> Option<Selection>` 与 `redo(&mut self) -> Option<Selection>`（500ms 内连续单字符键入合并为同一事务；换行、粘贴、格式快捷操作单独成事务）
  - `version(&self) -> u64`（单调递增修订号，用于驱动增量解析与脏状态判断）

### 4.2 块与行内语法模型（`parser.rs`）

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentAst {
    pub version: u64,
    pub blocks: Vec<BlockNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockNode {
    pub id: u64,
    pub range: std::ops::Range<ByteOffset>, // 含块前缀与尾部换行前内容
    pub kind: BlockKind,
    pub inlines: Vec<InlineSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Heading { level: u8, marker_range: std::ops::Range<ByteOffset> },
    Paragraph,
    BlockQuote { depth: u8, marker_range: std::ops::Range<ByteOffset> },
    ListItem {
        ordered: bool,
        number: Option<u64>,
        task: Option<bool>, // Some(true)=[x], Some(false)=[ ], None=普通列表
        indent: usize,
        marker_range: std::ops::Range<ByteOffset>,
    },
    CodeFence {
        language: Option<String>,
        open_fence_range: std::ops::Range<ByteOffset>,
        content_range: std::ops::Range<ByteOffset>,
        close_fence_range: Option<std::ops::Range<ByteOffset>>,
    },
    ThematicBreak,
    Blank,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSpan {
    pub range: std::ops::Range<ByteOffset>,         // 完整语法范围，例如 **bold**
    pub content_range: std::ops::Range<ByteOffset>, // 纯内容范围，例如 bold
    pub kind: InlineKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineKind {
    Bold,
    Italic,
    Strikethrough,
    InlineCode,
    Link { url: String },
}
```

### 4.3 实时投影与坐标双向映射（`projection.rs`）

核心规则（对标 Typora Seamless Live Preview）：
1. **块前缀显隐**：
   - `Heading`（`# `..`###### `）、`BlockQuote`（`> `）、`ListItem`（`- `/`1. `/`[ ] `）：当 `selection` 与该块相交时，前缀标记以 `syntax_marker` 弱色展示；光标移出该块后，前缀折叠（`BlockQuote` 显示左侧竖条，`ListItem` 显示圆点/序号/复选框）。
   - `CodeFence`：失焦时隐藏围栏反引号行并在右上角/右下角展示语言标签；光标落入该块时可编辑语言标签与代码正文。
2. **行内标记显隐**：
   - 当 `selection` 落入 `InlineSpan.range`（含起止边界 `range.start..=range.end`）时，起止语法符（如 `**`、`` ` ``、`[`、`]`、`(url)`）展开显示；光标移出后折叠，仅渲染 `content_range` 的富样式。
3. **双向坐标映射（`OffsetMap`）**：
   - 每个投影块输出：
     - `display_text: String`（实际交给 GPUI 排版引擎渲染的字符串）
     - `style_runs: Vec<StyledRun>`（相对于 `display_text` 的字节区间 + 语义样式枚举）
     - `offset_map: OffsetMap`：提供 `buffer_to_display(ByteOffset) -> usize` 与 `display_to_buffer(usize) -> ByteOffset`，保证鼠标点击定位、拖选、光标左右移动、IME 组合串定位 100% 精确，绝不出现“光标漂移”或落在非 UTF-8 字符边界。

### 4.4 大纲与字数统计（`outline.rs`）

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    pub byte_offset: ByteOffset,
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentStats {
    pub words: usize,           // CJK 每字计 1 词 + 英文按空白分词
    pub chars: usize,
    pub chars_no_spaces: usize,
    pub lines: usize,
    pub reading_minutes: usize, // 按 300 词/分钟向上取整（空文档为 0）
}
```

---

## 5. 平台适配契约（Windows & macOS 主力端）

| 能力 | macOS | Windows |
|---|---|---|
| 主修饰键 `Mod` | `Cmd` (`cmd`) | `Ctrl` (`ctrl`) |
| 窗口标题栏 | 统一透明标题栏 + 原生红黄绿交通灯，居中显示文件名与脏状态圆点 | 极简自定义/原生标题栏，左侧文件名与脏状态圆点，右侧标准最小化/最大化/关闭按钮 |
| 重做快捷键 | `Cmd+Shift+Z` | `Ctrl+Shift+Z` 与 `Ctrl+Y` 均支持 |
| 源码模式切换 | `Cmd+/` | `Ctrl+/` |
| 换行符保留 | 新建默认 `LF`；打开既有文件保留原行尾 | 新建默认 `LF`（可配置）；打开既有 `CRLF` 文件保存时保持原行尾 |
| 字体回退栈 | 正文：`-apple-system, PingFang SC`；代码：`SF Mono, Menlo` | 正文：`Segoe UI, Microsoft YaHei UI`；代码：`Cascadia Mono, Consolas` |

---

## 6. 研发与构建隔离规范（amd-server）

1. **禁止宿主机裸跑重型 Cargo 编译**：`amd-server` 上 `hermes-gateway.service` cgroup 存在内存上限，所有 `cargo check` / `cargo test` / `cargo build` 必须通过容器隔离执行，并设置 `CARGO_BUILD_JOBS=2`、开发/测试 profile 关闭 LTO。
2. **禁止多张重编译卡并发**：同一时刻最多运行 1 张涉及 Rust 重编译的看板卡，纯文档/设计卡不受限。
3. **验证分层**：
   - `typort-core` 与 `typort-theme`：无头单测覆盖所有解析、投影折叠、双向坐标映射、Undo/Redo、CJK 字数统计与文件原子写入。
   - `typort-editor` 与 `typort-app`：本地执行 `cargo fmt --check` + `cargo clippy --workspace --all-targets` + `cargo test --workspace`；Windows 与 macOS 实机可运行产物由 GitHub Actions CI 产出并在实机验收。
