import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import vm from 'node:vm'
import {
  dualsenseFields,
  friendlyDescriptions,
  graphicsTabFields,
  hdrSliderFields,
  hdrTabFields,
  keybindGroups,
  launchFields,
  postfxFields,
  upscalingTabFields,
  walkScaleControl,
} from '../src/controls.ts'
import en from '../src/i18n/en.json' with { type: 'json' }
import ar from '../src/i18n/ar.json' with { type: 'json' }

const HERE = path.dirname(fileURLToPath(import.meta.url))
const LAUNCHER_ROOT = path.resolve(HERE, '..')

function readLauncherText(relPath: string): string {
  return fs.readFileSync(path.join(LAUNCHER_ROOT, relPath), 'utf8')
}

test('Quick Play 780x500 vs Full View 1360x880 contracts across main.rs, main.ts, and types.ts', () => {
  const rustMain = readLauncherText('src-tauri/src/main.rs')
  const tsMain = readLauncherText('src/main.ts')
  const tsTypes = readLauncherText('src/types.ts')

  assert.match(rustMain, /const QUICK_PLAY_W:\s*f64\s*=\s*780\.0;/)
  assert.match(rustMain, /const QUICK_PLAY_H:\s*f64\s*=\s*500\.0;/)
  assert.match(rustMain, /const FULL_WINDOW_W:\s*f64\s*=\s*1360\.0;/)
  assert.match(rustMain, /const FULL_WINDOW_H:\s*f64\s*=\s*880\.0;/)
  assert.match(rustMain, /tauri_plugin_single_instance::init/)
  assert.match(rustMain, /--quick-play/)
  assert.match(rustMain, /--wait-ms/)

  assert.match(tsMain, /function mountQuickPlayShell\(\)/)
  assert.match(tsMain, /function renderQuickPlayView\(\)/)
  assert.match(tsMain, /gta6-quick-play\.webp/)
  assert.match(tsMain, /async function expandToFullWindow\(\)/)
  assert.match(tsMain, /const STUDIO_DESIGN_W\s*=\s*1360/)
  assert.match(tsMain, /const STUDIO_DESIGN_H\s*=\s*880/)
  assert.match(tsTypes, /export interface LaunchMode\s*\{\s*quickPlay:\s*boolean\s*\}/)
})

