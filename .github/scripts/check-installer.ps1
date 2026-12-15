#Requires -Version 7.0
param(
    [Parameter(Mandatory)][string]$Tag,
    [Parameter(Mandatory)][string]$AssetDirectory,
    [string]$NativeExecutable
)
$ErrorActionPreference = 'Stop'
$report = & node "$PSScriptRoot/release-assets.mjs" validate $Tag $AssetDirectory
if ($LASTEXITCODE -ne 0) { throw 'Invalid installer or version' }
$asset = $report | ConvertFrom-Json
$sevenZip = Join-Path $env:ProgramFiles '7-Zip/7z.exe'
if (!(Test-Path -LiteralPath $sevenZip)) { $sevenZip = (Get-Command 7z.exe -CommandType Application).Source }
# Check the program inside NSIS without running it or changing the user's installation.
$work = [System.IO.Directory]::CreateTempSubdirectory('droidpilot-check-').FullName
$program = Join-Path $work 'droidpilot.exe'
try {
    & $sevenZip e $asset.file "-o$work" 'droidpilot.exe' -y | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read the NSIS package' }
    $info = (Get-Item -LiteralPath $program).VersionInfo
    if ($info.ProductName -ne 'DroidPilot' -or $info.ProductVersion -ne $asset.version -or $info.FilePrivatePart -ne $asset.build) {
        throw "Wrong application, version or build inside the installer. Expected DroidPilot $($asset.version) #$($asset.build)"
    }
    if ($NativeExecutable -and (Get-FileHash -LiteralPath $program -Algorithm SHA256).Hash -ne
        (Get-FileHash -LiteralPath $NativeExecutable -Algorithm SHA256).Hash) {
        throw 'Packaged application differs from the local release build'
    }
} finally {
    if (Test-Path -LiteralPath $program -PathType Leaf) { Remove-Item -LiteralPath $program }
    [System.IO.Directory]::Delete($work)
}
