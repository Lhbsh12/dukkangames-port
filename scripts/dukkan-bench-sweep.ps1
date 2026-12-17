#Requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$EngineExe,

    [Parameter(Mandatory = $true)]
    [string]$GameExe,

    [Parameter(Mandatory = $true)]
    [string]$SaveSnapshotDir,

    [Parameter(Mandatory = $true)]
    [string]$WarmCacheDir,

    [string]$InputScript = '',

    [string]$ShaderReplaceDir = '',

    [ValidateRange(15, 3600)]
    [int]$DurationSeconds = 110,

    [ValidateRange(0, 65536)]
    [int]$CardBudgetMb = 0,

    [ValidateSet('borderless', 'windowed')]
    [string]$DisplayMode = 'borderless',

    [string]$OutRoot = "$env:TEMP\dukkan-bench-v080",

    [string[]]$Only = @(),

    [switch]$IsolateCachePerRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

$ManagedEnvVars = @(
    'LARP_GAME_DIR',
    'LARP_DATA_DIR',
    'LARP_CACHE_DIR',
    'LARP_SHADER_REPLACE',
    'LARP_NO_MODS',
    'LARP_LANGUAGE',
    'LARP_RESOLUTION',
    'LARP_DLSS_PRESET',
    'LARP_DLSS_INT8',
    'LARP_DLSS_INT8_DIR',
    'LARP_DLSS_PATH',
    'LARP_FSR_PATH',
    'LARP_XESS_PATH',
    'LARP_STREAMLINE_DIR',
    'LARP_FRAME_GENERATOR',
    'LARP_FG_BACKEND',
    'LARP_XESS_FG',
    'LARP_RT',
    'LARP_HDR',
    'LARP_DISPLAY_MODE',
    'LARP_RAIN_FIX',
    'LARP_XESS_LOG',
    'LARP_INPUT_SCRIPT',
    'LARP_BENCH_LOCK_PHYSICAL_INPUT',
    'LARP_FRAME_TIMES',
    'LARP_CAPTURE',
    'LARP_CAPTURE_FRAMES'
)

function Resolve-RequiredPath {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][ValidateSet('Leaf', 'Container')][string]$PathType,
        [Parameter(Mandatory = $true)][string]$Label
    )
    if (-not (Test-Path -LiteralPath $Path -PathType $PathType)) {
        throw "$Label not found ($PathType): $Path"
    }
    return (Resolve-Path -LiteralPath $Path).ProviderPath
}

function Resolve-FirstExistingDir {
    param(
        [Parameter(Mandatory = $true)][string]$BaseDir,
        [Parameter(Mandatory = $true)][hashtable[]]$Checks,
        [AllowNull()][string]$Fallback = $null
    )
    foreach ($check in $Checks) {
        $dir = Join-Path $BaseDir $check.RelDir
        $marker = Join-Path $dir $check.MarkerFile
        if (Test-Path -LiteralPath $marker -PathType Leaf) {
            return (Resolve-Path -LiteralPath $dir).ProviderPath
        }
    }
    if (-not [string]::IsNullOrWhiteSpace($Fallback)) {
        return $Fallback
    }
    return $null
}

function Clear-ReadOnlyRecursive {
    param([Parameter(Mandatory = $true)][string]$TargetDir)
    $entries = @(Get-ChildItem -LiteralPath $TargetDir -Recurse -Force -ErrorAction SilentlyContinue)
    foreach ($entry in $entries) {
        if (($entry.Attributes -band [System.IO.FileAttributes]::ReadOnly) -ne 0) {
            $newAttrs = $entry.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)
            if ($newAttrs -eq 0) {
                $newAttrs = [System.IO.FileAttributes]::Normal
            }
            $entry.Attributes = $newAttrs
        }
    }
}

function Reset-Directory {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (Test-Path -LiteralPath $Path) {
        Clear-ReadOnlyRecursive -TargetDir $Path
        Remove-Item -LiteralPath $Path -Recurse -Force
    }
    $null = New-Item -ItemType Directory -Path $Path -Force
}

