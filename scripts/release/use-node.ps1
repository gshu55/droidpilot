# Use an installed release runtime for this worker only. Do not switch the
# shared nvm-windows symlink while other projects are running.
$node = Get-Command node.exe -ErrorAction SilentlyContinue | Select-Object -First 1
if ($node -and $node.FileVersionInfo.FileMajorPart -ge 22) { return }
if ($env:NVM_HOME) {
    $runtime = Get-Item -Path "$env:NVM_HOME/v*/node.exe" -ErrorAction SilentlyContinue |
        Where-Object { $_.VersionInfo.FileMajorPart -ge 22 } |
        Sort-Object { $_.VersionInfo.FileMajorPart } |
        Select-Object -First 1
    if ($runtime) {
        $env:PATH = "$($runtime.DirectoryName);$env:PATH"
        return
    }
}
throw 'Windows 打包与 CLM 发布需要 Node.js 22 或更新版本'
