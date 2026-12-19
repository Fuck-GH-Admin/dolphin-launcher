<p align="center">
  <img src="assets/logo/logo-horizontal.png" alt="Dolphin Launcher" width="340" />
</p>

<p align="center">
  <a href="README.md">🇺🇸 English</a> · <a href="README.id.md">🇮🇩 Bahasa Indonesia</a> · <strong>简体中文</strong>
</p>

# Dolphin Launcher

本仓库是 [Fuck-GH-Admin 维护的社区分支](https://github.com/Fuck-GH-Admin/dolphin-launcher)，派生自 [budicuy/dolphin-launcher](https://github.com/budicuy/dolphin-launcher)。感谢原作者 [budicuy](https://github.com/budicuy) 和所有上游贡献者。本分支增加了**简体中文界面**和**《白银之城》国服**支持。

Dolphin Launcher 是用 Rust 和 [GPUI](https://www.gpui.rs/) 编写的 Linux 原生游戏启动器。你可以直接下载、更新、修复和运行受支持的 Windows 游戏，也可以导入已有安装，无需为每款游戏单独安装官方启动器。

| 经典模式 | 手柄模式 |
| :---: | :---: |
| ![经典模式下的白银之城国服首页](.github/assets/classic-mode-zh-CN.webp) | ![手柄模式下的白银之城国服首页](.github/assets/gamepad-mode-zh-CN.webp) |

## 构建并运行本分支

需要 x86-64 Linux、Wayland 或 X11 桌面环境，以及支持 Rust 2024 版的工具链。仓库默认使用 Clang 和 mold 链接程序。编译 Windows 组件还需要 LLVM 的 `llvm-dlltool` 和 LLD 的 `lld-link`。

在 Ubuntu 或 Debian 上，可用以下命令安装构建依赖。请先确保已安装 Git 和 rustup。

```sh
sudo apt install build-essential pkg-config clang mold llvm lld \
  libfontconfig1-dev libwayland-dev libx11-dev libxcb1-dev libxcb-xkb-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libasound2-dev libudev-dev libvulkan-dev

git clone https://github.com/Fuck-GH-Admin/dolphin-launcher.git
cd dolphin-launcher
rustup target add x86_64-pc-windows-msvc
cargo build --locked --release -p dolphin-launcher
./target/release/dolphin-launcher
```

后续更新本分支时，在仓库目录运行 `git pull --ff-only`，再执行上面的构建命令。启动器默认从上游检查自身更新，安装上游版本可能会失去本分支的功能。游戏资源仍可直接在启动器内更新。

## 切换中文并安装国服

1. 首次启动时选择游戏目录和 Wine / Proton 前缀目录。
2. 按 **Tab** 打开设置，在 **Settings → General & UI → Language** 中选择 **简体中文**。切换立即生效，下次打开会沿用该设置。
3. 在游戏库选择 **白银之城 (Silver Palace CN)**，按界面提示下载或导入已有国服文件。**Silver Palace** 是国际服条目。切换界面语言不会改变游戏区服。
4. 完成安装后点击 **开始游戏**。

如果中文显示成方框，请确认系统已安装中文字体，例如思源黑体或 Noto Sans CJK。

## 支持的游戏

内置 14 款游戏，共 15 个条目。

| 游戏 | 启动器中的名称 |
| --- | --- |
| 原神 | Genshin Impact |
| 崩坏：星穹铁道 | Honkai: Star Rail |
| 绝区零 | Zenless Zone Zero |
| 崩坏 3 | Honkai Impact 3rd |
| 鸣潮 | Wuthering Waves |
| 战双帕弥什 | Punishing: Gray Raven |
| 明日方舟：终末地 | Arknights: Endfield |
| 异环 | Neverness to Everness |
| 白银之城 | 白银之城 (Silver Palace CN) / Silver Palace |
| Aniimo | Aniimo |
| 星布谷地 | Petit Planet |
| 明日方舟 | Arknights |
| 星塔旅人 | Stella Sora |
| 少女前线 2：追放 | Girls' Frontline 2: Exilium |

还可以通过 **添加本地游戏** 手动加入其他 Windows 游戏。这是实验性功能，[Dolphin Proton](https://github.com/budicuy/dolphin-proton) 为内置游戏精简了部分组件，其他游戏可能无法运行。

## 上游发行版与卸载

[上游官网](https://dolphinlauncher.vercel.app)的一键安装脚本和 [GitHub Releases](https://github.com/budicuy/dolphin-launcher/releases) 提供的是上游版本。如果需要简体中文和国服支持，请使用上面的源码构建步骤。

上游预编译包要求 64 位 Linux 和 `glibc >= 2.35`，支持 Wayland 和 X11。可下载 `Dolphin-Launcher-x86_64-*.tar.gz`，或运行以下命令安装上游测试版。

```sh
curl -fsSL https://dolphinlauncher.vercel.app/install.sh | sh -s -- --channel beta
```

通过安装脚本安装的版本可运行 `dolphin-launcher --uninstall` 卸载。直接运行源码构建产物无需执行这条命令。

## 开发与测试

使用 `make dev` 或 `make fresh` 前，先运行 `cargo install watchexec-cli`。**请谨慎使用 `make fresh`**，它会清除启动器配置、缓存、下载状态、Proton 前缀和部分运行环境。游戏安装目录会保留，前缀内的本地存档可能丢失。

```sh
make dev               # 监听文件变化并自动重启
make fresh             # 清除本地状态后启动开发模式
make test              # 运行工作区测试
make clippy            # 检查代码，将警告视为错误
make build             # 构建调试版
make build-production  # 构建发布版
```

简体中文文案位于 [zh_CN.json](crates/i18n/locales/zh_CN.json)。修改后运行 `cargo test -p dolphin-i18n`，检查语言文件的键名和占位符是否一致。

## 反馈与贡献

本分支的翻译或国服适配问题可向[本仓库提交修改](https://github.com/Fuck-GH-Admin/dolphin-launcher/pulls)。如果在上游版本也能复现，可向上游[报告问题](https://github.com/budicuy/dolphin-launcher/issues/new?template=bug_report.yml)或[申请支持新游戏](https://github.com/budicuy/dolphin-launcher/issues/new?template=game_request.yml)。

## 致谢与许可

项目使用 [gpui-ce](https://crates.io/crates/gpui-ce)、[Tokio](https://tokio.rs/)、[reqwest](https://github.com/seanmonstar/reqwest)、[sevenz-rust2](https://crates.io/crates/sevenz-rust2)、[Lucide Icons](https://github.com/lucide-icons/lucide)（ISC）、[Inter](https://github.com/rsms/inter) 和 [JetBrains Mono](https://github.com/JetBrains/JetBrainsMono)（均为 SIL OFL 1.1）。

Copyright (c) 2026 Dolphin Launcher Contributors。本分支沿用上游的 [MIT 许可证](LICENSE)。
