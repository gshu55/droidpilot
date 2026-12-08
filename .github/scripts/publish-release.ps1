#Requires -Version 7.0
param(
    [Parameter(Mandatory)][ValidatePattern('^v\d+\.\d+\.\d+$')][string]$Tag,
    [string]$AssetDirectory = "target/releases/$Tag"
)
$ErrorActionPreference = 'Stop'
Push-Location (Join-Path $PSScriptRoot '../..')
try {
    & node .github/scripts/release-assets.mjs verify $Tag
    if ($LASTEXITCODE -ne 0) { throw 'Release version validation failed' }
    & node .github/scripts/release-assets.mjs validate $Tag --output $AssetDirectory
    if ($LASTEXITCODE -ne 0) { throw 'Release asset validation failed' }
    $changes = git status --porcelain --untracked-files=normal
    if ($LASTEXITCODE -ne 0 -or $changes) { throw 'Commit all release sources before publishing' }
    $sha = git rev-parse HEAD
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the release commit' }
    $remote = git ls-remote origin refs/heads/main
    if ($LASTEXITCODE -ne 0 -or ($remote -split '\s+')[0] -ne $sha) { throw 'Push this release commit to origin/main before publishing' }
    $remoteTag = git ls-remote origin "refs/tags/$Tag"
    if ($LASTEXITCODE -ne 0) { throw 'Could not check the remote release tag' }
    if ($remoteTag -and ($remoteTag -split '\s+')[0] -ne $sha) { throw 'Release tag points at a different commit' }

    $token = $env:GH_TOKEN
    if (!$token) { $token = $env:GITHUB_TOKEN }
    if (!$token) {
        $credential = "protocol=https`nhost=github.com`n`n" | git -c credential.interactive=never credential fill 2>$null
        if ($LASTEXITCODE -ne 0) { throw 'Sign in to GitHub with Git or set GH_TOKEN' }
        foreach ($line in $credential) { if ($line.StartsWith('password=')) { $token = $line.Substring(9) } }
    }
    if (!$token) { throw 'No GitHub credential available' }
    $headers = @{ Authorization = "Bearer $token"; Accept = 'application/vnd.github+json'; 'User-Agent' = 'DroidPilot-Release' }
    $api = 'https://api.github.com/repos/gshu55/droidpilot'
    function Invoke-GitHub([string]$Method, [string]$Url, $Body) {
        $request = @{ Method = $Method; Uri = $Url; Headers = $headers; TimeoutSec = 120 }
        if ($null -ne $Body) { $request.Body = $Body | ConvertTo-Json -Depth 8; $request.ContentType = 'application/json' }
        Invoke-RestMethod @request
    }
    $releases = Invoke-GitHub GET "$api/releases?per_page=100" $null
    $release = @($releases | Where-Object tag_name -EQ $Tag) | Select-Object -First 1
    if ($release -and !$release.draft) { throw "$Tag is already published" }
    if (!$remoteTag) {
        # The source commit is already on main. Tagging does not trigger another build.
        $null = Invoke-GitHub POST "$api/git/refs" @{ ref = "refs/tags/$Tag"; sha = $sha }
    }
    $notes = Get-Content -LiteralPath "docs/releases/$Tag.md" -Raw -Encoding utf8
    if (!$release) {
        $release = Invoke-GitHub POST "$api/releases" @{ tag_name = $Tag; target_commitish = $sha; name = "DroidPilot $Tag"; body = $notes; draft = $true; prerelease = $false }
    }
    $files = @(Get-ChildItem -LiteralPath $AssetDirectory -File | Sort-Object Name)
    $names = @($files.Name)
    if (@($release.assets | Where-Object name -NotIn $names).Count) { throw 'The existing draft contains unexpected assets' }
    foreach ($file in $files) {
        $hash = 'sha256:' + (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        $existing = @($release.assets | Where-Object name -EQ $file.Name) | Select-Object -First 1
        if ($existing) {
            if ($existing.size -ne $file.Length -or $existing.digest -ne $hash) { throw "Draft asset differs: $($file.Name). Use a new version or remove that draft asset before retrying." }
            continue
        }
        $upload = $release.upload_url -replace '\{.*$', ''
        $null = Invoke-RestMethod -Method POST -Uri "${upload}?name=$([Uri]::EscapeDataString($file.Name))" -Headers $headers -ContentType 'application/octet-stream' -InFile $file.FullName -TimeoutSec 300
        Write-Host "Uploaded $($file.Name)"
    }
    $release = Invoke-GitHub GET "$api/releases/$($release.id)" $null
    if (@($release.assets).Count -ne $files.Count -or @($release.assets | Where-Object name -NotIn $names).Count) { throw 'Uploaded asset list mismatch' }
    foreach ($file in $files) {
        $asset = $release.assets | Where-Object name -EQ $file.Name
        $hash = 'sha256:' + (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($asset.size -ne $file.Length -or $asset.digest -ne $hash) { throw "Uploaded asset verification failed: $($file.Name)" }
    }
    $release = Invoke-GitHub PATCH "$api/releases/$($release.id)" @{ name = "DroidPilot $Tag"; body = $notes; draft = $false; prerelease = $false; make_latest = 'true' }
    Write-Host "Published $($release.html_url)"
} finally {
    Pop-Location
}
