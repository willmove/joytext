# 测试与验收

## 自动检查

1. `cargo fmt --all -- --check` 检查格式。
2. `cargo clippy --locked --all-targets -- -D warnings` 做静态检查。
3. `cargo test --locked --all-targets` 运行核心、文件和 CPUI 离屏交互测试。文件用例只写临时目录。
4. `cargo build --locked --release` 验证可分发的本机二进制。记录体积与平台。
5. 发布模式下生成确定性多语言大文件，分别记录打开、随机编辑、行定位和全文检索的数据规模与耗时。

GitHub Actions 对 Windows x64 / x86 / ARM64、macOS Apple Silicon / Intel 和 Ubuntu x86_64 / ARM64 执行构建与回归。x86_64 和 aarch64 的 Linux 包在 Ubuntu 20.04（glibc 2.31）容器中构建，以兼容 Ubuntu 20.04 及银河麒麟 V10 SP1 等旧 glibc 系统；AppImage 在 Ubuntu 22.04 和 Arch Linux 的 Weston Wayland 中测试，已安装的 `.deb` 在 Debian 12 和 Ubuntu 20.04 的 Xvfb X11 中测试。

Linux i686、ARMv7、PowerPC64LE、RISC-V 64 和 s390x 在 Debian 中交叉构建，并在目标架构的 X11 会话中安装和启动 `.deb`。i686 在 x86_64 runner 上运行，其他四种架构使用 QEMU。i686 也运行 AppImage。Alpine Linux 3.23 的 x86_64 和 ARM64 构建解压 `linux-musl` 归档后执行 X11 冒烟测试。

Linux 冒烟测试从独立目录打开一个文件名含空格的相对路径，并在窗口标题中核对文件名。Wayland 用例还检查窗口是否已提交绘制缓冲区。[CI 工作流](../.github/workflows/ci.yml)

Debian 12 容器还会用本次生成的 `.deb` 构造较高版本，验证更新助手拒绝校验值错误的包、能通过 APT 升级并拒绝同版本重装。桌面授权需在 UOS 或 Debian 图形会话中单独验收。使用包含更新助手、低于最新正式版的安装包，从“帮助 → 检查更新”下载新版，首次取消授权，确认文档和下载仍在。再次授权后核对 `dpkg-query -W joytext`，再选择“立即重启”，检查未保存提示和原文件的重新打开。

在 Linux 上复现打包与启动检查：

```sh
./scripts/bundle-linux.sh
./scripts/smoke-linux.sh wayland "target/linux/JoyText-linux-$(uname -m).AppImage"
```

glibc 包构建使用 `curl`、`file`、`jq`、`desktop-file-utils` 和 `dpkg-dev`。Wayland 检查使用 Weston。各架构的构建基线和测试依赖记录在 CI 工作流中。[CI 工作流](../.github/workflows/ci.yml)

## 应用内更新

默认测试使用模拟响应，覆盖下载中断、断点续传、服务器忽略续传请求、错误的下载范围、大小和 SHA-256 校验失败。以下可选测试会从 GitHub 获取最新正式版信息，下载并校验 macOS ARM64 和 Windows x64 压缩包。文件保存在临时目录，测试结束后删除，不安装或启动应用。

```sh
cargo test --locked --bin joytext update::tests::live_desktop_downloads -- --ignored --nocapture
```

验证系统代理时，在没有设置 `HTTPS_PROXY`、`ALL_PROXY`、`HTTP_PROXY` 及对应小写变量的进程中运行测试。检查 `NO_PROXY`、`no_proxy` 和系统代理例外列表是否包含 GitHub 或其下载域名。

## 风险用例

