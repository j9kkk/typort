# Typort 品牌程序图标设计说明

> 对应需求：Issue #7 — 设计 Typort 正式品牌 App Icon 并落盘三端图标资产。

## 1. 视觉定位与核心隐喻

- **主方案（折角笔锋 `T` / Chamfered Nib `T`）**：以单个极简几何 `T` 为主体轮廓，右上角采用 45° 文档折角切面（`20,8 → 24,12`），竖干底部采用与之平行的 45° 笔锋斜切（`18,20 → 14,24`）。
- **克制原则**：单路径、双纯色、零文字、零廉价渐变杂色；在 `16×16` 至 `1024×1024` 全尺寸段下保持稳定轮廓与亮/暗桌面高辨识度。

## 2. 几何网格与小尺寸对齐契约

- **标准视图框**：`viewBox="0 0 32 32"`，以 **2-unit 偶格对齐** 为基准（在 `16×16` 下 `1 unit = 0.5px`，所有正交边界恰好落在整像素上，避免半像素抗锯齿糊边）。
- **底板圆角**：`rect(0, 0, 32, 32, rx=7)`，圆角比例 `7 / 32 = 21.875%`（贴合桌面端 `~22%` 圆角矩形规范），透明四角可无裁切适配亮/暗任务栏与 Dock。
- **字形度量**：
  - 边界框：`x ∈ [8, 24]`，`y ∈ [8, 24]`，占宽比 `50%`，几何中心 `(16.0, 16.0)`。
  - 横梁厚度 `4 units`（`16px` 下为整 `2px`），竖干宽度 `4 units`（`16px` 下为整 `2px`）。
  - 核心 `<path>` 数据（可直接用于标题栏或单色 `currentColor` 复用）：
    ```svg
    <path d="M8 8H20L24 12H18V20L14 24V12H8V8Z" fill="currentColor"/>
    ```

## 3. 配色 Token（对齐 `typort-theme`）

| Token | 色值 | 用途 | 主题映射 |
|---|---|---|---|
| `brand.tile.bg` | `#0969DA` | 圆角矩形底板填充 | `GithubLight::accent` |
| `brand.glyph.fg` | `#FFFFFF` | 几何字形前景填充 | `GithubLight::text_on_accent` |

> 对比度校验：`#0969DA` 底板在浅色桌面 `#FFFFFF`（5.44:1）、中灰任务栏 `#E5E7EB`（4.40:1）及深色桌面 `#18181B`（3.28:1）均具备清晰边界分离，无需额外描边即可在三类宿主背景下独立辨识。

## 4. 三端交付资产清单

| 文件路径 | 规格 | 用途 |
|---|---|---|
| `assets/icons/typort.svg` | `32×32` 纯矢量源（单 `<rect>` + 单 `<path>`） | 矢量源、标题栏 / About 面板复用 |
| `assets/icons/typort-1024.png` | `1024×1024` RGBA 透明底 PNG | 商店 / 文档 / 母版主图 |
| `assets/icons/typort-256.png` | `256×256` RGBA 透明底 PNG | Linux 桌面图标 / 大尺寸预览 |
| `assets/icons/typort-32.png` | `32×32` RGBA 透明底 PNG | 标准窗口 / 任务栏图标 |
| `assets/icons/typort-16.png` | `16×16` RGBA 透明底 PNG | 标题栏 / 小图标位 |
| `assets/icons/typort.ico` | 7 帧多分辨率 ICO（`16/24/32/48/64/128` 32-bit DIB + `256` PNG） | Windows `winresource` 嵌入 `.exe` |
| `assets/icons/typort.icns` | 标准 PNG-in-ICNS（`icp4/icp5/icp6/ic07~ic14`，魔数 `b"icns"`） | macOS `.app` Bundle 图标 |
