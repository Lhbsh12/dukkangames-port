export type StartupAutoTuneDecision = 'apply' | 'refresh-sig' | 'noop'

export interface StartupAutoTuneInput {
  hasSavedConfig: boolean
  autoTuneMode: string
  savedSignature: string
  currentSignature: string
  hasSettingsOverrides: boolean
}

export interface PresetProfileLike {
  console: string
  resolution: string
  ultrawide: boolean | null
  texture: string
  upscaler: string
  upscalerMode: string
  dlssPreset: string
  dlssInt8: string
  frameGeneration: string
  frameGenerator: string
  useMfgUnlocker: boolean
  reflex: string
  drawScale: string
  crowdDensity: string
  trafficDensity: string
  smallCullThreshold: string
  frameRate: string
  motionBlur: string
  subrenderWorkers: number
  asyncCompute: boolean
  allowTearing: boolean
  vsync: boolean
  rainFix: boolean
  upscalerSharpening: string
  upscalerSharpener?: string
  rayReconstruction?: string
  rrPreset?: string
  beerRr?: string
  dlssPresetSetting?: string
  hdr: string
  keptMipsMb?: number | null
  streamBudget?: number | null
  gameSettings?: Record<string, string>
}

export const V10_TUNE_PRESET_IDS = [
  '6gb-vram',
  '8gb-vram',
  '10gb-vram',
  '12gb-vram',
  '16gb-vram',
  '24gb-vram',
] as const

export type V10PresetId = (typeof V10_TUNE_PRESET_IDS)[number]

const V10_PRESET_SET: ReadonlySet<string> = new Set(V10_TUNE_PRESET_IDS)

export const NON_TUNE_SETTING_KEYS: ReadonlySet<string> = new Set([
  'language',
  'perf_overlay',
  'panel_scale',
  'perf_alerts',
])

export function hasSettingsOverrides(
  values: Record<string, string>,
  launch: Record<string, unknown>,
  defaultLaunch: Record<string, unknown>,
): boolean {
  if (Object.keys(values).length > 0) return true
  const keys = new Set([...Object.keys(launch), ...Object.keys(defaultLaunch)])
  for (const key of keys) {
    if (JSON.stringify(launch[key] ?? null) !== JSON.stringify(defaultLaunch[key] ?? null)) {
      return true
    }
  }
  return false
}

export function shouldAutoTuneOnStartup(input: StartupAutoTuneInput): StartupAutoTuneDecision {
  const sigChanged = input.savedSignature !== input.currentSignature
  const isV10Migration =
    input.currentSignature.startsWith('v10|') && !input.savedSignature.startsWith('v10|')
  if (isV10Migration) {
    return 'apply'
  }
  if (input.autoTuneMode === 'custom') {
    return sigChanged ? 'refresh-sig' : 'noop'
  }
  if (input.hasSavedConfig || input.hasSettingsOverrides) {
    return sigChanged ? 'refresh-sig' : 'noop'
  }
  if (!input.savedSignature) {
    return 'apply'
  }
  return sigChanged ? 'refresh-sig' : 'noop'
}

function normVal(v: unknown): string {
  return String(v ?? '').trim().toLowerCase()
}

