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
  '16gb-vram': {
    console: 'series-x',
    resolution: '2560x1440',
    ultrawide: false,
    texture: 'default',
    upscaler: 'dlss',
    upscalerMode: 'quality',
    dlssPreset: 'L',
    dlssInt8: 'off',
    frameGeneration: '3x',
    frameGenerator: 'dlss',
    useMfgUnlocker: true,
    reflex: 'on',
    drawScale: '100%',
    crowdDensity: '85%',
    trafficDensity: '85%',
    smallCullThreshold: 'default',
    frameRate: '40',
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
    dlssPresetSetting: 'l',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
  },
  '24gb-vram': {
    console: 'series-x',
    resolution: '3840x2160',
    ultrawide: false,
    texture: 'default',
    upscaler: 'dlss',
    upscalerMode: 'quality',
    dlssPreset: 'L',
    dlssInt8: 'off',
    frameGeneration: '4x',
    frameGenerator: 'dlss',
    useMfgUnlocker: false,
    reflex: 'on',
    drawScale: '100%',
    crowdDensity: 'default',
    trafficDensity: 'default',
    smallCullThreshold: 'default',
    frameRate: '40',
    motionBlur: 'off',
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
    dlssPresetSetting: 'l',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
  },
}

test('V10_TUNE_PRESET_IDS lists exactly the 6 v1.1 VRAM preset cards', () => {
  assert.deepEqual(
    [...V10_TUNE_PRESET_IDS],
    ['6gb-vram', '8gb-vram', '10gb-vram', '12gb-vram', '16gb-vram', '24gb-vram'],
  )
})

