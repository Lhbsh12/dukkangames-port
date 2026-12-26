import assert from 'node:assert/strict'
import test from 'node:test'
import { doesConfigMatchPreset, type PresetProfileLike } from '../src/startupGuard.ts'

const defaultLaunch: Record<string, unknown> = {
  ultrawide: false,
}

const enhanced2Profile: PresetProfileLike = {
  console: 'series-s',
  resolution: '1920x1080',
  ultrawide: false,
  texture: '1 level down',
  upscaler: 'dlss',
  upscalerMode: 'performance',
  dlssPreset: 'default',
  dlssInt8: 'off',
  frameGeneration: '2x',
  frameGenerator: 'xess',
  useMfgUnlocker: false,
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
  upscalerSharpening: '0.2',
  hdr: 'default',
  keptMipsMb: 1600,
  streamBudget: 3000,
  gameSettings: {
    frame_rate: '30',
    motion_blur: 'off',
    draw_scale: '60%',
    upscaler: 'dlss',
    upscaler_mode: 'performance',
    upscaler_sharpening: '0.2',
    frame_generation: '2x',
    frame_generator: 'xess',
    reflex: 'on',
    crowd_density: '50%',
    traffic_density: '50%',
    texture_detail: '1 level down',
    heat_haze: 'off',
    small_cull_threshold: '4',
    bvh_quality: 'low',
    ped_max_texture_quality: 'low',
    ped_prop_max_texture_quality: 'low',
    vehicle_max_texture_quality: 'medium',
    hair_gpu_memory_budget: 'low',
    decoration_resolution_shift: '2',
    max_tex_upgrades_per_frame: '2',
    vrs_enabled: 'on',
    shadow_grass_shadows: 'low',
    shadow_particle_shadows: 'off',
    shadow_long_shadows: 'off',
    volumetrics_lighting_quality: 'low',
    ssro_sample_count: '1',
    decal_quality: 'low',
    particle_quality: 'medium',
  },
}

const enhancedProfile: PresetProfileLike = {
  console: 'series-s',
  resolution: '1920x1080',
  ultrawide: false,
  texture: 'default',
  upscaler: 'dlss',
  upscalerMode: 'balanced',
  dlssPreset: 'default',
  dlssInt8: 'off',
  frameGeneration: '2x',
  frameGenerator: 'xess',
  useMfgUnlocker: false,
  reflex: 'on',
  drawScale: '80%',
  crowdDensity: '75%',
  trafficDensity: '75%',
  smallCullThreshold: '2',
  frameRate: '30',
  motionBlur: 'off',
  subrenderWorkers: 0,
  asyncCompute: true,
  allowTearing: true,
  vsync: false,
  rainFix: true,
  upscalerSharpening: '0.2',
  hdr: 'off',
  keptMipsMb: null,
  streamBudget: null,
  gameSettings: {
    frame_rate: '30',
    upscaler: 'dlss',
    upscaler_mode: 'balanced',
    upscaler_sharpening: '0.2',
    frame_generation: '2x',
    frame_generator: 'xess',
    reflex: 'on',
    motion_blur: 'off',
    texture_detail: 'default',
    draw_scale: '80%',
    crowd_density: '75%',
    traffic_density: '75%',
    small_cull_threshold: '2',
  },
}

function matchingEnhanced2Launch(): Record<string, unknown> {
  return {
    console: 'series-s',
    resolution: '1920x1080',
    ultrawide: false,
    dlssPreset: 'default',
    dlssInt8: 'off',
    useMfgUnlocker: false,
    subrenderWorkers: 0,
    asyncCompute: false,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    keptMipsMb: 1600,
    streamBudget: 3000,
    cardBudget: null,
    mipBias: null,
    lazyPipelines: false,
    weatherFix: false,
    frameGenerator: 'xess',
    rt: 'hardware',
    memoryMode: 'auto',
    cpuCoresPolicy: 'fast',
    shaderReplaceMode: 'auto',
  }
}

function matchingEnhancedLaunch(): Record<string, unknown> {
  return {
    console: 'series-s',
    resolution: '1920x1080',
    ultrawide: false,
    dlssPreset: 'default',
    dlssInt8: 'off',
    useMfgUnlocker: false,
    subrenderWorkers: 0,
    asyncCompute: true,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    keptMipsMb: null,
    streamBudget: null,
    cardBudget: null,
    mipBias: null,
    lazyPipelines: false,
    weatherFix: false,
    frameGenerator: 'auto',
  }
}

test('exact match for dukkan-enhanced-2 returns true', () => {
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-2',
      enhanced2Profile,
      { ...enhanced2Profile.gameSettings },
      matchingEnhanced2Launch(),
      defaultLaunch,
    ),
    true,
  )
})

test('exact match for dukkan-enhanced returns true (default texture omitted)', () => {
  const vals = { ...enhancedProfile.gameSettings, hdr: 'off' }
  delete vals.texture_detail
  assert.equal(
    doesConfigMatchPreset('dukkan-enhanced', enhancedProfile, vals, matchingEnhancedLaunch(), defaultLaunch),
    true,
  )
})

test('old dukkan-enhanced-2 config (unlimited, keptMipsMb null) promotes to custom', () => {
  const oldVals = { ...enhanced2Profile.gameSettings, frame_rate: 'unlimited' }
  const oldLaunch = { ...matchingEnhanced2Launch(), keptMipsMb: null }
  assert.equal(
    doesConfigMatchPreset('dukkan-enhanced-2', enhanced2Profile, oldVals, oldLaunch, defaultLaunch),
    false,
  )
})

