#Requires -Version 7.0
param(
    [Parameter(Mandatory)][ValidatePattern('^v\d+\.\d+\.\d+$')][string]$Tag,
    [string]$AssetDirectory = "target/releases/$Tag",
    [switch]$Publish,
    [switch]$DryRun
)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    & "$PSScriptRoot/check-installer.ps1" -Tag $Tag -AssetDirectory $AssetDirectory
    $mode = if ($DryRun) { 'preflight' } elseif ($Publish) { 'publish' } else { 'upload' }
    & node "$PSScriptRoot/release-assets.mjs" $mode $Tag $AssetDirectory
    if ($LASTEXITCODE -ne 0) { throw 'CLM operation failed. Review the list of releases before retrying.' }
} finally {
    Pop-Location
}
