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
The native version (native/, a workspace of its own) is built into <TargetDir>\native.
.PARAMETER PackageName
Output folder and zip base name under dist/. Defaults to dukkangames-port-win64.
.PARAMETER D3D12Core
Microsoft's D3D12Core.dll of the Agility SDK 1.620.2, with its LICENSE.txt beside it. It goes into
native\D3D12 of the package, where the game's program looks for it. Defaults to
TEQUILA_D3D12CORE, target\D3D12\D3D12Core.dll, or read-only G:\GTA 6\Tequila-0.7.1\D3D12\D3D12Core.dll.
.PARAMETER PipelineList
A list of the engine's pipelines for DukkanGamesEngine.exe to carry (apps/larp/src/native/list.rs),
made with "DukkanGamesEngine pipeline-list <file> --carry --from <render.pipelines>". Defaults to
TEQUILA_NATIVE_LIST, read-only G:\GTA 6\BenchPorts\tequila-0.8.1\app\native\render.pipelines, or
read-only G:\GTA 6\Tequila-0.7.1\native\render.pipelines.
.PARAMETER ClassicEngineExe
Path to the built vodka-continued classic compatibility engine (vodka.exe), packaged as
presets/classic-engine/DukkanGamesClassic.exe. Defaults to
C:\DUKKAN\Dukkan-Port-Launcher\vodka-continued\target\release\vodka.exe.
.PARAMETER Lto
How the programs are linked: fat, as every published build is, or thin for faster local iteration.
.PARAMETER SkipBuild
Packages existing builds. Executables must carry a build ID of the current commit.
.PARAMETER AllowDirty
Packages a checkout with uncommitted changes to tracked files (local test builds only).
.PARAMETER IncludeZnver5
Also builds and packages DukkanGamesEngine-znver5.exe (-C target-cpu=znver5).
.EXAMPLE
.\scripts\build-release.ps1 -TargetDir F:\DevCaches\dukkan-port-fat
#>
[CmdletBinding()]
param(
    [string]$TargetDir = $env:CARGO_TARGET_DIR,
    [string]$PackageName = 'dukkangames-port-win64',
    [string]$D3D12Core = $env:TEQUILA_D3D12CORE,
    [string]$PipelineList = $env:TEQUILA_NATIVE_LIST,
    [ValidateSet('fat', 'thin')][string]$Lto = 'fat',
    [string]$PrebuiltEngineExe = '',
    [string]$ClassicEngineExe = '',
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

# Throws unless the executable carries exactly the expected build ID.
function Assert-BuildId([string]$Name, [byte[]]$Bytes, [string]$Expected) {
    $ids = @(Get-BuildIds $Bytes)
    if ($ids.Count -ne 1 -or $ids[0] -ne $Expected) {
        $found = if ($ids.Count) { $ids -join ', ' } else { 'none (a build made outside this script)' }
        throw "$Name has build ID $found, expected $Expected. Refusing to package a stale or foreign build."
    }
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

function Join-RustFlags([string]$Repo, [string[]]$Flags) {
    $user = [Environment]::GetFolderPath('UserProfile')
    $cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $user '.cargo' }
    $rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $user '.rustup' }
    $remap = "--remap-path-prefix=$user=~", "--remap-path-prefix=$Repo=build",
        "--remap-path-prefix=$rustup=rustup", "--remap-path-prefix=$cargo=cargo"
    (@($Flags) + $remap | Where-Object { $_ }) -join [string][char]0x1F
}