function Copy-DirectoryContents {
    param(
        [Parameter(Mandatory = $true)][string]$SourceDir,
        [Parameter(Mandatory = $true)][string]$DestDir
    )
    $items = @(Get-ChildItem -LiteralPath $SourceDir -Force)
    foreach ($item in $items) {
        Copy-Item -LiteralPath $item.FullName -Destination $DestDir -Recurse -Force
    }
    Clear-ReadOnlyRecursive -TargetDir $DestDir
}

function Set-ProcessEnvVar {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [AllowNull()][AllowEmptyString()][string]$Value
    )
    if ([string]::IsNullOrEmpty($Value)) {
        [System.Environment]::SetEnvironmentVariable($Name, $null, 'Process')
    } else {
        [System.Environment]::SetEnvironmentVariable($Name, $Value, 'Process')
    }
}

function Write-SettingsIni {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][hashtable]$Case
    )
    $lines = New-Object 'System.Collections.Generic.List[string]'
    $lines.Add('[picture]')
    $lines.Add("upscaler = $($Case.Upscaler)")
    $lines.Add("upscaler_mode = $($Case.UpscalerMode)")
    $lines.Add("upscaler_sharpening = $($Case.Sharpening)")
    $lines.Add("frame_generation = $($Case.FrameGeneration)")
    $lines.Add("frame_generator = $($Case.FrameGenerator)")
    $lines.Add("reflex = $($Case.Reflex)")
    $lines.Add("draw_scale = $($Case.DrawScale)")
    if ($Case.CrowdDensity -ne 'default') {
        $lines.Add("crowd_density = $($Case.CrowdDensity)")
    }
    if ($Case.TrafficDensity -ne 'default') {
        $lines.Add("traffic_density = $($Case.TrafficDensity)")
    }
    if ($Case.FrameRate -ne 'default') {
        $lines.Add("frame_rate = $($Case.FrameRate)")
    }
    if ($Case.TextureDetail -ne 'default') {
        $lines.Add("texture_detail = $($Case.TextureDetail)")
    }
    $lines.Add('motion_blur = off')
    $lines.Add('rain_fix = on')

    $hasUntested = ($null -ne $Case.SmallCullThreshold) -or ($null -ne $Case.LightingQuality)
    if ($hasUntested) {
        $lines.Add('')
        $lines.Add('[untested]')
        if ($null -ne $Case.SmallCullThreshold) {
            $lines.Add("small_cull_threshold = $($Case.SmallCullThreshold)")
        }
        if ($null -ne $Case.LightingQuality) {
            $lines.Add("lighting_quality = $($Case.LightingQuality)")
        }
    }

    $content = [string]::Join("`r`n", $lines.ToArray()) + "`r`n"
    [System.IO.File]::WriteAllText($Path, $content, $Utf8NoBom)
}

function New-BenchCase {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        [Parameter(Mandatory = $true)][string]$Stage,
        [ValidateSet('series-s', 'series-x')][string]$Console = 'series-s',
        [string]$Upscaler = 'dlss',
        [string]$UpscalerMode = 'balanced',
        [string]$Sharpening = '0.2',
        [string]$FrameGeneration = '2x',
        [string]$FrameGenerator = 'xess',
        [string]$Reflex = 'on',
        [string]$DrawScale = '100%',
        [string]$CrowdDensity = 'default',
        [string]$TrafficDensity = 'default',
        [string]$FrameRate = '30',
        [string]$TextureDetail = 'default',
        [AllowNull()]$SmallCullThreshold = $null,
        [AllowNull()]$LightingQuality = $null,
        [AllowNull()][string]$Language = 'en',
        [AllowNull()][string]$DlssPreset = 'M',
        [AllowNull()][string]$DlssInt8 = 'off',
        [AllowNull()][string]$XessFg = '2'
    )
    return @{
        Name               = $Name
        Stage              = $Stage
        Console            = $Console
        Upscaler           = $Upscaler
        UpscalerMode       = $UpscalerMode
        Sharpening         = $Sharpening
        FrameGeneration    = $FrameGeneration
        FrameGenerator     = $FrameGenerator
        Reflex             = $Reflex
        DrawScale          = $DrawScale
        CrowdDensity       = $CrowdDensity
        TrafficDensity     = $TrafficDensity
        FrameRate          = $FrameRate
        TextureDetail      = $TextureDetail
        SmallCullThreshold = $SmallCullThreshold
        LightingQuality    = $LightingQuality
        Language           = $Language
        DlssPreset         = $DlssPreset
        DlssInt8           = $DlssInt8
        XessFg             = $XessFg
    }
}

