# Typort 构建环境与容器化编译说明（BUILD_ENV.md）

> 适用主机：`amd-server`（Ubuntu Linux，16 核 / 27 GB RAM，Docker 通过 `sg docker -c "..."` 调用）。
> 核心红线：**禁止在宿主机裸跑任何 `cargo check/test/build/clippy` 重编译命令**；一律在容器内以 `--user 1000:1000`、`CARGO_BUILD_JOBS=2` 执行。

---

## 1. 本机镜像与工具链实测（2026-12-15）

宿主机自带 `rustc 1.100.0 / cargo 1.100.0`（`~/.cargo/bin`），**仅用于 IDE 补全/读代码，不得用于编译**。

Docker 已有可复用镜像：

| 镜像 | 基础 | 体积 | 结论 |
|---|---|---|---|
| `nebula-buildenv:1`（`sha256:b8e956f3…`） | Debian 12 bookworm + rustup/cargo/rustc **1.100.0**，`/usr/local/cargo` 对 uid 1000 可写，含 `node`、`python3`、`git`、`pkg-config`、`gcc/g++`、`make` | 3.3 GB | **推荐复用**：可立即跑 `typort-core` / `typort-theme` 无头编译与单测；GPUI GUI crate 需补系统库（见 §3） |
| `docker.1panel.live/library/rust:1-bookworm` | 官方 rust 1-bookworm（rustc 1.100.0） | 2.24 GB | 不推荐：无任何 GUI/X11/Wayland/Vulkan 开发库 |

容器化最小冒烟实测（离线 std-only crate，`--user 1000:1000`、`CARGO_BUILD_JOBS=2`）：
`cargo build --offline` 退出码 0，产物 `target/debug/smoke` 归属 `joker:joker` 并可运行输出 `smoke=ok`。

镜像内已安装的 GPUI 相关库（实测 `dpkg -s` / `pkg-config`）：

- 已具备：`libxkbcommon-dev 1.5.0`、`libx11-dev 1.8.4`、`libxcb1-dev 1.15`、`libxcb-render0-dev 1.15`、`libwayland-dev 1.21.0`、`wayland-protocols`、`libvulkan-dev 1.3.239` + `libvulkan1`、`libfontconfig-dev 2.14.1`、`libfreetype-dev`、`libssl-dev 3.0.22`、`libgl-dev`、`libegl-dev`、`pkg-config`、`gcc/g++/make`。
- **缺失**：`libxkbcommon-x11-dev`（及运行时 `libxkbcommon-x11-0`）、`libxcb-xkb-dev`（及 `libxcb-xkb1`）、`libxcb-shape0-dev`、`libxcb-xfixes0-dev`（仅有运行时 `libxcb-xfixes0.so.0`）、`libx11-xcb-dev`、`clang` / `libclang-dev`（bindgen 类依赖需要）、`ld.lld` / `mold`（可选加速链接器）。

已实测这些缺失包在 Debian 12 bookworm 源中可解析（`apt-get install -s` 全部命中），补齐即可支撑 GPUI Linux 编译。

---

## 2. 容器化 Cargo 命令模板（必须照抄）

容器内 `HOME=/`，`CARGO_HOME=/usr/local/cargo` 可用但推荐挂载宿主机持久缓存；使用 `--network host` + 宿主机代理 `http://127.0.0.1:7890` 拉取 crates.io；宿主机侧的 `sg docker -c "..."` 由 shell 执行。

```bash
# 在 /home/joker/project/typort 下执行（替换 <IMAGE> 与 cargo 子命令）
sg docker -c "docker run --name typort-cargo-\$(date +%s) \
  --user 1000:1000 \
  --network host \
  -v /home/joker/project/typort:/work \
  -v /home/joker/.cache/typort-cargo-home:/cargo-home \
  --workdir /work \
  -e CARGO_HOME=/cargo-home \
  -e CARGO_TARGET_DIR=/work/target \
  -e CARGO_BUILD_JOBS=2 \
  -e CARGO_PROFILE_DEV_LTO=false \
  -e CARGO_PROFILE_TEST_LTO=false \
  -e http_proxy=http://127.0.0.1:7890 \
  -e https_proxy=http://127.0.0.1:7890 \
  -e no_proxy=localhost,127.0.0.1 \
  <IMAGE> \
  cargo test -p typort-core"
```

