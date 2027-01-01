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

test('Engine version badge and Previous Version (v{version}) rollback UI replace legacy Classic rollback', () => {
  const tsMain = readLauncherText('src/main.ts')
  assert.equal(en.brand.engineBadge, 'Engine v1.1.0-dukkangames.1')
  assert.match(ar.brand.engineBadge, /v1\.1\.0-dukkangames\.1/)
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

test('v10TuneMode, vramResolutions, and 6 VRAM preset cards + Custom bar are wired cleanly in types.ts and main.ts', () => {
  const tsTypes = readLauncherText('src/types.ts')
  const tsMain = readLauncherText('src/main.ts')

  assert.match(tsTypes, /v10TuneMode\?:\s*TunePresetId\s*\|\s*string\s*\|\s*null/)
  assert.match(tsTypes, /vramResolutions\?:\s*Record<string,\s*string>/)
  assert.doesNotMatch(tsTypes, /VramTierStyle|vramTierStyles/)
  assert.doesNotMatch(tsMain, /VramTierStyle|vramTierStyles|vramTierStyle/)

  assert.match(tsMain, /config\.v10TuneMode\s*=\s*'custom'/)
  assert.match(tsMain, /normalizeTuneMode\(config\.v10TuneMode\s*\?\?\s*config\.autoTuneMode\)/)

  // Verify all 6 VRAM preset cards + full-width custom bar exist in renderSmartTuneCard
  const cardFnStart = tsMain.indexOf('function renderSmartTuneCard()')
  const cardFnEnd = tsMain.indexOf('function renderChoiceSelectHtml', cardFnStart)
  assert.ok(cardFnStart !== -1 && cardFnEnd > cardFnStart)
  const cardHtml = tsMain.slice(cardFnStart, cardFnEnd)
  const presetMatches = [...cardHtml.matchAll(/\{\s*id:\s*'([^']+)'/g)].map(m => m[1])
  assert.match(cardHtml, /data-tune-preset="\$\{c\.id\}"/)
  assert.match(cardHtml, /data-tune-preset="custom"/)
  assert.deepEqual([...presetMatches, 'custom'], [
    '6gb-vram',
    '8gb-vram',
    '10gb-vram',
    '12gb-vram',
    '16gb-vram',
    '24gb-vram',
    'custom',
  ])
  assert.doesNotMatch(cardHtml, /data-tune-preset="(?:series-x|ps5-pro)"/)
  assert.doesNotMatch(cardHtml, /is-recommended/)
  assert.doesNotMatch(cardHtml, /tune-preset-badge/)
  assert.doesNotMatch(cardHtml, /c\.descKey/)
  assert.match(cardHtml, /tune-preset-btn is-custom/)
  assert.match(tsMain, /id="tune-cpu-chip"/)

  // Legacy preset migrations in normalizeTuneMode
  assert.match(tsMain, /case 'dukkan-enhanced-visuals':[\s\S]*?return '6gb-vram'/)
  assert.match(tsMain, /case 'series-x':[\s\S]*?return '12gb-vram'/)
  assert.match(tsMain, /case 'ps5-pro':[\s\S]*?return '16gb-vram'/)

  // <card>:<res> override slot keying & v10| signature at both startup and refreshDualEngineStatus
  assert.match(tsMain, /function tierOverrideKey\(card: TuneCardId, res: VramResolutionSlug\): string \{\s*return `\$\{card\}:\$\{res\}`\s*\}/)
  assert.match(tsMain, /function defaultVramResolutionFor\(_mode: string\): VramResolutionSlug \{\s*return '1080p'\s*\}/)
  assert.match(tsMain, /if \(!config\.autoTunedSignature\.startsWith\('v10\|'\)\) \{\s*config\.vramTierOverrides = \{\}\s*\}/)
  const v10SigMatches = [...tsMain.matchAll(/`v10\|\$\{[^}]+\}\|\$\{[^}]+\}\|\$\{[^}]+\}\|\$\{[^}]+\}\|\$\{[^}]+\}`/g)]
  assert.ok(v10SigMatches.length >= 2, `Expected >= 2 v10| signature builders in main.ts, found ${v10SigMatches.length}`)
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
    /function isActiveConfigCpuTuned\(mode: TuneMode\): boolean \{[\s\S]*?\n\}\s*\n\s*function parseDensityPct\(raw: string\): number \{[\s\S]*?\n\}/.exec(
      tsMain,
    )
  assert.ok(fnMatch, 'Could not locate isActiveConfigCpuTuned + parseDensityPct in main.ts')
  const jsSource = fnMatch[0]
    .replace('function isActiveConfigCpuTuned(mode: TuneMode): boolean', 'function isActiveConfigCpuTuned(mode)')
    .replace('function parseDensityPct(raw: string): number', 'function parseDensityPct(raw)')

  return (opts: {
    mode: string
    engine?: 'native' | 'classic'
    cpuTier?: 'low' | 'mid' | 'high'
    logicalCores?: number
    cpu?: string
    settings: Record<string, string>
  }): boolean => {
    const context = {
      activePresetEngine: () => opts.engine ?? 'native',
      hardware: {
        logicalCores: opts.logicalCores ?? 12,
        cpu: opts.cpu ?? 'Intel Core i5-12400F',
      },
      hardwareProfile: opts.cpuTier ? { cpuTier: opts.cpuTier } : undefined,
      settingValue: (key: string) => opts.settings[key] ?? 'default',
    }
    return Boolean(
      vm.runInNewContext(
        `${jsSource}\nisActiveConfigCpuTuned(${JSON.stringify(opts.mode)});`,
        context,
      ),
    )
  }
}

test('isActiveConfigCpuTuned compares CPU tier caps (50/40/40, 80/65/65, 100/100/100) against generalized CleanSharp v4 6-card ceilings cleanly', () => {
  const tsMain = readLauncherText('src/main.ts')
  const evaluate = loadCpuTunedEvaluator(tsMain)

  // All 6 cards sit at or below the Low CPU cap (6gb: 40/25/25, 8..24gb: 50/40/40), so even a Low
  // or Mid CPU paired with a 24 GB GPU never triggers CPU-tuned warnings.
  for (const engine of ['native', 'classic'] as const) {
    for (const [mode, settings] of [
      ['6gb-vram', { draw_scale: '40%', crowd_density: '25%', traffic_density: '25%' }],
      ['8gb-vram', { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' }],
      ['10gb-vram', { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' }],
      ['12gb-vram', { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' }],
      ['16gb-vram', { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' }],
      ['24gb-vram', { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' }],
    ] as const) {
      for (const [cpuTier, logicalCores, cpu] of [
        ['low', 6, 'Intel Core i5-9400F'],
        ['mid', 16, 'Intel(R) Core(TM) i5-14400F'],
        ['high', 16, 'AMD Ryzen 7 7800X3D'],
      ] as const) {
        assert.equal(
          evaluate({ mode, engine, cpuTier, logicalCores, cpu, settings: { ...settings } }),
          false,
          `${engine}/${mode}/${cpuTier} should not trigger CPU-tuned`,
        )
      }
    }
  }

  // Fallback X3D / >=20 threads detection without hardwareProfile also stays non-tuned on 12gb-vram
  assert.equal(
    evaluate({
      mode: '12gb-vram',
      engine: 'native',
      logicalCores: 16,
      cpu: 'AMD Ryzen 7 9800X3D',
      settings: { draw_scale: '50%', crowd_density: '40%', traffic_density: '40%' },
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
})

test('i18n Graphics Profiles, 6 VRAM cards, v0.8.4 switch, ReBAR, quickModal sections, and Arabic saves.newSaveBtn contract', () => {
  assert.equal(en.play.smartTuneTitle, 'Graphics Profiles')
  assert.equal(ar.play.smartTuneTitle, 'أوضاع الرسوميات')
  assert.equal(ar.saves.newSaveBtn, '+ تخزين جديد')
  assert.equal(en.play.tune8gbBadge, 'Recommended')
  assert.equal(ar.play.tune8gbBadge, 'موصى به')

  for (const dict of [en, ar] as const) {
    for (const k of [
      'tune6gb', 'tune6gbBadge', 'tune6gbDesc',
      'tune8gb', 'tune8gbBadge', 'tune8gbDesc',
      'tune10gb', 'tune10gbBadge', 'tune10gbDesc',
      'tune12gb', 'tune12gbBadge', 'tune12gbDesc',
      'tune16gb', 'tune16gbBadge', 'tune16gbDesc',
      'tune24gb', 'tune24gbBadge', 'tune24gbDesc',
      'resGroupLabel',
    ] as const) {
      assert.ok(dict.play[k], `missing play.${k}`)
    }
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

test('v1.1 per-card resolution pills, VRAM bucket parity, unselected card pill demotion, decluttered sidebar, and Classic keybinds restore contracts', () => {
  const tsMain = readLauncherText('src/main.ts')
  const tsTypes = readLauncherText('src/types.ts')
  const dukkanCss = readLauncherText('src/dukkan.css')

  assert.match(tsTypes, /export type VramResolutionSlug = '720p' \| '1080p' \| '2k' \| '4k'/)
  assert.match(tsTypes, /vramResolutions\?: Record<string, string>/)
  assert.match(tsMain, /'6gb-vram':\s*\['720p',\s*'1080p'\]/)
  assert.match(tsMain, /'8gb-vram':\s*\['1080p',\s*'2k'\]/)
  assert.match(tsMain, /'10gb-vram':\s*\['1080p',\s*'2k'\]/)
  assert.match(tsMain, /'12gb-vram':\s*\['1080p',\s*'2k',\s*'4k'\]/)
  assert.match(tsMain, /'16gb-vram':\s*\['1080p',\s*'2k',\s*'4k'\]/)
  assert.match(tsMain, /'24gb-vram':\s*\['1080p',\s*'2k',\s*'4k'\]/)
  assert.match(tsMain, /function renderVramResolutionSwitch\(id: TuneCardId, isSelectedCard = true\): string/)
  assert.match(tsMain, /const active = isSelectedCard && activeRes === res/)
  assert.match(tsMain, /is-card-unselected/)
  assert.match(tsMain, /if \(gb <= 0 \|\| gb < 7\.6\) return '6gb-vram'[\s\S]*?if \(gb < 9\.6\) return '8gb-vram'[\s\S]*?if \(gb < 11\.6\) return '10gb-vram'[\s\S]*?if \(gb < 15\.0\) return '12gb-vram'[\s\S]*?if \(gb < 22\.0\) return '16gb-vram'[\s\S]*?return '24gb-vram'/)
  assert.match(dukkanCss, /\.vram-mode-switch\.is-card-unselected\s*\{[\s\S]*?border-color:\s*transparent;[\s\S]*?background:\s*transparent;/)
  assert.match(dukkanCss, /\.tune-preset-btn:not\(\[aria-pressed="true"\]\) \.vram-mode-btn/)
  assert.match(tsMain, /class="rail-utility-bar"/)
  assert.doesNotMatch(tsMain, /<div class="rail-version-card">/)
  assert.match(tsMain, /dlssInt8\s*=\s*isRtx && !is40 && !is50 \? 'l-int8' : 'off'/)
  assert.match(tsMain, /data-action="restore-classic-keybinds"/)
  assert.match(tsMain, /case 'restore-classic-keybinds':/)
  assert.match(tsMain, /async function resetBindingsToDefaults\(\): Promise<void>/)
  assert.match(tsMain, /aria-label="\$\{esc\(groupLabel\)\}"/)
  assert.match(tsMain, /id="quick-modal-tier-bar"/)
  assert.match(tsMain, /quick-modal-custom-badge/)
  assert.match(tsMain, /data-action="reset-quick-tier"/)
  assert.match(tsMain, /rtx\\s\*pro\\s\*\(\?:6000\|5000\|4500\|4000\|2000\)/)
  assert.match(tsMain, /\\bl40s\?\\b/)
})

test('v1.1 slimmed Custom Quick Settings exposes everyday controls cleanly and links power users to All Advanced Settings', () => {
  const tsMain = readLauncherText('src/main.ts')
  const tsTypes = readLauncherText('src/types.ts')

  assert.match(tsTypes, /vramTierOverrides\?:\s*Record<string,\s*Values>/)
  assert.match(tsMain, /data-action="quick-select-card"/)
  assert.match(tsMain, /quick-modal-edited-badge/)
  assert.match(tsMain, /quick-modal-default-badge/)
  assert.match(tsMain, /case 'quick-select-card':/)

  const modalStart = tsMain.indexOf('function renderQuickSettingsModal()')
  const modalEnd = tsMain.indexOf('function formatGbShort(', modalStart)
  assert.ok(modalStart !== -1 && modalEnd > modalStart)
  const modalSrc = tsMain.slice(modalStart, modalEnd)

  // Everyday controls are present in slim Custom modal
  for (const key of [
    'quick-resolution',
    'frame_rate',
    'frame_generation',
    'quick-upscaler-mode',
    'upscaler_sharpening',
    'texture_detail',
    'draw_scale',
    'crowd_density',
    'traffic_density',
    'motion_blur',
    'quick-dlss-preset',
    'quick-dlss-int8',
    'ray_reconstruction',
    'beer_rr',
    'quick-open-advanced',
  ]) {
    assert.ok(modalSrc.includes(key), `Slim Custom Quick Settings missing everyday control: ${key}`)
  }
  // Overcrowded low-level engine knobs are kept in Settings -> Advanced, NOT in Custom modal
  for (const advOnly of ['bvh_quality', 'ssro_sample_count', 'decoration_resolution_shift', 'small_cull_threshold', 'vrs_enabled']) {
    assert.ok(!modalSrc.includes(advOnly), `Slim Custom Quick Settings should not expose advanced knob: ${advOnly}`)
  }

  for (const dict of [en, ar] as const) {
    for (const k of ['cardSelectorLabel', 'presetDefaultBadge', 'presetEditedBadge', 'sectionDlssRt', 'sectionWorld', 'labelFrameBoost', 'labelImageQuality'] as const) {
      assert.ok(dict.quickModal[k], `missing quickModal.${k}`)
    }
  }
})

test('v1.1 Home & Quick Play remove Driver 621 banner, wire Case 6 auto-DRS Fix Now, await refreshDualEngineStatus, and surface Quick Play Fix Now', () => {
  const tsMain = readLauncherText('src/main.ts')
  const bannerStart = tsMain.indexOf('function renderDualEngineBannersHtml()')
  const bannerEnd = tsMain.indexOf('function renderDualEngineAdvancedSection()', bannerStart)
  assert.ok(bannerStart !== -1 && bannerEnd > bannerStart)
  const bannerFn = tsMain.slice(bannerStart, bannerEnd)

  // Driver 621.xx banner removed everywhere
  assert.doesNotMatch(tsMain, /renderDriver621FgWarningHtml|driver621FgTitle|driver621FgBody/)
  // Spurious Faster Mode banner suppressed while Native is active/building
  assert.match(bannerFn, /dualEngineStatus\.canUpgradeToNative && !nativeProgress && dualEngineStatus\.activeEngine !== 'native'/)
  // Case 5/6 needsAutoDrsSetup auto-DRS banner wired with Fix Now action
  assert.match(bannerFn, /dualEngineStatus\.probe\?\.needsAutoDrsSetup/)
  assert.match(bannerFn, /id="auto-drs-setup-banner"/)
  assert.match(bannerFn, /data-action="auto-enable-rebar"/)

  // Quick Play surfaces PC fixes directly via #quick-play-fix-slot and renders Case 5/6 Auto-DRS banner without duplication
  assert.match(tsMain, /function renderQuickPlayFixAlert\(\): string/)
  assert.match(tsMain, /id="quick-play-fix-slot"/)
  assert.match(tsMain, /id="quick-play-fix-card"/)
  // Home & Quick Play both suppress duplicate nvprofile card when Case 5/6 Auto-DRS banner is active
  const homeFixFn = tsMain.slice(
    tsMain.indexOf('function renderHomePcFixAlert()'),
    tsMain.indexOf('function renderQuickPlayFixAlert()'),
  )
  assert.match(homeFixFn, /autoDrsShown && check\.id === 'nvprofile'/)
  const qpFixFn = tsMain.slice(
    tsMain.indexOf('function renderQuickPlayFixAlert()'),
    tsMain.indexOf('function syncHomePcFixSlot()'),
  )
  assert.match(qpFixFn, /autoDrsShown && check\.id === 'nvprofile'/)
  assert.match(tsMain, /function renderQuickPlayView\(\)[\s\S]*?renderDualEngineBannersHtml\(\)/)
  // Minimal-jargon Native Mode ready line (no raw pipelines jargon on Home)
  assert.equal(en.nativePrep.readyLine, 'Native Mode is ready.')
  assert.equal(ar.nativePrep.readyLine, 'الوضع الأصلي جاهز الآن.')

  // Post-fix live refresh awaits refreshDualEngineStatus
  const rebarStart = tsMain.indexOf('async function refreshRebarStatus()')
  const rebarEnd = tsMain.indexOf('async function refreshPreviousUpdateStatus()', rebarStart)
  const rebarSection = tsMain.slice(rebarStart, rebarEnd)
  assert.match(rebarSection, /await refreshDualEngineStatus\(\)/)
  assert.match(rebarSection, /await Promise\.all\(\[refreshDualEngineStatus\(\), refreshSetup\(\)\]\)/)

  // Minimal-jargon EN & AR customer copy
  assert.equal(en.dualEngine.badgeNative, 'Native Mode')
  assert.equal(en.dualEngine.badgeClassic, 'Classic')
  assert.equal(ar.dualEngine.badgeNative, 'الوضع الأصلي')
  assert.equal(ar.dualEngine.badgeClassic, 'كلاسيك')
  for (const dict of [en, ar] as const) {
    assert.ok(dict.dualEngine.case5AutoSetupTitle && dict.dualEngine.case5AutoSetupBody)
    assert.ok(dict.dualEngine.case6AutoDrsTitle && dict.dualEngine.case6AutoDrsBody)
    assert.ok(dict.quickPlay.fixNeeded)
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
      'engineModeNative',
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

test('v1.1 6-card Classic & Direct Native preset parity between pcsetup.rs and main.ts fallback profiles', () => {
  const tsMain = readLauncherText('src/main.ts')
  const rsPcsetup = readLauncherText('src-tauri/src/pcsetup.rs')
  const rsProcess = readLauncherText('src-tauri/src/process.rs')

  const classicFn = tsMain.slice(
    tsMain.indexOf('function applyClassicFallbackOverrides('),
    tsMain.indexOf('function fallbackHardwareProfile('),
  )
  assert.match(classicFn, /gs\.beer_rr = 'off'/)
  assert.match(classicFn, /gs\.async_compute_enabled = 'off'/)
  assert.match(classicFn, /gs\.vrs_enabled = 'off'/)
  assert.match(classicFn, /gs\.upscaler_sharpening = '0\.5'/)
  assert.match(classicFn, /gs\.perf_alerts = 'off'/)
  assert.match(classicFn, /gs\.frame_rate = '30'/)
  assert.match(classicFn, /const upscalerMode = 'balanced'/)
  assert.match(classicFn, /const baseDlssPreset = isRtx \? 'L' : 'default'/)
  assert.doesNotMatch(classicFn, /CLASSIC_SMOOTH_ENV_FX|CLASSIC_SAFE_RT_SHADOW_TRIMS|CLASSIC_SAFE_DIR_SHADOW_TRIMS/)
  assert.match(classicFn, /keptMipsMb = 128/)
  assert.match(classicFn, /streamBudget = 1500/)
  assert.match(classicFn, /keptMipsMb = 512/)
  assert.match(classicFn, /streamBudget = 3000/)
  assert.match(classicFn, /keptMipsMb = 640/)
  assert.match(classicFn, /streamBudget = 3500/)
  assert.match(classicFn, /keptMipsMb = 768/)
  assert.match(classicFn, /streamBudget = 4000/)
  assert.match(classicFn, /keptMipsMb = 1024/)
  assert.match(classicFn, /streamBudget = 5000/)
  assert.match(classicFn, /keptMipsMb = 1536/)
  assert.match(classicFn, /streamBudget = 6000/)

  const nativeFn = tsMain.slice(
    tsMain.indexOf('function fallbackNativeHardwareProfile('),
    tsMain.indexOf('async function resolveHardwareProfile('),
  )
  assert.match(nativeFn, /const isAmd = !isRtx && \/amd\|radeon\/i\.test\(gpuLower\)/)
  assert.match(nativeFn, /const isIntel = !isRtx && !isAmd && \/intel\|arc\/i\.test\(gpuLower\)/)
  assert.match(nativeFn, /vrs_enabled:\s*'off'/)
  assert.match(nativeFn, /upscaler_sharpening:\s*'0\.5'/)
  assert.match(nativeFn, /const allowMfgTier = normalizedMode !== '6gb-vram'/)
  assert.match(nativeFn, /const frameRate = '30'/)
  assert.match(nativeFn, /const upscalerMode = 'balanced'/)
  assert.match(nativeFn, /const baseDlssPreset = isRtx \? 'L' : 'default'/)

  const classicRs = rsPcsetup.slice(
    rsPcsetup.indexOf('if preset_engine == PresetEngine::Classic'),
    rsPcsetup.indexOf('pub fn recommended_preset('),
  )
  assert.match(classicRs, /game_settings\.insert\("perf_alerts",\s*"off"\);/)
  assert.match(classicRs, /Some\(128\)/)
  assert.match(classicRs, /Some\(1500\)/)
  assert.match(classicRs, /Some\(512\)/)
  assert.match(classicRs, /Some\(3000\)/)
  assert.match(classicRs, /Some\(640\)/)
  assert.match(classicRs, /Some\(3500\)/)
  assert.match(classicRs, /Some\(768\)/)
  assert.match(classicRs, /Some\(4000\)/)
  assert.match(classicRs, /Some\(1024\)/)
  assert.match(classicRs, /Some\(5000\)/)
  assert.match(classicRs, /Some\(1536\)/)
  assert.match(classicRs, /Some\(6000\)/)
  assert.match(rsPcsetup, /"world_height_shadow_quality"/)
  assert.match(tsMain, /'world_height_shadow_quality'/)
  assert.match(tsMain, /'desired_fps'/)
  assert.match(rsProcess, /"LARP_LAZY_PIPELINES"/)

  // Verify fallbackHardwareProfile + fallbackNativeHardwareProfile runtime parity across GPU/CPU/engine combos
  const fnBlock = tsMain.slice(
    tsMain.indexOf('function resolveEngineFg('),
    tsMain.indexOf('async function resolveHardwareProfile('),
  )
  const jsSource = fnBlock
    .replace(/variant\?/g, 'variant')
    .replace(/:\s*string\s*\|\s*null/g, '')
    .replace(/:\s*Values/g, '')
    .replace(/:\s*HardwareProfile\['cpuTier'\]/g, '')
    .replace(/:\s*HardwareProfile/g, '')
    .replace(/:\s*TuneCardId/g, '')
    .replace(/:\s*VramResolutionSlug/g, '')
    .replace(/:\s*'native'\s*\|\s*'classic'/g, '')
    .replace(/:\s*boolean/g, '')
    .replace(/:\s*number/g, '')
    .replace(/:\s*string/g, '')
    .replace(/:\s*\(ceiling,\s*cap\)\s*=>\s*string/g, '')
    .replace(/:\s*\{\s*frameGen:\s*string;\s*frameGenKind:\s*string;\s*useMfgUnlocker:\s*boolean\s*\}/g, '')
    .replace(/=\s*activePresetEngine\(\)/g, "= 'native'")
    .replace(/\(([^)]*)\)\s*:\s*\{[^}]*\}/g, '($1)')

  const presetKeysBlock = tsMain.slice(
    tsMain.indexOf('const PRESET_MANAGED_KEYS:'),
    tsMain.indexOf('const hardwareProfileCache'),
  )
  const presetKeys = vm.runInNewContext(
    `${presetKeysBlock.replace(': readonly string[]', '')}\nPRESET_MANAGED_KEYS;`,
    {},
  ) as string[]

  const runFallback = (opts: { gpu: string; cores: number; cpu: string; mode: string; variant?: string; engine: 'native' | 'classic' }) => {
    const context = {
      PRESET_MANAGED_KEYS: presetKeys,
      hardware: { gpu: opts.gpu, logicalCores: opts.cores, cpu: opts.cpu },
      activePresetEngine: () => opts.engine,
      normalizeVramResolutionFor: (_m: string, v?: string) => v ?? '1080p',
      resolutionSlugToDims: (s: string) => (s === '720p' ? '1280x720' : s === '2k' ? '2560x1440' : s === '4k' ? '3840x2160' : '1920x1080'),
    }
    return vm.runInNewContext(
      `${jsSource}\nfallbackHardwareProfile(${JSON.stringify(opts.mode)}, ${JSON.stringify(opts.variant ?? '1080p')}, ${JSON.stringify(opts.engine)});`,
      context,
    ) as Record<string, any>
  }

  // RTX 50 Direct Native 8gb-vram -> native 4x DLSS FG with useMfgUnlocker=true (guarded at runtime)
  const rtx50Native = runFallback({ gpu: 'NVIDIA GeForce RTX 5090', cores: 16, cpu: 'Ryzen 7', mode: '8gb-vram', engine: 'native' })
  assert.equal(rtx50Native.frameGenerator, 'dlss')
  assert.equal(rtx50Native.frameGeneration, '4x')
  assert.equal(rtx50Native.useMfgUnlocker, true)
  assert.equal(rtx50Native.dlssPreset, 'L')
  assert.equal(rtx50Native.dlssInt8, 'off')
  assert.equal(rtx50Native.upscalerMode, 'balanced')
  assert.equal(rtx50Native.frameRate, '30')
  assert.equal(rtx50Native.gameSettings.vrs_enabled, 'off')
  assert.equal(rtx50Native.gameSettings.upscaler_sharpening, '0.5')

  // RTX 50 Direct Native 6gb-vram -> safe FG-OFF/2x XeSS, 30 FPS
  const rtx50Native6gb = runFallback({ gpu: 'NVIDIA GeForce RTX 5060', cores: 8, cpu: 'i5', mode: '6gb-vram', variant: '720p', engine: 'native' })
  assert.equal(rtx50Native6gb.resolution, '1280x720')
  assert.equal(rtx50Native6gb.frameGenerator, 'xess')
  assert.equal(rtx50Native6gb.frameGeneration, '2x')
  assert.equal(rtx50Native6gb.useMfgUnlocker, true)
  assert.equal(rtx50Native6gb.dlssPreset, 'L')
  assert.equal(rtx50Native6gb.upscalerMode, 'balanced')
  assert.equal(rtx50Native6gb.frameRate, '30')
  assert.equal(rtx50Native6gb.smallCullThreshold, '4')
  assert.equal(rtx50Native6gb.gameSettings.small_cull_threshold, '4')

  const rtx20Classic6gb = runFallback({ gpu: 'NVIDIA GeForce RTX 2060', cores: 12, cpu: 'i5', mode: '6gb-vram', variant: '1080p', engine: 'classic' })
  assert.equal(rtx20Classic6gb.smallCullThreshold, '4')
  assert.equal(rtx20Classic6gb.gameSettings.small_cull_threshold, '4')
  assert.equal(rtx20Classic6gb.dlssPreset, 'L')
  assert.equal(rtx20Classic6gb.upscalerMode, 'balanced')
  assert.equal(rtx20Classic6gb.gameSettings.directional_shadow_quality, 'default')
  assert.equal(rtx20Classic6gb.gameSettings.volumetrics_quality, 'default')
  assert.equal(rtx20Classic6gb.gameSettings.water_quality, 'default')
  assert.equal(rtx20Classic6gb.gameSettings.reflection_quality, 'default')
  assert.equal(rtx20Classic6gb.gameSettings.local_shadow_quality, 'default')
  assert.equal(rtx20Classic6gb.gameSettings.rt_lod_light_shadows, 'default')
  assert.equal(rtx20Classic6gb.gameSettings.rt_dynamic_shadows, 'default')

  // RTX 40 Classic 8gb-vram -> 3x DLSS with useMfgUnlocker=true, CleanSharp v4 (balanced, 0.5, km=512, sb=3000, 50/40/40)
  const rtx40Classic = runFallback({ gpu: 'NVIDIA GeForce RTX 4070', cores: 16, cpu: 'Ryzen 7', mode: '8gb-vram', variant: '2k', engine: 'classic' })
  assert.equal(rtx40Classic.resolution, '2560x1440')
  assert.equal(rtx40Classic.frameGenerator, 'dlss')
  assert.equal(rtx40Classic.frameGeneration, '3x')
  assert.equal(rtx40Classic.useMfgUnlocker, true)
  assert.equal(rtx40Classic.dlssPreset, 'L')
  assert.equal(rtx40Classic.upscalerMode, 'balanced')
  assert.equal(rtx40Classic.texture, 'default')
  assert.equal(rtx40Classic.drawScale, '50%')
  assert.equal(rtx40Classic.crowdDensity, '40%')
  assert.equal(rtx40Classic.trafficDensity, '40%')
  assert.equal(rtx40Classic.keptMipsMb, 512)
  assert.equal(rtx40Classic.streamBudget, 3000)
  assert.equal(rtx40Classic.frameRate, '30')
  assert.equal(rtx40Classic.gameSettings.vrs_enabled, 'off')
  assert.equal(rtx40Classic.gameSettings.upscaler_sharpening, '0.5')
  assert.equal(rtx40Classic.gameSettings.perf_alerts, 'off')
  assert.equal(rtx40Classic.gameSettings.particle_quality, 'low')
  assert.equal(rtx40Classic.gameSettings.shadow_grass_shadows, 'low')
  assert.equal(rtx40Classic.gameSettings.small_cull_threshold, '2')
  assert.equal(rtx40Classic.gameSettings.max_tex_upgrades_per_frame, '2')
  for (const untouched of ['volumetrics_quality', 'water_quality', 'reflection_quality', 'local_shadow_quality', 'rt_lod_light_shadows', 'rt_dynamic_shadows', 'directional_shadow_quality', 'world_height_shadow_quality']) {
    assert.equal(rtx40Classic.gameSettings[untouched], 'default', `Classic fallback must match pcsetup.rs and leave ${untouched} at default`)
  }

  // RTX 30 Direct Native 8gb-vram -> l-int8 + L + xess 2x; AMD -> fsr 2x
  const rtx30Native = runFallback({ gpu: 'NVIDIA GeForce RTX 3070', cores: 16, cpu: 'i5', mode: '8gb-vram', engine: 'native' })
  assert.equal(rtx30Native.dlssPreset, 'L')
  assert.equal(rtx30Native.dlssInt8, 'l-int8')
  assert.equal(rtx30Native.frameGenerator, 'xess')
  assert.equal(rtx30Native.frameGeneration, '2x')
  assert.equal(rtx30Native.useMfgUnlocker, true)
  assert.equal(rtx30Native.upscalerMode, 'balanced')
  assert.equal(rtx30Native.frameRate, '30')
  assert.equal(rtx30Native.drawScale, '50%')

  const amdClassic = runFallback({ gpu: 'AMD Radeon RX 7800 XT', cores: 16, cpu: 'Ryzen 7', mode: '16gb-vram', variant: '4k', engine: 'classic' })
  assert.equal(amdClassic.console, 'series-x')
  assert.equal(amdClassic.resolution, '3840x2160')
  assert.equal(amdClassic.upscaler, 'fsr')
  assert.equal(amdClassic.upscalerMode, 'balanced')
  assert.equal(amdClassic.frameGenerator, 'fsr')
  assert.equal(amdClassic.frameGeneration, '2x')
  assert.equal(amdClassic.useMfgUnlocker, true)
  assert.equal(amdClassic.keptMipsMb, 1024)
  assert.equal(amdClassic.streamBudget, 5000)

  // i5-14400F paired with 24 GB GPU keeps exact CleanSharp v4 CPU/world/FX lock on both engines,
  // steps console up to series-x, and enables RR + Max RT on RTX Direct Native.
  for (const engine of ['classic', 'native'] as const) {
    const imbalanced24 = runFallback({
      gpu: 'NVIDIA GeForce RTX 4090',
      cores: 16,
      cpu: 'Intel(R) Core(TM) i5-14400F',
      mode: '24gb-vram',
      variant: '4k',
      engine,
    })
    const expRr = engine === 'native' ? 'on' : 'off'
    assert.equal(imbalanced24.console, 'series-x')
    assert.equal(imbalanced24.upscalerMode, 'balanced')
    assert.equal(imbalanced24.frameRate, '30')
    assert.equal(imbalanced24.dlssPreset, 'L')
    assert.equal(imbalanced24.useMfgUnlocker, true)
    assert.equal(imbalanced24.drawScale, '50%')
    assert.equal(imbalanced24.crowdDensity, '40%')
    assert.equal(imbalanced24.trafficDensity, '40%')
    assert.equal(imbalanced24.gameSettings.upscaler_sharpening, '0.5')
    assert.equal(imbalanced24.gameSettings.small_cull_threshold, '2')
    assert.equal(imbalanced24.gameSettings.bvh_quality, 'low')
    assert.equal(imbalanced24.gameSettings.particle_quality, 'low')
    assert.equal(imbalanced24.gameSettings.shadow_grass_shadows, 'low')
    assert.equal(imbalanced24.gameSettings.shadow_long_shadows, 'off')
    assert.equal(imbalanced24.gameSettings.shadow_particle_shadows, 'off')
    assert.equal(imbalanced24.gameSettings.volumetrics_lighting_quality, 'low')
    assert.equal(imbalanced24.gameSettings.ssro_sample_count, '1')
    assert.equal(imbalanced24.gameSettings.ray_reconstruction, expRr)
    assert.equal(imbalanced24.gameSettings.beer_rr, expRr)
    assert.equal(imbalanced24.gameSettings.max_tex_upgrades_per_frame, '2')
    assert.equal(imbalanced24.gameSettings.ped_max_texture_quality, 'ultra')
    assert.equal(imbalanced24.gameSettings.ped_prop_max_texture_quality, 'ultra')
    assert.equal(imbalanced24.gameSettings.vehicle_max_texture_quality, 'ultra')
    if (engine === 'classic') {
      assert.equal(imbalanced24.keptMipsMb, 1536)
      assert.equal(imbalanced24.streamBudget, 6000)
    } else {
      assert.equal(imbalanced24.keptMipsMb, null)
      assert.equal(imbalanced24.streamBudget, null)
    }
  }
})

test('R2 bug fixes: RTX 50 MFG UI/Rust exclusion, bidirectional frame_generator sync, closeQuickModal flush, and window.focus guard', () => {
  const tsMain = readLauncherText('src/main.ts')
  const rsProcess = readLauncherText('src-tauri/src/process.rs')

  // 1. RTX 50 native MFG: UI allows 3x/4x for isRtx50Gpu() without requiring useMfgUnlocker; process.rs excludes GpuTier::Rtx50
  assert.match(tsMain, /function canUseMultiFrameGen\(\): boolean[\s\S]*?isRtx50Gpu\(\)\s*\|\|\s*config\.launch\.useMfgUnlocker/)
  assert.match(tsMain, /if \(!canUseMultiFrameGen\(\)\)[\s\S]*?frame_generation[\s\S]*?2x/)
  assert.match(rsProcess, /fn resolve_mfg_unlocker[\s\S]*?GpuTier::Rtx50/)

  // 2. Bidirectional frame_generator <-> launch.frameGenerator sync in saveTitleSetting & setLaunchOptionValue
  const saveTitleFn = tsMain.slice(tsMain.indexOf('function saveTitleSetting('), tsMain.indexOf('function resetLiveMetrics('))
  assert.match(saveTitleFn, /if \(key === 'frame_generator'\)[\s\S]*?config\.launch\.frameGenerator\s*=\s*mappedLaunchGen/)
  const setLaunchFn = tsMain.slice(tsMain.indexOf('function setLaunchOptionValue('), tsMain.indexOf('function handleLaunchInput('))
  assert.match(setLaunchFn, /if \(key === 'frameGenerator'\)[\s\S]*?pendingSettingWrites\.frame_generator\s*=\s*mappedSetting/)

  // 3. Shared closeQuickModal() flushes pending setting writes and awaits configQueue + settingsQueue before closing
  const closeFn = tsMain.slice(tsMain.indexOf('async function closeQuickModal('), tsMain.indexOf('function selectTab('))
  assert.match(closeFn, /await flushSettingWrites\(\)/)
  assert.match(closeFn, /await Promise\.all\(\[configQueue,\s*settingsQueue\]\)/)
  assert.match(closeFn, /quickModalOpen = false/)
  assert.ok([...tsMain.matchAll(/closeQuickModal\(/g)].length >= 5, 'All quick-modal close paths must use closeQuickModal()')

  // 4. window.focus guard prevents refreshSettings() from clobbering active modal / pending edits
  const focusIdx = tsMain.indexOf("window.addEventListener('focus'")
  assert.ok(focusIdx !== -1)
  const focusBody = tsMain.slice(focusIdx, focusIdx + 360)
  assert.match(focusBody, /quickModalOpen/)
  assert.match(focusBody, /quickModalClosing/)
  assert.match(focusBody, /settingFlushTimer !== undefined/)
  assert.match(focusBody, /Object\.keys\(pendingSettingWrites\)\.length > 0/)
  assert.match(focusBody, /savingCount > 0/)
  assert.match(focusBody, /void refreshSettings\(\)/)
})

test('Arabic RTL bidi isolation separates custom profile badge and modal reset card/tier label', () => {
  const tsMain = readLauncherText('src/main.ts')
  assert.match(tsMain, /function tuneProfileBadgeHtml\(\): string/)
  assert.match(tsMain, /<bdi dir="auto">\$\{esc\(t\('play\.tuneCustom'\)\)\}<\/bdi> · <bdi dir="ltr">\$\{esc\(res\)\}<\/bdi>/)
  const resetBtnStart = tsMain.indexOf('id="quick-modal-reset-btn"')
  assert.ok(resetBtnStart !== -1)
  const resetBtnSlice = tsMain.slice(resetBtnStart, resetBtnStart + 420)
  assert.ok(
    resetBtnSlice.includes('<bdi dir="ltr">${esc(cardLabel)} (${esc(resLabel)})</bdi>'),
    `Expected LTR <bdi> isolation inside #quick-modal-reset-btn, got:\n${resetBtnSlice}`,
  )
  assert.doesNotMatch(en.play.tune24gbDesc, /Full draw distance/i)
  assert.doesNotMatch(en.play.tune16gbDesc, /extended shadows/i)
  assert.doesNotMatch(en.play.tune10gbDesc, /richer lighting/i)
  assert.doesNotMatch(ar.play.tune24gbDesc, /مدى رؤية كامل/)
  assert.doesNotMatch(ar.play.tune16gbDesc, /ظلال ممتدة/)
  assert.doesNotMatch(ar.play.tune10gbDesc, /إضاءة أغنى/)
})