$EngineExeResolved = Resolve-RequiredPath -Path $EngineExe -PathType Leaf -Label 'EngineExe'
$GameExeResolved = Resolve-RequiredPath -Path $GameExe -PathType Leaf -Label 'GameExe'
$SaveSnapshotResolved = Resolve-RequiredPath -Path $SaveSnapshotDir -PathType Container -Label 'SaveSnapshotDir'
$WarmCacheResolved = Resolve-RequiredPath -Path $WarmCacheDir -PathType Container -Label 'WarmCacheDir'

$EngineDir = Split-Path -Parent $EngineExeResolved
$GameDir = Split-Path -Parent $GameExeResolved

$ShaderReplaceResolved = '0'
if (-not [string]::IsNullOrWhiteSpace($ShaderReplaceDir)) {
    $ShaderReplaceResolved = Resolve-RequiredPath -Path $ShaderReplaceDir -PathType Container -Label 'ShaderReplaceDir'
}

if (-not (Test-Path -LiteralPath $OutRoot -PathType Container)) {
    $null = New-Item -ItemType Directory -Path $OutRoot -Force
}
$OutRootResolved = (Resolve-Path -LiteralPath $OutRoot).ProviderPath

if ([string]::IsNullOrWhiteSpace($InputScript)) {
    $InputScriptResolved = Join-Path $OutRootResolved 'bench-walk.txt'
    $defaultWalk = @(
        '15s press A 250',
        '20s press A 250',
        '25s press A 250',
        '30s press A 250',
        '35s press A 250',
        '40s press A 250',
        '45s press A 250',
        '50s press A 250',
        '55s press A 250',
        '60s press A 250',
        '65s press A 250',
        '70s press A 250',
        '75s press A 250',
        '80s press A 250',
        '85s press A 250',
        '90s press A 250',
        '95s stick l 0 1',
        '105s stick r 0.55 0',
        '110s stick r 0 0',
        '115s stick l -0.4 0.9',
        '125s stick l 0 0'
    ) -join "`r`n"
    [System.IO.File]::WriteAllText($InputScriptResolved, $defaultWalk + "`r`n", $Utf8NoBom)
    Write-Host "[init] Created deterministic menu+walk input script: $InputScriptResolved"
} else {
    $InputScriptResolved = Resolve-RequiredPath -Path $InputScript -PathType Leaf -Label 'InputScript'
}

$SharedCacheDir = $null
if (-not $IsolateCachePerRun) {
    $SharedCacheDir = Join-Path $OutRootResolved 'shared-cache-v06'
    if (-not (Test-Path -LiteralPath $SharedCacheDir -PathType Container)) {
        Write-Host "[init] Cloning warm shader cache once to $SharedCacheDir ..."
        $null = New-Item -ItemType Directory -Path $SharedCacheDir -Force
        Copy-DirectoryContents -SourceDir $WarmCacheResolved -DestDir $SharedCacheDir
    }
}

