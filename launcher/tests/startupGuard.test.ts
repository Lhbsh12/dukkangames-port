import assert from 'node:assert/strict'
import test from 'node:test'
import {
  V10_TUNE_PRESET_IDS,
  doesConfigMatchPreset,
  hasSettingsOverrides,
  shouldAutoTuneOnStartup,
  type PresetProfileLike,
  type V10PresetId,
} from '../src/startupGuard.ts'

const defaultLaunch: Record<string, unknown> = {
  ultrawide: false,
}

function makeLaunchForProfile(profile: PresetProfileLike): Record<string, unknown> {
  return {
    console: profile.console,
    resolution: profile.resolution,
    ultrawide: profile.ultrawide ?? false,
    dlssPreset: profile.dlssPreset,
    dlssInt8: profile.dlssInt8,
    useMfgUnlocker: profile.useMfgUnlocker,
    subrenderWorkers: profile.subrenderWorkers,
    asyncCompute: profile.asyncCompute,
    allowTearing: profile.allowTearing,
    vsync: profile.vsync,
    rainFix: profile.rainFix,
    skipIntro: true,
    keptMipsMb: profile.keptMipsMb ?? null,
    streamBudget: profile.streamBudget ?? null,
    cardBudget: null,
    mipBias: null,
    lazyPipelines: false,
    weatherFix: false,
    frameGenerator: profile.frameGenerator,
  }
}

function makeSettingsForProfile(profile: PresetProfileLike): Record<string, string> {
  const settings: Record<string, string> = {}
  const put = (key: string, val: string | undefined) => {
    if (val !== undefined && val !== '' && val.toLowerCase() !== 'default') {
      settings[key] = val
    }
  }
  put('hdr', profile.hdr)
  put('upscaler', profile.upscaler)
  put('upscaler_mode', profile.upscalerMode)
  put('frame_generator', profile.frameGenerator)
  put('frame_generation', profile.frameGeneration)
  put('texture_detail', profile.texture)
  put('reflex', profile.reflex)
  put('draw_scale', profile.drawScale)
  put('crowd_density', profile.crowdDensity)
  put('traffic_density', profile.trafficDensity)
  put('small_cull_threshold', profile.smallCullThreshold)
  put('frame_rate', profile.frameRate)
  put('motion_blur', profile.motionBlur)
  put('upscaler_sharpening', profile.upscalerSharpening)
  put('upscaler_sharpener', profile.upscalerSharpener)
  put('ray_reconstruction', profile.rayReconstruction)
  put('rr_preset', profile.rrPreset)
  put('beer_rr', profile.beerRr)
  put('dlss_preset', profile.dlssPresetSetting)
  if (profile.gameSettings) {
    for (const [k, v] of Object.entries(profile.gameSettings)) {
      if (k === 'texture_quality') continue
      put(k, v)
    }
  }
  return settings
}

