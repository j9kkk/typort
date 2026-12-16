//! Built-in Chinese help manuals opened as virtual documents inside the editor.
//!
//! Both manuals are shipped as Markdown source strings so they obey the same
//! real-time preview / source-mode toggle as user documents, and their outline
//! can be extracted with the exact same `typort-core` parser. They carry no
//! disk path: saving always routes through the "另存为" dialog so the built-in
//! resources can never be overwritten.

/// Built-in Markdown syntax guide identifier.
pub const MARKDOWN_GUIDE_ID: &str = "markdown-guide";
/// Built-in shortcuts cheat-sheet identifier.
pub const SHORTCUTS_GUIDE_ID: &str = "shortcuts-guide";

/// One built-in help document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpDoc {
    /// Stable identifier used to detect an already-open manual.
    pub id: &'static str,
    /// Short human title used in notices.
    pub title: &'static str,
    /// File name shown in the titlebar (also the Save As default name).
    pub file_name: &'static str,
    /// Markdown source rendered by the editor.
    pub content: &'static str,
}

/// Markdown syntax guide.
pub const MARKDOWN_GUIDE: HelpDoc = HelpDoc {
    id: MARKDOWN_GUIDE_ID,
    title: "Markdown 语法指南",
    file_name: "Markdown 语法指南.md",
    content: r##"# Markdown 语法指南

欢迎使用 Typort！这份内置手册既是语法参考，也是可以直接动手练习的示例文档。

> 提示：按 `Mod+/` 可以在「实时预览」与「源码模式」之间来回切换，对照查看每一段 Markdown 的渲染结果与原始写法。按 `Mod+S` 时，Typort 会弹出「另存为」对话框，不会覆盖这份内置手册。

## 实时预览与源码模式

Typort 默认使用**实时预览**模式：标记符号会弱化显示，编辑的同时就能看到排版效果。按下 `Mod+/` 切换到**源码模式**后，所有 `#`、`**`、反引号等标记都会完整显示，方便逐字符对照学习；再按一次即可返回实时预览。

## 标题

在行首写 1 到 6 个 `#`，后面跟一个空格，即可创建对应级别的标题：

# 一级标题
## 二级标题
### 三级标题
#### 四级标题
##### 五级标题
###### 六级标题

也可以使用菜单「段落 → 标题 1…6」或快捷键 `Mod+1` 至 `Mod+6`，`Mod+0` 恢复为正文。

## 强调

- **加粗**：用两个星号包裹，例如 `**加粗文字**`
- *斜体*：用一个星号包裹，例如 `*斜体文字*`
- ~~删除线~~：用两个波浪线包裹，例如 `~~删除线~~`
- 组合使用：***加粗斜体***、**加粗中的 *斜体* 文字**

对应快捷键：`Mod+B` 加粗、`Mod+I` 斜体、`Mod+Shift+X` 删除线。

## 列表

### 无序列表

以 `-`、`*` 或 `+` 加空格开头：

- 第一项
- 第二项
  - 嵌套子项
  - 另一个子项
- 第三项

### 有序列表

以数字加点加空格开头，Typort 会自动续接编号：

1. 打开一份文档
2. 写下今天的想法
3. 保存到本地

### 任务列表

在列表项里加入方括号即可制作待办清单：

- [ ] 尚未完成的任务
- [x] 已经完成的任务
- [ ] 可以继续添加新的待办

## 引用

在段落前写 `>` 即可引用他人的观点或摘录：

> 写作不是把想到的东西倒出来，而是把想清楚的东西留下来。
>
> 引用中可以包含 **强调** 和 `行内代码`，也可以有多行。

多个 `>` 可以嵌套引用：

> 第一层引用
> > 第二层引用

## 行内代码

用反引号把代码片段包起来，例如 `let answer = 42;` 或者 `Mod+Shift+P`。需要显示反引号本身时，可以用双反引号包裹：`` `code` ``。

快捷键 `Mod+E` 可以切换行内代码。

## 代码块

用三个反引号包裹多行代码，并可在开头注明语言以获得语法高亮：

```rust
fn main() {
    let greeting = "你好，Typort";
    println!("{greeting}");
}
```

```python
def outline(items):
    for level, title in items:
        print(f"{'#' * level} {title}")
```

快捷键 `Mod+Shift+K` 可以插入围栏代码块。

## 链接

- 行内链接：[Typort 项目主页](https://github.com/j9kkk/typort)
- 自动链接：<https://github.com/j9kkk/typort>
- 带标题的链接：[Markdown 规范](https://commonmark.org "CommonMark")
- 引用式链接：[快捷键速查][shortcuts]

[shortcuts]: https://github.com/j9kkk/typort

快捷键 `Mod+K` 可以插入链接。

## 分割线

在单独一行写三个或更多 `-` 即可生成分割线：

---

## 专注、打字机与禅模式

- **专注模式**（`F8`）：淡化当前段落之外的文字，让注意力回到正在写的那一句。
- **打字机模式**（`F9`）：让光标所在行始终保持在窗口垂直方向的中间位置。
- **禅模式**（`Mod+Shift+Enter`）：隐藏标题栏、侧边栏和状态栏，只留下居中的写作画布；按 `Esc` 或再次按下快捷键退出。

三种模式可以自由组合，专注模式与打字机模式的状态会显示在底部状态栏右侧。

## 三端 Mod 键说明

手册中的 `Mod` 指「平台主修饰键」：

- **macOS**：`Command ⌘`
- **Windows**：`Ctrl`
- **Linux**：`Ctrl`

例如 `Mod+S` 在 macOS 上是 `⌘S`，在 Windows 与 Linux 上是 `Ctrl+S`。

## 保存与练习

这份文档是内置示例：你可以随意修改内容并切换源码模式练习，按 `Mod+S` 时会自动弹出「另存为」对话框，把练习结果保存到你自己的位置，不会改动内置资源。

想快速查找所有按键？请打开「帮助 → 快捷键速查」。
"##,
};

/// Typort keyboard shortcuts cheat sheet.
pub const SHORTCUTS_GUIDE: HelpDoc = HelpDoc {
    id: SHORTCUTS_GUIDE_ID,
    title: "快捷键速查",
    file_name: "Typort 快捷键速查.md",
    content: r##"# Typort 快捷键速查

> 本页列出 Typort 的全部常用快捷键。`Mod` 在 macOS 上是 `Command ⌘`，在 Windows 与 Linux 上是 `Ctrl`。按 `Mod+/` 可以切换到源码模式查看原始写法。

## 三端 Mod 键对照

| 平台 | 主修饰键 | 复制 | 保存 | 源码模式切换 |
| --- | --- | --- | --- | --- |
| macOS | `Command ⌘` | `⌘C` | `⌘S` | `⌘/` |
| Windows | `Ctrl` | `Ctrl+C` | `Ctrl+S` | `Ctrl+/` |
| Linux | `Ctrl` | `Ctrl+C` | `Ctrl+S` | `Ctrl+/` |

## 文件

- `Mod+N`：新建文档
- `Mod+O`：打开文件
- `Mod+Shift+O`：打开文件夹
- `Mod+S`：保存（未绑定路径或内置手册会弹出「另存为」）
- `Mod+Shift+S`：另存为
- `⌘Q`（仅 macOS）：退出 Typort

## 编辑

- `Mod+Z`：撤销
- `Mod+Shift+Z`：重做
- `Mod+X`：剪切
- `Mod+C`：复制
- `Mod+V`：粘贴
- `Mod+A`：全选
- `Mod+F`：查找
- `Mod+H`：查找与替换
- `Mod+P`：快速打开工作区文件
- `Mod+Shift+P`：命令面板

## 段落

- `Mod+0`：正文
- `Mod+1` … `Mod+6`：标题 1 至标题 6
- `Mod+Shift+K`：围栏代码块
- 「段落」菜单：有序列表、无序列表、任务列表、引用、分割线

## 格式

- `Mod+B`：加粗
- `Mod+I`：斜体
- `Mod+Shift+X`：删除线
- `Mod+E`：行内代码
- `Mod+K`：插入超链接

## 视图与写作模式

- `Mod+Shift+L`：切换侧边栏
- `Mod+Shift+F`：工作区搜索
- `Mod+/`：实时预览 / 源码模式切换
- `F8`：专注模式（淡化其他段落）
- `F9`：打字机模式（光标行居中）
- `Mod+Shift+Enter`：禅模式（隐藏全部窗口装饰）
- `Esc`：关闭查找栏、命令面板或退出禅模式

## 帮助

- 「帮助 → Markdown 语法指南」：打开内置语法手册
- 「帮助 → 快捷键速查」：打开本页
- 「帮助 → 检查更新…」：检查 GitHub Releases 上的新版本
- 「帮助 → 打开日志目录」：打开崩溃日志所在文件夹
- 「帮助 → 关于 Typort」：查看版本号、仓库地址与日志路径

> 底部状态栏右侧常驻当前版本芯片，点击它同样可以立即检查更新。
"##,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_manuals_are_non_empty_chinese_markdown() {
        for doc in [MARKDOWN_GUIDE, SHORTCUTS_GUIDE] {
            assert!(!doc.id.is_empty());
            assert!(!doc.title.is_empty());
            assert!(doc.file_name.ends_with(".md"), "{}", doc.file_name);
            assert!(doc.content.chars().count() > 400, "{} too short", doc.id);
            assert!(doc.content.starts_with("# "), "{} needs an H1", doc.id);
            assert!(
                doc.content.contains("Mod+"),
                "{} documents shortcuts",
                doc.id
            );
            assert!(
                doc.content.contains("macOS") && doc.content.contains("Windows"),
                "{} documents platform modifiers",
                doc.id
            );
        }
    }

    #[test]
    fn markdown_guide_covers_every_required_syntax_topic() {
        let content = MARKDOWN_GUIDE.content;
        for topic in [
            "标题",
            "强调",
            "无序列表",
            "有序列表",
            "任务列表",
            "引用",
            "围栏",
            "行内代码",
            "链接",
            "分割线",
            "实时预览",
            "源码模式",
            "专注模式",
            "打字机模式",
            "禅模式",
            "三端 Mod 键说明",
            "另存为",
        ] {
            assert!(content.contains(topic), "guides must cover {topic}");
        }
        assert!(content.contains("```rust"));
        assert!(content.contains("- [ ]"));
        assert!(content.contains("> "));
        assert!(content.contains("---"));
    }

    #[test]
    fn shortcuts_guide_covers_three_platforms_and_core_bindings() {
        let content = SHORTCUTS_GUIDE.content;
        for expected in [
            "macOS",
            "Windows",
            "Linux",
            "Command",
            "Ctrl",
            "Mod+S",
            "Mod+/",
            "F8",
            "F9",
            "Mod+Shift+Enter",
            "Mod+Shift+P",
        ] {
            assert!(content.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn built_in_manuals_parse_into_headings_outline() {
        let guide = typort_core::outline(MARKDOWN_GUIDE.content);
        assert!(guide.len() >= 10, "guide outline: {guide:?}");
        assert_eq!(guide[0].level, 1);
        assert!(guide[0].title.contains("Markdown 语法指南"));
        let titles: Vec<&str> = guide.iter().map(|item| item.title.as_str()).collect();
        for expected in [
            "实时预览与源码模式",
            "标题",
            "强调",
            "列表",
            "引用",
            "行内代码",
            "代码块",
            "链接",
            "分割线",
            "专注、打字机与禅模式",
            "三端 Mod 键说明",
        ] {
            assert!(
                titles.iter().any(|title| title.contains(expected)),
                "outline missing {expected}: {titles:?}"
            );
        }
        assert!(guide.iter().all(|item| (1..=6).contains(&item.level)));
        assert!(guide.iter().all(|item| !item.title.trim().is_empty()));

        let shortcuts = typort_core::outline(SHORTCUTS_GUIDE.content);
        assert!(shortcuts.len() >= 6);
        assert_eq!(shortcuts[0].level, 1);
        assert!(shortcuts[0].title.contains("快捷键速查"));
        assert!(
            shortcuts
                .iter()
                .all(|item| (1..=6).contains(&item.level) && !item.title.is_empty())
        );
    }
}