# Stage A-D hardware-tier matrix (12 deterministic cases on read-only snapshot + 1920x1080).
$AllCases = @(
    # Stage A: Dukkan Enhanced & Smooth tier (low stutter / minimum hitching / 6 GB VRAM)
    (New-BenchCase -Name 'enhanced_6gb_k_70_tex1_xefg' -Stage 'A' -UpscalerMode 'performance' -DlssPreset 'K' -DlssInt8 'off' -FrameGeneration '2x'  -FrameGenerator 'xess' -XessFg '2' -DrawScale '70%' -CrowdDensity '65%' -TrafficDensity '65%' -TextureDetail '1 level down' -SmallCullThreshold 2),
    (New-BenchCase -Name 'enhanced_8gb_k_80_xefg'      -Stage 'A' -UpscalerMode 'balanced'    -DlssPreset 'K' -DlssInt8 'off' -FrameGeneration '2x'  -FrameGenerator 'xess' -XessFg '2' -DrawScale '80%' -CrowdDensity '75%' -TrafficDensity '75%' -SmallCullThreshold 2),
    (New-BenchCase -Name 'vram_6gb_1080p'              -Stage 'A' -UpscalerMode 'performance' -DlssPreset 'K' -DlssInt8 'off' -FrameGeneration 'off' -FrameGenerator 'xess' -XessFg $null -DrawScale '70%' -CrowdDensity '65%' -TrafficDensity '65%' -TextureDetail '1 level down' -SmallCullThreshold 2),
    (New-BenchCase -Name 'smooth_k_80_xefg'            -Stage 'A' -UpscalerMode 'performance' -DlssPreset 'K' -DlssInt8 'off' -FrameGeneration '2x'  -FrameGenerator 'xess' -XessFg '2' -DrawScale '80%' -CrowdDensity '75%' -TrafficDensity '75%'),
    (New-BenchCase -Name 'smooth_k_90_cull2_xefg'      -Stage 'A' -UpscalerMode 'performance' -DlssPreset 'K' -DlssInt8 'off' -FrameGeneration '2x'  -FrameGenerator 'xess' -XessFg '2' -DrawScale '90%' -CrowdDensity '75%' -TrafficDensity '75%' -SmallCullThreshold 2),

    # Stage B: Balanced tier (crisp visuals + smooth frame pacing)
    (New-BenchCase -Name 'bal_m_int8_100_xefg'    -Stage 'B' -UpscalerMode 'balanced'    -DlssPreset 'M' -DlssInt8 'm-int8' -FrameGeneration '2x'  -FrameGenerator 'xess' -XessFg '2' -DrawScale '100%'),
    (New-BenchCase -Name 'bal_k_90_cull2_xefg'    -Stage 'B' -UpscalerMode 'balanced'    -DlssPreset 'K' -DlssInt8 'off'    -FrameGeneration '2x'  -FrameGenerator 'xess' -XessFg '2' -DrawScale '90%'  -CrowdDensity '85%' -TrafficDensity '85%' -SmallCullThreshold 2),
    (New-BenchCase -Name 'bal_m_100_dlssfg'       -Stage 'B' -UpscalerMode 'balanced'    -DlssPreset 'M' -DlssInt8 'm-int8' -FrameGeneration '2x'  -FrameGenerator 'dlss' -XessFg $null -DrawScale '100%'),
    (New-BenchCase -Name 'bal_m_100_fgoff'        -Stage 'B' -UpscalerMode 'balanced'    -DlssPreset 'M' -DlssInt8 'm-int8' -FrameGeneration 'off' -FrameGenerator 'xess' -XessFg $null -DrawScale '100%'),

    # Stage C: Quality tier (maximum clarity)
    (New-BenchCase -Name 'qual_l_int8_100_xefg'   -Stage 'C' -UpscalerMode 'quality'     -Sharpening '0.3' -DlssPreset 'L' -DlssInt8 'l-int8' -FrameGeneration '2x' -FrameGenerator 'xess' -XessFg '2' -DrawScale '100%' -FrameRate 'default'),
    (New-BenchCase -Name 'qual_l_90_cull2_xefg'   -Stage 'C' -UpscalerMode 'quality'     -Sharpening '0.3' -DlssPreset 'L' -DlssInt8 'l-int8' -FrameGeneration '2x' -FrameGenerator 'xess' -XessFg '2' -DrawScale '90%'  -SmallCullThreshold 2),

    # Stage D: Non-DLSS / XeSS baseline parity
    (New-BenchCase -Name 'bal_xess_100_xefg'      -Stage 'D' -Upscaler 'xess' -UpscalerMode 'balanced' -DlssPreset $null -DlssInt8 'off' -FrameGeneration '2x' -FrameGenerator 'xess' -XessFg '2' -DrawScale '100%')
)

$OnlySet = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)
foreach ($entry in $Only) {
    if ($null -eq $entry) { continue }
    foreach ($part in ($entry -split ',')) {
        $trimmed = $part.Trim()
        if ($trimmed.Length -gt 0) {
            $null = $OnlySet.Add($trimmed)
        }
    }
}