const v10Profiles: Record<V10PresetId, PresetProfileLike> = {
  '6gb-vram': {
    console: 'series-s',
    resolution: '1920x1080',
    ultrawide: false,
    texture: '1 level down',
    upscaler: 'dlss',
    upscalerMode: 'performance',
    dlssPreset: 'L',
    dlssInt8: 'off',
    frameGeneration: '2x',
    frameGenerator: 'xess',
    useMfgUnlocker: true,
    reflex: 'on',
    drawScale: '50%',
    crowdDensity: '40%',
    trafficDensity: '40%',
    smallCullThreshold: '4',
    frameRate: '30',
    motionBlur: 'off',
    subrenderWorkers: 0,
    asyncCompute: false,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    upscalerSharpening: '0.3',
    upscalerSharpener: 'rcas',
    rayReconstruction: 'off',
    rrPreset: 'default',
    beerRr: 'off',
    dlssPresetSetting: 'L',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
    gameSettings: {
      heat_haze: 'off',
      vrs_enabled: 'off',
      max_tex_upgrades_per_frame: '2',
      bvh_quality: 'low',
    },
  },
  '8gb-vram': {
    console: 'series-s',
    resolution: '1920x1080',
    ultrawide: false,
    texture: 'default',
    upscaler: 'dlss',
    upscalerMode: 'balanced',
    dlssPreset: 'L',
    dlssInt8: 'off',
    frameGeneration: '2x',
    frameGenerator: 'xess',
    useMfgUnlocker: true,
    reflex: 'on',
    drawScale: '60%',
    crowdDensity: '50%',
    trafficDensity: '50%',
    smallCullThreshold: '4',
    frameRate: '30',
    motionBlur: 'off',
    subrenderWorkers: 0,
    asyncCompute: false,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    upscalerSharpening: '0.3',
    upscalerSharpener: 'rcas',
    rayReconstruction: 'off',
    rrPreset: 'default',
    beerRr: 'off',
    dlssPresetSetting: 'L',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
    gameSettings: {
      heat_haze: 'off',
      vrs_enabled: 'off',
      particle_quality: 'medium',
      bvh_quality: 'low',
      decal_quality: 'low',
      decoration_resolution_shift: '2',
      hair_gpu_memory_budget: 'low',
      max_tex_upgrades_per_frame: '2',
      ped_max_texture_quality: 'low',
      ped_prop_max_texture_quality: 'low',
      vehicle_max_texture_quality: 'medium',
      shadow_grass_shadows: 'low',
      shadow_long_shadows: 'off',
      shadow_particle_shadows: 'off',
      ssro_sample_count: '1',
      volumetrics_lighting_quality: 'low',
    },
  },
  '10gb-vram': {
    console: 'series-s',
    resolution: '1920x1080',
    ultrawide: false,
    texture: 'default',
    upscaler: 'dlss',
    upscalerMode: 'quality',
    dlssPreset: 'L',
    dlssInt8: 'off',
    frameGeneration: '2x',
    frameGenerator: 'xess',
    useMfgUnlocker: true,
    reflex: 'on',
    drawScale: '80%',
    crowdDensity: '65%',
    trafficDensity: '65%',
    smallCullThreshold: 'default',
    frameRate: '30',
    motionBlur: 'off',
    subrenderWorkers: 0,
    asyncCompute: false,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    upscalerSharpening: '0.3',
    upscalerSharpener: 'rcas',
    rayReconstruction: 'off',
    rrPreset: 'default',
    beerRr: 'off',
    dlssPresetSetting: 'L',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
    gameSettings: {
      particle_quality: 'medium',
      bvh_quality: 'medium',
      decal_quality: 'medium',
      volumetrics_lighting_quality: 'medium',
      decoration_resolution_shift: '1',
      ped_max_texture_quality: 'medium',
      ped_prop_max_texture_quality: 'medium',
      vehicle_max_texture_quality: 'medium',
      shadow_grass_shadows: 'medium',
      vrs_enabled: 'off',
      max_tex_upgrades_per_frame: '5',
    },
  },
  '12gb-vram': {
    console: 'series-x',
    resolution: '2560x1440',
    ultrawide: false,
    texture: 'default',
    upscaler: 'dlss',
    upscalerMode: 'quality',
    dlssPreset: 'K',
    dlssInt8: 'off',
    frameGeneration: '2x',
    frameGenerator: 'xess',
    useMfgUnlocker: true,
    reflex: 'on',
    drawScale: '100%',
    crowdDensity: 'default',
    trafficDensity: 'default',
    smallCullThreshold: 'default',
    frameRate: '60',
    motionBlur: 'off',
    subrenderWorkers: 0,
    asyncCompute: false,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    upscalerSharpening: '0.3',
    upscalerSharpener: 'rcas',
    rayReconstruction: 'off',
    rrPreset: 'default',
    beerRr: 'off',
    dlssPresetSetting: 'K',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
    gameSettings: {
      bvh_quality: 'high',
      decal_quality: 'high',
      particle_quality: 'high',
      volumetrics_lighting_quality: 'high',
      texture_streaming_quality: 'medium',
      vrs_enabled: 'off',
    },
  },
  'series-x': {
    console: 'series-x',
    resolution: '1920x1080',
    ultrawide: false,
    texture: 'default',
    upscaler: 'dlss',
    upscalerMode: 'quality',
    dlssPreset: 'default',
    dlssInt8: 'off',
    frameGeneration: 'off',
    frameGenerator: 'default',
    useMfgUnlocker: true,
    reflex: 'on',
    drawScale: '100%',
    crowdDensity: 'default',
    trafficDensity: 'default',
    smallCullThreshold: 'default',
    frameRate: '60',
    motionBlur: 'default',
    subrenderWorkers: 0,
    asyncCompute: false,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    upscalerSharpening: '0.3',
    upscalerSharpener: 'rcas',
    rayReconstruction: 'off',
    rrPreset: 'default',
    beerRr: 'off',
    dlssPresetSetting: 'default',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
  },
  'ps5-pro': {
    console: 'series-x',
    resolution: '1920x1080',
    ultrawide: false,
    texture: 'default',
    upscaler: 'dlss',
    upscalerMode: 'quality',
    dlssPreset: 'default',
    dlssInt8: 'off',
    frameGeneration: 'off',
    frameGenerator: 'default',
    useMfgUnlocker: true,
    reflex: 'on',
    drawScale: '100%',
    crowdDensity: 'default',
    trafficDensity: 'default',
    smallCullThreshold: 'default',
    frameRate: '60',
    motionBlur: 'default',
    subrenderWorkers: 0,
    asyncCompute: false,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    upscalerSharpening: '0.3',
    upscalerSharpener: 'rcas',
    rayReconstruction: 'on',
    rrPreset: 'e',
    beerRr: 'on',
    dlssPresetSetting: 'L',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
  },
}

