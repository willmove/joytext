# JoyText

<img src="assets/joytext-window.png" alt="JoyText 应用图标" width="96">

JoyText 是使用 Rust 与 CPUI 构建的原生桌面文本编辑器。它使用 CPU 绘制界面，按可见行排版，支持中文输入、多标签编辑、源码着色和大日志检索。

![Windows 上打开 Cargo.toml 的 JoyText 窗口](docs/windows-desktop.png)

## 运行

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

应用包使用本地临时签名（ad hoc）。打包脚本从 `assets/joytext.png` 生成多分辨率 ICNS。窗口图标使用同一图稿的 128 像素版本 `assets/joytext-window.png`。

## 编辑与保存

- 从菜单、拖放或命令行打开文件。每个标签独立保留选区、视口和撤销历史。关闭有修改的标签或窗口时可以保存、放弃或取消。
- 左右移动和退格按字素处理，支持鼠标拖选、输入法预编辑、剪贴板、自动缩进、选区增减缩进、复制行、去行尾空白及大小写转换。
- 支持普通、全词、区分大小写和正则查找。结果可双向环绕，支持单处及全部替换。正则替换使用 `$1` 或 `${name}` 引用捕获组。批量替换可一次撤销。
- “搜索 → 在目录中查找”递归检索磁盘上的文本文件，可取消。文件筛选支持逗号分隔的通配符，例如 `*.rs, docs/**/*.md`。点击结果打开文件并定位，在缓冲区已修改时重新确认匹配。
- 自动识别 UTF-8、UTF-8 BOM、带 BOM 的 UTF-16 LE/BE 和可无损往返的 GB18030。混合行尾及末尾空行按原样读写，也可以从“格式”菜单统一换行和转换编码。
- 保存使用同目录临时文件和原子替换。磁盘内容发生变化时，编辑器保留本地编辑并提示另存。保存期间继续输入的内容会保持未保存状态。
- 崩溃重启后自动打开已经写入恢复副本的未保存文档，包括未命名标签。恢复的内容仍需保存。保存或确认放弃后清理对应副本。
- 内置 Rust、Python、JavaScript/TypeScript、C/C++、JSON、TOML、YAML 和 Shell 的行级语法着色。支持折行、行号、字号、制表宽度、浅色和深色外观。

## 常用快捷键

Mod 在 Windows 和 Linux 上为 Ctrl，在 macOS 上为 Command。

| 操作 | 快捷键 |
| --- | --- |
| 新建、打开、保存、另存为 | Mod+N、Mod+O、Mod+S、Mod+Shift+S |
| 关闭标签、退出 | Mod+W、Mod+Q |
| 下一个标签、上一个标签 | macOS 用 ⌘+]、⌘+[。Windows 和 Linux 用 Ctrl+Tab、Ctrl+Shift+Tab |
| 撤销、重做 | Mod+Z、Mod+Shift+Z |
| 查找、替换、下一个、上一个 | Mod+F、Mod+H、F3、Shift+F3 |
| 在目录中查找 | Mod+Shift+F |
| 转到行、复制当前行 | Mod+G、Mod+D |
| 转到文首、文末（macOS） | ⌘+↑、⌘+↓。按住 Shift 可扩选 |
| 缩进、减少缩进 | Tab、Shift+Tab |
| 自动折行、放大、缩小、恢复字号 | Mod+Alt+W、Mod+=、Mod+-、Mod+0 |

## 配置与扩展

设置位于 Windows 的 `%APPDATA%\joytext`、macOS 的 `~/Library/Application Support/joytext`、Linux 的 `$XDG_CONFIG_HOME/joytext`（通常是 `~/.config/joytext`）。环境变量 `JOYTEXT_CONFIG_DIR` 可为便携使用或测试指定独立目录。

`settings.json` 保存视图偏好和最近文件。在同目录新建 `keymap.conf` 并重启，即可覆盖命令快捷键。例如用以下一行绑定查找。

```ini
search.find = mod-k
```

`recovery/` 存放后台写入的未保存副本。强制中断时可恢复最近一次已完成写入的版本。

为新语言着色，可以在语言表中增加扩展名、行注释前缀和关键字。增加应用命令时，注册稳定 ID、菜单项和默认按键，再在编辑器命令处理函数中实现操作。核心库可在无窗口的 Rust 程序中单独使用。[语言表](src/syntax.rs) · [命令表](src/desktop/commands.rs) · [文档 API](src/document.rs)

## 设计与验证

[架构与功能规格](docs/SPEC.md) · [按优先级的任务清单](docs/TASKS.md) · [测试方法、性能数据与平台验收](docs/TESTING.md)
