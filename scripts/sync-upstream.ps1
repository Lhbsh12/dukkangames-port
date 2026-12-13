<#
.SYNOPSIS
Synchronizes a verified upstream nerofrizzy/Whiskey release drop into the Dukkan fork.
.DESCRIPTION
Implements Section B2 of the master plan:
1. Verifies whiskey-source.zip against upstream SHA256SUMS.txt.
2. Replaces contents on the `upstream` branch and commits + tags `upstream/vX.Y.Z`.
3. Merges `upstream/vX.Y.Z` into `main` so i18n/branding/updater layers stay clean.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$SourceZip,
    [Parameter(Mandatory)][string]$ChecksumsFile
)

$ErrorActionPreference = 'Stop'
$repo = (Get-Item (Join-Path $PSScriptRoot '..')).FullName
$cleanVersion = $Version.TrimStart('v', 'V')
$tag = "upstream/v$cleanVersion"

if (-not (Test-Path -LiteralPath $SourceZip -PathType Leaf)) { throw "Source ZIP not found: $SourceZip" }
if (-not (Test-Path -LiteralPath $ChecksumsFile -PathType Leaf)) { throw "SHA256SUMS.txt not found: $ChecksumsFile" }

$actualHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $SourceZip).Hash.ToLowerInvariant()
$sumsText = Get-Content -Raw -LiteralPath $ChecksumsFile
$expectedLine = ($sumsText -split "`r?`n") | Where-Object { $_ -match 'whiskey-source\.zip' } | Select-Object -First 1
if (-not $expectedLine -or $expectedLine -notmatch '([a-fA-F0-9]{64})') {
    throw "Could not find whiskey-source.zip SHA-256 in $ChecksumsFile"
}
$expectedHash = $Matches[1].ToLowerInvariant()
if ($actualHash -ne $expectedHash) {
    throw "Upstream checksum mismatch: expected $expectedHash, got $actualHash"
}

$stage = Join-Path $env:TEMP ("whiskey-sync-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $stage | Out-Null
try {
    Expand-Archive -Path $SourceZip -DestinationPath $stage
    $top = @(Get-ChildItem -LiteralPath $stage)
    $srcRoot = if ($top.Count -eq 1 -and $top[0].PSIsContainer) { $top[0].FullName } else { $stage }

    Push-Location $repo
    try {
        $dirty = & git status --porcelain
        if ($dirty) { throw "Working tree is dirty. Commit or stash changes first." }

        & git checkout upstream
        if ($LASTEXITCODE -ne 0) { throw "Could not checkout upstream branch." }

        Get-ChildItem -LiteralPath $repo -Force | Where-Object { $_.Name -ne '.git' } | Remove-Item -Recurse -Force
        Copy-Item -Path (Join-Path $srcRoot '*') -Destination $repo -Recurse -Force

        & git add -A
        & git commit -m "chore(upstream): import nerofrizzy/Whiskey v$cleanVersion verified source"
        & git tag -f -a $tag -m "Upstream Whiskey v$cleanVersion (SHA256 verified)"

        & git checkout main
        & git merge $tag --no-ff -m "chore(sync): merge $tag into main"
        Write-Host "Merged $tag into main. Resolve any i18n conflicts, run tests, then tag v$cleanVersion-dukkan.1"
    } finally {
        Pop-Location
    }
} finally {
    if (Test-Path -LiteralPath $stage) { Remove-Item -Recurse -Force $stage }
}
