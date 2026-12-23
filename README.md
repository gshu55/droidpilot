# DroidPilot 智控助手

DroidPilot 的原生桌面版使用 Rust 和 GPUI。启动后进入设备管理页，点「打开投屏」会为这台 Android 设备打开独立窗口。多台设备可以同时显示、移动到不同屏幕，也可以各自全屏。

## 原生桌面版

- **窗口操作**可在顶部空白处拖动窗口，双击可按系统设置最大化或还原。设备管理和设备工具把导航放在标题栏内，投屏窗口进入全屏后隐藏标题栏。macOS 保留系统窗口按钮，Linux 在桌面环境要求系统边框时使用系统标题栏。
- **操作提示**固定显示在窗口内容区右下角，切换页面时保持位置。提示在 4 秒后自动消失，也可点右侧的关闭按钮立即收起。
- **设备管理**会自动刷新，显示型号、设备短标识、连接方式、授权状态和已打开的窗口。「发送到其他设备」使用相同的短标识。鼠标悬停在标识上可查看完整 ADB 序列号。每个 ADB 序列号对应一个窗口。同一手机同时通过 USB 和无线连接时会显示两个连接。两台以上可用设备支持「全部打开」。同一台设备再次打开时会回到已有窗口。
- **虚拟设备**可从设备管理页创建、启动、冷启动、停止和删除 Android Emulator。支持选择版本、名称、CPU、内存、磁盘、分辨率、DPI 和 GPU，分别指定工具、SDK 和设备数据目录，也可导入完整自定义镜像或基于现有镜像替换 `system.img`。使用新版 `android emulator` / `android sdk` 命令。[使用说明](docs/ANDROID_EMULATOR.md)
- **系统托盘**：点击主窗口标题栏的关闭按钮会收起主窗口。点击托盘图标或选择「显示主窗口」可恢复原页面和终端会话。选择托盘菜单的「退出 DroidPilot」可退出整个应用。
- **单实例启动**：重复双击启动只会唤回已有主窗口；主窗口最小化或收起到托盘时也能恢复，原页面、终端会话和设备投屏保持不变。
- **投屏窗口**左侧显示设备画面，右侧窄工具栏只显示图标。鼠标悬停可查看工具名称和对应快捷键。点击或拖动可操作画面，键盘输入和剪贴板粘贴只送给当前设备。按 F11 切换全屏，Esc 发送 Android 返回键。
- **双向复制粘贴**支持中文、换行和 emoji。在设备里选中文字，点击右侧「复制到电脑」或按 Ctrl+C，即可粘贴到电脑应用。电脑复制文本后，在目标设备的输入框内点击「粘贴到设备」或按 Ctrl+V。macOS 使用 ⌘C 和 ⌘V。设备之间的剪贴板按窗口独立，只在主动复制或粘贴时传送。
- **旋转与音量**：投屏工具栏的「旋转」请求设备横竖屏切换，画面与触控区域会随设备调整。「音量＋」「音量－」「静音」操作当前设备的音量键。
- **摇一摇**：Android 官方模拟器通过加速度传感器模拟摇动，结束后恢复原值。实体设备可实际摇动，工具栏会提示当前连接的支持情况。
- **截屏**：点击「截屏」即可把当前投屏画面另存为 PNG，保存对话框从设置的电脑接收目录打开。Ctrl+S 直接保存到该目录，Ctrl+Shift+S 另存为。文件名包含设备序列号和时间。
- **录屏**可以从工具栏开始，点击画面上的计时条或「停止录屏」结束。无声的 H.264 MP4 直接写入设置的电脑接收目录。各设备可独立录制，横竖屏切换或编码参数变化时自动分段，后续文件带有 `-02`、`-03` 序号。关闭投屏或连接中断时会保存已收到的有效画面。如果磁盘写入持续跟不上，应用会提示并提前结束录屏，保存后显示文件位置，投屏可以继续使用。Ctrl+R 旋转，Ctrl+Shift+R 开始或停止录屏。macOS 可用 Command 代替 Ctrl。
- **自动点击器**在投屏右侧的靶心图标中。点「录制操作」，在投屏上点击、长按或向任意方向拖动，可随时暂停和继续录制。结束后点选一步即可修改与上一步的间隔和手势时长，再点「执行」按原轨迹回放。定点连点可直接选取位置并设置执行次数和轮间隔。方案可保存和跨设备打开，按 F8 可停止执行。[操作说明](docs/自动点击器.md)
- **连接中断**时，原窗口显示原因。设备恢复后点击「重新投屏」即可继续。关闭某台设备的窗口会结束它的投屏，其他窗口可以继续使用。「设备」按钮可返回或重新打开管理页。
- **外观**在主窗口「设置」里调整。默认跟随系统，也可固定浅色或暗色。浅色使用蓝色强调色，暗色使用黑灰玻璃背景和银灰色按钮。选择其他预设或输入六位十六进制色值后，两种模式共用所选强调色。点第一个色块可恢复默认。设置会应用到已打开的窗口，并保存到下次启动。
- **拖拽和安装**：把电脑上的文件或文件夹拖到目标投屏窗口，即可发送到这台设备。普通文件直接进入队列，APK 在「传输记录」中提供「安装」「仅传文件」和「取消」。一次拖入多种文件时，每项都有独立的结果。
- **文件管理**支持在主窗口的设备行或投屏工具栏打开「文件」。左侧浏览电脑，右侧浏览设备。单击选中，再次单击取消选中，双击进入文件夹。每栏的「传输」与粘贴、复制、重命名、删除并排。设备栏的「发送到其他设备」可选择另一台在线设备。传输遇到同名项会保留现有内容，并在记录中显示失败原因。
- **文件复制**支持在电脑栏、设备栏和另一台设备的文件窗口间复制粘贴。也可以从系统文件管理器复制多项，再粘贴到投屏或目标设备栏。粘贴到投屏使用该设备的接收目录，粘贴到文件栏使用当前目录。APK 继续提供安装或仅传文件的选择。从设备复制的文件可在应用的电脑栏粘贴并下载。
- **接收位置**默认为电脑的系统下载目录，可在主窗口「设置」中更改。每台设备初始使用 `/sdcard/Download`。进入设备目标文件夹后，在「接收位置」点击「使用右栏目录」。拖入投屏和设备互传使用接收设备的默认目录。点击文件栏的「传输」会将选中项复制到另一栏当前打开的目录。
- **内置终端**：主窗口的「终端」可以直接运行 `adb devices`，也可选择默认目标设备。从某台设备工具栏进入的终端则自动绑定该序列号。两个入口都使用项目自带的 ADB，支持交互式 `adb shell`、历史命令、粘贴、滚动和 Ctrl+C。切换页面或收起主窗口会保留会话，关闭设备工具窗口会结束其中的会话。
- **终端选区**支持拖选文字、双击选词、三击选行。Windows 和 Linux 用 Ctrl+C 复制选区，无选区时 Ctrl+C 中断命令。macOS 用 ⌘C 复制、Ctrl+C 中断。工具栏的「粘贴」和系统粘贴快捷键都可向当前会话输入文本。

