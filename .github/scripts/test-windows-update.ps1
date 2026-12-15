#Requires -Version 7.0
param([Parameter(Mandatory)][string]$AssetDirectory)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Run this installation check on a disposable GitHub-hosted Windows runner'
}
$setup = @(Get-ChildItem -LiteralPath $AssetDirectory -Filter '*_x64-setup.exe' -File)
if ($setup.Count -ne 1) { throw 'Expected a single installer' }
$install = Join-Path $env:RUNNER_TEMP 'DroidPilot-install-check'
if (Test-Path -LiteralPath $install) { throw 'Expected a clean installation directory' }
$process = Start-Process -FilePath $setup[0].FullName -ArgumentList "/S /D=$install" -PassThru -WindowStyle Hidden
if (!$process.WaitForExit(90000) -or $process.ExitCode -ne 0) { throw 'Installation failed' }
$exe = Join-Path $install 'droidpilot.exe'
if (!(Test-Path -LiteralPath (Join-Path $install 'uninstall.exe')) -or
    (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne
    (Get-FileHash -LiteralPath 'target/release/droidpilot-desktop.exe' -Algorithm SHA256).Hash) {
    throw 'Installed application differs from the verified release build'
}
Write-Host 'Verified Windows installation'