$repo = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..')).FullName
$plainPaths = @{ CC_SHELL_ESCAPED_FLAGS = '1'; CFLAGS = "`"/d1trimfile:$repo\`"" }
if (-not $TargetDir) { $TargetDir = Join-Path $repo 'target' }
$TargetDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($TargetDir)
$launcherTargetDir = Join-Path $TargetDir 'launcher'
$znver5TargetDir = Join-Path $TargetDir 'znver5'
$nativeTargetDir = Join-Path $TargetDir 'native'
$targetTriple = 'x86_64-pc-windows-msvc'
$nativeOutput = Join-Path $nativeTargetDir "$targetTriple\release"
$launcherDir = Join-Path $repo 'launcher'

# The commit being released, and a clean checkout so the build matches it.
$commit = (& git -C $repo rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0 -or $commit -notmatch '^[0-9a-f]{40}$') { throw 'Could not read the checkout commit.' }
$dirty = & git -C $repo status --porcelain --untracked-files=no
if ($dirty -and -not $AllowDirty) {
    throw "The checkout has uncommitted changes:`n$($dirty -join "`n")`nCommit them or pass -AllowDirty."
}

# One version everywhere across all 7 version files.
$version = ([regex]::Match((Get-Content -Raw (Join-Path $launcherDir 'src-tauri\Cargo.toml')),
    '(?m)^version\s*=\s*"([^"]+)"')).Groups[1].Value
$lockText = Get-Content -Raw (Join-Path $launcherDir 'src-tauri\Cargo.lock')
$lockMatch = [regex]::Match($lockText, '(?ms)^\[\[package\]\]\s*\r?\nname\s*=\s*"dukkangames-port"\s*\r?\nversion\s*=\s*"([^"]+)"')
$lockVersion = if ($lockMatch.Success) { $lockMatch.Groups[1].Value } else { '' }
$workspaceCargoVersion = ([regex]::Match((Get-Content -Raw (Join-Path $repo 'Cargo.toml')),
    '(?ms)^\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"')).Groups[1].Value
$overlayCargoVersion = ([regex]::Match((Get-Content -Raw (Join-Path $repo 'native\crates\tequila-overlay\Cargo.toml')),
    '(?m)^version\s*=\s*"([^"]+)"')).Groups[1].Value
$versions = [ordered]@{
    'launcher/package.json' = (Get-Content -Raw (Join-Path $launcherDir 'package.json') | ConvertFrom-Json).version
    'launcher/src-tauri/Cargo.toml' = $version
    'launcher/src-tauri/Cargo.lock' = $lockVersion
    'launcher/src-tauri/tauri.conf.json' = (Get-Content -Raw (Join-Path $launcherDir 'src-tauri\tauri.conf.json') | ConvertFrom-Json).version
    'Cargo.toml' = $workspaceCargoVersion
    'native/crates/tequila-overlay/Cargo.toml' = $overlayCargoVersion
    'CHANGELOG.md' = ([regex]::Match((Get-Content -Raw (Join-Path $repo 'CHANGELOG.md')), '(?m)^## v?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)')).Groups[1].Value
}
if (-not $version -or @($versions.Values | Select-Object -Unique).Count -ne 1) {
    throw "Versions disagree: $(($versions.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ', ')."
}

# Resolve D3D12Core.dll (Agility SDK 1.620.2) and optional carried pipeline list.
$d3d12Candidates = @(
    $D3D12Core
    (Join-Path $repo 'target\D3D12\D3D12Core.dll')
    (Join-Path $repo 'D3D12\D3D12Core.dll')
    'G:\GTA 6\Tequila-0.7.1\D3D12\D3D12Core.dll'
) | Where-Object { $_ }
$resolvedD3D12 = $d3d12Candidates |
    ForEach-Object { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($_) } |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
    Select-Object -First 1
if (-not $resolvedD3D12) {
    throw 'Missing D3D12Core.dll. Pass -D3D12Core, set TEQUILA_D3D12CORE, or run scripts\get-runtimes.ps1 -Components D3D12.'
}
$D3D12Core = $resolvedD3D12
$d3d12License = Join-Path (Split-Path -Parent $D3D12Core) 'LICENSE.txt'
if (-not (Test-Path -LiteralPath $d3d12License -PathType Leaf)) {
    throw "Missing '$d3d12License'. Pass -D3D12Core with Agility SDK 1.620.2 D3D12Core.dll and LICENSE.txt beside it."
}
if ((Get-FileHash -LiteralPath $D3D12Core -Algorithm SHA256).Hash -ne '70A6D47D335B4A15180544C01A35B84474522A369DC582D85FE057313A3AEAA0') {
    throw "'$D3D12Core' is not the D3D12Core.dll of Agility SDK 1.620.2 (SHA-256 mismatch)."
}

if (-not $PipelineList) {
    $pipelineCandidates = @(
        (Join-Path $TargetDir 'native-pipelines-v100.pipelines')
        'G:\GTA 6\BenchPorts\tequila-0.8.1\app\native\render.pipelines'
        'G:\GTA 6\Tequila-0.7.1\native\render.pipelines'
    )
    foreach ($candidate in $pipelineCandidates) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            $PipelineList = $candidate
            break
        }
    }
}
if ($PipelineList) {
    $PipelineList = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($PipelineList)
    if (-not (Test-Path -LiteralPath $PipelineList -PathType Leaf)) {
        throw "Missing '$PipelineList' (-PipelineList)."
    }
    $plHeader = New-Object byte[] 8
    $plStream = [IO.File]::OpenRead($PipelineList)
    try { [void]$plStream.Read($plHeader, 0, 8) } finally { $plStream.Dispose() }
    if ([Text.Encoding]::ASCII.GetString($plHeader) -ne 'VICPSOS1') {
        throw "'$PipelineList' does not have the VICPSOS1 pipeline-list magic header."
    }
}

$nativeBuilt = @('tequila_native.dll', 'tequila-native.exe')
$nativeFiles = [ordered]@{
    'native/tequila_native.dll' = Join-Path $nativeOutput 'tequila_native.dll'
    'native/tequila-native.exe' = Join-Path $nativeOutput 'tequila-native.exe'
    'native/D3D12/D3D12Core.dll' = $D3D12Core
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
$classicBuiltExe = Join-Path $TargetDir "$targetTriple\release\DukkanGamesClassic.exe"
$znver5Exe = Join-Path $znver5TargetDir "$targetTriple\release\DukkanGamesEngine.exe"
$launcherExe = Join-Path $launcherTargetDir "$targetTriple\release\DukkanGamesPort.exe"
$engineBuildId = $null

$buildClassicEngine = $false
if (-not $ClassicEngineExe) {
    $ClassicEngineExe = $classicBuiltExe
    $buildClassicEngine = $true
} else {
    $ClassicEngineExe = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ClassicEngineExe)
    if (-not (Test-Path -LiteralPath $ClassicEngineExe -PathType Leaf)) {
        throw "ClassicEngineExe not found at '$ClassicEngineExe'."
    }
}

# Resolve update repository slug for launcher feed and SHA256SUMS.txt header.
$updateRepo = $env:DUKKAN_PORT_UPDATE_REPO
if (-not $updateRepo) { $updateRepo = $env:GITHUB_REPOSITORY }
if (-not $updateRepo -and ((& git -C $repo remote) -contains 'origin')) {
    $origin = & git -C $repo remote get-url origin
    if ($origin -match '^(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)([\w.-]+/[\w.-]+?)(?:\.git)?/?$') {
        $updateRepo = $Matches[1]
    }
}
if (-not $updateRepo) { $updateRepo = 'Lhbsh12/dukkangames-port' }

if ($SkipBuild) {
    $requiredExes = @($exe, $launcherExe, $ClassicEngineExe) + @($nativeFiles.Values)
    if ($IncludeZnver5) { $requiredExes += $znver5Exe }
    foreach ($path in $requiredExes) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "Release artifact missing at '$path'. Run the script without -SkipBuild first."
        }
    }
    $ids = @(Get-BuildIds ([IO.File]::ReadAllBytes($exe)))
    if ($ids.Count -ne 1 -or -not $ids[0].StartsWith($commit.Substring(0, 12) + '-')) {
        throw "'$exe' was not built by this script from commit $($commit.Substring(0, 12)). Run without -SkipBuild."
    }
    $buildId = $ids[0]
    $engineBuildId = $buildId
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

    # pnpm builds the launcher's web UI: check for it (or corepack's) before the long LTO
    # build rather than failing after it (#128).
    $pnpm = @(if (Get-Command pnpm.cmd -ErrorAction SilentlyContinue) {
        'pnpm.cmd'
    } elseif (Get-Command pnpm -ErrorAction SilentlyContinue) {
        'pnpm'
    } elseif (Get-Command corepack -ErrorAction SilentlyContinue) {
        'corepack', 'pnpm'
    } else {
        throw "pnpm not found on PATH, and corepack is unavailable. Install pnpm or run 'corepack enable' before building a release."
    })
    $pnpmArgs = @($pnpm | Select-Object -Skip 1)
    $preference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        & $pnpm[0] @pnpmArgs --version | Out-Null
    } finally {
        $ErrorActionPreference = $preference
    }
    if ($LASTEXITCODE -ne 0) { throw "pnpm failed to start ('$($pnpm -join ' ') --version')." }

    Invoke-Build $launcherDir @{ COREPACK_ENABLE_AUTO_PIN = '0' } { & $pnpm[0] @pnpmArgs install --frozen-lockfile --config.strict-dep-builds=false }
    Invoke-Build $launcherDir @{ COREPACK_ENABLE_AUTO_PIN = '0' } { & $pnpm[0] @pnpmArgs build }

    # Build native/ workspace first (library and tool sequentially so they don't overwrite each other).
    $nativeEnv = @{
        DXC = $dxc
        RUSTFLAGS = $null
        CARGO_ENCODED_RUSTFLAGS = Join-RustFlags $repo @('-C', 'target-cpu=x86-64-v3')
        CARGO_PROFILE_RELEASE_DEBUG = '0'
        CARGO_TARGET_DIR = $nativeTargetDir
        CARGO_PROFILE_RELEASE_LTO = $Lto
        DUKKAN_PORT_BUILD_ID = $buildId
        TEQUILA_BUILD_ID = $buildId
    } + $plainPaths
    if ($Lto -eq 'fat') { $nativeEnv.CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '1' }
    Invoke-Build (Join-Path $repo 'native') $nativeEnv { cargo build --release --locked -p tequila-game --lib --target $targetTriple }
    Invoke-Build (Join-Path $repo 'native') $nativeEnv { cargo build --release --locked -p tequila-game --bin tequila-native --target $targetTriple }
    foreach ($name in $nativeBuilt) {
        if (-not (Test-Path -LiteralPath (Join-Path $nativeOutput $name) -PathType Leaf)) {
            throw "The native build produced no $name in '$nativeOutput'."
        }
    }

    # DukkanGamesEngine.exe: built with native-pack (or reuse a verified v1.0 release binary).
    $engineFlags = Join-RustFlags $repo @('-C', 'target-cpu=x86-64-v3')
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
        New-Item -ItemType Directory -Path (Split-Path -Parent $exe) -Force | Out-Null
        Copy-Item -LiteralPath $PrebuiltEngineExe -Destination $exe -Force
        Write-Host "Reusing verified prebuilt DukkanGamesEngine.exe (build $engineBuildId)"
    } else {
        $engineEnv = $plainPaths + @{
            TEQUILA_NATIVE_DIR = $nativeOutput
            TEQUILA_NATIVE_LIST = $PipelineList
            TEQUILA_NATIVE_D3D12 = $D3D12Core
            DXC = $dxc
            RUSTFLAGS = $null
            CARGO_ENCODED_RUSTFLAGS = $engineFlags
            CARGO_PROFILE_RELEASE_DEBUG = '0'
            CARGO_TARGET_DIR = $TargetDir
            CARGO_PROFILE_RELEASE_LTO = $Lto
            CARGO_PROFILE_RELEASE_CODEGEN_UNITS = if ($Lto -eq 'fat') { '1' } else { '16' }
            DUKKAN_PORT_BUILD_ID = $buildId
        }
        Invoke-Build $repo $engineEnv { cargo build --release --locked -p larp --bin DukkanGamesEngine --features native-pack --target $targetTriple }
    }

    if ($buildClassicEngine) {
        $classicEnv = $plainPaths + @{
            DXC = $dxc
            RUSTFLAGS = $null
            CARGO_ENCODED_RUSTFLAGS = $engineFlags
            CARGO_PROFILE_RELEASE_DEBUG = '0'
            CARGO_TARGET_DIR = $TargetDir
            CARGO_PROFILE_RELEASE_LTO = $Lto
            CARGO_PROFILE_RELEASE_CODEGEN_UNITS = if ($Lto -eq 'fat') { '1' } else { '16' }
            DUKKAN_PORT_BUILD_ID = $buildId
        }
        Invoke-Build $repo $classicEnv { cargo build --release --locked -p larp --bin DukkanGamesClassic --features classic-only --target $targetTriple }
    }

    if ($IncludeZnver5) {
        $znver5Flags = Join-RustFlags $repo @('-C', 'target-cpu=znver5')
        $znver5Env = $plainPaths + @{
            TEQUILA_NATIVE_DIR = $nativeOutput
            TEQUILA_NATIVE_LIST = $PipelineList
            TEQUILA_NATIVE_D3D12 = $D3D12Core
            DXC = $dxc
            RUSTFLAGS = $null
            CARGO_ENCODED_RUSTFLAGS = $znver5Flags
            CARGO_PROFILE_RELEASE_DEBUG = '0'
            CARGO_TARGET_DIR = $znver5TargetDir
            CARGO_PROFILE_RELEASE_LTO = $Lto
            CARGO_PROFILE_RELEASE_CODEGEN_UNITS = if ($Lto -eq 'fat') { '1' } else { '16' }
            DUKKAN_PORT_BUILD_ID = $buildId
        }
        Invoke-Build $repo $znver5Env { cargo build --release --locked -p larp --features native-pack --target $targetTriple }
    }

    Write-Host "DukkanGames Port release feed is $updateRepo"

    # DukkanGamesPort.exe: the Tauri launcher that embeds the web UI built above.
    Invoke-Build (Join-Path $launcherDir 'src-tauri') @{
        RUSTFLAGS = $null
        CARGO_ENCODED_RUSTFLAGS = Join-RustFlags $repo @()
        CARGO_PROFILE_RELEASE_DEBUG = '0'
        CARGO_TARGET_DIR = $launcherTargetDir
        DUKKAN_PORT_UPDATE_REPO = $updateRepo
        DUKKAN_PORT_BUILD_ID = $buildId
    } { cargo build --release --locked --target $targetTriple }
}

$exeBytes = [IO.File]::ReadAllBytes($exe)
Assert-BuildId 'DukkanGamesEngine.exe' $exeBytes $engineBuildId
Assert-NoForbiddenImports 'DukkanGamesEngine.exe' $exeBytes
$classicBytes = [IO.File]::ReadAllBytes($ClassicEngineExe)
$classicIds = @(Get-BuildIds $classicBytes)
if ($classicIds.Count -ne 1) {
    $classicFound = if ($classicIds.Count) { $classicIds -join ', ' } else { 'none (a build made outside this script)' }
    throw "DukkanGamesClassic.exe has build ID $classicFound, expected $buildId."
}
$commitPrefix = $commit.Substring(0, 12) + '-'
if ($buildClassicEngine) {
    $classicBuildId = $buildId
    Assert-BuildId 'DukkanGamesClassic.exe' $classicBytes $classicBuildId
} else {
    if (-not $classicIds[0].StartsWith($commitPrefix)) {
        throw "DukkanGamesClassic.exe has build ID $($classicIds[0]), expected commit $($commit.Substring(0, 12)). Refusing to package a stale or foreign build."
    }
    $classicBuildId = $classicIds[0]
    Assert-BuildId 'DukkanGamesClassic.exe' $classicBytes $classicBuildId
}
Assert-NoForbiddenImports 'DukkanGamesClassic.exe' $classicBytes
$launcherBytes = [IO.File]::ReadAllBytes($launcherExe)
Assert-BuildId 'DukkanGamesPort.exe' $launcherBytes $buildId
Assert-NoForbiddenImports 'DukkanGamesPort.exe' $launcherBytes
if ($IncludeZnver5) {
    $znver5Bytes = [IO.File]::ReadAllBytes($znver5Exe)
    Assert-BuildId 'DukkanGamesEngine-znver5.exe' $znver5Bytes $buildId
    Assert-NoForbiddenImports 'DukkanGamesEngine-znver5.exe' $znver5Bytes
}
$nativeDllText = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($nativeFiles['native/tequila_native.dll']))
if ($nativeDllText.IndexOf($buildId, [StringComparison]::Ordinal) -lt 0) {
    throw "tequila_native.dll is not of build $buildId. Refusing to package a stale or foreign build."
}

# Exclude shaders listed in RETIRED (crates/larp-gpu/src/retired_shaders.rs) so clean installs
# do not ship unused graphics-stage replacements or log "is retired" lines on boot (#227).
$shaderReplaceRs = Get-Content -Raw (Join-Path $repo 'crates\larp-gpu\src\retired_shaders.rs')
$retiredBlocks = [regex]::Matches(($shaderReplaceRs -replace '(?m)//.*$', ''),
    '(?ms)^[ \t]*const RETIRED:\s*&\[&str\]\s*=\s*&\[(.*?)\];')
if ($retiredBlocks.Count -ne 1) { throw 'Expected one RETIRED shader list in retired_shaders.rs.' }
$retiredBlock = $retiredBlocks[0].Groups[1].Value.Trim() -replace ',$', ''
$retiredShaders = @(foreach ($entry in $retiredBlock.Split(',')) {
    if ($entry.Trim() -cnotmatch '^"([0-9a-f]{16}\.(?:compute|pixel|vertex|mesh))"$') {
        throw "Invalid or empty RETIRED shader entry in retired_shaders.rs: '$entry'."
    }
    $Matches[1]
})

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
        $stem = [IO.Path]::GetFileNameWithoutExtension($leaf).ToLowerInvariant()
        if ($retiredShaders -contains $stem) { continue }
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
        Where-Object Extension -In '.hlsl', '.views', '.interface', '.cbvs', '.srvs', '.tsrvs', '.tuavs' |
        Where-Object {
            $stem = [IO.Path]::GetFileNameWithoutExtension($_.Name).ToLowerInvariant()
            $retiredShaders -notcontains $stem
        })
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
    $rawSources = @(Get-ChildItem -LiteralPath (Join-Path $shaderSource 'raw') -File -Filter '*.compute.hlsl' -ErrorAction SilentlyContinue)
    foreach ($source in $rawSources) {
        $name = [IO.Path]::ChangeExtension($source.Name, '.dxil')
        $rawPath = Join-Path $shaderOutput "raw\$name"
        if (-not (Test-Path -LiteralPath $rawPath -PathType Leaf)) { throw "Missing shader output '$rawPath'." }
        $raw = Get-Item -LiteralPath $rawPath
        if ($raw.Length -lt 32 -or $raw.LastWriteTimeUtc -lt $source.LastWriteTimeUtc -or
            ($latestInclude -and $raw.LastWriteTimeUtc -lt $latestInclude.LastWriteTimeUtc)) {
            throw "Shader output '$rawPath' is incomplete or stale. Rebuild before packaging."
        }
    }
    foreach ($sub in $allowedShaderSubdirs) {
        $subDir = Join-Path $shaderOutput ($sub.Replace('/', '\'))
        if (-not (Test-Path -LiteralPath $subDir -PathType Container)) { continue }
        foreach ($subFile in Get-ChildItem -LiteralPath $subDir -File) {
            if ($subFile.Name -notmatch $shaderFileRegex) {
                throw "Unexpected shader artifact '$($subFile.FullName)'."
            }
            $stem = [IO.Path]::GetFileNameWithoutExtension($subFile.Name).ToLowerInvariant()
            if ($retiredShaders -contains $stem) { continue }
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

$rootFiles = @('DukkanGamesEngine.exe', 'DukkanGamesPort.exe', 'LICENSE', 'ATTRIBUTION.md', 'README.md', 'CHANGELOG.md')
if ($IncludeZnver5) { $rootFiles += 'DukkanGamesEngine-znver5.exe' }

$subfolders = [ordered]@{
    'scripts' = '^get-runtimes\.ps1$'
    'licenses' = '^(D3D12MA-(LICENSE|NOTICES)|VI-Ultrawide-CREDITS|(D3D12|libdeflate|opus|RenoDX|faster-startup)-LICENSE|THIRD-PARTY)\.txt$'
    'native' = '^(tequila_native\.dll|tequila-native\.exe)$'
    'presets' = '^$'
}
if ($shaderMode -ne 'native') {
    $subfolders['shader-replace'] = $shaderFileRegex
}

$copies = [ordered]@{
    'licenses/THIRD-PARTY.txt' = 'packaging\frontier-launcher\THIRD-PARTY.txt'
    'licenses/Vodka-Continued-GPL-3.0.txt' = 'licenses\Vodka-Continued-GPL-3.0.txt'
    'LICENSE' = 'LICENSE'
    'ATTRIBUTION.md' = 'ATTRIBUTION.md'
    'README.md' = 'README.md'
    'CHANGELOG.md' = 'CHANGELOG.md'
    'scripts/get-runtimes.ps1' = 'scripts\get-runtimes.ps1'
    'licenses/D3D12MA-LICENSE.txt' = 'crates\larp-gpu\d3d12ma\LICENSE.txt'
    'licenses/D3D12MA-NOTICES.txt' = 'crates\larp-gpu\d3d12ma\NOTICES.txt'
    'licenses/VI-Ultrawide-CREDITS.txt' = 'crates\larp-ultrawide\CREDITS.txt'
    'licenses/libdeflate-LICENSE.txt' = 'native\third-party\libdeflate-1.27\COPYING'
    'licenses/opus-LICENSE.txt' = 'native\third-party\opus-1.5.2\COPYING'
    'licenses/RenoDX-LICENSE.txt' = 'third-party\renodx\LICENSE'
    'licenses/faster-startup-LICENSE.txt' = 'native\third-party\faster-startup\LICENSE'
}

$requiredStandardModFiles = @(
    'xinput1_4.dll'
    'vise-menu.asi'
    'MangoMenu.asi'
    'companions/vise-host/ViceHook.dll'
    'companions/vise-host/vise_core.dll'
    'companions/vise-host/vise-bundle.json'
    'companions/vise-host/vise.ini'
    'companions/vise-host/profiles/1.0.2.1.json'
    'companions/vise-host/profiles/natives.1.0.2.1.json'
    'companions/vise-menu/locales/ar.json'
    'companions/mango-menu/MangoMenu/locales/en-US.ini'
    'companions/mango-menu/MangoMenu/locales/ar-SA.ini'
    'companions/vise-menu/vise-menu-settings.json'
    'companions/mango-menu/MangoMenu/settings.ini'
)
$requiredStandardModLicenses = @(
    'MangoMenu-MIT.txt'
    'ViceHook-MIT.txt'
    'VISE-MIT.txt'
)

$standardModsSource = Join-Path $repo 'presets\standard-mods'
if (-not (Test-Path -LiteralPath $standardModsSource -PathType Container)) {
    throw "Required standard-mods directory missing at '$standardModsSource'."
}
if (-not $AllowDirty) {
    $untrackedPresets = @(& git -C $repo ls-files --others --exclude-standard -- presets/standard-mods)
    if ($untrackedPresets.Count -gt 0) {
        throw "Untracked stray file(s) inside presets/standard-mods: $($untrackedPresets -join ', '). Remove or commit them before packaging."
    }
}
$standardModFiles = @()
$standardModsRoot = $standardModsSource.TrimEnd('\', '/')
foreach ($file in Get-ChildItem -LiteralPath $standardModsRoot -File -Recurse -Force) {
    if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Unexpected reparse point in standard-mods source: '$($file.FullName)'."
    }
    $rel = $file.FullName.Substring($standardModsRoot.Length + 1).Replace('\', '/')
    $copies["presets/standard-mods/$rel"] = "presets\standard-mods\$($rel.Replace('/', '\'))"
    $standardModFiles += $rel
}
$missingStandardMods = @($requiredStandardModFiles | Where-Object { $_ -notin $standardModFiles })
if ($missingStandardMods.Count -gt 0) {
    throw "Missing required standard-mods file(s) in '$standardModsSource': $($missingStandardMods -join ', ')."
}

$standardModLicensesSource = Join-Path $repo 'licenses\standard-mods'
if (-not (Test-Path -LiteralPath $standardModLicensesSource -PathType Container)) {
    throw "Required standard-mods licenses directory missing at '$standardModLicensesSource'."
}
$standardModLicenseFiles = @()
$standardModLicensePattern = @()
foreach ($file in Get-ChildItem -LiteralPath $standardModLicensesSource -File -Force) {
    if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Unexpected reparse point in standard-mods licenses source: '$($file.FullName)'."
    }
    $copies["licenses/$($file.Name)"] = "licenses\standard-mods\$($file.Name)"
    $standardModLicenseFiles += $file.Name
    $standardModLicensePattern += [regex]::Escape($file.Name)
}
$missingStandardLicenses = @($requiredStandardModLicenses | Where-Object { $_ -notin $standardModLicenseFiles })
if ($missingStandardLicenses.Count -gt 0) {
    throw "Missing required standard-mods license file(s) in '$standardModLicensesSource': $($missingStandardLicenses -join ', ')."
}
$expectedNativeControlsDllHash = '90c9a640b6867d6d540005eff1f1eb9a8ce1546ccc3575fcec2705a3240c1a5c'
$nativeControlsFiles = @(
    @{ Zip = 'presets/native-controls/native_input.dll'; Repo = 'presets\native-controls\native_input.dll'; Sha256 = $expectedNativeControlsDllHash }
    @{ Zip = 'presets/native-controls/native-input.default.ini'; Repo = 'presets\native-controls\native-input.default.ini'; Sha256 = $null }
    @{ Zip = 'presets/native-controls/native-bindings.default.ini'; Repo = 'presets\native-controls\native-bindings.default.ini'; Sha256 = $null }
    @{ Zip = 'licenses/JF-PC-Native-Controls-GPL-3.0.txt'; Repo = 'licenses\JF-PC-Native-Controls-GPL-3.0.txt'; Sha256 = $null }
)
$nativeControlsPresetNames = @('native_input.dll', 'native-input.default.ini', 'native-bindings.default.ini')
$nativeControlsLicenseName = 'JF-PC-Native-Controls-GPL-3.0.txt'
foreach ($ncFile in $nativeControlsFiles) {
    $ncSrcPath = Join-Path $repo $ncFile.Repo
    if (-not (Test-Path -LiteralPath $ncSrcPath -PathType Leaf)) {
        throw "Required native-controls file missing at '$ncSrcPath'."
    }
    $ncSrcItem = Get-Item -LiteralPath $ncSrcPath -Force
    if (($ncSrcItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $ncSrcItem.Length -le 0) {
        throw "Invalid or empty native-controls file at '$ncSrcPath'."
    }
    if ($ncFile.Sha256) {
        $ncActualHash = (Get-FileHash -LiteralPath $ncSrcPath -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($ncActualHash -ne $ncFile.Sha256) {
            throw "SHA-256 mismatch for '$ncSrcPath': expected $($ncFile.Sha256), got $ncActualHash."
        }
    }
    $copies[$ncFile.Zip] = $ncFile.Repo
}
$vodkaLicenseName = 'Vodka-Continued-GPL-3.0.txt'
$vodkaLicensePath = Join-Path $repo "licenses\$vodkaLicenseName"
if (-not (Test-Path -LiteralPath $vodkaLicensePath -PathType Leaf)) {
    throw "Required classic engine license file missing at '$vodkaLicensePath'."
}
$standardModLicensePattern += [regex]::Escape($nativeControlsLicenseName)
$standardModLicensePattern += [regex]::Escape($vodkaLicenseName)

if ($standardModLicensePattern.Count -gt 0) {
    $subfolders['licenses'] = "^(?:D3D12MA-(?:LICENSE|NOTICES)|VI-Ultrawide-CREDITS|(?:D3D12|libdeflate|opus|RenoDX|faster-startup)-LICENSE|THIRD-PARTY)\.txt$|^($($standardModLicensePattern -join '|'))$"
}

$classicEngineEntry = 'presets/classic-engine/DukkanGamesClassic.exe'
$classicShaderCandidates = @(
    (Join-Path $TargetDir 'shader-replace')
    (Join-Path (Split-Path -Parent (Split-Path -Parent (Split-Path -Parent $ClassicEngineExe))) 'shader-replace')
    (Join-Path (Split-Path -Parent $ClassicEngineExe) 'presets\classic-engine\shader-replace')
    (Join-Path (Split-Path -Parent $ClassicEngineExe) 'shader-replace')
)
$classicShaderRoot = $classicShaderCandidates | Where-Object { Test-Path -LiteralPath $_ -PathType Container } | Select-Object -First 1
if (-not $classicShaderRoot) {
    throw "Required Classic shader-replace directory missing (checked: $($classicShaderCandidates -join ', '))."
}
$classicShaderEntries = @()
$classicShaderPrefix = $classicShaderRoot.TrimEnd('\', '/')
foreach ($csFile in Get-ChildItem -LiteralPath $classicShaderPrefix -File -Recurse -Force) {
    if ($csFile.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Unexpected reparse point in Classic shader-replace: '$($csFile.FullName)'."
    }
    $csStem = [IO.Path]::GetFileNameWithoutExtension($csFile.Name).ToLowerInvariant()
    if ($retiredShaders -contains $csStem) { continue }
    $csRel = $csFile.FullName.Substring($classicShaderPrefix.Length + 1).Replace('\', '/')
    $classicShaderEntries += [pscustomobject]@{
        File = $csFile
        Zip = "presets/classic-engine/shader-replace/$csRel"
    }
}
if ($classicShaderEntries.Count -eq 0) {
    throw "Required Classic shader-replace directory '$classicShaderRoot' is empty."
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
                    if ($entry.PSIsContainer -and $entry.Name -eq 'standard-mods') {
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
                    if ($entry.PSIsContainer -and $entry.Name -eq 'native-controls') {
                        foreach ($ncEntry in Get-ChildItem -LiteralPath $entry.FullName -Force) {
                            if ($ncEntry.PSIsContainer -or ($ncEntry.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                                ($ncEntry.Name -notin $nativeControlsPresetNames)) {
                                throw "Move '$($ncEntry.FullName)' out of the release folder before rebuilding."
                            }
                        }
                        continue
                    }
                    if ($entry.PSIsContainer -and $entry.Name -eq 'classic-engine') {
                        foreach ($ceEntry in Get-ChildItem -LiteralPath $entry.FullName -Force) {
                            if ($ceEntry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                                throw "Move '$($ceEntry.FullName)' out of the release folder before rebuilding."
                            }
                            if ($ceEntry.PSIsContainer -and $ceEntry.Name -eq 'shader-replace') {
                                continue
                            }
                            if ($ceEntry.PSIsContainer -or $ceEntry.Name -ne 'DukkanGamesClassic.exe') {
                                throw "Move '$($ceEntry.FullName)' out of the release folder before rebuilding."
                            }
                        }
                        continue
                    }
                    throw "Move '$($entry.FullName)' out of the release folder before rebuilding."
                }
                continue
            }
            if ($item.Name -eq 'native') {
                foreach ($entry in Get-ChildItem -LiteralPath $item.FullName -Force) {
                    if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                        throw "Move '$($entry.FullName)' out of the release folder before rebuilding."
                    }
                    if ($entry.PSIsContainer -and $entry.Name -eq 'D3D12') {
                        foreach ($runtime in Get-ChildItem -LiteralPath $entry.FullName -Force) {
                            if ($runtime.PSIsContainer -or ($runtime.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                                $runtime.Name -ne 'D3D12Core.dll') {
                                throw "Move '$($runtime.FullName)' out of the release folder before rebuilding."
                            }
                        }
                        continue
                    }
                    if ($entry.PSIsContainer -or $entry.Name -notmatch $subfolders['native']) {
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
    Copy-Item -LiteralPath $launcherExe -Destination (Join-Path $payload 'DukkanGamesPort.exe')
    foreach ($name in $copies.Keys) {
        $dest = Join-Path $payload ($name.Replace('/', '\'))
        New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
        Copy-Item -LiteralPath (Join-Path $repo $copies[$name]) -Destination $dest
    }
    $d3d12LicenseDest = Join-Path $payload 'licenses\D3D12-LICENSE.txt'
    New-Item -ItemType Directory -Path (Split-Path -Parent $d3d12LicenseDest) -Force | Out-Null
    Copy-Item -LiteralPath $d3d12License -Destination $d3d12LicenseDest
    $classicEngineDest = Join-Path $payload ($classicEngineEntry.Replace('/', '\'))
    New-Item -ItemType Directory -Path (Split-Path -Parent $classicEngineDest) -Force | Out-Null
    Copy-Item -LiteralPath $ClassicEngineExe -Destination $classicEngineDest
    foreach ($csEntry in $classicShaderEntries) {
        $csDest = Join-Path $payload ($csEntry.Zip.Replace('/', '\'))
        New-Item -ItemType Directory -Path (Split-Path -Parent $csDest) -Force | Out-Null
        Copy-Item -LiteralPath $csEntry.File.FullName -Destination $csDest
    }
    New-Item -ItemType Directory -Path (Join-Path $payload 'native\D3D12') -Force | Out-Null
    foreach ($name in $nativeFiles.Keys) {
        $nativeDest = Join-Path $payload ($name.Replace('/', '\'))
        New-Item -ItemType Directory -Path (Split-Path -Parent $nativeDest) -Force | Out-Null
        Copy-Item -LiteralPath $nativeFiles[$name] -Destination $nativeDest
    }
    foreach ($entry in $shaderEntries) {
        $dest = Join-Path $payload ("shader-replace/$($entry.Rel)".Replace('/', '\'))
        New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
        Copy-Item -LiteralPath $entry.File.FullName -Destination $dest
    }

    $requiredZipEntries = @($requiredStandardModFiles | ForEach-Object { "presets/standard-mods/$_" }) +
        @($requiredStandardModLicenses | ForEach-Object { "licenses/$_" }) +
        @($nativeControlsFiles | ForEach-Object { $_.Zip }) +
        @($classicEngineEntry, "licenses/$vodkaLicenseName")
    foreach ($reqEntry in $requiredZipEntries) {
        $reqPath = Join-Path $payload ($reqEntry.Replace('/', '\'))
        if (-not (Test-Path -LiteralPath $reqPath -PathType Leaf)) {
            throw "Staged release payload is missing required file '$reqEntry'."
        }
        $reqItem = Get-Item -LiteralPath $reqPath -Force
        if (($reqItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $reqItem.Length -le 0) {
            throw "Staged release payload has invalid or empty required file '$reqEntry'."
        }
    }

    Add-Type -AssemblyName System.IO.Compression
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = Join-Path $stage $zipName
    $exeChecks = [ordered]@{
        'DukkanGamesEngine.exe' = 'DukkanGamesEngine.exe'
        'DukkanGamesPort.exe' = 'DukkanGamesPort.exe'
    }
    if ($IncludeZnver5) {
        $exeChecks['DukkanGamesEngine-znver5.exe'] = 'DukkanGamesEngine-znver5.exe'
    }
    $entryNames = @($exeChecks.Keys) + @($classicEngineEntry) + @($classicShaderEntries | ForEach-Object { $_.Zip }) + @($nativeFiles.Keys) + @($copies.Keys) + @('licenses/D3D12-LICENSE.txt') +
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
        $missingRequiredZip = @($requiredZipEntries | Where-Object {
            -not $entries.ContainsKey($_) -or $entries[$_].Length -le 0
        })
        if ($missingRequiredZip) {
            throw "The zip is missing or has empty required standard-mods/license entry: $($missingRequiredZip -join ', ')."
        }
        foreach ($name in $nativeFiles.Keys) {
            $stream = $entries[$name].Open()
            try { $actual = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
            finally { $stream.Dispose() }
            if ($actual -ne (Get-FileHash -LiteralPath $nativeFiles[$name] -Algorithm SHA256).Hash) {
                throw "Zipped $name differs from its build output."
            }
        }
        $ncStream = $entries['presets/native-controls/native_input.dll'].Open()
        try { $ncZipHash = (Get-FileHash -InputStream $ncStream -Algorithm SHA256).Hash.ToLowerInvariant() }
        finally { $ncStream.Dispose() }
        if ($ncZipHash -ne $expectedNativeControlsDllHash) {
            throw "Zipped presets/native-controls/native_input.dll SHA-256 mismatch: expected $expectedNativeControlsDllHash, got $ncZipHash."
        }
        foreach ($name in @($exeChecks.Keys) + @($classicEngineEntry)) {
            $memory = New-Object IO.MemoryStream
            try {
                $stream = $entries[$name].Open()
                try { $stream.CopyTo($memory) } finally { $stream.Dispose() }
                $entryBytes = $memory.ToArray()
            } finally {
                $memory.Dispose()
            }
            $expectedEntryId = if ($name -eq 'DukkanGamesPort.exe') {
                $buildId
            } elseif ($name -eq $classicEngineEntry) {
                $classicBuildId
            } else {
                $engineBuildId
            }
            Assert-BuildId "zipped $name" $entryBytes $expectedEntryId
            Assert-NoForbiddenImports "zipped $name" $entryBytes
        }
    } finally {
        $archive.Dispose()
    }

    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash.ToLowerInvariant()
    $sums = Join-Path $stage 'SHA256SUMS.txt'
    $sumLines = @(
        "# DukkanGames Port $updateRepo v$version"
        "$hash  $zipName"
    )
    Set-Content -LiteralPath $sums -Value $sumLines -Encoding ascii

    if (Test-Path -LiteralPath $release) { [IO.Directory]::Move($release, $backup) }
    try {
        [IO.Directory]::Move($payload, $release)
    } catch {
        if (Test-Path -LiteralPath $backup) { [IO.Directory]::Move($backup, $release) }
        throw
    }
    Move-Item -LiteralPath $zip -Destination (Join-Path $dist $zipName) -Force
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

$ltoNote = if ($Lto -ne 'fat' -and -not $SkipBuild) { " Linked with $Lto LTO: for local tests only." } else { '' }
$listNote = if ($SkipBuild) { '' } elseif ($PipelineList) { ' DukkanGamesEngine.exe carries a pipeline list.' } else { ' DukkanGamesEngine.exe carries no pipeline list (-PipelineList).' }
Write-Host "Wrote $(Join-Path $dist $zipName) and SHA256SUMS.txt: v$version, build $buildId (shaderMode=$shaderMode, $($shaderEntries.Count) shader files).$ltoNote$listNote"