export function doesConfigMatchPreset(
  mode: string,
  profile: PresetProfileLike,
  values: Record<string, string>,
  launch: Record<string, unknown>,
  defaultLaunch: Record<string, unknown>,
): boolean {
  const normMode = normVal(mode)
  if (normMode === 'custom' || !V10_PRESET_SET.has(normMode)) return false

  const expectedUltrawide = profile.ultrawide !== null ? profile.ultrawide : defaultLaunch.ultrawide
  if (normVal(launch.console) !== normVal(profile.console)) return false
  if (normVal(launch.resolution) !== normVal(profile.resolution)) return false
  if (Boolean(launch.ultrawide) !== Boolean(expectedUltrawide)) return false
  if (normVal(launch.dlssPreset) !== normVal(profile.dlssPreset)) return false
  if (normVal(launch.dlssInt8) !== normVal(profile.dlssInt8)) return false
  if (Boolean(launch.useMfgUnlocker) !== Boolean(profile.useMfgUnlocker)) return false
  if (Number(launch.subrenderWorkers ?? 0) !== Number(profile.subrenderWorkers ?? 0)) return false
  if (Boolean(launch.asyncCompute) !== Boolean(profile.asyncCompute)) return false
  if (Boolean(launch.allowTearing) !== Boolean(profile.allowTearing)) return false
  if (Boolean(launch.vsync) !== Boolean(profile.vsync)) return false
  if (Boolean(launch.rainFix) !== Boolean(profile.rainFix)) return false
  if (Boolean(launch.skipIntro ?? true) !== true) return false
  if ((launch.keptMipsMb ?? null) !== (profile.keptMipsMb ?? null)) return false
  if ((launch.streamBudget ?? null) !== (profile.streamBudget ?? null)) return false
  if ((launch.cardBudget ?? null) !== null) return false
  if ((launch.mipBias ?? null) !== null) return false
  if (Boolean(launch.lazyPipelines) !== false) return false
  if (Boolean(launch.weatherFix) !== false) return false

  const fgGen = normVal(launch.frameGenerator)
  const profFgGen = normVal(profile.frameGenerator)
  if (!profFgGen || profFgGen === 'default') {
    if (fgGen !== '' && fgGen !== 'auto' && fgGen !== 'default') return false
  } else if (fgGen !== 'auto' && fgGen !== profFgGen) {
    return false
  }

  const expectedSettings: Record<string, string> = {}
  const setExp = (k: string, v: string | undefined) => {
    if (NON_TUNE_SETTING_KEYS.has(k)) return
    const nv = normVal(v)
    if (!nv || nv === 'default') delete expectedSettings[k]
    else expectedSettings[k] = nv
  }

  setExp('hdr', profile.hdr)
  setExp('upscaler', profile.upscaler)
  setExp('upscaler_mode', profile.upscalerMode)
  setExp('frame_generator', profile.frameGenerator)
  setExp('frame_generation', profile.frameGeneration)
  setExp('texture_detail', profile.texture)
  setExp('reflex', profile.reflex)
  setExp('draw_scale', profile.drawScale)
  setExp('crowd_density', profile.crowdDensity)
  setExp('traffic_density', profile.trafficDensity)
  setExp('small_cull_threshold', profile.smallCullThreshold)
  setExp('frame_rate', profile.frameRate)
  setExp('motion_blur', profile.motionBlur)
  setExp('upscaler_sharpening', profile.upscalerSharpening)
  if (profile.upscalerSharpener !== undefined) setExp('upscaler_sharpener', profile.upscalerSharpener)
  if (profile.rayReconstruction !== undefined) setExp('ray_reconstruction', profile.rayReconstruction)
  if (profile.rrPreset !== undefined) setExp('rr_preset', profile.rrPreset)
  if (profile.beerRr !== undefined) setExp('beer_rr', profile.beerRr)
  if (profile.dlssPresetSetting !== undefined) setExp('dlss_preset', profile.dlssPresetSetting)

  if (profile.gameSettings) {
    for (const [k, v] of Object.entries(profile.gameSettings)) {
      if (k === 'texture_quality') continue
      setExp(k, v)
    }
  }

  const effectiveValues: Record<string, string> = {}
  for (const [k, v] of Object.entries(values)) {
    if (NON_TUNE_SETTING_KEYS.has(k)) continue
    const nv = normVal(v)
    if (!nv || nv === 'default') continue
    effectiveValues[k] = nv
  }

  const expKeys = Object.keys(expectedSettings)
  const effKeys = Object.keys(effectiveValues)
  if (expKeys.length !== effKeys.length) return false
  for (const k of expKeys) {
    if (effectiveValues[k] !== expectedSettings[k]) return false
  }
  return true
}
