param([string]$AssetDirectory = 'release-assets')
$ErrorActionPreference = 'Stop'
$previous = gh api "repos/$env:GITHUB_REPOSITORY/releases/latest" | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'Could not read the previous release' }
$asset = @($previous.assets | Where-Object { $_.name -like '*_x64-setup.exe' })
if ($asset.Count -ne 1 -or $asset[0].digest -notmatch '^sha256:[a-f0-9]{64}$') { throw 'Missing previous installer or digest' }
$work = Join-Path $env:RUNNER_TEMP 'DroidPilot-update-test'
$install = Join-Path $work 'installed'
New-Item -ItemType Directory -Path $work | Out-Null
gh release download $previous.tag_name --repo $env:GITHUB_REPOSITORY --pattern $asset[0].name --dir $work
if ($LASTEXITCODE -ne 0) { throw 'Could not download previous release' }
$old = Join-Path $work $asset[0].name
if ('sha256:' + (Get-FileHash -LiteralPath $old).Hash.ToLowerInvariant() -ne $asset[0].digest) { throw 'Previous installer hash mismatch' }
$first = Start-Process -FilePath $old -ArgumentList "/S /D=$install" -PassThru -WindowStyle Hidden
if (!$first.WaitForExit(90000) -or $first.ExitCode -ne 0) { throw 'Previous installation failed' }
$exe = Join-Path $install 'droidpilot.exe'
if (!(Test-Path -LiteralPath (Join-Path $install 'uninstall.exe')) -or (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion -ne $previous.tag_name.Substring(1)) {
    throw 'Previous installation was not detected at its original path'
}
$setup = @(Get-ChildItem -Path "$AssetDirectory/*_x64-setup.exe" -File)
if ($setup.Count -ne 1) { throw 'Expected a single new installer' }
$update = Start-Process -FilePath $setup[0].FullName -ArgumentList '/P /UPDATE /R /ARGS --droidpilot-updated' -PassThru -WindowStyle Hidden
if (!$update.WaitForExit(90000) -or $update.ExitCode -ne 0) { throw 'Automatic installation failed' }
$deadline = [DateTime]::UtcNow.AddSeconds(45)
do {
    $app = Get-CimInstance Win32_Process -Filter "Name='droidpilot.exe'" |
        Where-Object { $_.ExecutablePath -eq $exe -and $_.CommandLine -like '*--droidpilot-updated*' } | Select-Object -First 1
    if (!$app) { Start-Sleep -Milliseconds 500 }
} until ($app -or [DateTime]::UtcNow -gt $deadline)
if (!$app) { throw 'Updated application did not restart at its installed path' }
try {
    $expected = (Get-Content package.json -Raw | ConvertFrom-Json).version
    if ((Get-Item -LiteralPath $exe).VersionInfo.ProductVersion -ne $expected) { throw 'Restarted the wrong version' }
    "Verified automatic Windows installation from $($previous.tag_name) to $expected"
} finally {
    Stop-Process -Id $app.ProcessId -ErrorAction SilentlyContinue
}