test('V10_TUNE_PRESET_IDS lists exactly the 6 v1.0 home preset cards', () => {
  assert.deepEqual(
    [...V10_TUNE_PRESET_IDS],
    ['6gb-vram', '8gb-vram', '10gb-vram', '12gb-vram', 'series-x', 'ps5-pro'],
  )
})

for (const presetId of V10_TUNE_PRESET_IDS) {
  test(`exact match for v1.0 preset ${presetId} returns true`, () => {
    const profile = v10Profiles[presetId]
    assert.equal(
      doesConfigMatchPreset(
        presetId,
        profile,
        makeSettingsForProfile(profile),
        makeLaunchForProfile(profile),
        defaultLaunch,
      ),
      true,
    )
  })
}

test('custom mode always returns false regardless of matching settings', () => {
  const profile = v10Profiles['8gb-vram']
  assert.equal(
    doesConfigMatchPreset(
      'custom',
      profile,
      makeSettingsForProfile(profile),
      makeLaunchForProfile(profile),
      defaultLaunch,
    ),
    false,
  )
})

for (const legacyId of [
  'dukkan-enhanced-2',
  'dukkan-enhanced-visuals',
  'dukkan-enhanced',
  'cinematic',
]) {
  test(`legacy Classic preset ID "${legacyId}" is strictly rejected`, () => {
    const profile = v10Profiles['8gb-vram']
    assert.equal(
      doesConfigMatchPreset(
        legacyId,
        profile,
        makeSettingsForProfile(profile),
        makeLaunchForProfile(profile),
        defaultLaunch,
      ),
      false,
    )
  })
}

test('CPU-capped canonical values match when "default" is omitted and reject un-capped mismatches', () => {
  const highCpu12gb = v10Profiles['12gb-vram']
  const valsOmitted = makeSettingsForProfile(highCpu12gb)
  assert.equal(valsOmitted.crowd_density, undefined)
  assert.equal(valsOmitted.traffic_density, undefined)

  // Both omitted "default" and explicit "default" in settings.ini match
  assert.equal(
    doesConfigMatchPreset('12gb-vram', highCpu12gb, valsOmitted, makeLaunchForProfile(highCpu12gb), defaultLaunch),
    true,
  )
  assert.equal(
    doesConfigMatchPreset(
      '12gb-vram',
      highCpu12gb,
      { ...valsOmitted, crowd_density: 'default', traffic_density: 'default' },
      makeLaunchForProfile(highCpu12gb),
      defaultLaunch,
    ),
    true,
  )

  // Mid/Low CPU-capped 12gb-vram / ps5-pro profile (e.g., Low CPU: 50% / 40% / 40%)
  const lowCpuPs5Pro: PresetProfileLike = {
    ...v10Profiles['ps5-pro'],
    drawScale: '50%',
    crowdDensity: '40%',
    trafficDensity: '40%',
  }
  assert.equal(
    doesConfigMatchPreset(
      'ps5-pro',
      lowCpuPs5Pro,
      makeSettingsForProfile(lowCpuPs5Pro),
      makeLaunchForProfile(lowCpuPs5Pro),
      defaultLaunch,
    ),
    true,
  )

  // Un-capped INI values (e.g. missing 40% cap) do not match the CPU-capped profile
  assert.equal(
    doesConfigMatchPreset(
      'ps5-pro',
      lowCpuPs5Pro,
      makeSettingsForProfile(v10Profiles['ps5-pro']),
      makeLaunchForProfile(lowCpuPs5Pro),
      defaultLaunch,
    ),
    false,
  )
})

