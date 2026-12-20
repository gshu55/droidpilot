#requires -Version 7.2
[CmdletBinding()]
param(
    [ValidateSet('Windows', 'Linux')]
    [string]$Target = 'Windows',
    [ValidateSet('check', 'test', 'release')]
    [string]$Action = 'check',
    [ValidatePattern('^v\d+\.\d+\.\d+$')]
    [string]$Tag
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$windowsRelease = $Target -eq 'Windows' -and $Action -eq 'release'
if ($Tag -and !$windowsRelease) { throw '-Tag 仅适用于 Windows 安装包' }
if ($windowsRelease) {
    $version = (Get-Content -Raw -LiteralPath "$root/package.json" | ConvertFrom-Json).version
    if ($Tag -and $Tag -cne "v$version") { throw "当前项目版本为 v$version" }
    $Tag = "v$version"
}

# A CLI invocation submits the same task as the RustBuild UI. Only its worker
# receives RUSTBUILD_MANAGED and runs the staged adapter below.
if ($env:RUSTBUILD_MANAGED -ne '1') {
    $center = 'http://127.0.0.1:18773'
    $sources = Invoke-RestMethod "$center/api/sources?paths_only=true" -NoProxy
    $source = $sources | Where-Object id -eq 'droidpilot'
    if ($source.directory -ne $root) { throw "请在 RustBuild 将 droidpilot 登记到 $root，使用 staged 驱动" }
    $task = @{ project = 'droidpilot'; target = $Target; action = $Action.ToLowerInvariant() }
    $id = Invoke-RestMethod "$center/api/jobs" -Method Post -NoProxy -Headers @{ Origin = $center } `
        -ContentType 'application/json' -Body ($task | ConvertTo-Json)
    Write-Host "RustBuild 任务 $id  $center/api/jobs/$id"
    do {
        Start-Sleep -Seconds 2
        $job = (Invoke-RestMethod "$center/api/state" -NoProxy).jobs | Where-Object id -eq $id
        if (!$job) { throw "找不到 RustBuild 任务 $id" }
    } while ($job.phase -in 'queued', 'running')
    Invoke-RestMethod "$center/api/jobs/$id" -NoProxy
    if ($job.phase -ne 'success') { throw "RustBuild 任务 $id 失败" }
    return
}

$builder = Join-Path $env:RUSTBUILD_ROOT 'scripts/build.ps1'
if (!(Test-Path -LiteralPath $builder -PathType Leaf)) {
    throw "找不到 $builder"
}

# The generic builder writes dist/ and mirrors its project into WSL. Keep both
# separate from the Vite output, local signing files and frontend caches.
$platform = $Target.ToLowerInvariant()
$work = Join-Path $root 'target/rustbuild'
$project = Join-Path $work $platform
[void][IO.Directory]::CreateDirectory($project)
$lock = [IO.File]::Open("$work/$platform.lock", 'OpenOrCreate', 'ReadWrite', 'None')
try {
    $inputs = @(
        'Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', 'updates.json'
        'crates/device/Cargo.toml', 'crates/device/build.rs', 'crates/updater/Cargo.toml'
        'desktop/Cargo.toml', 'desktop/build.rs', 'src/assets/action-icons.json'
        'src-tauri/icons/32x32.png', 'src-tauri/icons/128x128.png'
        'src-tauri/binaries/scrcpy/scrcpy-server-v4.1'
        if ($Target -eq 'Windows') {
            'desktop/windows.rc', 'src-tauri/icons/icon.ico'
            'src-tauri/binaries/windows/adb.exe', 'src-tauri/binaries/windows/AdbWinApi.dll'
            'src-tauri/binaries/windows/AdbWinUsbApi.dll'
        } else {
            'src-tauri/binaries/linux/adb'
        }
        foreach ($dir in 'crates/device/src', 'crates/updater/src', 'desktop/src', 'desktop/tests', 'desktop/assets') {
            Get-ChildItem -LiteralPath (Join-Path $root $dir) -Recurse -File -Include '*.rs', '*.svg' |
                ForEach-Object { [IO.Path]::GetRelativePath($root, $_.FullName) }
        }
    )

    # Reuse Cargo's cache and prior batches, but never build deleted sources.
    $files = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($path in $inputs) {
        $source = Join-Path $root $path
        $dest = Join-Path $project $path
        [void]$files.Add($dest)
        [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($dest))
        [IO.File]::Copy($source, $dest, $true)
    }
    foreach ($dir in 'crates', 'desktop', 'src', 'src-tauri') {
        Get-ChildItem -LiteralPath (Join-Path $project $dir) -Recurse -File |
            Where-Object { !$files.Contains($_.FullName) } |
            Remove-Item
    }

    if (!$windowsRelease) {
        & $builder -Project $project -Target $Target -Action $Action
        return
    }

    # Only the checked NSIS package becomes a finished Windows batch.
    & "$PSScriptRoot/release/use-node.ps1"
    & node "$PSScriptRoot/release/release-assets.mjs" verify $Tag
    if ($LASTEXITCODE) { throw '发布版本校验失败' }
    & node --test "$PSScriptRoot/release/release-assets.test.mjs"
    if ($LASTEXITCODE) { throw '安装包与发布流程测试失败' }
    $env:RUSTBUILD_STAGE = '1'
    $stage = $null
    & $builder -Project $project -Target Windows -Action release | ForEach-Object {
        if ($_ -match '^暂存  (.+)$') { $stage = $Matches[1] }
        $_
    }
    if (!$stage) { throw 'RustBuild 未返回本次暂存目录' }
    & "$PSScriptRoot/release/package-windows.ps1" -Tag $Tag -Stage $stage
} finally {
    $lock.Dispose()
}
