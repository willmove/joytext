# JoyText

<img src="assets/joytext-window.png" alt="JoyText 应用图标" width="96">

JoyText 是使用 Rust 与 CPUI 构建的原生桌面文本编辑器。它使用 CPU 绘制界面，按可见行排版，支持多标签和多光标编辑、Markdown 实时预览、源码着色、双向文字混排和大日志检索。

**v0.4.0 新增 [Markdown 实时预览](#markdown-与帮助)**。打开 Markdown 文件后，按 `Ctrl+Shift+M`（macOS 上按 `⌘+Shift+M`）即可并排查看源码和预览。可在预览中勾选任务、查看公式与 Mermaid 图表，或在正文和文末脚注之间跳转。

![Windows 上打开 Cargo.toml 的 JoyText 窗口](docs/windows-desktop.png)

## 下载正式版

| 系统 | 文件名中的架构 | 下载与运行 |
| --- | --- | --- |
| Windows 10 或更新版本 | `x64`、`x86`（32 位）、`arm64` | 解压 `JoyText-windows-<架构>.zip`，运行 `joytext.exe`。 |
| macOS 13 或更新版本 | `arm64`（Apple Silicon）、`x86_64`（Intel） | 解压 `JoyText-macos-<架构>.zip`，将 `JoyText.app` 拖入「应用程序」后打开。 |
| Linux（glibc） | `x86_64`、`aarch64`、`i686`、`armv7`、`powerpc64le`、`riscv64`、`s390x` | 下载 `.deb` 或解压 `.tar.gz` 后运行 `./joytext`。前三种架构也提供 AppImage。 |
| Alpine Linux 3.23（musl） | `x86_64`、`aarch64` | 解压 `JoyText-linux-musl-<架构>.tar.gz`，在图形会话运行 `./joytext`。 |

[下载最新正式版及 SHA-256 校验清单](https://github.com/willmove/joytext/releases/latest) · [v0.4.1 发布说明 / Release Notes](docs/releases/v0.4.1.md)

从 v0.3.2 起，macOS 正式版使用 Developer ID 签名并通过 Apple 公证。如果旧版被系统拦截，请下载最新正式版。`main` 分支的测试构建仍使用临时签名，从浏览器下载后可能被系统拦截。

## 应用内更新

带更新功能的构建会在启动后后台检查 [GitHub 正式版](https://github.com/willmove/joytext/releases/latest)。也可以打开“帮助 → 检查更新”。发现新版后，在应用内下载并验证更新。便携版选择“安装并重启”，Debian 安装包按下方步骤授权。重启前可以保存、放弃修改或取消重启。重启后 JoyText 会重新打开原先打开的磁盘文件。

遇到网络超时或连接中断时，JoyText 最多自动重试两次。下载中断后会尝试从断点继续，服务器不支持续传时会重新下载。更新器优先使用环境变量中的代理，也能读取 macOS 和 Windows 的手动系统代理设置。如果仍然超时，请检查网络和代理，或在更新对话框中打开下载页手动安装。

| 发布包 | 应用内更新 |
| --- | --- |
| Windows ZIP | 支持，解压到当前用户可写的目录。 |
| macOS `.app`（Apple Silicon、Intel） | 支持，在当前用户可写且支持应用包交换的卷上运行，例如 APFS 上的 `~/Applications`。 |
| Linux AppImage 或 `.tar.gz` | 支持，放在当前用户可写的目录运行。 |
| Debian `.deb`（含统信 UOS、deepin） | 支持。需要带更新助手的 JoyText 安装包、APT、`pkexec` 和桌面授权服务。 |

**首次启用 .deb 更新**　如果“检查更新”只显示“打开下载页”，请先用系统安装器手动安装一次带更新助手的新版 `.deb`。v0.3.2 及更早的官方 `.deb` 未包含此助手。以后有新版本时，选择“下载更新 → 授权安装”，在系统对话框中确认，安装成功后选择“立即重启”。取消授权可以稍后重试。

JoyText 根据当前架构下载 `.deb`，验证文件大小和 SHA-256，并核对包名、版本和架构。系统授权后，更新助手再次验证安装包，由 APT 升级 `joytext`。受管设备如不允许安装软件，请联系管理员。

v0.1.0 用户需要手动下载并安装新版，v0.2.0 及以上便携包支持通过应用内更新升级。发布新版时，将 `Cargo.toml` 和 `Cargo.lock` 的版本同步后推送匹配的 `vX.Y.Z` 标签。构建、测试和打包全部通过后，GitHub Actions 会将对应架构的产物发布为正式版。
直接用 `cargo run` 启动的开发构建在更新对话框中提供下载入口。

## 从 main 下载最新构建

打开最近一次成功的 Desktop checks，从页面底部的 Artifacts 下载对应架构，解开外层 ZIP。GitHub 登录后可下载最近 7 天的构建。[GitHub Actions 构建](https://github.com/willmove/joytext/actions/workflows/ci.yml?query=branch%3Amain)

### Linux 安装

Debian 及兼容发行版可用 `sudo apt install ./JoyText-linux-x86_64.deb` 安装，以便在应用菜单中启动。按上表替换文件名中的架构。32 位 ARM 适用于 ARMv7 硬浮点系统（如 Debian `armhf`）。`powerpc64le` 对应 Debian `ppc64el`，`i686` 对应 Debian `i386`。

Omarchy / Arch Linux 等带图形会话的发行版可使用对应架构的 AppImage。例如，下载 x86_64 包后运行以下命令。

```sh
image="JoyText-linux-x86_64.AppImage"
chmod +x "$image"
"./$image"
```

FUSE 无法挂载时，可运行 `"./$image" --appimage-extract-and-run`。glibc 构建的系统基线为 x86_64 和 aarch64 的 Ubuntu 20.04（glibc 2.31，兼容银河麒麟 V10 SP1、UOS 20 等）、i686、armv7 和 powerpc64le 的 Debian 12，以及 riscv64 和 s390x 的 Debian 13。便携包需要系统的 Fontconfig、libxkbcommon 和所用图形会话的显示库。Alpine 使用 `linux-musl` 压缩包，CI 覆盖 Alpine 3.23 的 X11 启动。[AppImage 运行说明](https://docs.appimage.org/user-guide/run-appimages.html) · [Omarchy 桌面验收](docs/TESTING.md#omarchy-hyprland-appimage-验收)

## 从源码运行

安装 Rust 1.98 或更新的稳定工具链。在项目目录运行以下命令，可以同时打开多个文件。

```sh
cargo run --locked --release -- Cargo.toml src/main.rs
```

省略文件参数会打开空白标签。Windows 发布程序位于 `target/release/joytext.exe`，Linux 和 macOS 的程序位于 `target/release/joytext`。Windows 使用 MSVC 工具链，macOS 需要 Xcode Command Line Tools。Linux 桌面使用系统字体和 X11 或 Wayland，文件选择优先使用桌面门户，也可使用 zenity 或 kdialog。[CPUI 平台说明](https://github.com/DEEIX-AI/cpui#platforms)

在 macOS 上运行以下命令可构建并启动带 Finder 和 Dock 图标的原生应用包。脚本末行输出应用包路径。默认位于 `target/macos/JoyText.app`，可从 Finder 双击启动。

```sh
./scripts/bundle-macos.sh
open target/macos/JoyText.app
```

本地应用包使用临时签名（ad hoc）。打包脚本从 `assets/joytext.png` 生成多分辨率 ICNS。窗口图标使用同一图稿的 128 像素版本 `assets/joytext-window.png`。

macOS 正式发布流程对两个架构分别使用 Developer ID Application 签名，提交 Apple 公证并将票据装订到应用包。发布前须配置 [macOS 签名与公证凭据](docs/TESTING.md#macos-签名与公证)。缺少凭据或校验失败会停止发布。

## 启动与环境兼容

打开窗口之前，JoyText 先检查字体和显示服务器：能自行恢复的先恢复，不能恢复的让用户看到原因。

- **字体**：系统的字体一个都打不开时（例如 Fontconfig 缓存损坏，或系统没有安装字体），改用常见发行版自带的字体文件，最后使用内置的 DejaVu Sans Mono，并在状态栏提示。字体正常的系统不受影响，界面仍用系统字体。
- **显示服务器**：Linux 上，`WAYLAND_DISPLAY` 指向已经退出的合成器时，自动改经 X11（XWayland）重新启动；只拿到失效的 `DISPLAY`、而会话的 Wayland 套接字可用时，自动改经 Wayland。只切换一次。
- **启动失败**：窗口或渲染器无法创建时，以退出码 1 结束，原因和环境变量写入配置目录的 `error.log`。从桌面启动时弹出系统对话框，从终端启动时写入标准错误。设置 `JOYTEXT_NO_DIALOG=1` 可关闭对话框。
- **崩溃**：panic 的原因同样记入 `error.log`，主线程上的 panic 在结束前显示原因。未保存的内容仍由崩溃恢复副本保护。
- **后台线程**：系统无法创建线程时，打开、保存和恢复副本改在界面线程同步完成。
- **大文件**：只打开普通文件，64 位进程最大 1 GiB，32 位 256 MiB。超限、目录或设备文件、内存不足都会给出提示，不会中断程序。

## 编辑与保存

- 从菜单、拖放或命令行打开文件，双击标签右侧空白处新建标签。每个标签独立保留选区、视口和撤销历史。关闭有修改的标签或窗口时可以保存、放弃或取消。
- 左右移动和退格按字素处理，支持鼠标拖选、输入法预编辑、剪贴板、自动缩进、选区增减缩进、复制行、去行尾空白及大小写转换。
- 按住 Mod 点击可添加或移除光标，也可从“编辑”菜单向上一行或下一行添加。输入、粘贴与删除应用到各光标，单次操作可一次撤销。Esc 保留主光标。
- 双向混排支持同一行中的阿拉伯文、希伯来文、中文和拉丁文字。点击与选区跟随可视布局，左右键按逻辑字素移动。Linux 输入法和纯 Wayland 的原生验收进度见[平台记录](docs/TESTING.md#linux-原生桌面验收)。
- 支持普通、全词、区分大小写和正则查找。结果可双向环绕，支持单处及全部替换。正则替换使用 `$1` 或 `${name}` 引用捕获组。批量替换可一次撤销。
- “搜索 → 在目录中查找”递归检索磁盘上的文本文件，可取消。文件筛选支持逗号分隔的通配符，例如 `*.rs, docs/**/*.md`。点击结果打开文件并定位，在缓冲区已修改时重新确认匹配。
- 自动识别 UTF-8、UTF-8 BOM、带 BOM 的 UTF-16 LE/BE 和可无损往返的 GB18030。混合行尾及末尾空行按原样读写，也可以从“格式”菜单统一换行和转换编码。
- 保存使用同目录临时文件和原子替换。磁盘内容发生变化时，编辑器保留本地编辑并提示另存。保存期间继续输入的内容会保持未保存状态。
- 崩溃重启后自动打开已经写入恢复副本的未保存文档，包括未命名标签。恢复的内容仍需保存。保存或确认放弃后清理对应副本。
- 支持折行、行号、字体类型与自定义字体、字号与字重、行距与段距、制表宽度、浅色和深色外观。

## 系统偏好设置

通过菜单栏“文件 → 系统偏好设置…”（快捷键 `Mod+,`）或右上角设置按钮打开，提供四个分类标签：

- **常规**：界面语言（跟随系统或 8 种内置语言）、浅色/深色/跟随系统外观、显示行号、自动折行、制表宽度。
- **字体与排版**：系统等宽 / 无衬线 / 衬线或自定义系统字体与本地字体文件（`.ttf` / `.otf` / `.ttc` / `.otc`）、字号（默认 14 px，可选 10–36 px）、字重（300–700）、行距（1.00–3.00 倍）与段距（0–48 px）。
- **快捷键**：按命令或快捷键搜索，支持按键录制与手动输入、冲突自动重分配提示、单条清除/恢复默认以及一键重置全部快捷键；修改即时生效并同步保存到 `keymap.conf`。
- **保存与恢复**：已命名文件自动保存及间隔、保存时清除行尾空白、保存时确保末尾换行、新建文档默认编码与默认行尾、崩溃恢复开关、启动时恢复上次打开的文件、打开配置目录、清除最近文件与恢复全部默认设置。

## 语法高亮与界面语言

- 支持 144 种语法模式（含纯文本共 145 种），涵盖 Rust、Python、JavaScript、TypeScript、JSX、TSX、C、C++、C#、Go、Java、Kotlin、Swift、Ruby、PHP、HTML、CSS、Vue、Svelte、SQL、JSON、TOML、YAML、Markdown、Elixir、Haskell、Scala、OCaml、Zig、Nix、Terraform、Protobuf、GraphQL、LaTeX、PowerShell、Verilog、VHDL、GLSL 等。可按扩展名或 `Dockerfile`、`Makefile`、`.gitignore`、`.env` 等文件名自动识别。
- “格式 → 语法高亮”通过多级子菜单展示全部语言与格式：顶层提供自动识别、纯文本、Markdown 与“选择语法…”搜索面板，下方按“常用语言与格式”及 8 个字母分组（`A – B` 至 `T – Z`）完整列出全部模式。
- “视图 → 界面语言”与“系统偏好设置 → 常规”提供 English · 简体中文 · 繁體中文 · 日本語 · 한국어 · Français · Deutsch · Español。切换即时生效并写入设置。默认跟随系统，系统语言未覆盖时回退到英语。

## Markdown 与帮助

### 编辑和阅读

- 打开 `.md`、`.markdown`、`.mdown` 或 `.mkd` 会自动启用 Markdown 高亮。通过“格式 → 语法高亮 → Markdown”可让未命名标签也使用 Markdown 模式。
- 源码视图着色井号标题、列表与任务标记、引用、链接、强调、删除线和行内代码。顶层围栏代码块可用反引号或波浪号，并可加 `rust`、`python`、`js` 等语言标签。
- 通过“视图 → Markdown 预览”（`Mod+Shift+M`）或右上角分栏按钮开启实时预览。源码与预览默认等宽，拖动分隔条可调整比例。缩放窗口时两栏保持所选比例，支持双向同步滚动。选择“视图 → 仅预览”可进入居中阅读模式。
- 大文档先显示开头，再由后台完成解析。预览最多读取文档开头的 2 MiB，超出时会在预览栏提示。源码仍可正常编辑和保存。
- “帮助”菜单提供使用帮助、Markdown 语法速查和当前版本。按 F1 可打开使用帮助。

### 排版与跳转

- 预览支持文首 YAML 高亮、标题与锚点跳转、网址和邮箱自动链接、GFM 表格、任务复选框同步回源码、提示块、嵌套列表与引用，以及 144 种语言的代码块按需高亮与一键复制。
- 多层引用会逐层缩进并保留外层竖线。正文中的脚注按首次引用顺序显示蓝色上标 `[1]`、`[2]` 等。点击上标可跳到文末的脚注，点击 `↩` 返回首次引用处。
- 用 `$...$` 和 `$$...$$` 插入行内和块级数学公式，用 `mermaid` 围栏绘制图表。宽图可切换原始大小与适应宽度。公式和图表在本机后台渲染，解析失败或超出限制时保留源码。单个公式上限为 4 KiB，单个图表上限为 16 KiB、128 行。

### 图片与网络访问

**打开预览会自动请求文档中的 HTTPS 图片直链。** 只看源码时不会发出图片请求。查看来源不明的文件时，可以先在源码中检查图片地址。

- 正文、引用、列表、表格和 HTML `<img>` 都能显示图片。预览会按可用宽度缩放，支持 HTML 指定像素宽高和居中。切换分栏与仅预览时保留阅读位置。
- 打开预览时按当前栏宽在后台解码图片，快速滚动时优先处理目标段落和滚动方向上的图片。拉宽窗口时，已显示的图片会保留到更清晰的版本准备好。
- 支持 PNG、JPEG、GIF、APNG、WebP、BMP、ICO、SVG。Windows 还可通过已安装的系统解码器显示 AVIF、HEIC、HEIF 和 TIFF。GIF、APNG 和 WebP 可播放动画，超过 180 帧或累计解码像素超过 6,291,456 时显示首帧。
- 本地图片的相对路径以文档所在目录为准。单张图片文件上限为 16 MiB。加载失败时显示替代文字或链接，可在预览栏重试。
- 对明确允许公开缓存且指定有效期的图片，JoyText 会在系统缓存目录中保存图片数据，按响应的剩余有效期复用，最长 24 小时，最多 128 张、共 32 MiB。

## 常用快捷键

Mod 在 Windows 和 Linux 上为 Ctrl，在 macOS 上为 Command。

| 操作 | 快捷键 |
| --- | --- |
| 新建、打开、保存、另存为 | Mod+N、Mod+O、Mod+S、Mod+Shift+S |
| 关闭标签、系统偏好设置、退出 | Mod+W、Mod+,、Mod+Q |
| 下一个标签、上一个标签 | macOS 用 ⌘+]、⌘+[。Windows 和 Linux 用 Ctrl+Tab、Ctrl+Shift+Tab |
| 撤销、重做 | Mod+Z、Mod+Shift+Z |
| 查找、替换、下一个、上一个 | Mod+F、Mod+H、F3、Shift+F3 |
| 在目录中查找 | Mod+Shift+F |
| 转到行、复制当前行 | Mod+G、Mod+D |
| 转到文首、文末（macOS） | ⌘+↑、⌘+↓。按住 Shift 可扩选 |
| 向上一行或下一行添加光标 | Mod+Alt+↑、Mod+Alt+↓ |
| 移除其他光标 | Esc |
| 使用帮助 | F1 |
| 缩进、减少缩进 | Tab、Shift+Tab |
| 自动折行、Markdown 预览、放大、缩小、恢复字号 | Mod+Alt+W、Mod+Shift+M、Mod+=、Mod+-、Mod+0 |

## 配置与扩展

设置位于 Windows 的 `%APPDATA%\joytext`、macOS 的 `~/Library/Application Support/joytext`、Linux 的 `$XDG_CONFIG_HOME/joytext`（通常是 `~/.config/joytext`）。环境变量 `JOYTEXT_CONFIG_DIR` 可为便携使用或测试指定独立目录。

`settings.json` 保存系统偏好、最近文件与会话恢复列表。快捷键可在“系统偏好设置 → 快捷键”中直接修改并即时生效（自动写入同目录 `keymap.conf`），也可以手动编辑 `keymap.conf` 覆盖命令快捷键。例如用以下一行绑定查找。

```ini
search.find = mod-k
```

`recovery/` 存放后台写入的未保存副本。强制中断时可恢复最近一次已完成写入的版本。

`error.log` 记录最近的启动失败和崩溃，含当时的版本、平台与显示环境变量。

可在语法目录中为 Two-Face 语法添加扩展名、文件名或别名。界面译文集中在多语言字典。增加应用命令时，注册稳定 ID、菜单项和默认按键，再在编辑器命令处理函数中实现操作。核心库可在无窗口的 Rust 程序中单独使用。[语法目录](src/syntax/grammars.rs) · [第三方许可](packaging/THIRD-PARTY-NOTICES.md) · [界面译文](src/desktop/i18n/messages.rs) · [命令表](src/desktop/commands.rs) · [文档 API](src/document.rs)

## 设计与验证

[架构与功能规格](docs/SPEC.md) · [按优先级的任务清单](docs/TASKS.md) · [测试方法、性能数据与平台验收](docs/TESTING.md)
