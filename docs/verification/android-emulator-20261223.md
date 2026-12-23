# Android 虚拟设备验证记录 · 2026-12-23

DroidPilot 2.0.8 新增「设备管理 → 虚拟设备」。开发期间使用本地预览版本进行镜像下载、创建和开机验证，正式构建复核了工作区测试、原生窗口及安装程序。使用说明见 [Android 虚拟设备](../ANDROID_EMULATOR.md)。

## 工具与构建

- Google Android CLI：`1.1.17205650`；启动器从 Google `latest` 地址获取。
- Android Emulator：`37.3.10`，build `16970787`；Platform Tools：`37.0.3`。
- Rust：`1.100.0`，Windows x64 MSVC；未新增依赖。
- Windows RustBuild 正式构建：`1798006216549`，版本 2.0.8，构建号 1。
- 本地安装包：`target/rustbuild/windows/dist/windows-x64/20261223T061018039Z/DroidPilot_2.0.8_x64-setup.exe`，9,889,394 字节。
- 安装包 SHA-256：`069772776f0444f091a9f92c244464533953e5d8ea66fffbc70f91b2ee852075`。
- 安装包结构、内部版本、哈希、更新客户端的安装包校验及 CLM 发布预检通过。测试未覆盖安装现有应用。

## Windows 验证

最终构建的工作区测试通过（桌面 33 项、设备核心 15 项、更新器 5 项）。原生桌面的终端控制台、置顶与托盘恢复、终端颜色、虚拟设备管理页面均通过回归。另行运行的 window-tests Clippy 无警告。

API 31 Google Play x86_64 的真实启动测试使用隔离的 SDK、含中文与空格的数据目录和临时设备 `DP_DroidPilot_CLI_Smoke`。通过“复制基础镜像并替换 system.img”路径导入同一官方 system.img，保留源文件。创建、列表、启动、停止、删除以及运行中拒绝删除均通过，耗时 44.05 秒。该开机验证早于本次对新版镜像的兼容调整。

| 检查 | 配置 | 设备内结果 |
| --- | --- | --- |
| 开机 | 冷启动、无窗口 | `sys.boot_completed=1` |
| CPU | 4 核 | `0-3` |
| 内存 | 2048 MiB | `MemTotal=2015356 KiB` |
| 内部存储 | 8 GiB | `/data=8125880 KiB`，包含文件系统开销 |
| 分辨率 | 720×1280 | `Physical size: 720x1280` |
| DPI | 320 | `Physical density: 320` |

真实启动日志：`target/android-emulator-check/live-import-boot.txt`。原生浅色、深色和窄窗口截图位于同目录；最终界面截图已回读检查。

同时修复并回归了包含连续空格和 `android-` 的设备名称解析、过长名称的标识长度、Windows 规范路径导致的导入列表重复，以及模拟器继承输出句柄导致命令完成后仍等待的问题。

## 系统镜像与提示

- 在 Windows x64 使用 GPUI 模拟点击并调用真实 Android CLI。隔离的临时 SDK 获取 140 个匹配架构的镜像，搜索并下载 `system-images/android-37.2/default/x86_64`，本地检查通过后自动选中并返回创建页。点击创建后，`android emulator list --long` 返回 `DP_DroidPilot_Phone`、`android-37.2`、`Offline`。测试耗时 60.80 秒，临时 SDK 和设备已清理。此项验证到创建与列出，未启动 API 37.2。日志：`target/android-emulator-check/live-download.txt`。
- 实测 API 37.2 官方镜像使用带小版本号的 `AndroidVersion.ApiLevel` 和 `data/` 初始化目录。修复了仅识别整数和 `userdata.img` 导致下载成功却不能选用的问题，补充了本地镜像识别与创建回归。
- 6 项 GPUI 交互测试通过。102 条样例镜像验证滚轮滚动、搜索和清空、已安装筛选、下载失败保留选择及草稿。500×330 下检验进度按钮尺寸、日志滚动、取消、帮助与日志弹窗的开关及布局稳定性。其余用例覆盖目录保存与校验、禁用按钮、表单滚动、删除确认、通用提示跨页面保持在窗口右下角。
- 原生窗口截图以样例镜像和模拟下载状态检查布局。深浅色列表、窄窗口进度与弹窗见 `target/android-emulator-check/android-images-{dark,light,compact}.png`、`android-log-compact.png`；通用提示见 `android-notice-dark.png`。操作日志和帮助采用浮层，任务状态复用已有按钮，删除使用通用确认弹窗。

## 范围与限制

- Windows x64：完成编译、自动测试、原生界面检查与上述真实开机。
- macOS Intel / Apple Silicon：开发期间设备核心对 `x86_64-apple-darwin` 和 `aarch64-apple-darwin` 的交叉编译检查通过；未运行桌面程序或模拟器，未生成安装包。
- Linux x64：实现已接入；RustBuild 任务 `1797996040497` 因本机 WSL `HCS_E_CONNECTION_TIMEOUT` 失败，未完成编译和运行验收。未重启或重配用户的 WSL。
- Windows ARM / Linux ARM：当前实现明确拒绝创建。
- 本次导入验收使用官方镜像作为夹具，不能证明任意自定义 ROM、GSI 或刷机包兼容。ISO、OVA 等通用虚拟机镜像不支持直接导入。
- API 24 及以上或 Google Play 镜像首次开机会要求至少 6 GiB 数据分区；已加入创建校验，并以 8 GiB 配置验收实际容量。
- 配置目录影响后续操作，更换目录不会迁移已有文件。测试未修改已有虚拟设备或物理设备。

## 对接资料

- [新版 Android CLI](https://developer.android.com/tools/agents/android-cli)
- [Emulator 命令](https://developer.android.com/tools/agents/android-cli/commands/emulator)
- [SDK 命令](https://developer.android.com/tools/agents/android-cli/commands/sdk)
- [Emulator 数据分区限制源码](https://android.googlesource.com/platform/external/qemu/+/emu-master-dev/android-qemu2-glue/main.cpp)

当前 `android emulator create` 的公开参数不能表达这些资源设置，创建时写入标准 AVD 配置，生命周期和 SDK 操作使用新版 `android` CLI；不调用旧版 avdmanager 或 sdkmanager。