| 对象 | 输入与动作 | 预期 |
| --- | --- | --- |
| Unicode | 中英文、组合重音、家庭 emoji、制表符和 CRLF 相邻时移动、退格、撤销 | 完整字素和换行一起移动、删除，选区保持有效 |
| 持久化 | 编码及混合行尾往返、末尾空行、非法 BOM 内容、二进制和外部改写 | 正常文件逐字节往返，写入冲突报告失败并保留原文件 |
| 多标签 | 同一文件打开两次、保存后再编辑、另存时切换标签、关闭多个脏标签时取消 | 定位到正确文档，未保存内容继续保留 |
| 查找替换 | 中文全词、跨行、大小写、环绕、捕获组、空匹配、无效正则 | 查找有界、替换结果正确，批量操作只占一个撤销步骤 |
| 视口 | 小窗口、长行、折行、拖选、滚轮及跳转大文件末行 | 光标、行号和选区对应同一文本位置 |
| 语法 | 大小写扩展名、特殊文件名、手动切换、Markdown 围栏内跨行注释及撤销 | 自动识别与手动覆盖生效，跨行重算保持准确 |
| Markdown 图片 | 在正文、列表和表格中混用本地图片、HTTPS 直链、引用式图片和失效地址，关闭后再开预览 | 仅看源码时不请求图片。预览自动加载图片，同一地址在途时不重复请求，失败可重试。慢速网络不阻塞正文和本地图片 |
| Markdown 分栏 | 打开分栏后拉宽到 2229 像素，拖动分隔条改为约 65∶35，再缩小、放大窗口 | 初始两侧等宽，手动拖动后按新比例伸缩，图片适应栏宽 |
| Markdown 大文档 | 预览近 1 MB 的多段落文档，连续编辑、切换标签后再返回 | 首屏先显示，后台解析完成后同步到当前源码，旧版本不会覆盖新内容 |
| 嵌套引用 | 输入四层引用，逐层增加深度，再退至第一层，隔一空行开始新引用 | 每层增加一条竖线，父层跨越段落间距保持连续，独立引用之间留白 |
| 脚注 | 在正文前、中、后定义脚注，交叉引用、重复引用，点击上标，再点文末的 `↩` | 上标按首次引用顺序编号，重复编号一致。定义集中在最后一个正文段落之后，保留段落、粗体和链接，返回首次引用。源码滚动同步仍定位到正文 |
| 图片布局与动画 | 用两帧颜色不同的 GIF、APNG、WebP 和指定宽高的 HTML 图片，拖动分隔条并切换到仅预览 | 可见动图按帧间隔切换，图片适应可用宽度，切换后保留当前阅读段落 |
| 界面语言 | 从菜单逐一选择 8 种语言，打开查找与未保存对话框，重新读取设置 | 翻译即时生效，语言偏好保存，旧设置可读 |
| 快捷键 | 修改快捷键并重启 | 使用持久化设置，配置错误有反馈 |
| 崩溃恢复 | 命名及未命名标签有未保存内容时强制中断，重启后保存、另存或放弃 | 恢复副本保留文本与格式，外部改写受保护，已落盘或主动放弃的副本被清理 |
| 目录内搜索 | 递归搜索并筛选文件，取消扫描，点开命中后移动或删除原匹配 | 目录和筛选范围正确，取消后不显示旧结果，跳转时重新核对缓冲区 |
| 系统字体 | Fontconfig 对任何请求都返回渲染器无法解析的字体，或系统没有安装字体 | 启动时改用常见字体文件，最后用内置字体；窗口照常打开并在状态栏提示 |
| 显示服务器 | `WAYLAND_DISPLAY` 指向已退出的合成器；只有失效的 `DISPLAY`，而会话的 Wayland 套接字可用 | 经另一台服务器重新启动一次并记下首次失败，不反复切换 |
| 启动失败 | 没有图形会话，或切换后仍无法创建窗口 | 退出码为 1，原因写入 `error.log`；终端里打印到标准错误，桌面上弹出对话框 |
| 崩溃 | 主线程和后台线程 panic | 原因和位置写入 `error.log`，主线程上的 panic 在结束前显示原因 |
| 后台线程 | 系统拒绝创建线程 | 打开、保存和恢复副本在界面线程完成，内容不丢失 |
| 大文件 | 打开目录、超过大小上限的文件，内存不足 | 给出具体错误，不读入整个文件，程序继续运行 |

## 原生平台验收

