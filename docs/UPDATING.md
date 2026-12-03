# 在线更新与发布

主窗口的「关于」页面从以下地址检查正式版更新。原生版和经典版使用同一个更新源。

`https://github.com/gshu55/droidpilot/releases/latest/download/latest.json`

点击一次「检查更新」即可检查、下载、安装并重启。原生版先用内置公钥验证对应标签的 `latest.json.sig`，再按签名清单中的平台、字节数及 SHA-256 验证下载文件。下载或校验失败时原程序继续运行，可用同一按钮重试。经典版沿用 Tauri 的更新包签名。

有正在进行的录屏、终端或传输任务时，请先结束任务再点击更新。

## 首次配置

独立签名密钥已生成在本地 `.release-signing/droidpilot.key`，公钥已写入
`src-tauri/tauri.conf.json`。该目录被 Git 忽略。备份私钥，不要提交到仓库或输出到日志。

在仓库 Settings → Secrets and variables → Actions 中添加：

- `TAURI_SIGNING_PRIVATE_KEY`：上述私钥文件的完整内容。
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`：本次密钥没有密码，可不设置；更换加密密钥时才需提供密码。

不要使用 Portiva 的签名私钥，也不要在后续版本中重新生成密钥，否则已安装客户端不能验证更新。
签名与 Windows Authenticode 是不同机制，此处不提供 Windows 代码签名证书。

## 发布新版

1. 同步原生桌面版、共享设备库、经典版的 Cargo 清单和锁文件，以及 `package.json` 和 `src-tauri/tauri.conf.json` 的应用版本。
2. 添加对应的 `docs/releases/vX.Y.Z.md`。
3. 提交并推送到 main，从这个分支手动运行 Release。也可推送匹配版本的 `vX.Y.Z` 标签触发发布。
4. Actions 测试、打包各平台，生成经典版更新包，并签署包含五种安装形式的 `latest.json`。签名文件为 `latest.json.sig`。从 main 发布时，工作流在这些步骤成功后为同一提交建立版本标签。
5. 所有文件先上传到草稿 Release，再发布为 latest，避免客户端读到不完整的更新。

重试已标记的版本时选择原标签。工作流可以继续上传已有草稿，发布前会核对资产清单和标签对应的提交。

## 平台与首次迁移

2.0.0、2.0.1 原生版和 1.1.2 及更早的经典版需手动安装一次支持在线更新的版本。已有更新功能的经典版 Windows x64、macOS arm64 可以使用原有公钥升级。

- Windows 原生安装版使用 NSIS 自动安装，便携版会在原文件名和路径直接更新。经典版绿色版首次迁移时使用 NSIS 安装。
- Linux amd64、arm64 使用对应架构的 Debian 包，通过系统授权交给 apt 安装和处理依赖。
- macOS arm64 原生版校验 ZIP 内的应用签名后替换现有 .app。经典版通过 .app.tar.gz 更新。应用使用 ad-hoc 签名。