test('single manual edit in settings.ini or launch returns false', () => {
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-2',
      enhanced2Profile,
      { ...enhanced2Profile.gameSettings, draw_scale: '70%' },
      matchingEnhanced2Launch(),
      defaultLaunch,
    ),
    false,
  )
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-2',
      enhanced2Profile,
      { ...enhanced2Profile.gameSettings, taa: 'off' },
      matchingEnhanced2Launch(),
      defaultLaunch,
    ),
    false,
  )
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-2',
      enhanced2Profile,
      { ...enhanced2Profile.gameSettings },
      { ...matchingEnhanced2Launch(), keptMipsMb: 1350 },
      defaultLaunch,
    ),
    false,
  )
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-2',
      enhanced2Profile,
      { ...enhanced2Profile.gameSettings },
      { ...matchingEnhanced2Launch(), streamBudget: null },
      defaultLaunch,
    ),
    false,
  )
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-2',
      enhanced2Profile,
      { ...enhanced2Profile.gameSettings },
      { ...matchingEnhanced2Launch(), asyncCompute: true },
      defaultLaunch,
    ),
    false,
  )
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-2',
      enhanced2Profile,
      { ...enhanced2Profile.gameSettings },
      { ...matchingEnhanced2Launch(), frameGenerator: 'dlss' },
      defaultLaunch,
    ),
    false,
  )
})

test('changing only UI-only keys keeps preset match true', () => {
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-2',
      enhanced2Profile,
      {
        ...enhanced2Profile.gameSettings,
        language: 'ar',
        perf_overlay: 'on',
        panel_scale: '125%',
        perf_alerts: 'off',
      },
      matchingEnhanced2Launch(),
      defaultLaunch,
    ),
    true,
  )
})

test('custom mode always returns false', () => {
  assert.equal(
    doesConfigMatchPreset(
      'custom',
      enhanced2Profile,
      { ...enhanced2Profile.gameSettings },
      matchingEnhanced2Launch(),
      defaultLaunch,
    ),
    false,
  )
})

const enhancedVisualsProfile: PresetProfileLike = {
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
  useMfgUnlocker: false,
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
  upscalerSharpening: '0.2',
  hdr: 'default',
  keptMipsMb: 1600,
  streamBudget: 3000,
  gameSettings: {
    frame_rate: '30',
    motion_blur: 'off',
    draw_scale: '60%',
    upscaler: 'dlss',
    upscaler_mode: 'balanced',
    upscaler_sharpening: '0.2',
    frame_generation: '2x',
    frame_generator: 'xess',
    reflex: 'on',
    heat_haze: 'off',
    crowd_density: '50%',
    traffic_density: '50%',
    particle_quality: 'medium',
    bvh_quality: 'low',
    decal_quality: 'low',
    decoration_resolution_shift: '2',
    hair_gpu_memory_budget: 'low',
    small_cull_threshold: '4',
    max_tex_upgrades_per_frame: '2',
    ped_max_texture_quality: 'low',
    ped_prop_max_texture_quality: 'low',
    shadow_grass_shadows: 'low',
    shadow_long_shadows: 'off',
    shadow_particle_shadows: 'off',
    ssro_sample_count: '1',
    vehicle_max_texture_quality: 'medium',
    volumetrics_lighting_quality: 'low',
    vrs_enabled: 'on',
  },
}

function matchingEnhancedVisualsLaunch(): Record<string, unknown> {
  return {
    console: 'series-s',
    resolution: '1920x1080',
    ultrawide: false,
    dlssPreset: 'L',
    dlssInt8: 'off',
    useMfgUnlocker: false,
    subrenderWorkers: 0,
    asyncCompute: false,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    skipIntro: true,
    keptMipsMb: 1600,
    streamBudget: 3000,
    cardBudget: null,
    mipBias: null,
    lazyPipelines: false,
    weatherFix: false,
    frameGenerator: 'xess',
    rt: 'hardware',
    memoryMode: 'auto',
    cpuCoresPolicy: 'fast',
    shaderReplaceMode: 'auto',
  }
}

test('exact match for dukkan-enhanced-visuals returns true', () => {
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-visuals',
      enhancedVisualsProfile,
      { ...enhancedVisualsProfile.gameSettings },
      matchingEnhancedVisualsLaunch(),
      defaultLaunch,
    ),
    true,
  )
})

test('dukkan-enhanced-visuals rejects stale texture_detail, wrong dlssPreset, or skipIntro false', () => {
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-visuals',
      enhancedVisualsProfile,
      { ...enhancedVisualsProfile.gameSettings, texture_detail: '1 level down' },
      matchingEnhancedVisualsLaunch(),
      defaultLaunch,
    ),
    false,
  )
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-visuals',
      enhancedVisualsProfile,
      { ...enhancedVisualsProfile.gameSettings },
      { ...matchingEnhancedVisualsLaunch(), dlssPreset: 'default' },
      defaultLaunch,
    ),
    false,
  )
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-visuals',
      enhancedVisualsProfile,
      { ...enhancedVisualsProfile.gameSettings },
      { ...matchingEnhancedVisualsLaunch(), skipIntro: false },
      defaultLaunch,
    ),
    false,
  )
})

test('old series-s config promotes to custom under dukkan-enhanced-visuals', () => {
  const oldSeriesSVals = {
    ...enhancedVisualsProfile.gameSettings,
    frame_rate: 'unlimited',
  }
  const oldSeriesSLaunch = {
    ...matchingEnhancedVisualsLaunch(),
    dlssPreset: 'K',
    streamBudget: null,
    asyncCompute: true,
  }
  assert.equal(
    doesConfigMatchPreset(
      'dukkan-enhanced-visuals',
      enhancedVisualsProfile,
      oldSeriesSVals,
      oldSeriesSLaunch,
      defaultLaunch,
    ),
    false,
  )
})
