# DroidPilot 在线更新与发布

Windows x64 的正式更新使用 [CLM 发布中心](https://update.clm.show/)。每个构建只发布一个原生版 NSIS 安装程序 `DroidPilot_X.Y.Z_x64-setup.exe`。文件大小和 SHA-256 由 CLM 保存。更新源、客户端和发布流程均直接使用 CLM，无需另传压缩包、清单或签名文件。

## 客户端

在「关于」中点击「检查更新」。客户端使用 HTTPS 请求以下公开接口，带上当前版本和构建号，无需发布凭据。

```http
GET /api/v1/check/droidpilot/windows-x64/stable?version=2.0.6&build=1
Host: update.clm.show
```

原生版和经典版共用 [Rust 更新模块](../crates/updater/src/lib.rs) 和 [通道配置](../updates.json)。只在服务返回 `has_update=true`，且项目、平台、通道、本机版本和构建号都匹配时提供升级。同一版本只有更高的构建号才能升级。

- 可选更新展示版本、构建号和纯文本说明，可以稍后再装。服务要求更新时提供安装或退出操作。检查由用户手动发起。
- 确认前请结束录屏、文件传输和终端任务。客户端只接受 `https://update.clm.show/d/` 下的下载地址，不跟随重定向。安装程序写入临时文件，逐段计算 SHA-256，严格核验字节数及完整哈希。校验失败会丢弃临时文件，保留当前程序，可重新下载。
- 校验通过后用本地固定路径启动安装程序，安装完成后重启。SHA-256 可以发现文件损坏，文件和校验值来自同一服务，发布者身份依赖 CLM 服务和 HTTPS 的可信性。

## 本地打包

需要 Windows x64、Rust MSVC 工具链、Windows SDK、Node.js 22 或更新版、pnpm、PowerShell 7 和 7-Zip。使用 7-Zip 回读安装包中的主程序。

1. 在 `package.json`、`src-tauri/tauri.conf.json`、`desktop`、`crates/device`、`crates/updater` 和 `src-tauri` 的 Cargo 清单及两份 Cargo 锁文件中同步版本。
2. 在 `updates.json` 中设置 `build`。同版本重构建时递增。构建号写入 Windows 文件版本的第四段，范围 1 到 65535。
3. 将 UTF-8 纯文本更新说明写入 `docs/releases/vX.Y.Z.md`，最多 1200 字。
4. 在项目根目录运行以下命令，将示例版本替换为本次版本。

```powershell
pnpm install --frozen-lockfile
$env:DROIDPILOT_TEST_PRIVATE_DESKTOP = '1'
pnpm release:prepare -Tag v2.0.6
```

脚本执行测试、编译原生程序、制作 NSIS 安装包，回读其中的产品名、版本、构建号和程序哈希，最后用客户端再次校验安装包。输出目录 `target/releases/v2.0.6/` 只含安装 EXE，SHA-256 输出到终端。重新构建可用 `-OutputDirectory` 指定新的空路径，上传时通过 `-AssetDirectory` 指向该目录。打包不会连接 CLM 或发布。

## 上传和发布

本机使用 `$HOME/.codex/skills/clm-release/scripts/clm-release.mjs`。上传和查重使用当前 Windows 用户的 DPAPI 凭据或环境变量 `CLM_RELEASE_TOKEN`，凭据只在发布端使用。

先运行只读预检，确认版本、构建号、安装程序和已有记录。

```powershell
pnpm release:upload -Tag v2.0.6 -DryRun
```

按本次目标选择下面的一条命令。两条命令都只上传一个安装程序，默认更新策略为可选。

| 目标 | 命令 |
| --- | --- |
| 保存私有草稿 | `pnpm release:upload -Tag v2.0.6` |
| 上传并立即公开为当前版 | `pnpm release:publish -Tag v2.0.6` |

已有草稿请直接在 CLM 管理页发布。脚本在上传前查重，完成后复核服务端的发布状态、构建号、文件大小和 SHA-256。公开发布还会通过技能脚本检查 `latest` 和本版 `check`。发生超时、中断、重复或复核失败时，先在管理页核对记录，避免重复上传。

手动运行 **Build Windows installer** 工作流可以在 Windows 运行器上构建并验证全新安装。工作流只保存构建产物，不对外发布。