- `<IMAGE>` 取 `nebula-buildenv:1`（`typort-core` / `typort-theme`），或 `typort-buildenv:1`（含 GUI 库，见 §3）。
- 执行完清理容器：`sg docker -c "docker rm -f typort-cargo-<id>"`（不要用 `--rm` 或 `--context`，无头执行门控会拦截）。
- 先建缓存目录一次：`mkdir -p /home/joker/.cache/typort-cargo-home`。
- 同一时刻只允许 **1 张**涉及 Rust 重编译的看板卡运行；纯文档/设计卡不受限。
- `CARGO_BUILD_JOBS` 严禁超过 2；`dev`/`test` profile 保持 `lto = false`，禁止在宿主机或 worker cgroup 内裸跑编译（历史事故：宿主机 27 GB 内存被单次编译吃满触发 OOM）。

---

## 3. GPUI Linux 依赖缺口与 `typort-buildenv:1` 派生方案

**结论：现有镜像 `gpui_linux_deps_ready = false`。** `nebula-buildenv:1` 缺 5 个 X11/xkb 开发包（`libxkbcommon-x11-dev`、`libxcb-xkb-dev`、`libxcb-shape0-dev`、`libxcb-xfixes0-dev`、`libx11-xcb-dev`）及 `clang`/`libclang-dev`；`docker.1panel.live/library/rust:1-bookworm` 缺全部 GUI 库。因此：

- `typort-core`、`typort-theme`：**可立即**用 `nebula-buildenv:1` 无头构建与单测。
- `typort-editor`、`typort-app`（依赖 `gpui 0.3` + `gpui_platform` 的 `x11`/`wayland` 后端）：Linux 编译前必须先补齐系统库，二选一：

### 方案 A（本地推荐）：派生镜像 `typort-buildenv:1`

```dockerfile
FROM nebula-buildenv:1
USER root
RUN sed -i 's#http://deb.debian.org#http://mirrors.aliyun.com#g' /etc/apt/sources.list.d/debian.sources \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      libxkbcommon-x11-dev libxcb-xkb-dev libxcb-shape0-dev libxcb-xfixes0-dev \
      libx11-xcb-dev clang libclang-dev libvulkan1 \
 && rm -rf /var/lib/apt/lists/*
USER 1000:1000
```

构建命令（宿主机走代理）：

```bash
sg docker -c "docker build --network host \
  --build-arg HTTP_PROXY=http://127.0.0.1:7890 \
  --build-arg HTTPS_PROXY=http://127.0.0.1:7890 \
  -t typort-buildenv:1 -f Dockerfile.buildenv ."
```

> 注：当前仓库暂不落地 Dockerfile；M1-1 需要 Linux 编译 `typort-editor`/`typort-app` 时再补齐。若本机重建镜像，基础镜像拉取需加 `docker.m.daocloud.io/` 前缀（docker.io 直连被 reset）。

### 方案 B：GitHub Actions Linux runner

`ubuntu-latest` 上先安装：

```bash
sudo apt-get update && sudo apt-get install -y --no-install-recommends \
  build-essential pkg-config clang libclang-dev \
  libfontconfig-dev libfreetype-dev libssl-dev \
  libwayland-dev wayland-protocols libxkbcommon-dev libxkbcommon-x11-dev \
  libx11-xcb-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev \
  libxcb-xfixes0-dev libxcb-xkb-dev libvulkan-dev libvulkan1
```

再执行 `cargo fmt --all --check`、`cargo clippy --workspace --all-targets`、`cargo test --workspace`、`cargo build --workspace`。

---

## 4. 验证分层（M1 起执行）

| 层级 | crate | 环境 | 命令 |
|---|---|---|---|
| L1 无头单测（每卡必跑） | `typort-core`、`typort-theme` | `nebula-buildenv:1` 容器 | `cargo test -p typort-core -p typort-theme` |
| L2 工作区静态检查 | 全 workspace | `typort-buildenv:1` 或 CI Linux | `cargo fmt --all --check` + `cargo clippy --workspace --all-targets` |
| L3 全量测试 | 全 workspace | CI Linux / `typort-buildenv:1` | `cargo test --workspace` |
| L4 实机验收 | `typort-app` 二进制 | GitHub Actions 产出的 Windows / macOS 产物 | 实机运行验收 |

- 容器内一律 `--user 1000:1000`，避免 `target/` 出现 root 属主文件。
- Windows / macOS 真机运行验收由 CI 产物承担；本机（Linux 无显示）只做编译与测试校验。