for (const presetId of V10_TUNE_PRESET_IDS) {
  test(`exact match for v1.1 preset ${presetId} returns true`, () => {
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
  'series-x',
  'ps5-pro',
  'dukkan-enhanced-2',
  'dukkan-enhanced-visuals',
  'dukkan-enhanced',
  'cinematic',
]) {
  test(`legacy preset ID "${legacyId}" is strictly rejected by doesConfigMatchPreset`, () => {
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
  const highCpu24gb = v10Profiles['24gb-vram']
  const valsOmitted = makeSettingsForProfile(highCpu24gb)
  assert.equal(valsOmitted.crowd_density, undefined)
  assert.equal(valsOmitted.traffic_density, undefined)

  // Both omitted "default" and explicit "default" in settings.ini match
  assert.equal(
    doesConfigMatchPreset('24gb-vram', highCpu24gb, valsOmitted, makeLaunchForProfile(highCpu24gb), defaultLaunch),
    true,
  )
  assert.equal(
    doesConfigMatchPreset(
      '24gb-vram',
      highCpu24gb,
      { ...valsOmitted, crowd_density: 'default', traffic_density: 'default' },
      makeLaunchForProfile(highCpu24gb),
      defaultLaunch,
    ),
    true,
  )

  // Mid/Low CPU-capped 16gb-vram profile (e.g., Low CPU: 50% / 40% / 40%)
  const lowCpu16gb: PresetProfileLike = {
    ...v10Profiles['16gb-vram'],
    drawScale: '50%',
    crowdDensity: '40%',
    trafficDensity: '40%',
  }
  assert.equal(
    doesConfigMatchPreset(
      '16gb-vram',
      lowCpu16gb,
      makeSettingsForProfile(lowCpu16gb),
      makeLaunchForProfile(lowCpu16gb),
      defaultLaunch,
    ),
    true,
  )

  // Un-capped INI values (e.g. missing 40% cap) do not match the CPU-capped profile
  assert.equal(
    doesConfigMatchPreset(
      '16gb-vram',
      lowCpu16gb,
      makeSettingsForProfile(v10Profiles['16gb-vram']),
      makeLaunchForProfile(lowCpu16gb),
      defaultLaunch,
    ),
    false,
  )
})

test('Native INI keys (rr_preset, beer_rr, upscaler_sharpener, dlss_preset) are enforced', () => {
  const base = v10Profiles['24gb-vram']
  const baseVals = makeSettingsForProfile(base)
  const baseLaunch = makeLaunchForProfile(base)

  assert.equal(doesConfigMatchPreset('24gb-vram', base, baseVals, baseLaunch, defaultLaunch), true)

  for (const [key, badValue] of [
    ['rr_preset', 'd'],
    ['beer_rr', 'off'],
    ['upscaler_sharpener', 'cas'],
    ['dlss_preset', 'K'],
  ] as const) {
    assert.equal(
      doesConfigMatchPreset('24gb-vram', base, { ...baseVals, [key]: badValue }, baseLaunch, defaultLaunch),
      false,
      `expected mismatch when ${key}=${badValue}`,
    )
  }

  // Missing a required native key from settings.ini also rejects
  const missingBeer = { ...baseVals }
  delete missingBeer.beer_rr
  assert.equal(doesConfigMatchPreset('24gb-vram', base, missingBeer, baseLaunch, defaultLaunch), false)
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

test('changing only UI-only keys (including perf_alerts symmetry on Classic) keeps preset match true', () => {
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

  // Classic profile sets perf_alerts="off" in profile.gameSettings; both omitted and explicit
  // perf_alerts values in settings.ini must match without causing a false flip to 'custom'.
  const classicProfile: PresetProfileLike = {
    ...v10Profiles['8gb-vram'],
    keptMipsMb: 384,
    streamBudget: 3000,
    upscalerSharpening: '0.2',
    gameSettings: {
      ...v10Profiles['8gb-vram'].gameSettings,
      vrs_enabled: 'on',
      perf_alerts: 'off',
    },
  }
  const classicValsWithoutPerfAlerts = makeSettingsForProfile(classicProfile)
  delete classicValsWithoutPerfAlerts.perf_alerts
  const classicLaunch = makeLaunchForProfile(classicProfile)

  assert.equal(
    doesConfigMatchPreset('8gb-vram', classicProfile, classicValsWithoutPerfAlerts, classicLaunch, defaultLaunch),
    true,
  )
  assert.equal(
    doesConfigMatchPreset(
      '8gb-vram',
      classicProfile,
      { ...classicValsWithoutPerfAlerts, perf_alerts: 'off' },
      classicLaunch,
      defaultLaunch,
    ),
    true,
  )
  assert.equal(
    doesConfigMatchPreset(
      '8gb-vram',
      classicProfile,
      { ...classicValsWithoutPerfAlerts, perf_alerts: 'always' },
      classicLaunch,
      defaultLaunch,
    ),
    true,
  )
})

test('shouldAutoTuneOnStartup enforces one-time v9-or-earlier -> v10 reset and preserves v10+ edits', () => {
  const sigV9 = 'v9|classic|NVIDIA GeForce RTX 3070|8589934592|16|Intel Core i5-14400F'
  const sigV10Classic = 'v10|classic|NVIDIA GeForce RTX 3070|8589934592|16|Intel Core i5-14400F'
  const sigV10Native = 'v10|native|NVIDIA GeForce RTX 3070|8589934592|16|Intel Core i5-14400F'

  // One-time v10 migration resets v9|, v8|, v7|, v6|, or missing signature even for Custom or saved configs
  for (const savedSignature of [sigV9, 'v8|classic|NVIDIA GeForce RTX 3070|8589934592|16|Intel Core i5-14400F', 'v7|classic|NVIDIA GeForce RTX 3070|8589934592|16|Intel Core i5-14400F', 'v6|RTX 3070|8589934592|16|i5', '']) {
    for (const autoTuneMode of ['8gb-vram', 'custom', 'series-x']) {
      assert.equal(
        shouldAutoTuneOnStartup({
          hasSavedConfig: true,
          autoTuneMode,
          savedSignature,
          currentSignature: sigV10Classic,
          hasSettingsOverrides: true,
        }),
        'apply',
        `expected one-time v10 reset 'apply' for savedSignature="${savedSignature}" mode="${autoTuneMode}"`,
      )
    }
  }

  // Fresh install with no saved config also applies
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: false,
      autoTuneMode: '8gb-vram',
      savedSignature: '',
      currentSignature: sigV10Native,
      hasSettingsOverrides: false,
    }),
    'apply',
  )

  // Once savedSignature starts with v10|, custom and saved/overridden configs are strictly preserved
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: true,
      autoTuneMode: 'custom',
      savedSignature: sigV10Classic,
      currentSignature: sigV10Classic,
      hasSettingsOverrides: true,
    }),
    'noop',
  )
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: true,
      autoTuneMode: 'custom',
      savedSignature: sigV10Classic,
      currentSignature: sigV10Native,
      hasSettingsOverrides: true,
    }),
    'refresh-sig',
  )
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: false,
      autoTuneMode: 'custom',
      savedSignature: sigV10Classic,
      currentSignature: sigV10Native,
      hasSettingsOverrides: false,
    }),
    'refresh-sig',
  )
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: true,
      autoTuneMode: '8gb-vram',
      savedSignature: sigV10Classic,
      currentSignature: sigV10Native,
      hasSettingsOverrides: false,
    }),
    'refresh-sig',
  )
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: true,
      autoTuneMode: '8gb-vram',
      savedSignature: sigV10Native,
      currentSignature: sigV10Native,
      hasSettingsOverrides: false,
    }),
    'noop',
  )
  assert.equal(
    shouldAutoTuneOnStartup({
      hasSavedConfig: false,
      autoTuneMode: '8gb-vram',
      savedSignature: sigV10Native,
      currentSignature: sigV10Native,
      hasSettingsOverrides: true,
    }),
    'noop',
  )

  assert.equal(hasSettingsOverrides({}, { console: 'series-s' }, { console: 'series-s' }), false)
  assert.equal(hasSettingsOverrides({ frame_rate: '60' }, { console: 'series-s' }, { console: 'series-s' }), true)
  assert.equal(hasSettingsOverrides({}, { console: 'series-x' }, { console: 'series-s' }), true)
})
