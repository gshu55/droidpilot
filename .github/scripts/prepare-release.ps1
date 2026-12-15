#Requires -Version 7.0
param(
    [Parameter(Mandatory)][ValidatePattern('^v\d+\.\d+\.\d+$')][string]$Tag,
    [string]$OutputDirectory = "target/releases/$Tag"
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Build Windows releases on Windows' }
function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    Invoke-Checked node @('.github/scripts/release-assets.mjs', 'verify', $Tag)
    if (Test-Path -LiteralPath $OutputDirectory) { throw "Use a fresh release output directory: $OutputDirectory" }
    Invoke-Checked node @('--test', '.github/scripts/release-assets.test.mjs')
    Invoke-Checked cargo @('fmt', '--all', '--', '--check')
    Invoke-Checked cargo @('test', '--workspace', '--locked', '--features', 'droidpilot-desktop/window-tests')
    foreach ($test in @('embedded_terminal_has_no_visible_console', 'native_pin_and_tray_restore', 'native_terminal_colors')) {
        Invoke-Checked cargo @('test', '--locked', '-p', 'droidpilot-desktop', '--features', 'window-tests', '--bin', 'droidpilot-desktop', $test, '--', '--ignored', '--test-threads=1')
    }
    Invoke-Checked cargo @('build', '--release', '--locked', '-p', 'droidpilot-desktop', '--target-dir', 'target')
    $exe = Get-Item target/release/droidpilot-desktop.exe
    if ($exe.VersionInfo.ProductVersion -ne $Tag.Substring(1)) { throw 'Wrong Windows executable version' }

    # Bundle the native program as droidpilot.exe without a WebView runtime.
    $bundleRoot = 'src-tauri/target/x86_64-pc-windows-msvc/release'
    New-Item -ItemType Directory -Force -Path $bundleRoot | Out-Null
    Copy-Item -LiteralPath $exe.FullName -Destination "$bundleRoot/droidpilot.exe"
    Invoke-Checked pnpm @('tauri', 'bundle', '--ci', '--target', 'x86_64-pc-windows-msvc', '--bundles', 'nsis', '--config', '{"bundle":{"windows":{"webviewInstallMode":{"type":"skip"}}}}')
    $installer = "DroidPilot_$($Tag.Substring(1))_x64-setup.exe"
    New-Item -ItemType Directory -Path $OutputDirectory | Out-Null
    Copy-Item -LiteralPath "$bundleRoot/bundle/nsis/$installer" -Destination $OutputDirectory
    & "$PSScriptRoot/check-installer.ps1" -Tag $Tag -AssetDirectory $OutputDirectory -NativeExecutable $exe.FullName
    $env:DROIDPILOT_TEST_INSTALLER = (Resolve-Path -LiteralPath "$OutputDirectory/$installer").Path
    $env:DROIDPILOT_TEST_SHA256 = (Get-FileHash -LiteralPath $env:DROIDPILOT_TEST_INSTALLER -Algorithm SHA256).Hash.ToLowerInvariant()
    Invoke-Checked cargo @('test', '--locked', '-p', 'droidpilot-updater', '--lib', 'tests::prepared_installer_passes_client_verification', '--', '--ignored', '--exact')
    Write-Host "Verified $env:DROIDPILOT_TEST_INSTALLER"
    Write-Host "SHA-256 $env:DROIDPILOT_TEST_SHA256"
} finally {
    Pop-Location
}