在 Windows、macOS 和 Linux 原生会话打开、修改、保存并重新打开同一文件，核对文本及编码。测试系统剪贴板、文件选择器、中文输入法候选窗、拖入多个文件和系统关闭按钮。Linux 另覆盖 Wayland/X11，macOS 使用 Command 快捷键。

## 可复现实验

```sh
cargo run --release --locked --example perf
cargo test --release --locked --bin joytext viewport_latency -- --ignored --nocapture
cargo test --release --locked --bin joytext markdown_preview_ -- --ignored --nocapture --test-threads=1
```

第一个命令生成临时 UTF-8 多语言日志。打开耗时包含读取、校验、编码识别和构建 Rope。编辑采样每次定位到不同的逻辑行，插入一个汉字并撤销，共 2,000 次。保存包含编码输出、临时文件同步、旧内容校验及替换。第二个命令在 860 × 520 的 CPUI 离屏窗口内，对 53 万行文档做 240 次随机定位与输入，每次计入输入帧和随后的绘制帧。

第三个命令测量 Markdown 分栏首帧、同一文档重开 40 次的中位数和 P95、约 1 MB 文档的首个标题与完整解析、编辑刷新耗时。默认使用 README，可设置 `JOYTEXT_PREVIEW_SAMPLE` 指向待测 Markdown。首帧计时包含离屏绘制，图片请求在后台继续。测试含网络图片的文档时，另用空的 `JOYTEXT_CONFIG_DIR` 测试冷启动，记录打开预览到滚入图片之间的间隔，区分下载时间和滚入视口后的等待时间。

同一命令中的 `markdown_preview_image_scroll_times` 在临时目录生成 48 张 1600 × 900 的 JPEG。生成和打开源码不计时。从切换预览开始测量首帧和首张图片可见时间，再以 16 毫秒为目标间隔向下和向上各定位 46 次，统计定位与下一帧绘制的中位数、P95、最大耗时，以及目标图片进入可见区域的次数。这些时间包括离屏绘制，不含操作系统合成与屏幕刷新。设置 `JOYTEXT_KEEP_GALLERY=1` 可保留测试目录，在其他编辑器中打开同一份 `gallery.md` 对照。

Windows 桌面测试在临时目录建立独立配置与中文样本，操作发布程序并核对保存结果。在项目根目录使用 PowerShell 7.4 或更新版本运行。

```powershell
cargo build --release --locked
pwsh.exe -File ./scripts/smoke-windows.ps1
```

macOS 本地开发使用临时签名的应用包，可用独立配置目录启动。

```sh
./scripts/bundle-macos.sh
codesign --verify --strict target/macos/JoyText.app
open -n --env "JOYTEXT_CONFIG_DIR=$(mktemp -d)" target/macos/JoyText.app
```

### macOS 签名与公证

安装包含 `notarytool` 和 `stapler` 的 Xcode。使用钥匙串中的 Developer ID Application 证书及其配套私钥，在项目根目录运行以下命令。首次运行 `store-credentials` 时按交互提示保存公证凭据，后续可跳过这一步。

```sh
security find-identity -v -p codesigning
xcrun notarytool store-credentials joytext-notary
./scripts/bundle-macos.sh
MACOS_SIGNING_IDENTITY='Developer ID Application: 姓名 (团队 ID)' \
APPLE_NOTARY_PROFILE=joytext-notary ./scripts/release-macos.sh
```

签名身份可填写上面列出的完整名称或 SHA-1 指纹。发布脚本处理输入包的临时副本，原始 `target/macos/JoyText.app` 保留临时签名。分发文件为 `target/macos/JoyText-macos-<架构>.zip`。指定架构时先安装相应 Rust 目标，如 `rustup target add x86_64-apple-darwin`，再用 `./scripts/bundle-macos.sh x86_64` 和 `./scripts/release-macos.sh target/macos/x86_64/JoyText.app`，签名和公证环境变量同上。

在 GitHub 仓库的 **Settings → Environments → macos-release** 中，只允许匹配 `v*` 的标签部署，并将下列凭据保存为该环境的加密密钥。主仓库推送版本标签后，独立的 macOS 发布任务下载两个架构的构建产物，核对版本和架构，再分别签名。普通构建与拉取请求无需凭据。私钥、密码和 Base64 内容均不得提交到仓库。