if ($OnlySet.Count -gt 0) {
    $ValidNames = @($AllCases | ForEach-Object { $_.Name })
    $Unknown = @()
    foreach ($name in $OnlySet) {
        if ($ValidNames -notcontains $name) {
            $Unknown += $name
        }
    }
    if ($Unknown.Count -gt 0) {
        throw "Unknown case(s) in -Only: $($Unknown -join ', '). Valid: $($ValidNames -join ', ')"
    }
    $SelectedCases = @($AllCases | Where-Object { $OnlySet.Contains($_.Name) })
} else {
    $SelectedCases = $AllCases
}

$OriginalEnv = @{}
foreach ($key in $ManagedEnvVars) {
    $OriginalEnv[$key] = [System.Environment]::GetEnvironmentVariable($key, 'Process')
}

$DlssInt8Dir = Resolve-FirstExistingDir -BaseDir $EngineDir -Checks @(@{ RelDir = 'dlss-int8'; MarkerFile = 'dlssg_sm86.dll' })
$StreamlineDir = Resolve-FirstExistingDir -BaseDir $EngineDir -Checks @(@{ RelDir = 'streamline'; MarkerFile = 'sl.interposer.dll' })
$DlssDir = Resolve-FirstExistingDir -BaseDir $EngineDir -Checks @(@{ RelDir = 'dlss'; MarkerFile = 'nvngx_dlss.dll' }) -Fallback $OriginalEnv['LARP_DLSS_PATH']
$FsrDir = Resolve-FirstExistingDir -BaseDir $EngineDir -Checks @(@{ RelDir = 'fsr'; MarkerFile = 'amd_fidelityfx_loader_dx12.dll' }) -Fallback $OriginalEnv['LARP_FSR_PATH']
$XessDir = Resolve-FirstExistingDir -BaseDir $EngineDir -Checks @(@{ RelDir = 'xess'; MarkerFile = 'libxess.dll' }) -Fallback $OriginalEnv['LARP_XESS_PATH']

Write-Host "[sweep] Cases: $($SelectedCases.Count) | Duration: ${DurationSeconds}s | OutRoot: $OutRootResolved"
if ($DurationSeconds -lt 125) {
    Write-Warning "[sweep] DurationSeconds=$DurationSeconds is shorter than the default walk script (125s)."
}

