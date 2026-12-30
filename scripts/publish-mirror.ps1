<#
.SYNOPSIS
Copies a GitHub release of DukkanGames Port to an optional Forgejo mirror.

.DESCRIPTION
Pushes main and all tags to <MirrorBase>/<Owner>/<Repo>, creates the release for -Tag with the
GitHub release's title and notes (unless it exists), and uploads dukkangames-port-win64.zip and
SHA256SUMS.txt from -Dist. The SHA-256 of the zip is checked against SHA256SUMS.txt before upload.

Configure -MirrorBase (or DUKKAN_PORT_MIRROR_URL) when using a mirror; no third-party mirror URL
is configured by default. The token is read from -TokenFile or $env:MIRROR_TOKEN (sent as an HTTP
header and never stored in the git remote).

.EXAMPLE
pwsh scripts\publish-mirror.ps1 -Tag v1.0.0-dukkangames.1 -Dist dist -MirrorBase https://mirror.example.com -TokenFile C:\secrets\mirror.txt
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Tag,
    [string]$Dist = (Join-Path (Split-Path -Parent $PSScriptRoot) 'dist'),
    [string]$TokenFile = '',
    [string]$MirrorBase = $env:DUKKAN_PORT_MIRROR_URL,
    [string]$Owner = 'Lhbsh12',
    [string]$Repo = 'dukkangames-port',
    [string]$GitHubRepo = 'Lhbsh12/dukkangames-port'
)
$ErrorActionPreference = 'Stop'
if (-not $MirrorBase) { throw 'No mirror URL configured: pass -MirrorBase or set DUKKAN_PORT_MIRROR_URL.' }
$MirrorBase = $MirrorBase.TrimEnd('/')
$token = if ($TokenFile) { (Get-Content -LiteralPath $TokenFile -Raw).Trim() } else { $env:MIRROR_TOKEN }
if (-not $token) { throw 'No token: pass -TokenFile or set MIRROR_TOKEN.' }
$headers = @{ Authorization = "token $token" }
$api = "$MirrorBase/api/v1/repos/$Owner/$Repo"
$root = Split-Path -Parent $PSScriptRoot

$zip = Join-Path $Dist 'dukkangames-port-win64.zip'
$sums = Join-Path $Dist 'SHA256SUMS.txt'
foreach ($f in $zip, $sums) { if (-not (Test-Path -LiteralPath $f)) { throw "Missing $f" } }
$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLower()
if ((Get-Content -LiteralPath $sums -Raw) -notmatch [regex]::Escape($hash)) { throw "SHA256SUMS.txt does not list $hash" }

# Code and tags. The token goes in a header for this one command only.
# git reports progress on stderr, which Windows PowerShell 5.1 would turn into an error.
$ErrorActionPreference = 'Continue'
& git -C $root -c "http.extraHeader=Authorization: token $token" push "$MirrorBase/$Owner/$Repo.git" 'HEAD:refs/heads/main' --tags 2>&1 | ForEach-Object { "$_" }
$pushed = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
if ($pushed -ne 0) { throw "git push failed ($pushed)" }

# Title and notes from the GitHub release.
$gh = gh release view $Tag -R $GitHubRepo --json name,body | ConvertFrom-Json

$release = $null
try { $release = Invoke-RestMethod -Headers $headers "$api/releases/tags/$Tag" } catch { }
if (-not $release) {
    $payload = @{ tag_name = $Tag; name = $gh.name; body = $gh.body; draft = $false; prerelease = $false } | ConvertTo-Json
    $release = Invoke-RestMethod -Method Post -Headers $headers -ContentType 'application/json; charset=utf-8' `
        -Body ([Text.Encoding]::UTF8.GetBytes($payload)) "$api/releases"
}
foreach ($f in $zip, $sums) {
    $name = Split-Path -Leaf $f
    $old = $release.assets | Where-Object name -EQ $name
    if ($old) { Invoke-RestMethod -Method Delete -Headers $headers "$api/releases/$($release.id)/assets/$($old.id)" | Out-Null }
    & curl.exe -sS -f -X POST -H "Authorization: token $token" -F "attachment=@$f" "$api/releases/$($release.id)/assets?name=$name" | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "Uploading $name failed" }
}
$latest = Invoke-RestMethod "$api/releases/latest"
"mirror: $($latest.tag_name) assets: $(($latest.assets | ForEach-Object name) -join ', ')"
