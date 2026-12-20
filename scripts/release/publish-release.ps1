#Requires -Version 7.2
param(
    [Parameter(Mandatory)][ValidatePattern('^v\d+\.\d+\.\d+$')][string]$Tag,
    [Parameter(Mandatory)][long]$JobId,
    [switch]$Publish,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    $center = 'http://127.0.0.1:18773'
    $job = (Invoke-RestMethod "$center/api/state" -NoProxy).jobs | Where-Object id -eq $JobId
    if ($job.phase -ne 'success' -or $job.task.project -ne 'droidpilot' -or
        $job.task.target -ne 'Windows' -or $job.task.action -ne 'release') {
        throw "任务 $JobId 不是成功的 DroidPilot Windows 正式构建"
    }

    # RustBuild's staged driver records the batch in the job log and file catalog.
    $log = Invoke-RestMethod "$center/api/jobs/$JobId" -NoProxy
    if ($log -notmatch '(?m)^SHA-256 ([a-f0-9]{64})\r?\n产物  ([^\r\n]+)\r?$') {
        throw "任务 $JobId 缺少安装包记录"
    }
    $hash = $Matches[1]
    $AssetDirectory = $Matches[2]
    $filename = "DroidPilot_$($Tag.Substring(1))_x64-setup.exe"
    $catalog = Invoke-RestMethod "$center/api/outputs" -NoProxy | ForEach-Object { $_ } | Where-Object id -eq 'droidpilot'
    $batch = $catalog.outputs | Where-Object directory -eq $AssetDirectory
    $dist = Join-Path $PWD 'target/rustbuild/windows/dist/windows-x64'
    if ($batch.target -ne 'Windows' -or (Split-Path -Parent $AssetDirectory) -ne $dist -or
        $batch.files.Count -ne 1 -or $batch.files[0] -cne $filename -or
        (Get-Content -LiteralPath "$AssetDirectory/SHA256SUMS" -Raw).TrimEnd() -cne "$hash  $filename") {
        throw "安装包与 RustBuild 任务 $JobId 不一致"
    }
    & "$PSScriptRoot/use-node.ps1"
    & "$PSScriptRoot/check-installer.ps1" -Tag $Tag -AssetDirectory $AssetDirectory
    $mode = if ($DryRun) { 'preflight' } elseif ($Publish) { 'publish' } else { 'upload' }
    & node "$PSScriptRoot/release-assets.mjs" $mode $Tag $AssetDirectory
    if ($LASTEXITCODE -ne 0) { throw 'CLM operation failed. Review the list of releases before retrying.' }
} finally {
    Pop-Location
}
