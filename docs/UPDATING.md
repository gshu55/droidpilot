# 在线更新与发布

关于页沿用 Portiva 的 Tauri 官方 updater 方案。更新源为：

`https://github.com/gshu55/droidpilot/releases/latest/download/latest.json`

仅在用户点击时检查和安装。检查最多等待 60 秒；下载允许 30 分钟，临时网络错误最多尝试 3 次。
更新包必须通过内置公钥的签名校验才会安装。发布说明按纯文本展示，不执行远程 HTML。
安装会退出并重启应用；开始前结束录屏、终端和文件传输任务。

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
4. Actions 在四种架构上测试、构建原生版，再生成旧客户端使用的更新包、签名和 `latest.json`。从 main 发布时，工作流在这些步骤成功后为同一提交建立版本标签。
5. 所有文件先上传到草稿 Release，再发布为 latest，避免客户端读到不完整的更新。

重试已标记的版本时选择原标签。工作流可以继续上传已有草稿，发布前会核对资产清单和标签对应的提交。

## 平台与首次迁移

2.0 发布 Windows x64 绿色版和安装程序、Linux amd64 和 arm64 的 Debian 包，以及 Apple Silicon Mac 的应用 ZIP。经典版 Windows x64 和 macOS arm64 可以使用原有签名公钥更新到同一原生版。2.0 原生版后续升级通过 GitHub Releases 下载。

Windows 使用 NSIS 安装程序更新。绿色版也可检查和安装，但会转为安装版，原独立 EXE 不会被替换。
v1.1.2 尚无更新模块和 `latest.json`：用户需要手动安装首个带此功能的版本，之后才可在线更新。
在首个签名 Release 发布前，“检查更新”会显示获取更新失败，并提供手动下载入口。

macOS 使用 ad-hoc 签名，目前未配置 Apple Developer ID 和公证。2.0 的 app.zip 用于首次安装，app.tar.gz 用于经典版在线更新。