test('VRAM meter/sliders (renderFitBar, renderFitHint, renderHomeFitPill, streamBudget, cardBudget) are removed from UI tabs', () => {
  const tsMain = readLauncherText('src/main.ts')
  const tsControls = readLauncherText('src/controls.ts')
  const indexHtml = readLauncherText('index.html')

  assert.doesNotMatch(tsMain, /home-vram-meter|quick-modal-vram-meter|renderFitBar|renderFitHint|renderHomeFitPill|open-vram-fit/)
  assert.doesNotMatch(tsControls, /['"](?:streamBudget|cardBudget)['"]/)
  assert.doesNotMatch(indexHtml, /home-vram-meter|quick-modal-vram-meter/)
})

test('Engine v1.0 badge and Previous Version (v{version}) rollback UI replace legacy Classic rollback', () => {
  const tsMain = readLauncherText('src/main.ts')
  assert.equal(en.brand.engineBadge, 'Engine v1.0')
  assert.match(ar.brand.engineBadge, /v1\.0/)
  assert.equal(en.updates.previousVersionTitle, 'Previous Version (v{version})')
  assert.match(ar.updates.previousVersionTitle, /v\{version\}/)

  assert.match(tsMain, /t\('brand\.engineBadge'\)/)
  assert.match(tsMain, /t\('updates\.engineV1Desc'\)/)
  assert.match(tsMain, /t\('updates\.previousVersionTitle'/)
  assert.match(tsMain, /t\('updates\.previousVersionBtn'/)
  assert.match(tsMain, /data-action="previous-update-rollback"/)

  // Legacy Classic rollback flow must no longer be invoked from main.ts
  assert.doesNotMatch(tsMain, /classic_rollback_status/)
  assert.doesNotMatch(tsMain, /confirm_new_port_upgrade/)
  assert.doesNotMatch(tsMain, /rollback_to_classic_port/)
  assert.doesNotMatch(tsMain, /classicModalOpen/)
})

test('7 DualSense/input fields + Walk + WalkScale exist in controls.ts and types.ts', () => {
  const tsTypes = readLauncherText('src/types.ts')
  const fieldByKey = new Map(launchFields.map(f => [f.key, f]))

  const requiredInputKeys = [
    'keyboardMouse',
    'dsSpeakerGainDb',
    'dsHapticsGainDb',
    'dsPoliceRadio',
    'dsPs5Feel',
    'dsHapticsLog',
    'xboxLed',
  ] as const

  for (const key of requiredInputKeys) {
    assert.ok(fieldByKey.has(key), `launchFields missing ${key}`)
    assert.match(tsTypes, new RegExp(`\\b${key}\\b`))
  }

  for (const dsKey of [
    'dsSpeakerGainDb',
    'dsHapticsGainDb',
    'dsPoliceRadio',
    'dsPs5Feel',
    'dsHapticsLog',
    'xboxLed',
  ]) {
    assert.ok(dualsenseFields.includes(dsKey), `dualsenseFields missing ${dsKey}`)
  }

  const speakerGain = fieldByKey.get('dsSpeakerGainDb')!
  assert.equal(speakerGain.min, -24)
  assert.equal(speakerGain.max, 24)
  const hapticsGain = fieldByKey.get('dsHapticsGainDb')!
  assert.equal(hapticsGain.min, -24)
  assert.equal(hapticsGain.max, 24)

  assert.equal(walkScaleControl.key, 'walkScale')
  assert.match(tsTypes, /\bwalkScale\?:\s*number\b/)
  const movementGroup = keybindGroups.find(g => g.title === 'Movement & Sprint')
  assert.ok(movementGroup, 'Movement & Sprint keybind group missing')
  assert.ok(movementGroup.actions.some(a => a.key === 'Walk'), 'Walk action missing in Movement & Sprint')
})

test('v10TuneMode is persisted in types.ts and preserved in main.ts alongside 6 Home preset cards', () => {
  const tsTypes = readLauncherText('src/types.ts')
  const tsMain = readLauncherText('src/main.ts')

  assert.match(tsTypes, /v10TuneMode\?:\s*TunePresetId\s*\|\s*string\s*\|\s*null/)
  assert.match(tsMain, /config\.v10TuneMode\s*=\s*'custom'/)
  assert.match(tsMain, /normalizeTuneMode\(config\.v10TuneMode\s*\?\?\s*config\.autoTuneMode\)/)

  // Verify all 6 Home preset cards + custom exist in renderSmartTuneCard
  for (const cardId of ['6gb-vram', '8gb-vram', '10gb-vram', '12gb-vram', 'series-x', 'ps5-pro', 'custom']) {
    assert.match(tsMain, new RegExp(`data-tune-preset="${cardId}"`))
  }
  assert.match(tsMain, /id="tune-cpu-chip"/)
  // Legacy dukkan-enhanced-visuals maps to 6gb-vram in normalizeTuneMode
  assert.match(tsMain, /case 'dukkan-enhanced-visuals':[\s\S]*?return '6gb-vram'/)
})

test('main.rs emits launch-mode-changed and main.ts listens to switch Quick Play (780x500) vs full shell (1360x880)', () => {
  const rustMain = readLauncherText('src-tauri/src/main.rs')
  const tsMain = readLauncherText('src/main.ts')

  assert.match(rustMain, /app\.emit\("launch-mode-changed",\s*LaunchMode\s*\{\s*quick_play\s*\}\)/)
  assert.match(
    tsMain,
    /listen<LaunchMode>\('launch-mode-changed',[\s\S]*?if \(quickPlayMode\) \{\s*tab\s*=\s*'Play'[\s\S]*?mountQuickPlayShell\(\)[\s\S]*?appliedViewportZoom\s*=\s*1[\s\S]*?setZoom\(1\)[\s\S]*?\} else \{\s*mountShell\(\)[\s\S]*?renderPane\(\)[\s\S]*?void syncViewportScale\(\)/,
  )
})

test('P1-1 & P1-2: Save Picker lock sync and Quick Play async state guards in main.ts', () => {
  const tsMain = readLauncherText('src/main.ts')
  assert.match(tsMain, /function updateSavePickerLockState\(\): void/)
  assert.match(tsMain, /updateSavePickerLockState\(\)/)
  assert.match(
    tsMain,
    /else if \(button\.dataset\.saveAction\)\s*\{\s*if \(saveProfilesBusy \|\| isBusyProcess\(\) \|\| nativeProgress\) return/,
  )
  // Shared Play/Quick Play async guards use quickPlayMode || tab === 'Play'
  for (const fnName of ['submitActivationCode', 'refreshActivationStatus', 'refreshReady', 'ensureAllRuntimesInstalled', 'refreshArabicMod', 'refreshRuntimes']) {
    const fnIdx = tsMain.indexOf(`async function ${fnName}(`)
    assert.ok(fnIdx !== -1, `Could not find ${fnName} in main.ts`)
    const snippet = tsMain.slice(fnIdx, fnIdx + 2400)
    assert.match(snippet, /quickPlayMode\s*\|\|\s*tab\s*===\s*'Play'/, `${fnName} must check quickPlayMode || tab === 'Play'`)
  }
})

test('R4 HDR/Tone parity: retired Classic keys removed and Native HDR/tone controls exposed & gated', () => {
  const tsControls = readLauncherText('src/controls.ts')
  const tsMain = readLauncherText('src/main.ts')

  for (const retiredKey of ['hdr_tonemap', 'rr_mode', 'vram_limit', 'texture_bias']) {
    assert.ok(!graphicsTabFields.includes(retiredKey), `graphicsTabFields must not include ${retiredKey}`)
    assert.ok(!upscalingTabFields.includes(retiredKey), `upscalingTabFields must not include ${retiredKey}`)
    assert.equal(friendlyDescriptions[retiredKey], undefined, `friendlyDescriptions must not include ${retiredKey}`)
    assert.doesNotMatch(tsControls, new RegExp(`['"]${retiredKey}['"]`))
    assert.doesNotMatch(tsMain, new RegExp(`['"]${retiredKey}['"]`))
  }

  for (const nativeKey of ['hdr_brightness_multiplier', 'hdr_peak_nits']) {
    assert.ok(hdrTabFields.includes(nativeKey), `hdrTabFields missing ${nativeKey}`)
    assert.ok(!graphicsTabFields.includes(nativeKey), `graphicsTabFields should not duplicate ${nativeKey}`)
  }
  assert.ok(hdrTabFields.includes('hdr'), 'hdrTabFields missing hdr')
  assert.ok(!graphicsTabFields.includes('hdr'), 'graphicsTabFields should not duplicate hdr')
  assert.ok(graphicsTabFields.includes('color_temperature'), 'graphicsTabFields missing color_temperature')
  assert.ok(hdrSliderFields.includes('hdr_brightness_multiplier'))
  assert.ok(hdrSliderFields.includes('hdr_peak_nits'))
  assert.ok(upscalingTabFields.includes('neural_rendering'))
  assert.ok(upscalingTabFields.includes('nr_color_tone'))
  assert.match(
    tsMain,
    /settingValue\('neural_rendering'\)\s*!==\s*'on'[\s\S]*?offHint:\s*t\('settings\.nrEnabledHint'\)/,
  )
})

test('R6 prep completion active gating requires nativeProgress and refreshes native state when cleared', () => {
  const tsMain = readLauncherText('src/main.ts')
  assert.match(tsMain, /active:\s*Boolean\(process\?\.active\s*&&\s*process\.kind\s*===\s*'play'\s*&&\s*nativeProgress\)/)
  assert.match(tsMain, /const activePlay\s*=\s*Boolean\(process\?\.active\s*&&\s*process\.kind\s*===\s*'play'\s*&&\s*nativeProgress\)/)
  assert.match(tsMain, /listen<NativeProgress \| null>\('native-progress',[\s\S]*?if\s*\(prev\s*!==\s*null\s*&&\s*process\?\.active\)\s*\{\s*nativeStateRefreshing\s*=\s*true\s+void refreshNativeState\(\)/)
})

function loadCpuTunedEvaluator(tsMain: string) {
  const fnMatch =
    /function isActiveConfigCpuTuned\(mode: TuneMode, styleOverride\?: VramTierStyle\): boolean \{[\s\S]*?\n\}\s*\n\s*function parseDensityPct\(raw: string\): number \{[\s\S]*?\n\}/.exec(
      tsMain,
    )
  assert.ok(fnMatch, 'Could not locate isActiveConfigCpuTuned + parseDensityPct in main.ts')
  const jsSource = fnMatch[0]
    .replace('function isActiveConfigCpuTuned(mode: TuneMode, styleOverride?: VramTierStyle): boolean', 'function isActiveConfigCpuTuned(mode, styleOverride)')
    .replace('const style: VramTierStyle =', 'const style =')
    .replace('function parseDensityPct(raw: string): number', 'function parseDensityPct(raw)')

  return (opts: {
    mode: string
    style?: 'performance' | 'balanced' | 'quality' | 'ultra'
    cpuTier?: 'low' | 'mid' | 'high'
    logicalCores?: number
    cpu?: string
    settings: Record<string, string>
  }): boolean => {
    const context = {
      hardware: {
        logicalCores: opts.logicalCores ?? 12,
        cpu: opts.cpu ?? 'Intel Core i5-12400F',
      },
      hardwareProfile: opts.cpuTier ? { cpuTier: opts.cpuTier } : undefined,
      settingValue: (key: string) => opts.settings[key] ?? 'default',
    }
    return Boolean(
      vm.runInNewContext(
        `${jsSource}\nisActiveConfigCpuTuned(${JSON.stringify(opts.mode)}, ${JSON.stringify(opts.style)});`,
        context,
      ),
    )
  }
}

test('isActiveConfigCpuTuned compares CPU tier caps (50/40/40, 80/65/65, 100/100/100) against card+tier ceilings cleanly', () => {
  const tsMain = readLauncherText('src/main.ts')
  const evaluate = loadCpuTunedEvaluator(tsMain)

  // 6gb-vram default (performance) is 40/25/25 <= Low CPU cap: must NOT trigger CPU-tuned
  assert.equal(
    evaluate({
      mode: '6gb-vram',
      style: 'performance',
      cpuTier: 'low',
      logicalCores: 6,
      settings: { draw_scale: '40%', crowd_density: '25%', traffic_density: '25%' },
    }),
    false,
  )
  // 6gb-vram balanced is 50/40/40 == Low CPU cap: must NOT trigger CPU-tuned
  assert.equal(
    evaluate({
      mode: '6gb-vram',
      style: 'balanced',
      cpuTier: 'low',
      logicalCores: 6,
      settings: { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' },
    }),
    false,
  )
  // 6gb-vram quality is 60/50/50 > Low CPU cap: DOES trigger CPU-tuned on Low CPU
  assert.equal(
    evaluate({
      mode: '6gb-vram',
      style: 'quality',
      cpuTier: 'low',
      logicalCores: 6,
      settings: { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' },
    }),
    true,
  )

  // 8gb-vram performance is 50/40/40 == Low CPU cap: must NOT falsely trigger CPU-tuned
  assert.equal(
    evaluate({
      mode: '8gb-vram',
      style: 'performance',
      cpuTier: 'low',
      logicalCores: 8,
      settings: { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' },
    }),
    false,
  )

  // 8gb-vram balanced (60/50/50) on Low CPU capped down to 50/40/40 DOES trigger CPU-tuned
  assert.equal(
    evaluate({
      mode: '8gb-vram',
      style: 'balanced',
      cpuTier: 'low',
      logicalCores: 8,
      settings: { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' },
    }),
    true,
  )

  // 10gb-vram balanced has 80/65/65 ceiling == Mid CPU cap (80/65/65): must NOT trigger CPU-tuned on Mid CPU
  assert.equal(
    evaluate({
      mode: '10gb-vram',
      style: 'balanced',
      cpuTier: 'mid',
      logicalCores: 12,
      settings: { draw_scale: '80%', crowd_density: '65%', traffic_density: '65%' },
    }),
    false,
  )
  // 10gb-vram quality (90/65/65) capped to 80/65/65 on Mid CPU DOES trigger CPU-tuned
  assert.equal(
    evaluate({
      mode: '10gb-vram',
      style: 'quality',
      cpuTier: 'mid',
      logicalCores: 12,
      settings: { draw_scale: '80%', crowd_density: '65%', traffic_density: '65%' },
    }),
    true,
  )

  // 12gb-vram performance (80/65/65) == Mid CPU cap: must NOT trigger CPU-tuned on Mid CPU
  assert.equal(
    evaluate({
      mode: '12gb-vram',
      style: 'performance',
      cpuTier: 'mid',
      logicalCores: 12,
      settings: { draw_scale: '80%', crowd_density: '65%', traffic_density: '65%' },
    }),
    false,
  )

  // 12gb-vram balanced/quality, series-x, ps5-pro on Mid CPU capped to 80/65/65 DO trigger CPU-tuned
  for (const [mode, style] of [
    ['12gb-vram', 'balanced'],
    ['12gb-vram', 'quality'],
    ['series-x', undefined],
    ['ps5-pro', undefined],
  ] as const) {
    assert.equal(
      evaluate({
        mode,
        style,
        cpuTier: 'mid',
        logicalCores: 12,
        settings: { draw_scale: '80%', crowd_density: '65%', traffic_density: '65%' },
      }),
      true,
      `${mode}/${style ?? 'default'} on mid CPU with 80/65/65 should report CPU-tuned`,
    )
    // High CPU (or X3D) with default/100% does NOT trigger CPU-tuned
    assert.equal(
      evaluate({
        mode,
        style,
        cpuTier: 'high',
        logicalCores: 16,
        cpu: 'AMD Ryzen 7 7800X3D',
        settings: { draw_scale: '100%' },
      }),
      false,
      `${mode}/${style ?? 'default'} on high/X3D CPU should not report CPU-tuned`,
    )
  }

  // Fallback X3D / >=20 threads detection without hardwareProfile also stays non-tuned on 12gb-vram
  assert.equal(
    evaluate({
      mode: '12gb-vram',
      logicalCores: 16,
      cpu: 'AMD Ryzen 7 9800X3D',
      settings: { draw_scale: '100%' },
    }),
    false,
  )

  // Custom mode never reports CPU-tuned
  assert.equal(
    evaluate({
      mode: 'custom',
      cpuTier: 'low',
      settings: { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' },
    }),
    false,
  )

  // Ultra ceilings: 6gb=70/50/50, 8gb=60/50/50, 10gb=100/75/75, 12gb=100/100/100
  assert.equal(
    evaluate({
      mode: '6gb-vram',
      style: 'ultra',
      cpuTier: 'low',
      logicalCores: 6,
      settings: { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' },
    }),
    true,
  )
  assert.equal(
    evaluate({
      mode: '10gb-vram',
      style: 'ultra',
      cpuTier: 'mid',
      logicalCores: 12,
      settings: { draw_scale: '80%', crowd_density: '65%', traffic_density: '65%' },
    }),
    true,
  )
  assert.equal(
    evaluate({
      mode: '10gb-vram',
      style: 'ultra',
      cpuTier: 'high',
      logicalCores: 16,
      cpu: 'AMD Ryzen 7 7800X3D',
      settings: { draw_scale: '100%', crowd_density: '75%', traffic_density: '75%' },
    }),
    false,
  )
})

test('i18n Graphics Profiles, v0.8.4 switch, ReBAR, quickModal sections, and Arabic saves.newSaveBtn contract', () => {
  assert.equal(en.play.smartTuneTitle, 'Graphics Profiles')
  assert.equal(ar.play.smartTuneTitle, 'أوضاع الرسوميات')
  assert.equal(ar.saves.newSaveBtn, '+ تخزين جديد')

  for (const dict of [en, ar] as const) {
    assert.ok(dict.vramModePerf && dict.vramModeBalanced && dict.vramModeQuality && dict.vramModeUltra)
    assert.ok(dict.play.ultra8gbWarnShort && dict.play.ultra8gbFallbackBtn)
    assert.ok(dict.quickModal.ultra8gbWarn)
    assert.ok(dict.keybinds.restoreClassicBtn && dict.keybinds.restoreClassicTip)
    for (const k of [
      'titlebarSwitchV084Btn', 'titlebarSwitchV084Tip', 'v084BannerText', 'v084BannerLink',
      'v084ModalTitle', 'v084ModalBodyOffline', 'v084ModalBodyOnline', 'v084ModalConfirm',
      'v084ModalCancel', 'v084Switching', 'checkAgain', 'upToDateShort', 'tryAgain',
    ] as const) {
      assert.ok(dict.updates[k], `missing updates.${k}`)
    }
    for (const k of ['ready', 'devModeOff', 'rebarOff', 'unsupportedGpu', 'nonNvidia', 'openDevSettings'] as const) {
      assert.ok(dict.rebar[k], `missing rebar.${k}`)
    }
    assert.ok(dict.runtimes.quickPlayBar)
    for (const k of [
      'sectionDisplay', 'sectionUpscaling', 'sectionTextures', 'sectionLighting', 'sectionSystem',
      'tierLabel', 'resetToCardTier', 'vrsHeldHint', 'asyncHint', 'groupSunShadows',
    ] as const) {
      assert.ok(dict.quickModal[k], `missing quickModal.${k}`)
    }
  }
})

test('4-tier VRAM pill switch, Ultra RR/L-INT8, 8 GB Ultra warning, and Classic keybinds restore contracts', () => {
  const tsMain = readLauncherText('src/main.ts')
  const tsTypes = readLauncherText('src/types.ts')

  assert.match(tsTypes, /export type VramTierStyle = 'performance' \| 'balanced' \| 'quality' \| 'ultra'/)
  assert.match(tsTypes, /vramTierStyles\?: Partial<Record<TuneCardId, VramTierStyle>>/)
  assert.match(tsMain, /data-variant="performance"/)
  assert.match(tsMain, /data-variant="balanced"/)
  assert.match(tsMain, /data-variant="quality"/)
  assert.match(tsMain, /data-variant="ultra"/)
  assert.match(tsMain, /aria-pressed="\$\{activeVariant === 'performance'\}"/)
  assert.match(tsMain, /aria-pressed="\$\{activeVariant === 'balanced'\}"/)
  assert.match(tsMain, /aria-pressed="\$\{activeVariant === 'quality'\}"/)
  assert.match(tsMain, /aria-pressed="\$\{activeVariant === 'ultra'\}"/)
  assert.match(tsMain, /function shouldShow8gbUltraVramWarning\(/)
  assert.match(tsMain, /id="\$\{compact \? 'home-ultra8gb-warn' : 'quick-modal-ultra8gb-warn'\}"/)
  assert.match(tsMain, /dlssInt8:\s*!is40 && !is50 \? 'l-int8' : 'off'/)
  assert.match(tsMain, /data-action="restore-classic-keybinds"/)
  assert.match(tsMain, /case 'restore-classic-keybinds':/)
  assert.match(tsMain, /async function resetBindingsToDefaults\(\): Promise<void>/)
  assert.match(tsMain, /aria-label="\$\{esc\(groupLabel\)\}"/)
  assert.match(tsMain, /id="quick-modal-tier-bar"/)
  assert.match(tsMain, /quick-modal-custom-badge/)
  assert.match(tsMain, /data-action="reset-quick-tier"/)
  assert.match(tsMain, /vrsHeldHint/)
  assert.match(tsMain, /asyncHint/)
  assert.match(tsMain, /Default \(M · RTX 20\/30: K\)/)
  assert.match(tsMain, /if \(mode === normalizeTuneMode\(config\.autoTuneMode\)\)/)
  assert.match(tsMain, /const canRr = isRtx && vramGb >= 11\b/)
  assert.match(tsMain, /rtx\\s\*pro\\s\*\(\?:6000\|5000\|4500\|4000\|2000\)/)
  assert.match(tsMain, /\\bl40s\?\\b/)
})

test('Custom Quick Settings is the single source of truth for all 12 VRAM tier keys (zero hidden overrides)', () => {
  const tsMain = readLauncherText('src/main.ts')
  const tsTypes = readLauncherText('src/types.ts')
  const pcsetupRs = readLauncherText('src-tauri/src/pcsetup.rs')

  // Card selector + per-(card, tier) overrides + status badge
  assert.match(tsTypes, /vramTierOverrides\?:\s*Record<string,\s*Values>/)
  assert.match(tsMain, /data-action="quick-select-card"/)
  assert.match(tsMain, /quick-modal-edited-badge/)
  assert.match(tsMain, /quick-modal-default-badge/)
  assert.match(tsMain, /case 'quick-select-card':/)

  // Extract every game_settings key inserted in the 4 VRAM cards in pcsetup.rs
  const blockStart = pcsetupRs.indexOf('"6gb-vram" =>')
  const blockEnd = pcsetupRs.indexOf('"series-x" =>', blockStart)
  assert.ok(blockStart !== -1 && blockEnd > blockStart)
  const vramBlock = pcsetupRs.slice(blockStart, blockEnd)
  const keysInPcsetup = new Set<string>()
  for (const m of vramBlock.matchAll(/\("([a-z][a-z0-9_]+)",\s*[^)]+\)/g)) {
    keysInPcsetup.add(m[1])
  }
  for (const m of vramBlock.matchAll(/insert\("([a-z][a-z0-9_]+)"/g)) {
    keysInPcsetup.add(m[1])
  }

  // Extract renderQuickSettingsModal body
  const modalStart = tsMain.indexOf('function renderQuickSettingsModal()')
  const modalEnd = tsMain.indexOf('function formatGbShort(', modalStart)
  assert.ok(modalStart !== -1 && modalEnd > modalStart)
  const modalSrc = tsMain.slice(modalStart, modalEnd)

  // Every key emitted by the 4 VRAM cards must be visibly rendered in renderQuickSettingsModal
  // (display_mode/hdr live outside modal; dlss_preset maps to quick-dlss-preset launch select;
  // postfxFields are mapped dynamically inside the Screen Effects grid).
  const allowOutsideModal = new Set(['display_mode', 'hdr', 'dlss_preset'])
  const postfxSet = new Set(postfxFields)
  const hiddenKeys = [...keysInPcsetup].filter(k => {
    if (allowOutsideModal.has(k)) return false
    if (postfxSet.has(k) && modalSrc.includes('postfxFields.map(')) return false
    return !modalSrc.includes(`'${k}'`) && !modalSrc.includes(`"${k}"`)
  })
  assert.deepEqual(hiddenKeys, [], `Hidden engine-only preset keys missing from Custom Quick Settings: ${hiddenKeys.join(', ')}`)

  // All 8 newly exposed labels must exist in ar.json exact map
  const exactAr = (ar as Record<string, Record<string, string>>).exact ?? {}
  for (const label of [
    'Small object cull size',
    'People props texture limit',
    'Decal quality',
    'Particle quality',
    'Grass shadows',
    'Long shadows',
    'Particle shadows',
    'Screen-space samples',
  ]) {
    assert.ok(exactAr[label] && /[\u0600-\u06FF]/.test(exactAr[label]), `Missing Arabic exact translation for "${label}"`)
  }

  for (const dict of [en, ar] as const) {
    for (const k of ['cardSelectorLabel', 'presetDefaultBadge', 'presetEditedBadge', 'groupShadowsEffects'] as const) {
      assert.ok(dict.quickModal[k], `missing quickModal.${k}`)
    }
  }
})

test('Dual-Engine v1.0 keeps Play & updates unlocked via Classic Compatibility while gating Direct Native on ReBAR readiness with zero BIOS nag', () => {
  const tsMain = readLauncherText('src/main.ts')
  const tsTypes = readLauncherText('src/types.ts')
  const rsMain = readLauncherText('src-tauri/src/main.rs')
  const rsHardware = readLauncherText('src-tauri/src/hardware.rs')

  assert.match(tsTypes, /engine\?:\s*'auto'\s*\|\s*'classic'\s*\|\s*'native'/)
  assert.match(tsTypes, /interface ClassicPrepProgress/)
  assert.match(tsTypes, /interface ClassicPrepDone/)
  assert.match(tsMain, /function isRebarBlocked\(\): boolean \{\s*return false\s*\}/)
  assert.match(tsMain, /function renderClassicPrepDock\(/)
  assert.match(tsMain, /data-action="classic-prep-cancel"/)
  assert.match(tsMain, /case 'prepare-direct-native':[\s\S]*?launchProcess\('play', 'native'\)/)
  assert.match(tsMain, /function renderDriver621FgWarningHtml\(/)
  assert.match(tsMain, /dualEngineStatus\.capabilities\.beerRr/)
  assert.match(tsMain, /dualEngineStatus\.capabilities\.rrPreset/)
  assert.match(tsMain, /dualEngineStatus\.capabilities\.nvapiCvv/)
  assert.match(tsMain, /function renderRebarEligibilityModal\(\)/)
  assert.match(tsMain, /case 'open-rebar-modal':/)
  assert.match(tsMain, /case 'auto-enable-rebar':/)
  assert.match(tsMain, /raw\.includes\('REBAR_REQUIRED'\)/)

  assert.match(rsHardware, /pub fn is_eligible\(&self\) -> bool/)
  assert.match(rsHardware, /pub fn resolve_active_engine\(/)
  assert.match(rsMain, /REBAR_REQUIRED\|/)
  assert.match(rsMain, /fn auto_enable_rebar\(/)

  for (const dict of [en, ar] as const) {
    for (const k of [
      'autoEnableBtn', 'autoEnableBusy', 'autoEnableDone', 'autoEnableStillOff', 'closeBtn',
    ] as const) {
      assert.ok(dict.rebar[k], `missing rebar.${k}`)
    }
    for (const k of [
      'badgeNative', 'badgeClassic', 'upgradeBannerTitle', 'upgradeBannerBody',
      'upgradeBannerAction', 'engineModeLabel', 'engineModeAuto', 'engineModeClassic',
      'engineModeNative', 'driver621FgTitle', 'driver621FgBody',
      'classicPrepIdleTitle', 'classicPrepIdleDesc', 'classicPrepDesc',
      'classicPrepCanceled', 'classicPrepFailed', 'classicLowDiskTitle', 'classicLowDiskBody',
    ] as const) {
      assert.ok(dict.dualEngine[k], `missing dualEngine.${k}`)
      assert.doesNotMatch(String(dict.dualEngine[k]), /\b(BIOS|Above 4G|CSM|VBIOS)\b/i)
    }
  }
})

test('Home removes redundant v0.8.4 compatibility strip and Settings -> Keybinds splits cleanly into Keyboard & Mouse (JF Native Controls always ON) and Controller tabs', () => {
  const tsMain = readLauncherText('src/main.ts')
  const dukkanCss = readLauncherText('src/dukkan.css')

  // Redundant #home-v084-link strip is removed from Home (titlebar switch stays intact)
  assert.doesNotMatch(tsMain, /id="home-v084-link"/)
  assert.match(tsMain, /data-action="open-v084-modal"/)

  // Accessible 2-tab Controls structure: Keyboard & Mouse + Controller
  assert.match(tsMain, /id="controls-tab-keyboard"/)
  assert.match(tsMain, /id="controls-tab-controller"/)
  assert.match(tsMain, /id="controls-panel-keyboard"/)
  assert.match(tsMain, /id="controls-panel-controller"/)
  assert.match(tsMain, /class="controls-subtabs" role="tablist"/)
  assert.match(tsMain, /data-controls-subtab="keyboard"/)
  assert.match(tsMain, /data-controls-subtab="controller"/)

  // JF PC Native Controls stays active & visible alongside Mouse & PC Keybinds (never early-returns hiding settings)
  assert.match(tsMain, /id="jf-native-controls-card"/)
  assert.match(tsMain, /id="jf-native-status-pill"/)
  assert.match(tsMain, /id="kb-sec-mouse"/)
  assert.match(tsMain, /id="kb-sec-actions"/)
  assert.doesNotMatch(tsMain, /if \(mode === 'jf_native'\) \{\s*return `\$\{selectorHtml\}\$\{renderJfNativeControlsCard\(\)\}`/)

  // Controller tab contains DualSense / PlayStation / Xbox / Button Prompts / Shortcuts
  assert.match(tsMain, /function renderControllerTabPanel\(\): string/)
  assert.match(tsMain, /id="ctrl-sec-general"/)
  assert.match(tsMain, /id="ctrl-sec-dualsense"/)
  assert.match(tsMain, /id="ctrl-sec-audio"/)
  assert.match(tsMain, /id="ctrl-sec-other"/)
  assert.match(tsMain, /id="ctrl-sec-shortcuts"/)

  // Zero-scroll Home compaction CSS + accessible tab underline indicator
  assert.match(dukkanCss, /\.canvas\.is-home \.dual-engine-banner/)
  assert.match(dukkanCss, /\.controls-subtab\[aria-selected="true"\]::after/)

  for (const dict of [en, ar] as const) {
    for (const k of [
      'tabsAria', 'tabKeyboardMouse', 'tabController', 'jfStatusActive', 'jfStatusPaused',
      'jfAlwaysOnHint', 'kbInputSection', 'kbDisabledNote',
      'controllerSectionGeneral', 'controllerSectionDualSense', 'controllerSectionAudio',
      'controllerSectionOther', 'controllerSectionShortcuts', 'controllerShortcutsDesc',
      'shortcutMangoLabel', 'shortcutViseLabel', 'shortcutJfLabel', 'shortcutOverlayLabel',
      'controllerResetDone',
    ] as const) {
      assert.ok(dict.keybinds[k], `missing keybinds.${k}`)
    }
  }
})

test('Stage 2 Classic 8 GB preset parity between pcsetup.rs and main.ts keeps medium streaming, rt_directional_shadows=low, and beer_rr=off', () => {
  const tsMain = readLauncherText('src/main.ts')
  const rsPcsetup = readLauncherText('src-tauri/src/pcsetup.rs')
  const classicFn = tsMain.slice(
    tsMain.indexOf('function applyClassicFallbackOverrides('),
    tsMain.indexOf('function fallbackHardwareProfile('),
  )
  assert.match(classicFn, /gs\.beer_rr = 'off'/)
  assert.match(classicFn, /gs\.frame_generator = fgMult === 'off' \? 'default' : fgGen/)
  assert.match(classicFn, /gs\.texture_streaming_quality =\s*effectiveVariant === 'performance' \? 'low' : 'medium'/)
  assert.doesNotMatch(classicFn, /gs\.rt_directional_shadows = 'default'/)

  const fallbackFn = tsMain.slice(
    tsMain.indexOf('function fallbackHardwareProfile('),
    tsMain.indexOf('function fallbackNativeHardwareProfile('),
  )
  assert.match(fallbackFn, /const isAmd = !isRtx && \/amd\|radeon\/i\.test\(gpuLower\)/)
  assert.match(fallbackFn, /const isIntel = !isRtx && !isAmd && \/intel\|arc\/i\.test\(gpuLower\)/)

  const classicRs = rsPcsetup.slice(
    rsPcsetup.indexOf('if preset_engine == PresetEngine::Classic'),
    rsPcsetup.indexOf('pub fn recommended_preset('),
  )
  assert.match(classicRs, /profile\.game_settings\.insert\("beer_rr",\s*"off"\);/)
  assert.match(classicRs, /let tex_stream = if vram_style == "performance" \{/)
  assert.doesNotMatch(classicRs, /"rt_directional_shadows",\s*crate::settings::DEFAULT/)
  assert.doesNotMatch(rsPcsetup, /initial baseline pending ReBAR-OFF autotuner pass/)
})
