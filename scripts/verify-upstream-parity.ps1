<#
.SYNOPSIS
  Verifies 1:1 upstream Tequila engine parity for DukkanGames Port.
.DESCRIPTION
  Diffs TargetRef (default HEAD) against BaseRef (default tequila-upstream) and FAILS if:
    1. Any upstream file has EOL-only diff noise (CRLF vs LF).
    2. Any modified or deleted upstream file is outside scripts/upstream-allowlist.txt.
    3. Any core performance/rendering module diverges from upstream
       (cardmem*, shader_cache.rs, pipeline/*, dlss*, fsr*, xess*, rr*, rt*, reflex*,
        framewarp*, hdr*, reno4*).
.EXAMPLE
  powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-upstream-parity.ps1
#>
[CmdletBinding()]
param(
    [string]$BaseRef = 'tequila-upstream',
    [string]$TargetRef = 'HEAD',
    [string]$AllowlistPath = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ([string]::IsNullOrWhiteSpace($AllowlistPath)) {
    $AllowlistPath = Join-Path $PSScriptRoot 'upstream-allowlist.txt'
}

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).ProviderPath

function Invoke-GitLines([string[]]$GitArgs) {
    $out = & git -C $repo @GitArgs 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "git $($GitArgs -join ' ') failed (exit $LASTEXITCODE): $($out -join "`n")"
    }
    @($out | ForEach-Object { [string]$_ } | Where-Object { $_ -ne '' })
}

$baseSha = (@(Invoke-GitLines @('rev-parse', '--verify', "$BaseRef^{commit}"))[0]).Trim()
$targetSha = (@(Invoke-GitLines @('rev-parse', '--verify', "$TargetRef^{commit}"))[0]).Trim()

if (-not (Test-Path -LiteralPath $AllowlistPath -PathType Leaf)) {
    throw "Missing allowlist file: $AllowlistPath"
}

$allowPatterns = New-Object 'System.Collections.Generic.List[string]'
foreach ($rawLine in Get-Content -LiteralPath $AllowlistPath -Encoding UTF8) {
    $line = $rawLine.Trim()
    if (-not $line -or $line.StartsWith('#')) { continue }
    $allowPatterns.Add($line.Replace('\', '/'))
}

function Test-Allowlisted([string]$Path) {
    $p = $Path.Replace('\', '/')
    foreach ($pat in $allowPatterns) {
        if ($pat.EndsWith('/**')) {
            $prefix = $pat.Substring(0, $pat.Length - 2)
            if ($p.StartsWith($prefix, [StringComparison]::Ordinal)) { return $true }
        } elseif ($pat.Contains('*')) {
            $escaped = [regex]::Escape($pat).Replace('\*', '[^/]*')
            if ($p -cmatch "^$escaped$") { return $true }
        } else {
            if ($p -ceq $pat) { return $true }
        }
    }
    return $false
}

# Core performance & rendering modules that MUST stay 1:1 with upstream Tequila.
$perfDenylist = @(
    '(^|/)cardmem[^/]*$'
    '(^|/)shader_cache\.rs$'
    '(^|/)pipeline(/|$)'
    '(^|/)dlss[^/]*$'
    '(^|/)fsr[^/]*$'
    '(^|/)xess[^/]*$'
    '(^|/)rr[^/]*\.rs$'
    '(^|/)rt[^/]*\.rs$'
    '(^|/)reflex[^/]*$'
    '(^|/)framewarp[^/]*$'
    '(^|/)hdr[^/]*$'
    '(^|/)reno4[^/]*$'
)

function Test-CorePerfModule([string]$Path) {
    $p = $Path.Replace('\', '/')
    if ($p -notmatch '^(crates|native/crates|apps/larp)/') { return $false }
    foreach ($rx in $perfDenylist) {
        if ($p -imatch $rx) { return $true }
    }
    return $false
}

$rawLines = @(Invoke-GitLines @('diff', '--name-status', '--no-renames', "$baseSha..$targetSha"))
$normLines = @(Invoke-GitLines @('diff', '--name-status', '--no-renames', '--ignore-cr-at-eol', "$baseSha..$targetSha"))

$rawMap = @{}
foreach ($line in $rawLines) {
    $parts = $line -split "`t", 2
    if ($parts.Count -eq 2) { $rawMap[$parts[1]] = $parts[0] }
}

$normMap = @{}
foreach ($line in $normLines) {
    $parts = $line -split "`t", 2
    if ($parts.Count -eq 2) { $normMap[$parts[1]] = $parts[0] }
}

$eolNoise = New-Object 'System.Collections.Generic.List[string]'
foreach ($k in $rawMap.Keys) {
    if ($rawMap[$k] -eq 'M' -and -not $normMap.ContainsKey($k)) {
        $eolNoise.Add($k)
    }
}

$modifiedUpstream = New-Object 'System.Collections.Generic.List[string]'
$deletedUpstream = New-Object 'System.Collections.Generic.List[string]'
$addedDukkan = New-Object 'System.Collections.Generic.List[string]'
$disallowed = New-Object 'System.Collections.Generic.List[string]'
$perfDiverged = New-Object 'System.Collections.Generic.List[string]'

foreach ($k in ($normMap.Keys | Sort-Object)) {
    $status = $normMap[$k]
    if ($status -eq 'A') {
        $addedDukkan.Add($k)
        continue
    }
    if ($status -eq 'M') {
        $modifiedUpstream.Add($k)
    } elseif ($status -eq 'D') {
        $deletedUpstream.Add($k)
    }
    if (-not (Test-Allowlisted $k)) {
        $disallowed.Add("$status`t$k")
    }
    if (Test-CorePerfModule $k) {
        $perfDiverged.Add("$status`t$k")
    }
}

$failed = $false
if ($eolNoise.Count -gt 0) {
    $failed = $true
    Write-Error "EOL-ONLY DIFF NOISE ($($eolNoise.Count) file(s)) vs $BaseRef`:`n  $($eolNoise -join "`n  ")"
}
if ($disallowed.Count -gt 0) {
    $failed = $true
    Write-Error "NON-ALLOWLISTED UPSTREAM CHANGES ($($disallowed.Count) file(s)) vs $BaseRef`:`n  $($disallowed -join "`n  ")"
}
if ($perfDiverged.Count -gt 0) {
    $failed = $true
    Write-Error "CORE PERF MODULE DIVERGENCE ($($perfDiverged.Count) file(s)) vs $BaseRef`:`n  $($perfDiverged -join "`n  ")"
}

if ($failed) {
    exit 1
}

Write-Output "UPSTREAM PARITY PASS ($BaseRef=$($baseSha.Substring(0,8)) -> $TargetRef=$($targetSha.Substring(0,8)))"
Write-Output "  Modified upstream (allowlisted) : $($modifiedUpstream.Count)"
Write-Output "  Deleted upstream  (allowlisted) : $($deletedUpstream.Count)"
Write-Output "  Dukkan-only added               : $($addedDukkan.Count)"
Write-Output "  EOL-only noise                  : 0"
Write-Output "  Core perf module divergences    : 0"
exit 0
