# DroidPilot 在线更新与发布

Windows x64 的正式更新使用 [CLM 发布中心](https://update.clm.show/)。每个构建只发布一个原生版 NSIS 安装程序 `DroidPilot_X.Y.Z_x64-setup.exe`。文件大小和 SHA-256 由 CLM 保存。更新源、客户端和发布流程均直接使用 CLM，无需另传压缩包、清单或签名文件。

## 客户端

在「关于」中点击「检查更新」。客户端使用 HTTPS 请求以下公开接口，带上当前版本和构建号，无需发布凭据。

```http
GET /api/v1/check/droidpilot/windows-x64/stable?version=2.0.8&build=1
Host: update.clm.show
```

原生版和经典版共用 [Rust 更新模块](../crates/updater/src/lib.rs) 和 [通道配置](../updates.json)。只在服务返回 `has_update=true`，且项目、平台、通道、本机版本和构建号都匹配时提供升级。同一版本只有更高的构建号才能升级。

- 可选更新展示版本、构建号和纯文本说明，可以稍后再装。服务要求更新时提供安装或退出操作。检查由用户手动发起。
- 确认前请结束录屏、文件传输和终端任务。客户端只接受 `https://update.clm.show/d/` 下的下载地址，不跟随重定向。安装程序写入临时文件，逐段计算 SHA-256，严格核验字节数及完整哈希。校验失败会丢弃临时文件，保留当前程序，可重新下载。
- 点击「更新并重启」后，原按钮显示下载进度。校验通过后从本地固定路径静默启动安装程序。旧进程退出后，安装程序更新原目录，成功后自动启动新版。SHA-256 可以发现文件损坏，文件和校验值来自同一服务，发布者身份依赖 CLM 服务和 HTTPS 的可信性。

原生版和经典版共用 `/S /UPDATE /R /ARGS --droidpilot-updated`。旧版客户端传入的 `/P` 会显示安装进度，所以[打包脚本](../scripts/release/build-update-installer.ps1)在 NSIS 的 `.onInit` 中对 `/UPDATE` 开启静默模式。更新时至多等待旧程序正常退出约 30 秒，超时停止更新。手动打开安装包仍显示向导，卸载流程独立。

## RustBuild 构建中心

在 Windows x64 上启动 [RustBuild 构建中心](http://127.0.0.1:18773/)，将 `droidpilot` 登记到当前仓库根目录，驱动选 `staged`，Windows 更新平台保留 `windows-x64`。使用项目指定的 Rust MSVC 工具链、Windows SDK、Node.js 22 或更新版、pnpm、PowerShell 7.2 或更新版和 7-Zip。首次打包前运行 `pnpm install --frozen-lockfile` 安装仓库锁定的 Tauri 打包工具。

1. 在 `package.json`、`src-tauri/tauri.conf.json`、`desktop`、`crates/device`、`crates/updater` 和 `src-tauri` 的 Cargo 清单及两份 Cargo 锁文件中同步版本。
2. 在 `updates.json` 中设置 `build`。同版本重构建时递增。构建号写入 Windows 文件版本的第四段，范围 1 到 65535。
3. 将 UTF-8 纯文本更新说明写入 `docs/releases/vX.Y.Z.md`，最多 1200 字。
4. 在中心选择 DroidPilot → Windows → 构建，或在仓库根目录运行以下命令提交同一任务。命令中的标签须与项目版本一致。

```powershell
pnpm release:prepare -Tag v2.0.9
```

记录任务编号。构建中心检查格式、Clippy 和工作区测试，编译原生程序，在独立桌面执行窗口回归。打包脚本用 Tauri 将本次 GPUI 程序封装成 NSIS 安装包，解出主程序，核对产品名、版本、构建号和程序摘要，再用客户端校验安装包。打包不会上传文件。

成功后在「文件与存储」查看 `target/rustbuild/windows/dist/windows-x64/<UTC批次>/`。可发布文件只有 `DroidPilot_X.Y.Z_x64-setup.exe`。`build-info.txt` 和 `SHA256SUMS` 是本地记录。GitHub 只用于推送源码和版本标签。

## CLM 发布中心

RustBuild 的「发布中心」指向 CLM。DroidPilot 使用项目自管打包和三段式更新目标 `droidpilot/windows-x64/stable`。发布脚本从成功任务的日志和中心文件列表定位安装包，复核 SHA-256 和包内版本，再通过 `$HOME/.codex/skills/clm-release/scripts/clm-release.mjs` 调用发布中心。上传和查重使用当前 Windows 用户的 DPAPI 凭据或环境变量 `CLM_RELEASE_TOKEN`，凭据只在发布端使用。

先用刚才的任务编号进行只读预检，确认版本、构建号、安装程序和已有记录。

```powershell
$jobId = Read-Host 'RustBuild 任务编号'
pnpm release:upload -Tag v2.0.9 -JobId $jobId -DryRun
```

按本次目标选择下面的一条命令。两条命令都只上传一个安装程序，默认更新策略为可选。

| 目标 | 命令 |
| --- | --- |
| 保存私有草稿 | `pnpm release:upload -Tag v2.0.9 -JobId $jobId` |
| 上传并立即公开为当前版 | `pnpm release:publish -Tag v2.0.9 -JobId $jobId` |

已有草稿请直接在 CLM 管理页发布。脚本在上传前查重，完成后复核服务端的发布状态、构建号、文件大小和 SHA-256。公开发布还会通过技能脚本检查 `latest` 和本版 `check`。发生超时、中断、重复或复核失败时，先在管理页核对记录，避免重复上传。

公开后，用上一个版本的实际版本号和构建号检查升级，确认返回本次文件的链接、大小和 SHA-256。重新下载并比对完整文件。使用当前版本查询应返回 `up_to_date`。