### 运行和构建

开发调试可在项目根目录使用 `cargo run --locked` 启动原生版。Windows 和 Linux 的构建统一提交给 [RustBuild 构建中心](http://127.0.0.1:18773/)。GitHub 只保存源码和版本标签。

正式版由 [CLM 发布中心](https://update.clm.show/) 提供一个 Windows x64 安装程序。在「关于」中检查更新，确认后下载，文件大小和 SHA-256 均匹配后才会安装。构建和发布步骤见[在线更新与发布](docs/UPDATING.md)。

首次编译需要按 `rust-toolchain.toml` 安装 Rust，以及本机 C/C++ 构建工具。投屏使用内置 scrcpy 服务端和进程内的 OpenH264 解码，按各设备的屏幕分辨率采集，默认上限为 30 帧/秒。设备窗口随画面方向调整，缩放窗口时等比显示完整画面。

| 系统 | 图形启动方式 | 构建环境 |
| --- | --- | --- |
| Windows | 安装后打开 DroidPilot。ADB 在后台运行，终端显示在应用窗口内。 | MSVC 与 Windows SDK |
| macOS | 在 Finder 打开 `DroidPilot.app`。当前 RustBuild 项目未配置此目标。 | Xcode 命令行工具 |
| Linux | 在图形桌面运行 `droidpilot-desktop`。 | Clang、CMake、pkg-config、Wayland、XKB、Fontconfig、Vulkan 等开发包。 |

Windows x64、Linux amd64 / arm64、macOS 的 Intel 与 Apple Silicon 构建使用内置 ADB。Linux arm64 的 ADB 来自 Ubuntu 24.04，安装 `.deb` 时 apt 会安装它需要的共享库。本机编译或测试 ARM64 版时可先运行 `sudo apt install adb` 拉取这些库。

文件管理的「此电脑」按系统列出磁盘。Linux 可以打开系统根目录和已挂载的磁盘，macOS 可以打开系统卷和已挂载的外置卷。从列表打开一个卷后，在卷根目录返回即可切换到另一块磁盘。电脑栏和设备栏的复制粘贴在 Linux 使用 Ctrl+C / Ctrl+V，在 macOS 使用 ⌘C / ⌘V。

原生 macOS 构建按应用内实际包含的架构命名。Intel Mac 使用 `x86_64.app.zip`，Apple Silicon 使用 `arm64.app.zip`。Linux 构建脚本生成 Debian 格式安装包，Ubuntu 24.04 构建的 amd64 包需要 glibc 2.39 或更新版本。

USB 设备需要开启并授权 USB 调试。无线设备请先按 Android 的配对流程连接 ADB，管理页会显示当前 ADB 服务中的设备。

### RustBuild 命令行

在 Windows 上启动 RustBuild，将项目 `droidpilot` 登记到当前仓库根目录，选择 `staged` 驱动。可在网页选择目标，也可用 PowerShell 7.2 或更高版本运行[命令行入口](scripts/rustbuild.ps1)提交任务。脚本输出任务编号并等待构建结束。Linux 目标使用 WSL2 的 `RustBuild` 发行版和 `builder` 用户。两端均使用 `rust-toolchain.toml` 固定的 Rust 版本、rustfmt 和 Clippy。

```powershell
pwsh -NoProfile -File .\scripts\rustbuild.ps1
pwsh -NoProfile -File .\scripts\rustbuild.ps1 -Target Windows -Action release
pwsh -NoProfile -File .\scripts\rustbuild.ps1 -Target Linux -Action release
```

也可以用 `pnpm rustbuild -Target Windows -Action test` 传入相同参数。默认执行 Windows 的 `check`，检查格式并将 Clippy 警告视为错误。`test` 追加工作区测试，`release` 再编译并导出产物。Windows 的 `release` 还会执行独立桌面回归、打包和安装程序校验，需要先安装[打包依赖](docs/UPDATING.md)。

脚本调用 RustBuild 的 `scripts/build.ps1`，以根目录的 `Cargo.lock` 构建设备库、更新库和 GPUI 桌面程序。它从当前工作区复制原生源码、共享资源和目标平台的 ADB，包含尚未提交的改动。新增编译期资源时请同步更新脚本的输入清单。每个平台的副本和缓存独立，经典版的 `dist/` 和本地发布密钥不参与同步。

构建成功后在「文件与存储」查看本次批次。每批包含本地构建记录 `build-info.txt` 和 `SHA256SUMS`，Linux 另有 ELF 依赖报告。只有 Windows 安装程序进入正式发布通道。

| 目标 | 构建产物 |
| --- | --- |
| Windows x64 | `target/rustbuild/windows/dist/windows-x64/<UTC批次>/DroidPilot_X.Y.Z_x64-setup.exe` |
| Linux x64 | `target/rustbuild/linux/dist/linux-x64/<UTC批次>/droidpilot-desktop` |

### 验证

日常回归通过 RustBuild 的 Windows 或 Linux `test` 任务执行。下列用例用于单独调试窗口或设备行为。

如果在使用电脑的同时运行 `native_terminal_colors` 或 `native_pin_and_tray_restore`，可先设置 `$env:DROIDPILOT_TEST_PRIVATE_DESKTOP='1'`，让测试窗口在独立桌面运行，避免键盘输入进入测试终端。独立桌面通过菜单命令验证恢复流程，托盘图标的实际显示和点击需在普通桌面验证。

`cargo test --workspace --locked` 覆盖设备列表、投屏协议、画面坐标映射与 PNG 颜色。已授权的设备可以额外运行 `live_device_streams` 测试。将 `DROIDPILOT_TEST_SERIALS` 设置为逗号分隔的设备序列号后执行 `cargo test -p droidpilot-desktop live_device_streams -- --ignored --nocapture`。

Windows 上可用同一组序列号执行 `cargo test -p droidpilot-desktop --features window-tests --bin droidpilot-desktop live_device_display_fit -- --ignored --test-threads=1 --nocapture`，通过设备原始截图核对采集尺寸，并验证首次开窗、宽窄窗口、触控边缘与多设备窗口隔离。

在至少两台专用模拟器上设置 `DROIDPILOT_TEST_CLIPBOARD=1` 后，同一测试也会验证每台设备的多行 Unicode 文本往返。

`cargo test --locked -p droidpilot-desktop --features window-tests host_file_panel` 使用临时目录验证文件栏选择、重命名、双向传输按钮、删除确认和短提示。要实际验证电脑 → 设备 A → 设备 B → 电脑，请设置上述两个模拟器序列号，执行 `cargo test --locked -p droidpilot-desktop live_file_copy_between_device_windows -- --ignored`。测试会核对下载内容。

Windows 的双窗口回归使用两台可供测试的安卓模拟器，会在两台模拟器上打开系统设置、通过工具栏发送主页键，并验证关闭和重开窗口。设置两个 `emulator-…` 序列号后执行 `cargo test -p droidpilot-desktop --features window-tests live_windows -- --ignored --test-threads=1`。

验证操作回放时，设置 `ANDROID_HOME` 后运行 `node desktop/tests/gesture_probe/build.mjs`，再将 `DROIDPILOT_TEST_GESTURES_APK` 设为生成的 APK 路径，运行上述双窗口测试。专用测试应用会记录 Android 实际收到的触控坐标和时间，用于对照操作原样和回放结果。

为同一测试设置 `DROIDPILOT_TEST_APK` 和 `DROIDPILOT_TEST_PACKAGE`（测试 APK 的文件路径和包名），还会验证混合拖放、单设备安装、跨设备文件夹传输、下载内容、主题持久化和两个原生终端中的 ADB。请使用专门的测试模拟器。可用 `DROIDPILOT_PREVIEW_DIR` 保存实际窗口截图。

设置 `DROIDPILOT_TEST_CONTROLS=1` 会额外在两台带加速度传感器的 Android 官方模拟器上验证旋转、摇动与复位、音量和静音、截屏、同时录屏、旋转分段和关窗保存，并解码每段 MP4 的首帧。

## 经典工具版

Tauri 与 Vue 版本保留文件管理与预览、终端、录屏、APK 安装、命令历史和收藏。可使用 `pnpm install --frozen-lockfile`、`pnpm tauri dev` 开发调试。经典版和原生版共用设备发现、scrcpy 协议和 CLM 更新实现。CLM 稳定通道只提供原生版安装程序。

### 经典版的并排工作区

1. 在左上角的设备列表查看型号、序列号、连接方式和授权状态。选择 A 并点击「开始投屏」，再选择 B 并启动；切换工作区不会停止另一台的画面或录屏。
2. 两台设备都已投屏时，点击另一设备标签上的「并排」。标有「正在控制」的一侧接收键盘、触控和剪贴板；点击「仅查看」画面第一次只切换控制，不向手机发送点击。
3. 文件目录、删除确认、终端、截图各自归属于所在设备。文件复制和 APK 安装一次只执行一个，切换工作区不会改变目标；并排时不接收拖入文件。
4. 设备掉线时保留原工作区，不会自动接管其他设备；重新连接后可手动恢复投屏。「停止投屏」或关闭工作区不会断开 ADB，无线连接需在设备列表单独断开。USB 和无线使用不同序列号时，视为两个连接。

双机回归：`node --test tests/deviceWorkspace.test.cjs`；运行 `npm run build:web` 后执行 `node --test tests/deviceWorkspace.browser.mjs`，可用 `CHROME_BIN` 指定 Chromium 浏览器。测试使用模拟设备，不会连接手机。