test('Native INI keys (rr_preset, beer_rr, upscaler_sharpener, dlss_preset) are enforced', () => {
  const base = v10Profiles['ps5-pro']
  const baseVals = makeSettingsForProfile(base)
  const baseLaunch = makeLaunchForProfile(base)

  assert.equal(doesConfigMatchPreset('ps5-pro', base, baseVals, baseLaunch, defaultLaunch), true)

  for (const [key, badValue] of [
    ['rr_preset', 'd'],
    ['beer_rr', 'off'],
    ['upscaler_sharpener', 'cas'],
    ['dlss_preset', 'K'],
  ] as const) {
    assert.equal(
      doesConfigMatchPreset('ps5-pro', base, { ...baseVals, [key]: badValue }, baseLaunch, defaultLaunch),
      false,
      `expected mismatch when ${key}=${badValue}`,
    )
  }

  // Missing a required native key from settings.ini also rejects
  const missingBeer = { ...baseVals }
  delete missingBeer.beer_rr
  assert.equal(doesConfigMatchPreset('ps5-pro', base, missingBeer, baseLaunch, defaultLaunch), false)
})

test('single manual edit in settings.ini or launch fields returns false', () => {
  const profile = v10Profiles['8gb-vram']
  const vals = makeSettingsForProfile(profile)
  const launch = makeLaunchForProfile(profile)

  assert.equal(
    doesConfigMatchPreset('8gb-vram', profile, { ...vals, frame_rate: '60' }, launch, defaultLaunch),
    false,
  )
  assert.equal(
    doesConfigMatchPreset('8gb-vram', profile, { ...vals, taa: '0' }, launch, defaultLaunch),
    false,
  )
  assert.equal(
    doesConfigMatchPreset('8gb-vram', profile, vals, { ...launch, asyncCompute: true }, defaultLaunch),
    false,
  )
  assert.equal(
    doesConfigMatchPreset('8gb-vram', profile, vals, { ...launch, skipIntro: false }, defaultLaunch),
    false,
  )
  assert.equal(
    doesConfigMatchPreset('8gb-vram', profile, vals, { ...launch, lazyPipelines: true }, defaultLaunch),
    false,
  )
  assert.equal(
    doesConfigMatchPreset('8gb-vram', profile, vals, { ...launch, weatherFix: true }, defaultLaunch),
    false,
  )
  assert.equal(
    doesConfigMatchPreset('8gb-vram', profile, vals, { ...launch, frameGenerator: 'dlss' }, defaultLaunch),
    false,
  )
})

test('changing only UI-only keys keeps preset match true', () => {
  const profile = v10Profiles['8gb-vram']
  assert.equal(
    doesConfigMatchPreset(
      '8gb-vram',
      profile,
      {
        ...makeSettingsForProfile(profile),
        language: 'ar',
        perf_overlay: 'on',
        panel_scale: '125%',
        perf_alerts: 'off',
      },
      makeLaunchForProfile(profile),
      defaultLaunch,
    ),
    true,
  )
})

test('shouldAutoTuneOnStartup and hasSettingsOverrides behave cleanly', () => {
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: false,
      autoTuneMode: '8gb-vram',
      savedSignature: '',
      currentSignature: 'sig-1',
      hasSettingsOverrides: false,
    }),
    'apply',
  )
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: true,
      autoTuneMode: 'custom',
      savedSignature: 'sig-1',
      currentSignature: 'sig-2',
      hasSettingsOverrides: true,
    }),
    'refresh-sig',
  )
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: true,
      autoTuneMode: '8gb-vram',
      savedSignature: 'sig-1',
      currentSignature: 'sig-1',
      hasSettingsOverrides: false,
    }),
    'noop',
  )

  assert.equal(hasSettingsOverrides({}, { console: 'series-s' }, { console: 'series-s' }), false)
  assert.equal(hasSettingsOverrides({ frame_rate: '60' }, { console: 'series-s' }, { console: 'series-s' }), true)
  assert.equal(hasSettingsOverrides({}, { console: 'series-x' }, { console: 'series-s' }), true)
})
