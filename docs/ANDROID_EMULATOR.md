# Android 虚拟设备

在原生版「设备管理」中点击「虚拟设备」。此功能使用 Google 新版 Android CLI，SDK 和系统镜像按需安装。

## 初次使用

1. 打开「环境与目录」，选择工具目录、SDK 安装目录及设备数据根目录，点击「保存目录」。可以直接输入尚不存在的绝对路径。
2. 点击「安装最新 CLI」，再点击「安装 / 更新运行组件」。已有新版 CLI 或 SDK 可以直接选择其目录。
3. 点击「检测虚拟化加速」。Windows 需启用 Windows Hypervisor Platform；Linux 需安装并有权访问 KVM；macOS 使用系统虚拟化框架。
4. 在「创建」点击「获取可下载版本」，或直接进入「系统镜像」。在目标行点击「下载并使用」，安装校验通过后会选中镜像并回到创建表单。已有的镜像可在「已安装」中直接使用。
5. 填写设备名称、CPU 核心数、内存、内部存储、屏幕分辨率、DPI 和 GPU 模式，然后创建。
6. 回到「虚拟设备」启动。完成开机后可以在此投屏，也可返回设备管理页使用投屏、APK 安装和文件管理。

## 镜像浏览与下载

镜像列表按电脑架构筛选，支持滚轮和拖动右侧滚动条。顶部搜索和「全部 / 可下载 / 已安装」筛选保持固定，可同时输入多个关键词，例如 `37.2 play`。首次获取后，可用「浏览可下载版本」再次打开列表，右上角刷新按钮可重新从 Google 获取版本。浏览和下载会保留创建表单的内容。

下载时可在镜像所在行取消。切换页面后，仍可点击右上角显示操作状态的按钮，在弹窗里查看进度、复制日志或取消操作。完成后按钮恢复为「操作日志」。操作结果和校验错误使用统一的右下角提示，详细错误保留在日志中。帮助信息通过右上角信息图标打开。下载失败时，可保留已选镜像并重试。

## 目录含义

| 配置 | 内容 |
| --- | --- |
| 工具目录 | `android.exe`（Windows）或 `android`（macOS、Linux）启动器 |
| SDK 安装目录 | `emulator`、`platform-tools`、`system-images` 等 SDK 包 |
| 设备数据根目录 | `avd/<标识>.avd` 中保存设备配置、应用和数据；`cli` 中保存官方 CLI 自身运行缓存 |
| 自定义镜像 | 复制到所选 SDK 的 `droidpilot-images/import-*`，设备通过绝对路径引用它 |

更换目录不会搬迁已有数据，也不会更改系统的全局环境变量。Android CLI 每次调用都使用选定的 SDK 和 `ANDROID_USER_HOME`。实测 CLI 1.1.17205650 的设备列表不遵循单独的 `ANDROID_AVD_HOME`，因此使用数据根目录下固定的 `avd` 子目录；SDK Emulator 同时收到对应的 `ANDROID_AVD_HOME`。

删除设备会通过通用确认弹窗再次确认，并永久删除该设备的应用和数据；运行中的设备须先停止。它引用的系统镜像会保留，以便其他设备继续使用。

## 自定义镜像

- **导入镜像目录**：选择解压后的完整 Emulator 系统镜像目录。`source.properties` 需要包含有效的 `AndroidVersion.ApiLevel`（如 `31` 或 `37.2`）和 `SystemImage.Abi`。目录要包含非空的 `system.img`、`ramdisk.img` 及 Emulator 内核（`kernel-ranchu`、`kernel-ranchu-64` 或 `kernel-qemu`）。用户数据可以是非空的 `userdata.img` 或新版镜像提供的 `data/` 初始化目录。`vendor.img` 等配套文件会一起复制。
- **导入 system.img**：先选择一个已安装的基础系统镜像，再选择自定义 `system.img`。程序复制基础镜像及其配套内核、ramdisk、vendor 等文件，并在副本中替换 system 分区。Android 版本、ABI、分区布局和启动链需要与基础镜像兼容，文件检查通过不代表任意 GSI 都能启动。

导入保留原文件。未完成或取消的导入会清理临时副本。导入后的文件夹会在刷新时自动发现，可以在创建表单中选择。含符号链接的源目录须先展开。ISO、OVA、VDI、VMDK 和普通手机刷机包不能直接作为 Emulator 系统镜像导入。

## 命令与边界

本功能对接已实测的 Android CLI 1.1.17205650：

```text
android --no-metrics --sdk=<目录> --version
android --no-metrics --sdk=<目录> sdk list [--all] system-images/*
android --no-metrics --sdk=<目录> sdk install <包>
android --no-metrics --sdk=<目录> emulator list --long
android --no-metrics --sdk=<目录> emulator start <标识> [--cold]
android --no-metrics --sdk=<目录> emulator stop <标识>
android --no-metrics --sdk=<目录> emulator remove <标识>
android --no-metrics --sdk=<目录> update
```

当前 `android emulator create` 公开参数只有设备模板，不能指定这些资源和自定义镜像；DroidPilot 因此直接创建标准 AVD 的 `.ini` / `config.ini`，之后用新版 CLI 管理生命周期。没有调用旧 `avdmanager` 或 `sdkmanager`。虚拟化诊断调用 SDK Emulator 的 `-accel-check`。

Windows x64、Linux x64、macOS Intel / Apple Silicon 有对应实现。Windows ARM 和 Linux ARM 暂不开放创建，避免下载无法使用的宿主 Emulator。各平台的编译、真实开机与界面验收范围见[本次验证记录](verification/android-emulator-20261223.md)，不能互相替代。

内存单位为 MiB，磁盘为 GiB，屏幕宽高为像素。磁盘随使用增长，填写容量不代表创建时立即占满；CPU、GPU 和内存配置也不等于模拟某款手机的精确性能。

Android API 24 及以上或 Google Play 镜像首次开机会强制使用至少 6 GiB 数据分区；创建时会检查这一限制，避免实际容量与填写值不一致。文件系统元数据会占用分区的一部分容量。该限制已通过真实开机与 [Emulator 上游源码](https://android.googlesource.com/platform/external/qemu/+/emu-master-dev/android-qemu2-glue/main.cpp) 核对。
