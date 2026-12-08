# 在线更新与发布

正式版本仅发布 Windows x64 安装版和便携版。原生版和已有更新功能的经典版共用更新地址：

`https://github.com/gshu55/droidpilot/releases/latest/download/latest.json`

在主窗口「关于」中点击「检查更新」即可检查、下载、安装并重启。原生版先验证对应标签的 `latest.json.sig`，再按签名清单校验安装包或便携版的字节数与 SHA-256。经典版继续验证 NSIS 安装包签名。

有录屏、终端或传输任务时，请先结束任务再点击更新。

## 本地发布

需要 Windows x64、Rust MSVC 工具链、Windows SDK、Node.js、pnpm 和 PowerShell 7。首次执行 `pnpm install --frozen-lockfile` 安装打包工具。

签名私钥沿用本地 `.release-signing/droidpilot.key`，目录已被 Git 忽略。也可以用 `-SigningKey` 指定私钥文件，或设置 `TAURI_SIGNING_PRIVATE_KEY` 与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。公钥保存在 `src-tauri/tauri.conf.json`。备份原私钥，不要重新生成、提交或输出私钥，否则旧客户端无法验证更新。此签名用于自动更新，与 Windows Authenticode 代码签名不同。

1. 同步 `package.json`、`src-tauri/tauri.conf.json`、三个应用 Cargo 清单及两个 Cargo 锁文件的版本。
2. 添加 `docs/releases/vX.Y.Z.md`。
3. 在项目根目录执行：

   ```powershell
   pnpm release:prepare -Tag vX.Y.Z
   ```

   脚本运行发布清单、Rust、终端界面、单实例和便携版更新测试，本地编译原生 Release，打包并签名 NSIS 安装包、更新清单。默认输出为 `target/releases/vX.Y.Z/`，可用 `-OutputDirectory` 指定新的输出目录。它会拒绝已有输出目录，避免混入旧文件。

4. 提交代码并推送到 `main`，再执行：

   ```powershell
   pnpm release:publish -Tag vX.Y.Z
   ```

   发布脚本使用 `GH_TOKEN`、`GITHUB_TOKEN` 或 Git 保存的 GitHub 登录凭据。它要求工作区干净、当前提交已推送到 `origin/main`，核对版本、签名、文件完整性和精确资产列表。随后建立指向同一提交的版本标签，将六个文件上传到草稿 Release，核对服务端 SHA-256 后发布为 latest。推送标签不会触发重复构建。

上传失败可对原目录重试。相同草稿中已完整上传的文件会跳过，内容冲突会停止；已公开版本不能覆盖。

| 文件 | 用途 |
| --- | --- |
| `DroidPilot_X.Y.Z_x64-setup.exe` | Windows x64 安装版，保留已安装程序的 `droidpilot.exe` 名称 |
| `DroidPilot_X.Y.Z_x64-setup.exe.sig` | 经典版更新签名 |
| `DroidPilot_vX.Y.Z_windows_x64_portable.exe` | Windows x64 便携版 |
| `latest.json` | 安装版、便携版更新信息与完整性清单 |
| `latest.json.sig` | 原生版更新清单签名 |
| `SHA256SUMS.txt` | 五个发布文件的 SHA-256 |

## Actions 备用发布

也可从 `main` 手动运行 **Release Windows** 工作流，执行同一套 Windows 编译与发布脚本，并在独立运行器中检查从上一正式版安装升级和自动重启。

在仓库 Settings → Secrets and variables → Actions 中配置 `TAURI_SIGNING_PRIVATE_KEY` 为同一私钥文件的完整内容；加密私钥还需要 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`。当前密钥无密码。

## 旧版迁移

2.0.2、2.0.3 的 Windows 原生版可以直接在线升级，已有更新功能的经典版 Windows x64 继续通过原入口升级。安装版使用 NSIS 更新，便携版在原路径和文件名更新。2.0.0、2.0.1 原生版和 1.1.2 及更早经典版需手动安装一次。

Linux 和 macOS 的历史发布包保留在原版本中，后续正式发布只生成 Windows 包。