try {
    $Index = 0
    foreach ($r in $SelectedCases) {
        $Index++
        $runDir = Join-Path $OutRootResolved $r.Name
        $dataDir = Join-Path $runDir 'data'
        $titleDataDir = Join-Path $dataDir '7952987A'
        $savesDir = Join-Path $titleDataDir 'saves'
        $captureDir = Join-Path $runDir 'captures'
        $settingsPath = Join-Path $titleDataDir 'settings.ini'
        $frameTimesPath = Join-Path $runDir 'frame-times.csv'
        $stdoutLog = Join-Path $runDir 'stdout.log'
        $stderrLog = Join-Path $runDir 'stderr.log'
        $manifestPath = Join-Path $runDir 'manifest.json'

        if ($IsolateCachePerRun) {
            $cacheDir = Join-Path $runDir 'cache-v06'
        } else {
            $cacheDir = $SharedCacheDir
        }

        Write-Host ("[run {0}/{1}] {2} (Stage {3})" -f $Index, $SelectedCases.Count, $r.Name, $r.Stage)

        if (-not (Test-Path -LiteralPath $runDir -PathType Container)) {
            $null = New-Item -ItemType Directory -Path $runDir -Force
        }
        Reset-Directory -Path $savesDir
        Reset-Directory -Path $captureDir
        Copy-DirectoryContents -SourceDir $SaveSnapshotResolved -DestDir $savesDir
        if ($IsolateCachePerRun) {
            Reset-Directory -Path $cacheDir
            Copy-DirectoryContents -SourceDir $WarmCacheResolved -DestDir $cacheDir
        }

        foreach ($staleFile in @($frameTimesPath, $stdoutLog, $stderrLog, $manifestPath)) {
            if (Test-Path -LiteralPath $staleFile -PathType Leaf) {
                Remove-Item -LiteralPath $staleFile -Force
            }
        }

        Write-SettingsIni -Path $settingsPath -Case $r

        foreach ($key in $ManagedEnvVars) {
            Set-ProcessEnvVar -Name $key -Value $null
        }

        Set-ProcessEnvVar -Name 'LARP_GAME_DIR'                  -Value $GameDir
        Set-ProcessEnvVar -Name 'LARP_DATA_DIR'                  -Value $dataDir
        Set-ProcessEnvVar -Name 'LARP_CACHE_DIR'                 -Value $cacheDir
        Set-ProcessEnvVar -Name 'LARP_SHADER_REPLACE'            -Value $ShaderReplaceResolved
        Set-ProcessEnvVar -Name 'LARP_NO_MODS'                   -Value '1'
        Set-ProcessEnvVar -Name 'LARP_LANGUAGE'                  -Value $r.Language
        Set-ProcessEnvVar -Name 'LARP_RESOLUTION'                -Value '1920x1080'
        Set-ProcessEnvVar -Name 'LARP_RT'                        -Value 'hardware'
        Set-ProcessEnvVar -Name 'LARP_HDR'                       -Value '0'
        Set-ProcessEnvVar -Name 'LARP_DISPLAY_MODE'              -Value $DisplayMode
        Set-ProcessEnvVar -Name 'LARP_RAIN_FIX'                  -Value '1'
        Set-ProcessEnvVar -Name 'LARP_DLSS_PRESET'               -Value $r.DlssPreset
        if ($r.DlssInt8 -and $r.DlssInt8 -ne 'off' -and $DlssInt8Dir) {
            Set-ProcessEnvVar -Name 'LARP_DLSS_INT8'             -Value $r.DlssInt8
            Set-ProcessEnvVar -Name 'LARP_DLSS_INT8_DIR'         -Value $DlssInt8Dir
        }
        Set-ProcessEnvVar -Name 'LARP_DLSS_PATH'                 -Value $DlssDir
        Set-ProcessEnvVar -Name 'LARP_FSR_PATH'                  -Value $FsrDir
        Set-ProcessEnvVar -Name 'LARP_XESS_PATH'                 -Value $XessDir
        Set-ProcessEnvVar -Name 'LARP_STREAMLINE_DIR'            -Value $StreamlineDir
        if ($r.FrameGeneration -ne 'off') {
            Set-ProcessEnvVar -Name 'LARP_FRAME_GENERATOR'       -Value $r.FrameGenerator
            if ($r.FrameGenerator -eq 'xess' -and $r.XessFg) {
                if (-not $XessDir) {
                    Write-Warning "[run] Case $($r.Name) requested XeSS FG but libxess.dll was not found under $EngineDir\xess or LARP_XESS_PATH."
                }
                Set-ProcessEnvVar -Name 'LARP_XESS_FG'           -Value $r.XessFg
            } elseif ($r.FrameGenerator -eq 'dlss') {
                if ($StreamlineDir) {
                    Set-ProcessEnvVar -Name 'LARP_FG_BACKEND'    -Value 'streamline'
                } else {
                    Write-Warning "[run] Case $($r.Name) requested DLSS FG but sl.interposer.dll was not found under $EngineDir\streamline."
                }
            }
        }
        Set-ProcessEnvVar -Name 'LARP_INPUT_SCRIPT'              -Value $InputScriptResolved
        Set-ProcessEnvVar -Name 'LARP_BENCH_LOCK_PHYSICAL_INPUT' -Value '1'
        Set-ProcessEnvVar -Name 'LARP_FRAME_TIMES'               -Value $frameTimesPath
        Set-ProcessEnvVar -Name 'LARP_CAPTURE'                   -Value $captureDir

        # Inner double quotes preserved around GameExe for Windows CRT parsing in PS 5.1.
        $argList = @(
            'run',
            "`"$GameExeResolved`"",
            '--execute',
            '--console',
            $r.Console
        )
        if ($CardBudgetMb -gt 0) {
            $argList += @('--card-budget', "$CardBudgetMb")
        }

        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $proc = $null
        $exitedEarly = $false
        $forcedKill = $false
        $exitCode = $null

        try {
            $proc = Start-Process `
                -FilePath $EngineExeResolved `
                -ArgumentList $argList `
                -WorkingDirectory $EngineDir `
                -RedirectStandardOutput $stdoutLog `
                -RedirectStandardError $stderrLog `
                -PassThru

            if ($null -eq $proc) {
                throw "Start-Process returned null for case $($r.Name)"
            }

            while ($sw.Elapsed.TotalSeconds -lt $DurationSeconds) {
                $proc.Refresh()
                if ($proc.HasExited) {
                    $exitedEarly = $true
                    break
                }
                Start-Sleep -Milliseconds 500
            }

            $sw.Stop()

            if (-not $proc.HasExited) {
                $proc.Refresh()
                $closeSent = $false
                if ($proc.MainWindowHandle -ne [IntPtr]::Zero) {
                    $closeSent = $proc.CloseMainWindow()
                }
                $gracefulExit = $false
                if ($closeSent) {
                    $gracefulExit = $proc.WaitForExit(5000)
                }
                if (-not $gracefulExit) {
                    $forcedKill = $true
                    Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
                    $null = $proc.WaitForExit(3000)
                }
            } else {
                $null = $proc.WaitForExit(2000)
            }

            $proc.Refresh()
            if ($proc.HasExited) {
                try { $exitCode = $proc.ExitCode } catch { $exitCode = $null }
            }
        } finally {
            if ($sw.IsRunning) { $sw.Stop() }
            if ($null -ne $proc) { $proc.Dispose() }
        }

        $actualDurationS = [math]::Round($sw.Elapsed.TotalSeconds, 2)
        $hasCsv = Test-Path -LiteralPath $frameTimesPath -PathType Leaf
        $capCount = @(Get-ChildItem -LiteralPath $captureDir -Filter '*.png' -ErrorAction SilentlyContinue).Count

        $manifest = [ordered]@{
            name                 = $r.Name
            stage                = $r.Stage
            console              = $r.Console
            upscaler             = $r.Upscaler
            upscaler_mode        = $r.UpscalerMode
            frame_generation     = $r.FrameGeneration
            frame_generator      = $r.FrameGenerator
            draw_scale           = $r.DrawScale
            crowd_density        = $r.CrowdDensity
            traffic_density      = $r.TrafficDensity
            frame_rate           = $r.FrameRate
            texture_detail       = $r.TextureDetail
            small_cull_threshold = $r.SmallCullThreshold
            dlss_preset          = $r.DlssPreset
            dlss_int8            = $r.DlssInt8
            xess_fg              = $r.XessFg
            card_budget_mb       = $CardBudgetMb
            display_mode         = $DisplayMode
            ConfiguredDurationS  = $DurationSeconds
            DurationS            = $actualDurationS
            ExitedEarly          = $exitedEarly
            ForcedKill           = $forcedKill
            ExitCode             = $exitCode
            FrameTimes           = $frameTimesPath
            StderrLog            = $stderrLog
            StdoutLog            = $stdoutLog
            CaptureDir           = $captureDir
            CaptureCount         = $capCount
            SettingsIni          = $settingsPath
            TimestampUtc         = [DateTime]::UtcNow.ToString('o')
        }

        [System.IO.File]::WriteAllText($manifestPath, ($manifest | ConvertTo-Json -Depth 5), $Utf8NoBom)

        $csvFlag = if ($hasCsv) { 'CSV_OK' } else { 'NO_CSV' }
        $exitStr = if ($null -ne $exitCode) { $exitCode.ToString() } else { 'n/a' }
        Write-Host ("[done] {0} | {1}s | {2} | caps={3} | exit={4} | forced={5} | early={6}" -f $r.Name, $actualDurationS, $csvFlag, $capCount, $exitStr, $forcedKill, $exitedEarly)
    }
} finally {
    foreach ($key in $ManagedEnvVars) {
        Set-ProcessEnvVar -Name $key -Value $OriginalEnv[$key]
    }
    Write-Host '[sweep] Environment restored.'
}
