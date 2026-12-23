#Requires -Version 7.2
param(
    [Parameter(Mandatory)][ValidatePattern('^v\d+\.\d+\.\d+$')][string]$Tag,
    [Parameter(Mandatory)][string]$Stage
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUSTBUILD_MANAGED -ne '1') { throw '请从 RustBuild 构建中心发起 Windows 构建' }
function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    $project = (Get-Item -LiteralPath 'target/rustbuild/windows').FullName
    $dist = Join-Path $project 'dist/windows-x64'
    $pending = Get-Item -LiteralPath $Stage
    if ($pending.Parent.FullName -ne $dist -or $pending.Name -notmatch '^\.pending-(\d{8}T\d{9}Z)$') {
        throw '无效的 RustBuild 暂存目录'
    }
    $batch = Join-Path $dist $Matches[1]
    $exe = Get-Item -LiteralPath "$Stage/droidpilot-desktop.exe"
    if ($exe.VersionInfo.ProductVersion -ne $Tag.Substring(1)) { throw 'Wrong Windows executable version' }

    # Reuse the build center's staged sources, pinned toolchain and test cache.
    $compiler = Get-Content -LiteralPath "$Stage/build-info.txt" -First 1
    if ($compiler -notmatch '^rustc (\d+\.\d+\.\d+) ') { throw 'Missing RustBuild compiler version' }
    $env:CARGO_TARGET_DIR = Join-Path $project "target/windows/rust-$($Matches[1])"
    $env:CARGO_BUILD_TARGET = 'x86_64-pc-windows-msvc'
    $env:DROIDPILOT_TEST_PRIVATE_DESKTOP = '1'
    $tests = @('test', '--manifest-path', "$project/Cargo.toml", '--locked')
    foreach ($test in @('embedded_terminal_has_no_visible_console', 'native_pin_and_tray_restore', 'native_terminal_colors', 'native_android_manager')) {
        Invoke-Checked cargo ($tests + @('-p', 'droidpilot-desktop', '--features', 'window-tests', '--bin', 'droidpilot-desktop', $test, '--', '--ignored', '--test-threads=1'))
    }

    # Bundle the native program as droidpilot.exe without a WebView runtime.
    $cache = $env:CARGO_TARGET_DIR
    $env:CARGO_TARGET_DIR = Join-Path $project 'target/nsis'
    $bundleRoot = Join-Path $env:CARGO_TARGET_DIR "$env:CARGO_BUILD_TARGET/release"
    New-Item -ItemType Directory -Force -Path $bundleRoot | Out-Null
    Copy-Item -LiteralPath $exe.FullName -Destination "$bundleRoot/droidpilot.exe"
    Invoke-Checked node @('node_modules/@tauri-apps/cli/tauri.js', 'bundle', '--ci', '--target', $env:CARGO_BUILD_TARGET, '--bundles', 'nsis', '--config', '{"bundle":{"windows":{"webviewInstallMode":{"type":"skip"}}}}')
    $env:CARGO_TARGET_DIR = $cache
    $installer = "DroidPilot_$($Tag.Substring(1))_x64-setup.exe"
    $OutputDirectory = Join-Path $Stage 'installer'
    New-Item -ItemType Directory -Path $OutputDirectory | Out-Null
    & "$PSScriptRoot/build-update-installer.ps1" -NsisDirectory "$bundleRoot/nsis/x64" -Output "$OutputDirectory/$installer"
    & "$PSScriptRoot/check-installer.ps1" -Tag $Tag -AssetDirectory $OutputDirectory -NativeExecutable $exe.FullName
    $env:DROIDPILOT_TEST_INSTALLER = (Resolve-Path -LiteralPath "$OutputDirectory/$installer").Path
    $env:DROIDPILOT_TEST_SHA256 = (Get-FileHash -LiteralPath $env:DROIDPILOT_TEST_INSTALLER -Algorithm SHA256).Hash.ToLowerInvariant()
    Invoke-Checked cargo ($tests + @('-p', 'droidpilot-updater', '--lib', 'tests::prepared_installer_passes_client_verification', '--', '--ignored', '--exact'))

    # Complete the batch atomically. The raw executable stays out of the catalog.
    Copy-Item -LiteralPath "$Stage/build-info.txt" -Destination $OutputDirectory
    "$env:DROIDPILOT_TEST_SHA256  $installer" | Set-Content -LiteralPath "$OutputDirectory/SHA256SUMS"
    [IO.Directory]::Move($OutputDirectory, $batch)
    Remove-Item -LiteralPath $exe.FullName, "$Stage/build-info.txt", "$Stage/SHA256SUMS"
    [IO.Directory]::Delete($Stage)
    Write-Host "SHA-256 $env:DROIDPILOT_TEST_SHA256"
    Write-Output "产物  $batch"
} finally {
    Pop-Location
}
