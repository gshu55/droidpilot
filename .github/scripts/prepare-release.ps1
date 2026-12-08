#Requires -Version 7.0
param(
    [Parameter(Mandatory)][ValidatePattern('^v\d+\.\d+\.\d+$')][string]$Tag,
    [string]$SigningKey = '.release-signing/droidpilot.key',
    [string]$OutputDirectory = "target/releases/$Tag"
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Build Windows releases on Windows' }
function Invoke-Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}
Push-Location (Join-Path $PSScriptRoot '../..')
$originalKey = $env:TAURI_SIGNING_PRIVATE_KEY
$originalPassword = $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD
try {
    Invoke-Checked node @('.github/scripts/release-assets.mjs', 'verify', $Tag)
    if (Test-Path -LiteralPath $OutputDirectory) { throw "Use a fresh release output directory: $OutputDirectory" }
    if (!$env:TAURI_SIGNING_PRIVATE_KEY) {
        $env:TAURI_SIGNING_PRIVATE_KEY = (Get-Content -LiteralPath $SigningKey -Raw).Trim()
    }
    if ($null -eq $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD) { $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = '' }

    Invoke-Checked node @('--test', '.github/scripts/release-assets.test.mjs')
    Invoke-Checked cargo @('fmt', '--all', '--', '--check')
    Invoke-Checked cargo @('test', '--workspace', '--locked', '--features', 'droidpilot-desktop/window-tests')
    foreach ($test in @('embedded_terminal_has_no_visible_console', 'native_pin_and_tray_restore', 'native_terminal_colors', 'updater::install::tests::install_packaged_update')) {
        Invoke-Checked cargo @('test', '--locked', '-p', 'droidpilot-desktop', '--features', 'window-tests', '--bin', 'droidpilot-desktop', $test, '--', '--ignored', '--test-threads=1')
    }
    Invoke-Checked cargo @('build', '--release', '--locked', '-p', 'droidpilot-desktop', '--target-dir', 'target')
    $exe = Get-Item target/release/droidpilot-desktop.exe
    if ($exe.VersionInfo.ProductVersion -ne $Tag.Substring(1)) { throw 'Wrong Windows executable version' }

    # Preserve the executable name used by existing Windows installations.
    $bundleRoot = 'src-tauri/target/x86_64-pc-windows-msvc/release'
    New-Item -ItemType Directory -Force -Path $bundleRoot | Out-Null
    Copy-Item -LiteralPath $exe.FullName -Destination "$bundleRoot/droidpilot.exe"
    Invoke-Checked pnpm @('tauri', 'bundle', '--ci', '--target', 'x86_64-pc-windows-msvc', '--bundles', 'nsis', '--config', '{"bundle":{"windows":{"webviewInstallMode":{"type":"skip"}}}}')
    Invoke-Checked node @('.github/scripts/release-assets.mjs', 'stage', $Tag, 'windows-x86_64', $bundleRoot, '--output', $OutputDirectory)
    Invoke-Checked node @('.github/scripts/release-assets.mjs', 'merge', $Tag, '--output', $OutputDirectory)
    Invoke-Checked pnpm @('tauri', 'signer', 'sign', "$OutputDirectory/latest.json")
    Invoke-Checked node @('.github/scripts/release-assets.mjs', 'checksums', $Tag, '--output', $OutputDirectory)
    Invoke-Checked node @('.github/scripts/release-assets.mjs', 'validate', $Tag, '--output', $OutputDirectory)
    Write-Host "Verified Windows release: $((Resolve-Path -LiteralPath $OutputDirectory).Path)"
} finally {
    $env:TAURI_SIGNING_PRIVATE_KEY = $originalKey
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = $originalPassword
    Pop-Location
}
