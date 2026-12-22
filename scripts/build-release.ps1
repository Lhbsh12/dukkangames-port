<#
.SYNOPSIS
Builds and packages the portable Windows x64 release (DukkanGamesEngine.exe and DukkanGamesPort.exe).
.DESCRIPTION
Both programs are built from the current checkout with a fresh build ID (commit + time) that is
compiled into them (apps/larp/build.rs, launcher/src-tauri/build.rs). Before and after zipping,
the script checks that all packaged executables carry that ID, so an executable left over from an
earlier build or another target folder can never be packaged.
It also refuses a checkout with uncommitted changes and versions that
disagree between the launcher manifests and CHANGELOG.md.
.PARAMETER TargetDir
Cargo output directory. Defaults to CARGO_TARGET_DIR, then the checkout's target directory.
The launcher is built into <TargetDir>\launcher.
.PARAMETER PackageName
Output folder and zip base name under dist/. Defaults to dukkangames-port-win64.
.PARAMETER SkipBuild
Packages existing builds. Executables must carry a build ID of the current commit.
.PARAMETER AllowDirty
Packages a checkout with uncommitted changes to tracked files (local test builds only).
.PARAMETER NativeShadersOnly
Skips DXC lookup and external shader-replace packaging (pure native LMB v0.6.3 build; default).
.PARAMETER IncludeSourceShaders
Opt-in switch to compile and package legacy shaders/replace/*.hlsl overrides with DXC.
.PARAMETER ShaderPackDir
Packages verified precompiled .dxil replacement shaders from an external directory.
Requires -CorrespondingSourceArchive (or -AllowDirty for local smoke tests) to satisfy GPL-3.0.
.PARAMETER CorrespondingSourceArchive
Path to the corresponding .hlsl shader source archive when distributing -ShaderPackDir builds.
.PARAMETER IncludeZnver5
Also builds and packages DukkanGamesEngine-znver5.exe (-C target-cpu=znver5).
.PARAMETER EngineOnly
Builds and packages only DukkanGamesEngine.exe (skips pnpm/launcher checks and DukkanGamesPort.exe),
and emits engine-meta.json, shader-manifest.json, and dukkangames-engine-v<EngineVersion>-source.zip.
.PARAMETER EngineVersion
Required semver version (e.g. 1.0.0) when -EngineOnly is set.
.EXAMPLE
.\scripts\build-release.ps1 -TargetDir F:\DevCaches\dukkan-port-fat -NativeShadersOnly
#>
[CmdletBinding()]
param(
    [string]$TargetDir = $env:CARGO_TARGET_DIR,
    [string]$PackageName = 'dukkangames-port-win64',
    [string]$PrebuiltEngineExe = '',
    [switch]$EngineOnly,
    [string]$EngineVersion = '',
    [switch]$SkipBuild,
    [switch]$AllowDirty,
    [switch]$NativeShadersOnly,
    [switch]$IncludeSourceShaders,
    [string]$ShaderPackDir = '',
    [string]$CorrespondingSourceArchive = '',
    [switch]$IncludeZnver5,
    [switch]$Help
)

$ErrorActionPreference = 'Stop'
if ($Help) {
    Get-Help $PSCommandPath -Detailed
    return
}

function Find-Dxc {
    if ($env:DXC) {
        $command = Get-Command -Name $env:DXC -CommandType Application -ErrorAction SilentlyContinue |
            Select-Object -First 1
        if (-not $command) { throw "DXC points to '$env:DXC', which could not be found." }
        return $command.Source
    }

    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    foreach ($root in @($kits, 'C:\VulkanSDK')) {
        $relativeDxc = if ($root -eq $kits) { 'x64\dxc.exe' } else { 'Bin\dxc.exe' }
        $versions = Get-ChildItem -LiteralPath $root -Directory -ErrorAction SilentlyContinue |
            Where-Object Name -Match '^\d+\.\d+(\.\d+){0,2}$' |
            Sort-Object { [version]$_.Name } -Descending
        foreach ($version in $versions) {
            $candidate = Join-Path $version.FullName $relativeDxc
            if (Test-Path -LiteralPath $candidate -PathType Leaf) { return $candidate }
        }
    }

    $command = Get-Command -Name dxc.exe -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($command) { return $command.Source }
    throw 'DXC could not be found. Install the Windows or Vulkan SDK, or set DXC to dxc.exe.'
}

# The build IDs (`DUKKAN-PORT-BUILD-ID:<commit12>-<yyyyMMddHHmmss>;`) found in an executable's bytes.
function Get-BuildIds([byte[]]$Bytes) {
    $text = [Text.Encoding]::GetEncoding(28591).GetString($Bytes)
    @([regex]::Matches($text, 'DUKKAN-PORT-BUILD-ID:([0-9a-f]{12}-\d{14});') | ForEach-Object { $_.Groups[1].Value } |
        Select-Object -Unique)
}

# The shader ABI stamps (`DUKKAN-SHADER-ABI:<sha256>;`) found in an executable's bytes.
function Get-ShaderAbis([byte[]]$Bytes) {
    $text = [Text.Encoding]::GetEncoding(28591).GetString($Bytes)
    @([regex]::Matches($text, 'DUKKAN-SHADER-ABI:([0-9a-f]{64});') | ForEach-Object { $_.Groups[1].Value } |
        Select-Object -Unique)
}

# Throws unless the executable carries exactly the expected build ID.
function Assert-BuildId([string]$Name, [byte[]]$Bytes, [string]$Expected) {
    $ids = @(Get-BuildIds $Bytes)
    if ($ids.Count -ne 1 -or $ids[0] -ne $Expected) {
        $found = if ($ids.Count) { $ids -join ', ' } else { 'none (a build made outside this script)' }
        throw "$Name has build ID $found, expected $Expected. Refusing to package a stale or foreign build."
    }
}

# Throws unless the executable carries a single valid DUKKAN-SHADER-ABI stamp (matching $Expected if provided).
function Assert-ShaderAbi([string]$Name, [byte[]]$Bytes, [string]$Expected = '') {
    $abis = @(Get-ShaderAbis $Bytes)
    if ($abis.Count -ne 1 -or ($Expected -and $abis[0] -ne $Expected)) {
        $found = if ($abis.Count) { $abis -join ', ' } else { 'none' }
        $detail = if ($Expected) { "expected $Expected" } else { 'expected exactly one 64-hex SHA-256 stamp' }
        throw "$Name has shader ABI $found, $detail. Refusing to package a stale or unstamped engine build."
    }
    return $abis[0]
}

# Maps a PE RVA to a raw file offset via the section table (or header table before the first section).
function Resolve-PeRva([int64]$Rva, [int64]$SizeOfHeaders, [object[]]$Sections, [int]$BytesLength) {
    if ($Rva -lt 0) { return $null }
    foreach ($sec in $Sections) {
        $span = if ($sec.VirtualSize -gt 0) { $sec.VirtualSize } else { $sec.SizeOfRawData }
        if ($Rva -ge $sec.VirtualAddress -and $Rva -lt ($sec.VirtualAddress + $span)) {
            $delta = $Rva - $sec.VirtualAddress
            if ($sec.PointerToRawData -le 0 -or $delta -ge $sec.SizeOfRawData) { return $null }
            $fileOffset = $sec.PointerToRawData + $delta
            if ($fileOffset -ge 0 -and $fileOffset -lt $BytesLength) { return $fileOffset }
            return $null
        }
    }
    if ($Rva -lt $SizeOfHeaders -and $Rva -lt $BytesLength) { return $Rva }
    return $null
}

# Reads a NUL-terminated ASCII string from a PE byte array at the given file offset.
function Read-PeAsciiZ([byte[]]$Bytes, [int64]$Offset, [string]$Context) {
    if ($Offset -lt 0 -or $Offset -ge $Bytes.Length) {
        throw "$Context points outside PE bounds (offset $Offset)."
    }
    $end = $Offset
    $limit = [Math]::Min([int64]$Bytes.Length, $Offset + 512)
    while ($end -lt $limit -and $Bytes[[int]$end] -ne 0) {
        $end++
    }
    if ($end -ge $Bytes.Length -or $Bytes[[int]$end] -ne 0) {
        throw "$Context has an unterminated import DLL name at offset $Offset."
    }
    [Text.Encoding]::ASCII.GetString($Bytes, [int]$Offset, [int]($end - $Offset))
}

# Parses PE32+/PE32 DataDirectory[1] (Import) and DataDirectory[13] (Delay Import) DLL names.
function Get-PeImportedDlls([string]$Name, [byte[]]$Bytes) {
    if ($null -eq $Bytes -or $Bytes.Length -lt 64) {
        throw "$Name is not a valid PE executable (file too small)."
    }
    if ([BitConverter]::ToUInt16($Bytes, 0) -ne 0x5A4D) {
        throw "$Name is not a valid PE executable (missing MZ signature)."
    }
    $peOffset = [int64][BitConverter]::ToUInt32($Bytes, 0x3C)
    if ($peOffset -lt 64 -or ($peOffset + 24) -gt $Bytes.Length) {
        throw "$Name is not a valid PE executable (invalid PE header offset $peOffset)."
    }
    if ([BitConverter]::ToUInt32($Bytes, [int]$peOffset) -ne 0x00004550) {
        throw "$Name is not a valid PE executable (missing PE signature)."
    }

    $coffOffset = $peOffset + 4
    $numSections = [int][BitConverter]::ToUInt16($Bytes, [int]($coffOffset + 2))
    $sizeOfOpt = [int][BitConverter]::ToUInt16($Bytes, [int]($coffOffset + 16))
    $optOffset = $coffOffset + 20
    $optEnd = $optOffset + $sizeOfOpt
    if ($sizeOfOpt -lt 2 -or $optEnd -gt $Bytes.Length) {
        throw "$Name is not a valid PE executable (truncated optional header)."
    }

    $magic = [BitConverter]::ToUInt16($Bytes, [int]$optOffset)
    if ($magic -eq 0x020B) {
        if ($sizeOfOpt -lt 112) { throw "$Name has a truncated PE32+ optional header." }
        $imageBase = [uint64][BitConverter]::ToUInt64($Bytes, [int]($optOffset + 24))
        $sizeOfHeaders = [int64][BitConverter]::ToUInt32($Bytes, [int]($optOffset + 60))
        $numRvaAndSizes = [int64][BitConverter]::ToUInt32($Bytes, [int]($optOffset + 108))
        $dataDirOffset = $optOffset + 112
    } elseif ($magic -eq 0x010B) {
        if ($sizeOfOpt -lt 96) { throw "$Name has a truncated PE32 optional header." }
        $imageBase = [uint64][BitConverter]::ToUInt32($Bytes, [int]($optOffset + 28))
        $sizeOfHeaders = [int64][BitConverter]::ToUInt32($Bytes, [int]($optOffset + 60))
        $numRvaAndSizes = [int64][BitConverter]::ToUInt32($Bytes, [int]($optOffset + 92))
        $dataDirOffset = $optOffset + 96
    } else {
        throw "$Name has unsupported PE optional header magic 0x$($magic.ToString('X4'))."
    }

    $secTableOffset = $optEnd
    if (($secTableOffset + ([int64]$numSections * 40)) -gt $Bytes.Length) {
        throw "$Name has a truncated PE section table."
    }
    $sections = New-Object 'System.Collections.Generic.List[object]'
    for ($i = 0; $i -lt $numSections; $i++) {
        $secOff = [int]($secTableOffset + ($i * 40))
        $sections.Add([pscustomobject]@{
            VirtualSize      = [int64][BitConverter]::ToUInt32($Bytes, $secOff + 8)
            VirtualAddress   = [int64][BitConverter]::ToUInt32($Bytes, $secOff + 12)
            SizeOfRawData    = [int64][BitConverter]::ToUInt32($Bytes, $secOff + 16)
            PointerToRawData = [int64][BitConverter]::ToUInt32($Bytes, $secOff + 20)
        })
    }
    $sectionArray = $sections.ToArray()
    $dlls = New-Object 'System.Collections.Generic.List[string]'

    # DataDirectory[1]: IMAGE_IMPORT_DESCRIPTOR (20 bytes each, NUL-terminated).
    if ($numRvaAndSizes -ge 2 -and ($dataDirOffset + 16) -le $optEnd) {
        $importRva = [int64][BitConverter]::ToUInt32($Bytes, [int]($dataDirOffset + 8))
        $importSize = [int64][BitConverter]::ToUInt32($Bytes, [int]($dataDirOffset + 12))
        if ($importRva -ne 0) {
            $cursor = Resolve-PeRva $importRva $sizeOfHeaders $sectionArray $Bytes.Length
            if ($null -eq $cursor) {
                throw "$Name has an unmapped PE import directory RVA 0x$($importRva.ToString('X'))."
            }
            $bytesRead = [int64]0
            while (($cursor + 20) -le $Bytes.Length) {
                $d0 = [BitConverter]::ToUInt32($Bytes, [int]$cursor)
                $d1 = [BitConverter]::ToUInt32($Bytes, [int]($cursor + 4))
                $d2 = [BitConverter]::ToUInt32($Bytes, [int]($cursor + 8))
                $nameRva = [int64][BitConverter]::ToUInt32($Bytes, [int]($cursor + 12))
                $d4 = [BitConverter]::ToUInt32($Bytes, [int]($cursor + 16))
                if ($d0 -eq 0 -and $d1 -eq 0 -and $d2 -eq 0 -and $nameRva -eq 0 -and $d4 -eq 0) { break }
                if ($importSize -gt 0 -and ($bytesRead + 20) -gt $importSize) { break }
                if ($nameRva -eq 0) {
                    throw "$Name has a malformed PE import descriptor (Name RVA is 0)."
                }
                $nameOffset = Resolve-PeRva $nameRva $sizeOfHeaders $sectionArray $Bytes.Length
                if ($null -eq $nameOffset) {
                    throw "$Name has an unmapped import DLL name RVA 0x$($nameRva.ToString('X'))."
                }
                $dllName = Read-PeAsciiZ $Bytes $nameOffset "$Name import descriptor"
                if ($dllName) { $dlls.Add($dllName) }
                $cursor += 20
                $bytesRead += 20
            }
        }
    }

    # DataDirectory[13]: IMAGE_DELAYLOAD_DESCRIPTOR (32 bytes each, NUL-terminated).
    if ($numRvaAndSizes -ge 14 -and ($dataDirOffset + 112) -le $optEnd) {
        $delayRva = [int64][BitConverter]::ToUInt32($Bytes, [int]($dataDirOffset + 104))
        $delaySize = [int64][BitConverter]::ToUInt32($Bytes, [int]($dataDirOffset + 108))
        if ($delayRva -ne 0) {
            $cursor = Resolve-PeRva $delayRva $sizeOfHeaders $sectionArray $Bytes.Length
            if ($null -eq $cursor) {
                throw "$Name has an unmapped PE delay-import directory RVA 0x$($delayRva.ToString('X'))."
            }
            $bytesRead = [int64]0
            while (($cursor + 32) -le $Bytes.Length) {
                $attrs = [BitConverter]::ToUInt32($Bytes, [int]$cursor)
                $dllNameRaw = [uint64][BitConverter]::ToUInt32($Bytes, [int]($cursor + 4))
                $anyNonZero = ($attrs -ne 0) -or ($dllNameRaw -ne 0)
                if (-not $anyNonZero) {
                    for ($w = 8; $w -lt 32; $w += 4) {
                        if ([BitConverter]::ToUInt32($Bytes, [int]($cursor + $w)) -ne 0) {
                            $anyNonZero = $true
                            break
                        }
                    }
                }
                if (-not $anyNonZero) { break }
                if ($delaySize -gt 0 -and ($bytesRead + 32) -gt $delaySize) { break }
                if ($dllNameRaw -eq 0) {
                    throw "$Name has a malformed PE delay-import descriptor (DllName is 0)."
                }
                if (($attrs -band 1) -ne 0) {
                    $nameRva = [int64]$dllNameRaw
                } else {
                    if ($dllNameRaw -lt $imageBase) {
                        throw "$Name has an invalid legacy delay-import VA 0x$($dllNameRaw.ToString('X'))."
                    }
                    $nameRva = [int64]($dllNameRaw - $imageBase)
                }
                $nameOffset = Resolve-PeRva $nameRva $sizeOfHeaders $sectionArray $Bytes.Length
                if ($null -eq $nameOffset) {
                    throw "$Name has an unmapped delay-import DLL name RVA 0x$($nameRva.ToString('X'))."
                }
                $dllName = Read-PeAsciiZ $Bytes $nameOffset "$Name delay-import descriptor"
                if ($dllName) { $dlls.Add($dllName) }
                $cursor += 32
                $bytesRead += 32
            }
        }
    }

    return $dlls.ToArray()
}

# Throws if the executable imports non-standalone GNU/MinGW or dynamic WebView2Loader runtime DLLs.
function Assert-NoForbiddenImports([string]$Name, [byte[]]$Bytes) {
    $forbidden = @(
        'webview2loader.dll'
        'libunwind.dll'
        'libgcc_s_seh-1.dll'
        'libgcc_s_dw2-1.dll'
        'libstdc++-6.dll'
        'libwinpthread-1.dll'
    )
    $imports = @(Get-PeImportedDlls $Name $Bytes)
    $bad = @($imports | Where-Object {
        $forbidden -contains ($_.Trim() -split '[\\/]')[-1].ToLowerInvariant()
    } | Select-Object -Unique)
    if ($bad.Count -gt 0) {
        throw "$Name imports forbidden runtime DLL(s): $($bad -join ', '). Build with --target x86_64-pc-windows-msvc so the binary stays standalone."
    }
}

# Runs a native command in a folder with extra environment variables, restoring them after.
function Invoke-Build([string]$Dir, [hashtable]$Env, [scriptblock]$Command) {
    $previous = @{}
    foreach ($name in $Env.Keys) {
        $previous[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, $Env[$name], 'Process')
    }
    Push-Location -LiteralPath $Dir
    # cargo and pnpm report progress on stderr; with output redirected, Windows PowerShell
    # turns each line into an error record, so failure is judged by the exit code alone.
    $ErrorActionPreference = 'Continue'
    try {
        & $Command
        if ($LASTEXITCODE -ne 0) { throw "Build step in '$Dir' failed with exit code $LASTEXITCODE." }
    } finally {
        Pop-Location
        foreach ($name in $previous.Keys) {
            # PowerShell 7 can cast a missing value to an empty string. Cargo
            # rejects empty numeric profile settings when building the launcher.
            if ($null -eq $previous[$name]) {
                Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
            } else {
                [Environment]::SetEnvironmentVariable($name, $previous[$name], 'Process')
            }
        }
    }
}

$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
if (-not $TargetDir) { $TargetDir = Join-Path $repo 'target' }
$TargetDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($TargetDir)
$launcherTargetDir = Join-Path $TargetDir 'launcher'
$znver5TargetDir = Join-Path $TargetDir 'znver5'
$targetTriple = 'x86_64-pc-windows-msvc'
$launcherDir = Join-Path $repo 'launcher'

# The commit being released, and a clean checkout so the build matches it.
$commit = (& git -C $repo rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0 -or $commit -notmatch '^[0-9a-f]{40}$') { throw 'Could not read the checkout commit.' }
$dirty = & git -C $repo status --porcelain --untracked-files=no
if ($dirty -and -not $AllowDirty) {
    throw "The checkout has uncommitted changes:`n$($dirty -join "`n")`nCommit them or pass -AllowDirty."
}

# In -EngineOnly mode, validate -EngineVersion independently of launcher manifests.
if ($EngineOnly) {
    $normalizedEngineVersion = $EngineVersion.Trim() -replace '^v', ''
    if (-not $normalizedEngineVersion -or $normalizedEngineVersion -notmatch '^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$') {
        throw "When -EngineOnly is set, pass a valid semver -EngineVersion (e.g. 1.0.0). Got '$EngineVersion'."
    }
    $version = $normalizedEngineVersion
    $EngineVersion = $normalizedEngineVersion
} else {
    # One version everywhere: the launcher reads its own to offer updates.
    $version = ([regex]::Match((Get-Content -Raw (Join-Path $launcherDir 'src-tauri\Cargo.toml')),
        '(?m)^version\s*=\s*"([^"]+)"')).Groups[1].Value
    $lockText = Get-Content -Raw (Join-Path $launcherDir 'src-tauri\Cargo.lock')
    $lockMatch = [regex]::Match($lockText, '(?ms)^\[\[package\]\]\s*\r?\nname\s*=\s*"dukkangames-port"\s*\r?\nversion\s*=\s*"([^"]+)"')
    $lockVersion = if ($lockMatch.Success) { $lockMatch.Groups[1].Value } else { '' }
    $versions = [ordered]@{
        'launcher/src-tauri/Cargo.toml' = $version
        'launcher/src-tauri/Cargo.lock' = $lockVersion
        'launcher/src-tauri/tauri.conf.json' = (Get-Content -Raw (Join-Path $launcherDir 'src-tauri\tauri.conf.json') | ConvertFrom-Json).version
        'launcher/package.json' = (Get-Content -Raw (Join-Path $launcherDir 'package.json') | ConvertFrom-Json).version
        'CHANGELOG.md' = ([regex]::Match((Get-Content -Raw (Join-Path $repo 'CHANGELOG.md')), '(?m)^## (\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)')).Groups[1].Value
    }
    if (-not $version -or @($versions.Values | Select-Object -Unique).Count -ne 1) {
        throw "Versions disagree: $(($versions.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ', ')."
    }
}

# Determine shader packaging mode: native LMB v0.6.3 (default), pack (-ShaderPackDir), or opt-in source HLSL (-IncludeSourceShaders).
$shaderSource = Join-Path $repo 'shaders\replace'
$shaderOutput = Join-Path $repo 'target\shader-replace'
$hlslSources = if ($IncludeSourceShaders -and (Test-Path -LiteralPath $shaderSource -PathType Container)) {
    @(Get-ChildItem -LiteralPath $shaderSource -File | Where-Object Extension -EQ '.hlsl')
} else {
    @()
}
$shaderFileRegex = '^[0-9a-f]{16}\.(compute|pixel|vertex|mesh)\.(dxil|views|interface|cbvs|srvs|tsrvs|tuavs)$'
$allowedShaderSubdirs = @('nvidia-od', '6_10', 'heap-2097152', '6_10/heap-2097152', 'nvidia-od/heap-2097152')

$shaderFlagCount = [int]$NativeShadersOnly.IsPresent + [int]([bool]$ShaderPackDir) + [int]$IncludeSourceShaders.IsPresent
if ($shaderFlagCount -gt 1) {
    throw 'Pass at most one of -NativeShadersOnly, -ShaderPackDir, or -IncludeSourceShaders.'
}
if ($NativeShadersOnly) {
    $shaderMode = 'native'
} elseif ($ShaderPackDir) {
    $shaderMode = 'pack'
    if (-not (Test-Path -LiteralPath $ShaderPackDir -PathType Container)) {
        throw "ShaderPackDir not found: '$ShaderPackDir'."
    }
    if (-not $CorrespondingSourceArchive) {
        if (-not $AllowDirty) {
            throw 'GPL-3.0 gate: pass -CorrespondingSourceArchive <path> when distributing precompiled shaders via -ShaderPackDir.'
        }
        Write-Warning 'Packaging -ShaderPackDir without -CorrespondingSourceArchive (allowed only for local -AllowDirty test builds).'
    } elseif (-not (Test-Path -LiteralPath $CorrespondingSourceArchive -PathType Leaf)) {
        throw "CorrespondingSourceArchive not found: '$CorrespondingSourceArchive'."
    }
} elseif ($IncludeSourceShaders) {
    if ($hlslSources.Count -eq 0) {
        throw "IncludeSourceShaders was set, but no .hlsl files were found in '$shaderSource'."
    }
    $shaderMode = 'source'
} else {
    $shaderMode = 'native'
}

$exe = Join-Path $TargetDir "$targetTriple\release\DukkanGamesEngine.exe"
$znver5Exe = Join-Path $znver5TargetDir "$targetTriple\release\DukkanGamesEngine.exe"
$launcherExe = Join-Path $launcherTargetDir "$targetTriple\release\DukkanGamesPort.exe"
$engineBuildId = $null
$engineShaderAbi = $null

if ($SkipBuild) {
    $requiredExes = @($exe)
    if (-not $EngineOnly) { $requiredExes += $launcherExe }
    if ($IncludeZnver5) { $requiredExes += $znver5Exe }
    foreach ($path in $requiredExes) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "Release executable missing at '$path'. Run the script without -SkipBuild first."
        }
    }
    $exeSkipBytes = [IO.File]::ReadAllBytes($exe)
    $ids = @(Get-BuildIds $exeSkipBytes)
    if ($ids.Count -ne 1 -or -not $ids[0].StartsWith($commit.Substring(0, 12) + '-')) {
        throw "'$exe' was not built by this script from commit $($commit.Substring(0, 12)). Run without -SkipBuild."
    }
    $buildId = $ids[0]
    $engineBuildId = $buildId
    $engineShaderAbi = Assert-ShaderAbi 'DukkanGamesEngine.exe' $exeSkipBytes
} else {
    $buildId = $commit.Substring(0, 12) + '-' + (Get-Date).ToUniversalTime().ToString('yyyyMMddHHmmss')
    $engineBuildId = $buildId
    $dxc = $null
    if ($shaderMode -eq 'source') {
        $dxc = Find-Dxc
        & $dxc -help | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "DXC failed to start at '$dxc'." }
    } elseif ($env:DXC -and (Test-Path -LiteralPath $env:DXC -PathType Leaf)) {
        $dxc = $env:DXC
    }

    if (-not $EngineOnly) {
        # pnpm builds the launcher's web UI: check for it (or corepack's) before the long fat-LTO
        # build rather than failing after it (#128).
        $pnpm = @(if (Get-Command pnpm -ErrorAction SilentlyContinue) {
            'pnpm'
        } elseif (Get-Command corepack -ErrorAction SilentlyContinue) {
            'corepack', 'pnpm'
        } else {
            throw "pnpm not found on PATH, and corepack is unavailable. Install pnpm or run 'corepack enable' before building a release."
        })
        $pnpmArgs = @($pnpm | Select-Object -Skip 1)
        # (judged by the exit code alone, as Invoke-Build does: corepack's pnpm writes a download
        # notice to stderr on first use)
        $preference = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try {
            & $pnpm[0] @pnpmArgs --version | Out-Null
        } finally {
            $ErrorActionPreference = $preference
        }
        if ($LASTEXITCODE -ne 0) { throw "pnpm failed to start ('$($pnpm -join ' ') --version')." }
    }

    # Keep developer profile paths out of panic locations in release programs.
    # Cargo's encoded list preserves paths containing spaces.
    $stripHome = "--remap-path-prefix=$HOME=build"
    $appFlags = @('-C', 'target-cpu=x86-64-v3', $stripHome) -join [char]31

    # DukkanGamesEngine.exe: fat LTO and one codegen unit, or reuse an already-verified unchanged release binary.
    if ($PrebuiltEngineExe) {
        if ($IncludeZnver5) {
            throw '-PrebuiltEngineExe cannot currently be combined with -IncludeZnver5.'
        }
        if (-not (Test-Path -LiteralPath $PrebuiltEngineExe -PathType Leaf)) {
            throw "PrebuiltEngineExe not found at '$PrebuiltEngineExe'."
        }
        $prebuiltBytes = [IO.File]::ReadAllBytes($PrebuiltEngineExe)
        Assert-NoForbiddenImports 'Prebuilt DukkanGamesEngine.exe' $prebuiltBytes
        $prebuiltIds = @(Get-BuildIds $prebuiltBytes)
        if ($prebuiltIds.Count -ne 1) {
            throw "Prebuilt DukkanGamesEngine.exe has invalid build ID(s): $($prebuiltIds -join ', ')."
        }
        $engineBuildId = $prebuiltIds[0]
        $engineShaderAbi = Assert-ShaderAbi 'Prebuilt DukkanGamesEngine.exe' $prebuiltBytes
        New-Item -ItemType Directory -Path (Split-Path -Parent $exe) -Force | Out-Null
        Copy-Item -LiteralPath $PrebuiltEngineExe -Destination $exe -Force
        Write-Host "Reusing verified prebuilt DukkanGamesEngine.exe (build $engineBuildId, shaderAbi $engineShaderAbi)"
    } else {
        Invoke-Build $repo @{
            DXC = $dxc
            RUSTFLAGS = $null
            CARGO_ENCODED_RUSTFLAGS = $appFlags
            CARGO_PROFILE_RELEASE_DEBUG = '0'
            CARGO_TARGET_DIR = $TargetDir
            CARGO_PROFILE_RELEASE_LTO = 'fat'
            CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
            DUKKAN_PORT_BUILD_ID = $buildId
        } { cargo build --release --locked -p larp --target $targetTriple }
    }

    if ($IncludeZnver5) {
        $znver5Flags = @('-C', 'target-cpu=znver5', $stripHome) -join [char]31
        Invoke-Build $repo @{
            DXC = $dxc
            RUSTFLAGS = $null
            CARGO_ENCODED_RUSTFLAGS = $znver5Flags
            CARGO_PROFILE_RELEASE_DEBUG = '0'
            CARGO_TARGET_DIR = $znver5TargetDir
            CARGO_PROFILE_RELEASE_LTO = 'fat'
            CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1'
            DUKKAN_PORT_BUILD_ID = $buildId
        } { cargo build --release --locked -p larp --target $targetTriple }
    }

    if (-not $EngineOnly) {
        # Only use this fork's origin. A local checkout without a feed stays offline.
        $updateRepo = $env:DUKKAN_PORT_UPDATE_REPO
        if (-not $updateRepo) { $updateRepo = $env:GITHUB_REPOSITORY }
        if (-not $updateRepo -and ((& git -C $repo remote) -contains 'origin')) {
            $origin = & git -C $repo remote get-url origin
            if ($origin -match '^(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)([\w.-]+/[\w.-]+?)(?:\.git)?/?$') {
                $updateRepo = $Matches[1]
            }
        }
        if (-not $updateRepo) { $updateRepo = 'Lhbsh12/dukkangames-port' }
        Write-Host "DukkanGames Port release feed is $updateRepo"

        # DukkanGamesPort.exe: the web UI, then the Tauri program that embeds it.
        Invoke-Build $launcherDir @{} { & $pnpm[0] @pnpmArgs install --frozen-lockfile }
        Invoke-Build $launcherDir @{} { & $pnpm[0] @pnpmArgs build }
        Invoke-Build (Join-Path $launcherDir 'src-tauri') @{
            RUSTFLAGS = $null
            CARGO_ENCODED_RUSTFLAGS = $stripHome
            CARGO_PROFILE_RELEASE_DEBUG = '0'
            CARGO_TARGET_DIR = $launcherTargetDir
            DUKKAN_PORT_UPDATE_REPO = $updateRepo
            DUKKAN_PORT_BUILD_ID = $buildId
        } { cargo build --release --locked --target $targetTriple }
    }
}

$exeBytes = [IO.File]::ReadAllBytes($exe)
Assert-BuildId 'DukkanGamesEngine.exe' $exeBytes $engineBuildId
$engineShaderAbi = Assert-ShaderAbi 'DukkanGamesEngine.exe' $exeBytes
Assert-NoForbiddenImports 'DukkanGamesEngine.exe' $exeBytes
if (-not $EngineOnly) {
    $launcherBytes = [IO.File]::ReadAllBytes($launcherExe)
    Assert-BuildId 'DukkanGamesPort.exe' $launcherBytes $buildId
    Assert-NoForbiddenImports 'DukkanGamesPort.exe' $launcherBytes
}
if ($IncludeZnver5) {
    $znver5Bytes = [IO.File]::ReadAllBytes($znver5Exe)
    Assert-BuildId 'DukkanGamesEngine-znver5.exe' $znver5Bytes $buildId
    [void](Assert-ShaderAbi 'DukkanGamesEngine-znver5.exe' $znver5Bytes $engineShaderAbi)
    Assert-NoForbiddenImports 'DukkanGamesEngine-znver5.exe' $znver5Bytes
}

# Collect replacement shaders (relative path under shader-replace/ -> FileInfo) when enabled.
$shaderEntries = @()
if ($shaderMode -eq 'pack') {
    $packRoot = (Resolve-Path -LiteralPath $ShaderPackDir).ProviderPath.TrimEnd('\', '/')
    foreach ($item in Get-ChildItem -LiteralPath $packRoot -Recurse -File -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Refusing symlinked shader file '$($item.FullName)'."
        }
        $rel = $item.FullName.Substring($packRoot.Length + 1).Replace('\', '/')
        $parentRel = if ($rel.Contains('/')) { $rel.Substring(0, $rel.LastIndexOf('/')) } else { '' }
        $leaf = [IO.Path]::GetFileName($rel)
        if ($parentRel -and ($parentRel -notin $allowedShaderSubdirs)) {
            throw "Unsupported shader pack subdirectory '$parentRel' for '$rel'."
        }
        if ($leaf -notmatch $shaderFileRegex) {
            throw "Invalid file in shader pack '$rel'."
        }
        if ($leaf.EndsWith('.dxil') -and $item.Length -lt 32) {
            throw "Shader file '$rel' is truncated (< 32 bytes)."
        }
        $shaderEntries += [pscustomobject]@{ Rel = $rel; File = $item }
    }
    if (-not ($shaderEntries | Where-Object { $_.Rel.EndsWith('.dxil') })) {
        throw "ShaderPackDir '$ShaderPackDir' contains no valid .dxil shader files."
    }
} elseif ($shaderMode -eq 'source') {
    $latestInclude = Get-ChildItem -LiteralPath (Join-Path $repo 'shaders') -File -Recurse |
        Where-Object Extension -In '.hlsli', '.h' |
        Sort-Object LastWriteTimeUtc -Descending |
        Select-Object -First 1
    $sources = @(Get-ChildItem -LiteralPath $shaderSource -File |
        Where-Object Extension -In '.hlsl', '.views', '.interface', '.cbvs', '.srvs', '.tsrvs', '.tuavs')
    foreach ($source in $sources) {
        $name = if ($source.Extension -eq '.hlsl') {
            [IO.Path]::ChangeExtension($source.Name, '.dxil')
        } else {
            $source.Name
        }
        $path = Join-Path $shaderOutput $name
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "Missing shader output '$path'." }
        $output = Get-Item -LiteralPath $path
        if ($source.Extension -eq '.hlsl') {
            if ($output.Length -lt 32 -or $output.LastWriteTimeUtc -lt $source.LastWriteTimeUtc -or
                ($latestInclude -and $output.LastWriteTimeUtc -lt $latestInclude.LastWriteTimeUtc)) {
                throw "Shader output '$path' is incomplete or stale. Rebuild before packaging."
            }
        } elseif ((Get-FileHash -LiteralPath $path).Hash -ne (Get-FileHash -LiteralPath $source.FullName).Hash) {
            throw "Shader metadata '$path' differs from its source. Rebuild before packaging."
        }
        $shaderEntries += [pscustomobject]@{ Rel = $output.Name; File = $output }
    }
    foreach ($sub in $allowedShaderSubdirs) {
        $subDir = Join-Path $shaderOutput ($sub.Replace('/', '\'))
        if (-not (Test-Path -LiteralPath $subDir -PathType Container)) { continue }
        foreach ($subFile in Get-ChildItem -LiteralPath $subDir -File) {
            if ($subFile.Name -notmatch $shaderFileRegex) {
                throw "Unexpected shader artifact '$($subFile.FullName)'."
            }
            if ($subFile.Name.EndsWith('.dxil') -and $subFile.Length -lt 32) {
                throw "Shader output '$($subFile.FullName)' is incomplete (< 32 bytes)."
            }
            $shaderEntries += [pscustomobject]@{ Rel = "$sub/$($subFile.Name)"; File = $subFile }
        }
    }
}

$package = $PackageName
$zipName = "$package.zip"
$dist = Join-Path $repo 'dist'
$release = Join-Path $dist $package
$stage = Join-Path $dist ('.release-' + [guid]::NewGuid().ToString('N') + '.part')
$payload = Join-Path $stage $package
$backup = Join-Path $stage 'previous'

$rootFiles = @('DukkanGamesEngine.exe', 'LICENSE', 'README.md', 'CHANGELOG.md', 'shader_tune_table.json')
if ($EngineOnly) {
    $rootFiles += @('engine-meta.json', 'shader-manifest.json')
} else {
    $rootFiles += 'DukkanGamesPort.exe'
}
if ($IncludeZnver5) { $rootFiles += 'DukkanGamesEngine-znver5.exe' }

$subfolders = [ordered]@{
    'scripts' = '^get-runtimes\.ps1$'
    'licenses' = '^(D3D12MA-(LICENSE|NOTICES)|libdeflate-COPYING|THIRD-PARTY|Inter-LICENSE|IBMPlexSansArabic-LICENSE)\.txt$'
    'presets' = '^(classic|default|vodka)\.ini$|^series-s-own\.txt$'
}
if ($shaderMode -ne 'native') {
    $subfolders['shader-replace'] = $shaderFileRegex
}

$copies = [ordered]@{
    'licenses/libdeflate-COPYING.txt' = 'third-party\libdeflate-1.27\COPYING'
    'licenses/THIRD-PARTY.txt' = 'packaging\frontier-launcher\THIRD-PARTY.txt'
    'LICENSE' = 'LICENSE'
    'README.md' = 'README.md'
    'CHANGELOG.md' = 'CHANGELOG.md'
    'shader_tune_table.json' = 'packaging\shader_tune_table.json'
    'scripts/get-runtimes.ps1' = 'scripts\get-runtimes.ps1'
    'presets/classic.ini' = 'packaging\frontier-launcher\bin\presets\classic.ini'
    'presets/default.ini' = 'packaging\frontier-launcher\bin\presets\default.ini'
    'presets/vodka.ini' = 'packaging\frontier-launcher\bin\presets\vodka.ini'
    'presets/series-s-own.txt' = 'packaging\frontier-launcher\bin\presets\series-s-own.txt'

    'licenses/D3D12MA-LICENSE.txt' = 'crates\larp-gpu\d3d12ma\LICENSE.txt'
    'licenses/D3D12MA-NOTICES.txt' = 'crates\larp-gpu\d3d12ma\NOTICES.txt'
    'licenses/Inter-LICENSE.txt' = 'crates\larp-ui\assets\fonts\Inter-LICENSE.txt'
    'licenses/IBMPlexSansArabic-LICENSE.txt' = 'crates\larp-ui\assets\fonts\IBMPlexSansArabic-LICENSE.txt'
}

$standardModsSource = Join-Path $repo 'presets\standard-mods'
$standardModFiles = @()
$standardModsTotalBytes = [long]0
if (Test-Path -LiteralPath $standardModsSource -PathType Container) {
    $standardModsRoot = $standardModsSource.TrimEnd('\', '/')
    foreach ($file in Get-ChildItem -LiteralPath $standardModsRoot -File -Recurse -Force) {
        if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Unexpected reparse point in standard-mods source: '$($file.FullName)'."
        }
        $rel = $file.FullName.Substring($standardModsRoot.Length + 1).Replace('\', '/')
        $copies["presets/standard-mods/$rel"] = "presets\standard-mods\$($rel.Replace('/', '\'))"
        $standardModFiles += $rel
        $standardModsTotalBytes += $file.Length
    }
}

$requiredEngineFiles = @(
    'xinput1_4.dll',
    'companions/vise-host/ViceHook.dll',
    'companions/vise-host/vise_core.dll',
    'companions/vise-host/vise-bundle.json',
    'companions/vise-host/plugins/vise-luau.asi',
    'companions/vise-host/vise.ini',
    'companions/vise-host/profiles/1.0.2.1.json',
    'companions/vise-host/profiles/natives.1.0.2.1.json',
    'companions/vise-host/scripts/lib/ui_kit.luau',
    'companions/vise-host/scripts/lib/ui_kit_atlas.png',
    'builtin-menus/mango-menu/MangoMenu.asi',
    'builtin-menus/vise-menu/vise-menu.asi',
    'builtin-menus/manifest.json'
)
$missingEngineFiles = @($requiredEngineFiles | Where-Object { $standardModFiles -notcontains $_ })
if ($missingEngineFiles.Count -gt 0) {
    throw "Missing required default engine / built-in menu files in presets/standard-mods ($($missingEngineFiles -join ', ')). Stage all required files before packaging a release zip."
}

$allowedAsiPaths = @(
    'builtin-menus/mango-menu/MangoMenu.asi',
    'builtin-menus/vise-menu/vise-menu.asi',
    'companions/vise-host/plugins/vise-luau.asi'
)
$strictlyForbiddenMods = @(
    'NativeFirstPerson.asi',
    'gtavi_minimap_speedometer.asi'
)
$forbiddenModsFound = @($standardModFiles | Where-Object {
    $strictlyForbiddenMods -contains [IO.Path]::GetFileName($_)
})
if ($forbiddenModsFound.Count -gt 0) {
    throw "Forbidden catalog mod(s) in presets/standard-mods ($($forbiddenModsFound -join ', ')). Remove them before packaging a release zip."
}
$unexpectedAsiFiles = @($standardModFiles | Where-Object {
    $_.EndsWith('.asi', [System.StringComparison]::OrdinalIgnoreCase) -and ($allowedAsiPaths -notcontains $_)
})
if ($unexpectedAsiFiles.Count -gt 0) {
    throw "Unlisted or misplaced .asi file(s) in presets/standard-mods ($($unexpectedAsiFiles -join ', ')). Only $($allowedAsiPaths -join ', ') are permitted."
}

$builtinManifestPath = Join-Path $standardModsSource 'builtin-menus\manifest.json'
if (-not (Test-Path -LiteralPath $builtinManifestPath -PathType Leaf)) {
    throw "Missing built-in menus manifest: '$builtinManifestPath'."
}
try {
    $builtinManifest = Get-Content -LiteralPath $builtinManifestPath -Raw -Encoding UTF8 | ConvertFrom-Json
} catch {
    throw "Invalid JSON in built-in menus manifest '$builtinManifestPath': $($_.Exception.Message)"
}
if (-not $builtinManifest -or -not $builtinManifest.files) {
    throw "Built-in menus manifest '$builtinManifestPath' is missing required 'files' map."
}
$manifestEntries = @($builtinManifest.files.PSObject.Properties)
if ($manifestEntries.Count -eq 0) {
    throw "Built-in menus manifest '$builtinManifestPath' has an empty 'files' map."
}
$requiredManifestBinaries = @(
    'builtin-menus/mango-menu/MangoMenu.asi',
    'builtin-menus/vise-menu/vise-menu.asi',
    'companions/vise-host/plugins/vise-luau.asi',
    'companions/vise-host/vise_core.dll',
    'companions/vise-host/ViceHook.dll',
    'xinput1_4.dll'
)
$manifestEntryNames = @($manifestEntries | ForEach-Object { $_.Name })
$missingManifestBinaries = @($requiredManifestBinaries | Where-Object { $manifestEntryNames -notcontains $_ })
if ($missingManifestBinaries.Count -gt 0) {
    throw "Built-in menus manifest '$builtinManifestPath' is missing required built-in binary entry/entries: $($missingManifestBinaries -join ', ')."
}
foreach ($prop in $manifestEntries) {
    $entryRel = $prop.Name
    $entryMeta = $prop.Value
    $entryFull = Join-Path $standardModsSource ($entryRel.Replace('/', '\'))
    if (-not (Test-Path -LiteralPath $entryFull -PathType Leaf)) {
        throw "Built-in menus manifest references missing file: '$entryRel'."
    }
    $actualSize = (Get-Item -LiteralPath $entryFull -Force).Length
    if ($actualSize -ne [long]$entryMeta.sizeBytes) {
        throw "Size mismatch for '$entryRel' in manifest.json: expected $($entryMeta.sizeBytes), got $actualSize."
    }
    $actualHash = (Get-FileHash -LiteralPath $entryFull -Algorithm SHA256).Hash.ToLowerInvariant()
    $expectedHash = ([string]$entryMeta.sha256).ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "SHA-256 mismatch for '$entryRel' in manifest.json: expected $expectedHash, got $actualHash."
    }
}

$maxStandardModsBytes = 48 * 1024 * 1024
if ($standardModsTotalBytes -gt $maxStandardModsBytes) {
    $actualMb = [math]::Round($standardModsTotalBytes / 1MB, 2)
    throw "presets/standard-mods exceeds the 48 MB limit ($standardModsTotalBytes bytes / $actualMb MB > $maxStandardModsBytes bytes)."
}

$standardModLicensesSource = Join-Path $repo 'licenses\standard-mods'
$expectedStandardModLicenses = @(
    'VISE-MIT.txt',
    'ViceHook-MIT.txt',
    'Luau-MIT.txt',
    'MangoMenu-MIT.txt'
)
$missingStandardModLicenses = @($expectedStandardModLicenses | Where-Object {
    -not (Test-Path -LiteralPath (Join-Path $standardModLicensesSource $_) -PathType Leaf)
})
if ($missingStandardModLicenses.Count -gt 0) {
    throw "Missing required license file(s) in licenses\standard-mods ($($missingStandardModLicenses -join ', '))."
}
$standardModLicensePattern = @()
if (Test-Path -LiteralPath $standardModLicensesSource -PathType Container) {
    $standardModLicensesRoot = $standardModLicensesSource.TrimEnd('\', '/')
    foreach ($file in Get-ChildItem -LiteralPath $standardModLicensesRoot -File -Force) {
        if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Unexpected reparse point in standard-mods licenses source: '$($file.FullName)'."
        }
        $copies["licenses/$($file.Name)"] = "licenses\standard-mods\$($file.Name)"
        $standardModLicensePattern += [regex]::Escape($file.Name)
    }
}
if ($standardModLicensePattern.Count -gt 0) {
    $subfolders['licenses'] = "^(?:D3D12MA-(?:LICENSE|NOTICES)|VI-Ultrawide-CREDITS|libdeflate-COPYING|THIRD-PARTY|Inter-LICENSE|IBMPlexSansArabic-LICENSE)\.txt$|^($($standardModLicensePattern -join '|'))$"
}

# A release folder where someone installed runtimes or copied personal data is in use.
if (Test-Path -LiteralPath $release) {
    $existing = Get-Item -LiteralPath $release -Force
    if (-not $existing.PSIsContainer -or $existing.FullName -ne $release -or
        ($existing.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Expected a normal release folder at '$release'."
    }
    foreach ($item in Get-ChildItem -LiteralPath $release -Force) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Move '$($item.FullName)' out of the release folder before rebuilding."
        }
        if ($item.PSIsContainer -and $subfolders.Contains($item.Name)) {
            if ($item.Name -eq 'shader-replace') {
                $itemRoot = $item.FullName.TrimEnd('\', '/')
                foreach ($entry in Get-ChildItem -LiteralPath $itemRoot -Recurse -Force) {
                    if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                        throw "Move '$($entry.FullName)' out of the release folder before rebuilding."
                    }
                    $rel = $entry.FullName.Substring($itemRoot.Length + 1).Replace('\', '/')
                    if ($entry.PSIsContainer) {
                        if ($rel -notin $allowedShaderSubdirs) {
                            throw "Move '$($entry.FullName)' out of the release folder before rebuilding."
                        }
                    } else {
                        $parentRel = if ($rel.Contains('/')) { $rel.Substring(0, $rel.LastIndexOf('/')) } else { '' }
                        if (($parentRel -and ($parentRel -notin $allowedShaderSubdirs)) -or
                            ([IO.Path]::GetFileName($rel) -notmatch $shaderFileRegex)) {
                            throw "Move '$($entry.FullName)' out of the release folder before rebuilding."
                        }
                    }
                }
                continue
            }
            if ($item.Name -eq 'presets') {
                foreach ($entry in Get-ChildItem -LiteralPath $item.FullName -Force) {
                    if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                        throw "Move '$($entry.FullName)' out of the release folder before rebuilding."
                    }
                    if ($entry.PSIsContainer -and $entry.Name -eq 'standard-mods' -and $standardModFiles.Count -gt 0) {
                        $modRoot = $entry.FullName.TrimEnd('\', '/')
                        foreach ($modEntry in Get-ChildItem -LiteralPath $modRoot -Recurse -Force) {
                            if ($modEntry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                                throw "Move '$($modEntry.FullName)' out of the release folder before rebuilding."
                            }
                            if (-not $modEntry.PSIsContainer) {
                                $modRel = $modEntry.FullName.Substring($modRoot.Length + 1).Replace('\', '/')
                                if ($modRel -notin $standardModFiles) {
                                    throw "Move '$($modEntry.FullName)' out of the release folder before rebuilding."
                                }
                            }
                        }
                        continue
                    }
                    if ($entry.PSIsContainer -or $entry.Name -notmatch $subfolders['presets']) {
                        throw "Move '$($entry.FullName)' out of the release folder before rebuilding."
                    }
                }
                continue
            }
            foreach ($file in Get-ChildItem -LiteralPath $item.FullName -Force) {
                if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                    $file.Name -notmatch $subfolders[$item.Name]) {
                    throw "Move '$($file.FullName)' out of the release folder before rebuilding."
                }
            }
        } elseif ($item.PSIsContainer -or $item.Name -notin $rootFiles) {
            throw "Move '$($item.FullName)' out of the release folder before rebuilding."
        }
    }
}

try {
    New-Item -ItemType Directory -Path $payload -Force | Out-Null
    foreach ($folder in $subfolders.Keys) {
        New-Item -ItemType Directory -Path (Join-Path $payload $folder) -Force | Out-Null
    }
    Copy-Item -LiteralPath $exe -Destination (Join-Path $payload 'DukkanGamesEngine.exe')
    if ($IncludeZnver5) {
        Copy-Item -LiteralPath $znver5Exe -Destination (Join-Path $payload 'DukkanGamesEngine-znver5.exe')
    }
    if (-not $EngineOnly) {
        Copy-Item -LiteralPath $launcherExe -Destination (Join-Path $payload 'DukkanGamesPort.exe')
    }
    foreach ($name in $copies.Keys) {
        $dest = Join-Path $payload ($name.Replace('/', '\'))
        New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
        Copy-Item -LiteralPath (Join-Path $repo $copies[$name]) -Destination $dest
    }
    foreach ($entry in $shaderEntries) {
        $dest = Join-Path $payload ("shader-replace/$($entry.Rel)".Replace('/', '\'))
        New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
        Copy-Item -LiteralPath $entry.File.FullName -Destination $dest
    }

    $extraPayloadFiles = @()
    $sourceZipName = $null
    $sourceZipStage = $null
    if ($EngineOnly) {
        $builtAtUtc = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
        $isDirty = [bool]$dirty
        $engineSha256 = (Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash.ToLowerInvariant()
        $utf8NoBom = [Text.UTF8Encoding]::new($false)

        $engineMeta = [ordered]@{
            version    = $version
            build_id   = $engineBuildId
            shader_abi = $engineShaderAbi
            arch       = 'x86-64-v3'
            cache_dir  = 'cache-v08'
            sha256     = $engineSha256
            zip        = $zipName
            built_at   = $builtAtUtc
            dirty      = $isDirty
        }
        $engineMetaPath = Join-Path $payload 'engine-meta.json'
        [IO.File]::WriteAllText($engineMetaPath, ($engineMeta | ConvertTo-Json -Depth 4) + "`n", $utf8NoBom)

        $shaderInputs = New-Object 'System.Collections.Generic.List[object]'
        $shaderInputFiles = New-Object 'System.Collections.Generic.List[string]'
        foreach ($relDir in @('crates\larp-shader\src', 'shaders')) {
            $fullDir = Join-Path $repo $relDir
            if (Test-Path -LiteralPath $fullDir -PathType Container) {
                foreach ($f in (Get-ChildItem -LiteralPath $fullDir -File -Recurse -Force)) {
                    $relPath = $f.FullName.Substring($repo.Length + 1).Replace('\', '/')
                    $shaderInputFiles.Add($relPath)
                }
            }
        }
        $tuneTableRel = 'packaging/shader_tune_table.json'
        if (Test-Path -LiteralPath (Join-Path $repo 'packaging\shader_tune_table.json') -PathType Leaf) {
            $shaderInputFiles.Add($tuneTableRel)
        }
        $sortedInputPaths = @($shaderInputFiles | Select-Object -Unique | Sort-Object { $_ })
        foreach ($relPath in $sortedInputPaths) {
            $fullPath = Join-Path $repo ($relPath.Replace('/', '\'))
            $fileHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $fullPath).Hash.ToLowerInvariant()
            $shaderInputs.Add([ordered]@{
                path   = $relPath
                sha256 = $fileHash
            })
        }

        $packagedShaderFiles = New-Object 'System.Collections.Generic.List[object]'
        foreach ($entry in ($shaderEntries | Sort-Object { $_.Rel })) {
            $entryHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $entry.File.FullName).Hash.ToLowerInvariant()
            $packagedShaderFiles.Add([ordered]@{
                path   = "shader-replace/$($entry.Rel)"
                sha256 = $entryHash
                size   = [long]$entry.File.Length
            })
        }

        $shaderManifest = [ordered]@{
            version      = $version
            build_id     = $engineBuildId
            shader_abi   = $engineShaderAbi
            shader_mode  = $shaderMode
            cache_dir    = 'cache-v08'
            inputs       = $shaderInputs.ToArray()
            shader_files = $packagedShaderFiles.ToArray()
        }
        $shaderManifestPath = Join-Path $payload 'shader-manifest.json'
        [IO.File]::WriteAllText($shaderManifestPath, ($shaderManifest | ConvertTo-Json -Depth 6) + "`n", $utf8NoBom)

        $extraPayloadFiles = @('engine-meta.json', 'shader-manifest.json')

        $sourceZipName = "dukkangames-engine-v$EngineVersion-source.zip"
        $sourceZipStage = Join-Path $stage $sourceZipName
        if ($isDirty) {
            Write-Warning "Working tree is dirty (-AllowDirty): emitting GPL-3.0 source archive '$sourceZipName' from HEAD and recording dirty=true in engine-meta.json."
        }
        & git -C $repo archive --format=zip --prefix="dukkangames-engine-v$EngineVersion/" -o $sourceZipStage HEAD
        if ($LASTEXITCODE -ne 0) {
            throw "Failed to create GPL-3.0 corresponding source archive '$sourceZipName' (git archive exit code $LASTEXITCODE)."
        }
    }

    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = Join-Path $stage $zipName
    $exeChecks = [ordered]@{
        'DukkanGamesEngine.exe' = 'DukkanGamesEngine.exe'
    }
    if (-not $EngineOnly) {
        $exeChecks['DukkanGamesPort.exe'] = 'DukkanGamesPort.exe'
    }
    if ($IncludeZnver5) {
        $exeChecks['DukkanGamesEngine-znver5.exe'] = 'DukkanGamesEngine-znver5.exe'
    }
    $entryNames = @($exeChecks.Keys) + @($copies.Keys) + $extraPayloadFiles +
        @($shaderEntries | ForEach-Object { "shader-replace/$($_.Rel)" })
    $archive = [IO.Compression.ZipFile]::Open($zip, [IO.Compression.ZipArchiveMode]::Create)
    try {
        foreach ($entryName in $entryNames) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
                $archive, (Join-Path $payload ($entryName.Replace('/', '\'))), $entryName, [IO.Compression.CompressionLevel]::Optimal)
        }
    } finally {
        $archive.Dispose()
    }

    # Check what was zipped, not only what was built: every file present, every program this build.
    $archive = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $entries = @{}
        foreach ($entry in $archive.Entries) { $entries[$entry.FullName] = $entry }
        $missing = @($entryNames | Where-Object { -not $entries.ContainsKey($_) })
        if ($missing) { throw "The zip is missing: $($missing -join ', ')." }
        foreach ($name in $exeChecks.Keys) {
            $memory = New-Object IO.MemoryStream
            try {
                $stream = $entries[$name].Open()
                try { $stream.CopyTo($memory) } finally { $stream.Dispose() }
                $entryBytes = $memory.ToArray()
            } finally {
                $memory.Dispose()
            }
            $expectedEntryId = if ($name -eq 'DukkanGamesPort.exe') { $buildId } else { $engineBuildId }
            Assert-BuildId "zipped $name" $entryBytes $expectedEntryId
            if ($name -ne 'DukkanGamesPort.exe') {
                [void](Assert-ShaderAbi "zipped $name" $entryBytes $engineShaderAbi)
            }
            Assert-NoForbiddenImports "zipped $name" $entryBytes
        }
    } finally {
        $archive.Dispose()
    }

    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
    $sumsLines = @("$hash  $zipName")
    if ($EngineOnly -and $sourceZipStage -and $sourceZipName) {
        $sourceHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $sourceZipStage).Hash.ToLowerInvariant()
        $sumsLines += "$sourceHash  $sourceZipName"
    }
    $sums = Join-Path $stage 'SHA256SUMS.txt'
    Set-Content -LiteralPath $sums -Value ($sumsLines -join "`n") -Encoding ascii

    if (Test-Path -LiteralPath $release) { [IO.Directory]::Move($release, $backup) }
    try {
        [IO.Directory]::Move($payload, $release)
    } catch {
        if (Test-Path -LiteralPath $backup) { [IO.Directory]::Move($backup, $release) }
        throw
    }
    Move-Item -LiteralPath $zip -Destination (Join-Path $dist $zipName) -Force
    if ($EngineOnly -and $sourceZipStage -and $sourceZipName) {
        Move-Item -LiteralPath $sourceZipStage -Destination (Join-Path $dist $sourceZipName) -Force
    }
    Move-Item -LiteralPath $sums -Destination (Join-Path $dist 'SHA256SUMS.txt') -Force
} finally {
    $preserveBackup = (Test-Path -LiteralPath $backup) -and -not (Test-Path -LiteralPath $release)
    if ($preserveBackup) {
        Write-Warning "The previous release folder is still at '$backup'."
    } elseif (Test-Path -LiteralPath $stage -PathType Container) {
        $resolvedStage = (Resolve-Path -LiteralPath $stage).ProviderPath
        if ($resolvedStage -eq $stage -and $resolvedStage.StartsWith("$dist\", [StringComparison]::OrdinalIgnoreCase)) {
            Remove-Item -LiteralPath $resolvedStage -Recurse -Force
        }
    }
}

$extraSummary = if ($EngineOnly -and $sourceZipName) { ", $sourceZipName, shaderAbi=$engineShaderAbi" } else { '' }
Write-Host "Wrote $(Join-Path $dist $zipName) and SHA256SUMS.txt: v$version, build $buildId (shaderMode=$shaderMode, $($shaderEntries.Count) shader files$extraSummary)."