| Secret | 内容 |
| --- | --- |
| `MACOS_CERTIFICATE_BASE64` | 加密 `.p12` 文件的 Base64，包含一份 Developer ID Application 证书、配套私钥及中间证书 |
| `MACOS_CERTIFICATE_PASSWORD` | 导出该文件时设置的密码 |
| `APPLE_API_KEY_BASE64` | App Store Connect API 私钥 `.p8` 文件的 Base64 |
| `APPLE_API_KEY_ID` | API 密钥 ID |
| `APPLE_API_ISSUER_ID` | 团队密钥的 Issuer ID，个人密钥省略此项 |

脚本将 `.p12` 导入临时钥匙串，退出时清理钥匙串和密钥文件。签名启用 Hardened Runtime 和安全时间戳。公证状态必须为 `Accepted`。脚本将票据装订到 `.app` 后重新压缩，解压最终 ZIP 并校验签名、票据和 Gatekeeper。详见 [Apple 公证流程](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)。

如果本机 `codesign` 报 `unable to build chain to self-signed root`，请检查签名证书的颁发者，确认钥匙串内有与之匹配的 [Apple Developer ID 中间证书](https://www.apple.com/certificateauthority/)，并保留系统默认信任设置。

在另一台 Mac 上用浏览器下载发布包，解压后通过 Finder 启动。也可对解压目录执行以下检查，确认 Gatekeeper 显示 `accepted` 和 `Notarized Developer ID`。

```sh
codesign --verify --strict --verbose=2 JoyText.app
xcrun stapler validate JoyText.app
spctl --assess --type execute --verbose=4 JoyText.app
```

## 2026-12-17 macOS 公证验收

在 macOS 27.2.1 的 Apple M4 上从 v0.3.1 源码重新构建。Apple 对 `arm64` 和 `x86_64` 两份提交都返回 `Accepted`，公证日志均未列出问题。最终 ZIP 解压后两版均成功显示编辑器窗口，Intel 版通过 Rosetta 运行。对附加下载隔离标记的 ZIP 副本再次解压，两版均通过 `stapler validate`、`spctl` 和 `syspolicy_check distribution`。这些结果针对本地重新打包的文件，GitHub 已发布的 v0.3.1 附件未更改。

## 2026-12-10 验证记录

本机使用 Windows 11 x64、Intel Core Ultra 9 285H、Rust 1.98.1 和 CPUI 0.2.0。下表为本机发布构建的单轮采样。文件在同一轮实验中刚刚生成，操作系统文件缓存会影响读写时间。

| 日志规模 | 打开 | 随机定位、插入与撤销 P95 | 10 万次行定位 | 全文正则扫描¹ | 安全保存 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1.00 MiB，16,913 条记录 | 7.5 ms | 1.50 µs | 28.7 ms | 1.9 ms，265 处 | 5.5 ms |
| 32.00 MiB，541,201 条记录 | 71.5 ms | 2.90 µs | 60.1 ms | 34.5 ms，8,457 处 | 133.3 ms |

¹ 每次在一个完整文件中查找 `状态=(WARN|ERROR)`，包含建立可导航的匹配索引。

在 34,450,000 字节的离屏视口样本上，随机跳转、输入与绘制的中位耗时为 0.335 ms，P95 为 0.630 ms。另一次原生窗口采样从启动进程到观察到 `Cargo.toml` 文档标题为 289 ms，随后工作集为 27.2 MiB。Windows x64 发布程序为 7,826,432 字节，约 7.46 MiB。[原生窗口截图](windows-desktop.png)

| 平台 | 已验证 | 待验收 |
| --- | --- | --- |
| Windows x64 | 格式和 Clippy 检查、13 项自动回归、单独运行的视口基准、发布构建。真实窗口通过系统文件选择器打开中文样本、替换两处文本、保存并核对磁盘内容、正常关闭。 | 在不同 DPI 和真实输入法上人工检查候选位置及拖选体验 |
| Linux x86_64 | Windows 主机交叉目标检查，另有本机发布构建与 X11、Wayland 逐项验收记录 | 见下方 Linux 剩余项 |
| macOS ARM64 | 格式和 Clippy 检查、19 项自动回归、发布应用包签名校验、原生桌面逐项验收 | — |

三平台 CI 在各自原生 runner 上执行格式、Clippy、测试和发布构建。macOS runner 也生成并校验 `.app`。[CI 工作流](../.github/workflows/ci.yml)

### macOS 原生桌面验收

Mac mini（Apple M4，ARM64），macOS 27.2.1（26B131），Rust 1.98.1，CPUI 0.2.0。通过 Launch Services 运行应用包内的发布二进制，使用临时配置和测试文件。

| 用例 | 实测结果 |
| --- | --- |
| 文件选择、编辑及保存 | 通过。⌘+O 取消后保留当前标签，再次打开并选取含中文文件名的样本。编辑后用 ⌘+S 写入，比较磁盘字节并重开，确认 UTF-8 BOM 和混合 CRLF/LF 保留。 |
| 系统剪贴板 | 通过。用 ⌘+A、⌘+C、⌘+V 在系统「文本编辑」与 JoyText 之间双向复制粘贴，并核对含中文及 emoji 的接收文件。 |
| 简体拼音输入法 | 通过。输入 `nihao`，预编辑留在光标处，系统候选窗出现在编辑行下方。按空格选择「你好」，写入后逐字节确认仅提交一次。首次 JoyText 与系统「文本编辑」均直接收到拉丁字母，重启系统简体拼音输入服务后复验通过。[候选窗截图](macos-pinyin.png) |
| 双文件拖放 | 通过。从 Finder 选中两个 `.txt` 文件并一次拖入编辑区，应用打开两个独立标签。 |
| 脏标签与退出 | 通过。⌘+W 对脏标签提示确认。点原生窗口关闭按钮后取消，保留两个脏标签，再次关闭时逐项放弃，原文件字节保持一致。⌘+Q 取消后保留脏标签。再次 ⌘+Q 并选择保存，数据落盘后应用退出。 |
| Command 快捷键 | 通过。覆盖 ⌘+N、⌘+O、⌘+S、⌘+W、⌘+Q、⌘+Z、⌘+Shift+Z、⌘+[、⌘+]、⌘+↑、⌘+↓ 和相应的 Shift 扩选。文首和文末跳转使用按键发生时的修饰键，快速松开 Command 后仍按预期跳转。 |

#### 应用图标与打包

`JoyText.app` 内的 ARM64 发布二进制为 7,105,440 字节（约 6.78 MiB）。应用包从透明母图生成 16 至 1024 像素的 ICNS 表示，使用临时签名并通过 `codesign --verify --strict`。在 Finder 图标视图和运行时 Dock 核对了同一图稿。[Finder 截图](macos-finder-icon.png) · [Dock 截图](macos-dock-icon.png)

#### 发布模式性能

| 日志规模 | 打开 | 随机定位、插入与撤销 P95 | 10 万次行定位 | 全文正则扫描 | 安全保存 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1.00 MiB，16,913 条记录 | 5.5 ms | 2.83 µs | 38.6 ms | 0.8 ms，265 处 | 8.5 ms |
| 32.00 MiB，541,201 条记录 | 66.9 ms | 1.92 µs | 53.2 ms | 9.9 ms，8,457 处 | 79.5 ms |

34,450,000 字节、53 万行的离屏视口样本在 240 次随机定位、输入和呈现中，中位耗时 0.239 ms，P95 为 0.318 ms。

### Linux 原生桌面验收

Deepin 25 x86_64，Rust 1.99.1，CPUI 0.2.0。X11 使用本机 KWin，Wayland 使用运行在 X11 上的 Weston 14.0.2，以移除 `DISPLAY` 的方式启动 JoyText，并通过 `xdg_toplevel` 协议消息确认使用 Wayland 客户端。两次均使用 Linux 发布程序和独立的 `JOYTEXT_CONFIG_DIR`。

| 用例 | Deepin X11 | Weston Wayland |
| --- | --- | --- |
| 文件选择、编辑及保存 | 通过。系统门户选择文件，写入后核对磁盘内容。 | 通过。系统门户打开第二个文件，原生 Wayland 键盘输入后写入磁盘。 |
| 系统剪贴板 | 通过。使用 GTK 应用验证双向复制和粘贴，覆盖中文和 emoji。 | 受框架限制。CPUI 的 Linux 剪贴板使用 X11，纯 Wayland 客户端未绑定 Wayland 数据设备。 |
| 中文输入法 | 未通过。Fcitx5 搜狗输入法开启时，`nihao` 直接进入正文，未观察到候选窗。 | 未验收。测试合成器未提供 winit 使用的文本输入协议。 |
| 双文件拖放 | 通过。GTK 拖放源一次发出两个文件 URI，两个文件均打开为独立标签。 | 受框架限制。winit 0.30.13 的 Wayland 后端未向 CPUI 提供文件拖放事件。 |
| 脏标签退出 | 通过。使用系统 `Alt+F4`，取消后保留脏标签，放弃后退出并核对原文件。 | 通过。使用原生窗口关闭按钮，取消后保留脏标签，放弃后退出并核对原文件。 |

Linux 原生执行格式检查、Clippy、18 项自动回归和发布构建，均通过。发布程序约 14.22 MiB。单轮发布模式数据如下。

| 日志规模 | 打开 | 随机定位、插入与撤销 P95 | 10 万次行定位 | 全文正则扫描 | 安全保存 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1.00 MiB，16,913 条记录 | 2.4 ms | 4.01 µs | 37.2 ms | 0.9 ms，265 处 | 2.6 ms |
| 32.00 MiB，541,201 条记录 | 67.0 ms | 3.60 µs | 78.1 ms | 20.2 ms，8,457 处 | 77.4 ms |

34,450,000 字节的离屏视口样本在 240 次随机定位、输入和呈现中，中位耗时 0.355 ms，P95 为 0.629 ms。

### Omarchy Hyprland AppImage 验收

Apple M4 上以官方 Try Omarchy v1.5.0 镜像运行 ARM64 Omarchy `4.0.0.r8675.gf72858e`，来宾运行 Hyprland 0.57.2、Fcitx 5.1.24 和中文附加组件 5.1.16。两轮都直接运行 AppImage 并核对 FUSE 挂载。Hyprland 将 JoyText 窗口标记为 Wayland 客户端（`xwayland: false`）。修复后分别使用默认会话环境和移除 `DISPLAY` 的环境检查剪贴板。[官方镜像](https://github.com/omacom/try-omarchy/releases/tag/v1.5.0)

| 用例 | 实测结果 |
| --- | --- |
| 启动和打开 | 命令行传入含空格的文件名，随后用 Ctrl+O 通过 Omarchy 的 Folio 文件选择器打开第二个文件。两个文件均显示为独立标签。 |
| 编辑与保存 | Ctrl+S 写入现有文件。逐字节比较磁盘文件，确认中文、emoji、UTF-8 BOM 和 CRLF 保留。 |
| 双向剪贴板 | 原 AppImage 在默认会话中无法与 `wl-copy` / `wl-paste` 交换文本。使用 Wayland 数据控制协议后，默认会话和移除 `DISPLAY` 的会话均通过复制粘贴。纯 Wayland 下也通过 Ctrl+X、Shift+Insert 和磁盘字节核对。 |
| 中文拼音 | 在原 AppImage 和修复版中输入 `nihao`，光标处显示预编辑和候选窗。按空格选择「你好」，Ctrl+S 后确认只提交一次。Wayland 的 `commit_string` 和磁盘内容均已核对。 |

### 崩溃恢复

在 X11 发布版中分别编辑一个 UTF-8 BOM、混合行尾的命名文件和一个未命名标签。确认两个副本已写入后向编辑器进程发送 `SIGKILL`。重新启动同一配置目录后，两个标签均恢复为未保存状态。保存命名标签后核对 BOM、混合行尾和新增文本，并确认只剩未命名副本。通过窗口关闭流程放弃未命名标签后，确认恢复目录中无副本。

离屏回归另覆盖运行中的实例隔离、外部改写保护、保存已落盘但进程尚未处理保存回执，以及损坏副本的保留与提示。[桌面用例](../src/desktop/tests.rs)

### 目录内搜索

X11 发布版使用 `*.rs` 筛选，只显示符合条件的命中。点选结果打开文件，在顶部插入一行后再次点选同一结果，选区定位到第二行，并通过系统剪贴板核对所选文本。

核心回归覆盖多级目录、文件筛选、UTF-16、二进制文件跳过、符号链接、读取中取消、千条结果上限，以及原匹配移动、失效或位置不唯一的场景。离屏回归从目录搜索栏发起扫描并点选结果，验证打开文件、编辑缓冲区后重新定位和匹配失效提示。[核心用例](../tests/core.rs) · [桌面用例](../src/desktop/tests.rs)

### 进阶编辑与长单行验收

新增回归通过桌面菜单和输入事件验证帮助、手动语法切换、混排点击定位、多光标输入以及撤销。核心用例验证 Markdown 的围栏长度与语言选择、修改和撤销后的跨行重算、Rust 嵌套注释及字符串、C++ 原始字符串、Python 三引号和 JavaScript 模板字符串。混排样本包括拉丁文、简体中文、阿拉伯文、希伯来文、组合附加符、制表符和 emoji。

macOS 原生应用包打开混排 Markdown 样本，确认标题、Rust 围栏和跨行注释着色，F1 打开帮助。使用 ⌘+Option+↓ 添加光标后，通过系统输入法提交一次，在三个光标位置各写入一次。保存后比较磁盘字节，一次 ⌘+Z 并保存后样本恢复原样。

~~~sh
cargo test --locked --release --bin joytext long_line_latency -- --ignored --nocapture
~~~

测试在 macOS 27.2.1、Apple M4 的 860 × 520 离屏窗口进行。每个样本只有一个逻辑行，分别测量关闭与开启折行。首帧计入排版和绘制，P95 来自 40 次伪随机位置插入与两帧呈现。RTL 样本使用较小规模单独测量。

| 单行样本 | 字节数 | 折行 | 首帧 | 编辑与呈现 P95 |
| --- | ---: | --- | ---: | ---: |
| ASCII 日志 | 1,080,000 | 关 | 0.43 ms | 0.37 ms |
| ASCII 日志 | 1,080,000 | 开 | 0.57 ms | 0.55 ms |
| 左到右多语种日志 | 1,056,000 | 关 | 15.92 ms | 14.61 ms |
| 左到右多语种日志 | 1,056,000 | 开 | 18.43 ms | 18.33 ms |
| 双向混排日志 | 17,080 | 关 | 7.61 ms | 3.88 ms |
| 双向混排日志 | 17,080 | 开 | 0.55 ms | 0.45 ms |

同轮的 34,450,000 字节多行视口基准在 240 次随机定位、输入和呈现中，中位耗时为 0.251 ms，P95 为 0.270 ms。

## 2026-12-15 验证记录

### 稳健启动

本机为 Ubuntu 24.04.5 x86_64，GNOME X11 会话，Rust 1.99.1，CPUI 0.2.0。安装 0.3.0 的 `.deb` 后从应用菜单启动没有任何反应，进程以退出码 1 结束。

问题出在当前用户的 Fontconfig 缓存。`~/.cache/fontconfig` 里一个格式 12 的缓存文件含 16 条没有名字的 `.woff2` 记录，`FcFontMatch` 对任何请求都返回其中的 `JetBrainsMono-Bold.woff2`。系统的 Fontconfig 2.15.0 只写格式 9，`fc-cache` 又认为这份缓存仍然有效。CPUI 的渲染器无法解析 WOFF2，跳过全部字体后窗口创建失败。验证期间没有改动这份缓存，`fc-cache -f` 可以重建它。

新增回归分为两部分。字体回退：

- `reserve_fonts_open_without_the_system_and_stay_short_enough` 确认备用列表不超过 16 项，CPUI 只读取列表的前 16 项，内置字体排在最后并且可以打开。
- Linux 下 `startup_falls_back_to_reserve_fonts_without_system_fonts` 在子进程里用拒绝全部字体的 Fontconfig 配置启动，确认默认字体集打不开，启动流程得到的字体集可以打开，并带有提示。
- `files_and_recovery_copies_survive_without_worker_threads` 在没有工作线程时打开、保存文件并写出恢复副本。
- 核心用例 `opening_refuses_folders_and_files_past_the_limit` 覆盖目录、恰好等于上限的内容和超出上限一个字节的内容。

显示服务器与故障记录：

- `another_server_is_named_only_where_it_can_answer` 和 `switching_names_the_other_server_only` 确认何时选择另一台服务器，以及切换只改动对应的三个环境变量。
- `report` 的 8 项用例覆盖 UTC 公历时间戳、日志超过 16 KiB 时淘汰最旧记录、配置目录不可写时不留下报告、终端和没有显示时不弹对话框、zenity 收到完整文本、工具失败后换用下一个、卡住的工具被终止，以及子进程中的 panic 被记录。

桌面离屏用例统一用 `settings::start_fonts()` 取字体。它与启动走同一条预检路径，所以在字体缓存损坏的主机上也能通过。以上用例在本机真实的损坏缓存和临时的干净缓存下各运行一遍：二进制目标 42 项通过、2 项默认忽略，库目标 1 项，核心 16 项。

实机记录，均使用独立的 `JOYTEXT_CONFIG_DIR`。

| 场景 | 实测结果 |
| --- | --- |
| 损坏的字体缓存 | 已安装的 0.3.0 退出码为 1，没有窗口。新发布程序约 195 ms 打开窗口并正常绘制文字，状态栏显示 "No system font could be opened. JoyText is using a reserve font." |
| `WAYLAND_DISPLAY` 指向不存在的合成器，`DISPLAY` 可用 | 第一个进程在 `error.log` 记下 "could not start here; starting again through X11 after: … Could not find wayland compositor"，重新启动的进程打开 X11 窗口 |
| 移除 `DISPLAY` 和 `WAYLAND_*` | 退出码为 1。标准错误写出 winit 的原因和 "JoyText needs a graphical session…"，`error.log` 保存 UTC 时间、版本、平台与环境变量 |
| 已切换一次后仍然失败 | 不再切换，`error.log` 只有一条记录，退出码为 1 |
| 非终端启动且 `DISPLAY` 可用 | 拉起 `/usr/bin/zenity --error --title=JoyText --text=…`，参数含完整原因和 `error.log` 的路径。该工具被信号结束后转用 xmessage，对应的回归是 `a_tool_that_ends_without_showing_the_dialog_gives_way_to_the_next` |
| 字体预检的开销 | 在没有显示的环境里比较两个发布程序从启动到退出的时间，7 次取中位数。损坏缓存下旧版 6 ms、新版 25 ms，干净缓存下旧版 5 ms、新版 24 ms，预检约多 20 ms |

在 Linux 主机上另做了交叉类型检查，即 `cargo clippy --locked --all-targets --target <目标> -- -D warnings`，目标为 `x86_64-pc-windows-msvc`、`i686-pc-windows-msvc` 和 `aarch64-apple-darwin`，全部通过。`ring`、`onig_sys` 的 C 代码和 Windows 资源由只返回成功的替身工具顶替，也不做链接，所以这只说明 Rust 代码在这些目标上能通过类型检查和 Clippy。首轮检查发现两处会让 CI 失败的问题，均已修正：非 Linux 目标上 `Server` 的两个变体从未构造；Windows 对话框对 `str` 调用了属于 `OsStr` 的 `encode_wide`。Windows ARM64 和 Intel macOS 没有单独检查。

以下部分只经过代码检查，没有在真实平台触发：Windows 的 `MessageBoxW` 和 macOS 的 `osascript` 对话框，AppImage 在切换显示服务器后从镜像文件重新启动，以及屏幕上的 panic 对话框——自动化只核对 `error.log` 中的记录。
