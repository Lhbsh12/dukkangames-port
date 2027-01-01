import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import en from '../src/i18n/en.json' with { type: 'json' }
import ar from '../src/i18n/ar.json' with { type: 'json' }

const HERE = path.dirname(fileURLToPath(import.meta.url))
const LAUNCHER_ROOT = path.resolve(HERE, '..')
const REPO_ROOT = path.resolve(LAUNCHER_ROOT, '..')

const TEXT_EXTENSIONS = new Set(['.ts', '.tsx', '.js', '.mjs', '.json', '.html', '.css', '.md'])

function collectTextFiles(dir: string): string[] {
  const out: string[] = []
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      out.push(...collectTextFiles(full))
    } else if (entry.isFile() && TEXT_EXTENSIONS.has(path.extname(entry.name).toLowerCase())) {
      out.push(full)
    }
  }
  return out
}

function flattenStrings(obj: unknown, prefix = ''): Array<{ path: string; value: string }> {
  const results: Array<{ path: string; value: string }> = []
  if (typeof obj === 'string') {
    results.push({ path: prefix, value: obj })
  } else if (Array.isArray(obj)) {
    obj.forEach((item, idx) => results.push(...flattenStrings(item, `${prefix}[${idx}]`)))
  } else if (obj && typeof obj === 'object') {
    for (const [k, v] of Object.entries(obj)) {
      results.push(...flattenStrings(v, prefix ? `${prefix}.${k}` : k))
    }
  }
  return results
}

test('zero Tequila / تكيلا / recompdev / Vodka / both engines leaks across launcher/index.html, launcher/src/**, docs/mods.md, picker, trophies, mods, en.json, ar.json', () => {
  const files = Array.from(
    new Set([
      path.join(LAUNCHER_ROOT, 'index.html'),
      path.join(REPO_ROOT, 'docs', 'mods.md'),
      ...collectTextFiles(path.join(LAUNCHER_ROOT, 'src')),
    ]),
  )
  const forbidden = [/tequila/i, /تكيلا/, /recompdev/i, /vodka/i, /both engines/i]
  const leaks: string[] = []

  for (const file of files) {
    const raw = fs.readFileSync(file, 'utf8')
    // Allow legacy normalizeTuneMode() input alias `case 'dukkan classic':`
    const content = raw.replace(/case\s+['"]dukkan classic['"]\s*:/g, '')
    const rel = path.relative(REPO_ROOT, file)
    for (const re of forbidden) {
      const m = re.exec(content)
      if (m) {
        leaks.push(`${rel}: matched ${re} ("${m[0]}")`)
      }
    }
  }

  assert.deepEqual(leaks, [], `Found forbidden branding leaks:\n${leaks.join('\n')}`)
})

test('en.json and ar.json have zero unintended Classic leaks while sparing GTA VI in-game Classic scheme', () => {
  const allowedEnPaths = new Set([
    'keybinds.calloutTitle',
    'keybinds.calloutBody',
    'keybinds.sprintModeDesc',
    'keybinds.restoreClassicBtn',
    'keybinds.restoreClassicTip',
    'keybinds.pcControlsDesc',
    'keybinds.pcControlsClassicBtn',
    'keybinds.jfSwitchClassicBtn',
    'dualEngine.badgeClassic',
    'dualEngine.upgradeBannerBody',
    'dualEngine.engineModeClassic',
    'dualEngine.engineModeNativeLocked',
    'dualEngine.cacheClassicLabel',
    'dualEngine.classicPrepStart',
    'dualEngine.classicPrepDone',
    'dualEngine.classicPrepIdleTitle',
    'dualEngine.classicPrepIdleDesc',
    'dualEngine.classicPrepDesc',
    'dualEngine.classicPrepCanceled',
    'dualEngine.classicPrepFailed',
    'dualEngine.classicLowDiskTitle',
    'dualEngine.classicLowDiskBody',
    'dualEngine.transientFallbackNotice',
    'dualEngine.case4Win11Note',
  ])
  const allowedArPaths = new Set([
    'keybinds.calloutTitle',
    'keybinds.calloutBody',
    'keybinds.sprintModeDesc',
    'keybinds.restoreClassicBtn',
    'keybinds.restoreClassicTip',
    'keybinds.pcControlsDesc',
    'keybinds.pcControlsClassicBtn',
    'keybinds.jfSwitchClassicBtn',
    'dualEngine.badgeClassic',
    'dualEngine.upgradeBannerBody',
    'dualEngine.engineModeClassic',
    'dualEngine.engineModeNativeLocked',
    'dualEngine.cacheClassicLabel',
    'dualEngine.classicPrepStart',
    'dualEngine.classicPrepDone',
    'dualEngine.classicPrepIdleTitle',
    'dualEngine.classicPrepIdleDesc',
    'dualEngine.classicPrepDesc',
    'dualEngine.classicPrepCanceled',
    'dualEngine.classicPrepFailed',
    'dualEngine.classicLowDiskTitle',
    'dualEngine.classicLowDiskBody',
    'dualEngine.transientFallbackNotice',
    'dualEngine.case4Win11Note',
    'exact.Thmanyah Serif', // "كلاسيكي أنيق" serif font label
    'exact.Optional extra auto-sprint key (Shift already sprints via A on Classic scheme).',
    'exact.Hold Shift to run/sprint on Classic scheme; Enter confirms menus.',
  ])

  const enEntries = flattenStrings(en)
  const arEntries = flattenStrings(ar)

  const enLeaks = enEntries.filter(
    ({ path: p, value }) => /classic/i.test(value) && !allowedEnPaths.has(p),
  )
  const arLeaks = arEntries.filter(
    ({ path: p, value }) => (/classic/i.test(value) || /كلاسيك/.test(value)) && !allowedArPaths.has(p),
  )

  assert.deepEqual(enLeaks, [], `Unexpected Classic leak in en.json: ${JSON.stringify(enLeaks)}`)
  assert.deepEqual(arLeaks, [], `Unexpected Classic leak in ar.json: ${JSON.stringify(arLeaks)}`)

  // Verify the spared GTA VI in-game Classic scheme guidance actually remains intact
  assert.match(en.keybinds.calloutTitle, /Classic/)
  assert.match(ar.keybinds.calloutTitle, /Classic/)
})

test('launcher/index.html and launcher/src/** contain no user-visible Dukkan Classic / Return to Classic UI leaks', () => {
  const files = [
    path.join(LAUNCHER_ROOT, 'index.html'),
    ...collectTextFiles(path.join(LAUNCHER_ROOT, 'src')),
  ]
  const forbiddenUiPatterns = [
    /Dukkan Classic/i,
    /Return to Classic/i,
    /Reset to Dukkan Classic/i,
    /Classic Port/i,
    /دكّان كلاسيك/,
  ]
  const leaks: string[] = []
  for (const file of files) {
    const raw = fs.readFileSync(file, 'utf8')
    // Allow legacy normalizeTuneMode() input alias `case 'dukkan classic':`
    const content = raw.replace(/case\s+['"]dukkan classic['"]\s*:/g, '')
    const rel = path.relative(LAUNCHER_ROOT, file)
    for (const re of forbiddenUiPatterns) {
      if (re.test(content)) leaks.push(`${rel}: matched ${re}`)
    }
  }
  assert.deepEqual(leaks, [], `Found forbidden Classic UI leaks:\n${leaks.join('\n')}`)
})

test('all v1.0 UI i18n keys exist and are non-empty in both en.json and ar.json', () => {
  const requiredKeys: Array<[string, string]> = [
    ['brand', 'engineBadge'],
    ['play', 'cpuTunedBadge'],
    ['play', 'tune6gb'],
    ['play', 'tune8gb'],
    ['play', 'tune10gb'],
    ['play', 'tune12gb'],
    ['play', 'tune16gb'],
    ['play', 'tune24gb'],
    ['play', 'resGroupLabel'],
    ['updates', 'engineV1Desc'],
    ['updates', 'previousVersionTitle'],
    ['updates', 'previousVersionBtn'],
    ['nativePrep', 'stage1Badge'],
    ['nativePrep', 'stage2Badge'],
    ['nativePrep', 'lowSpaceTitle'],
    ['saves', 'pickYourSave'],
    ['saves', 'newSaveBtn'],
    ['saves', 'autosaveBadge'],
    ['saves', 'manualBadge'],
    ['saves', 'carrySettingsLabel'],
    ['quickPlay', 'fullView'],
  ]

  for (const [section, key] of requiredKeys) {
    const enVal = (en as Record<string, Record<string, string>>)[section]?.[key]
    const arVal = (ar as Record<string, Record<string, string>>)[section]?.[key]
    assert.ok(typeof enVal === 'string' && enVal.trim().length > 0, `Missing en.${section}.${key}`)
    assert.ok(typeof arVal === 'string' && arVal.trim().length > 0, `Missing ar.${section}.${key}`)
  }
})

test('Quick Play title, hero alt, and EN/AR customer copy standardize on Grand Theft Auto 6 / GTA 6', () => {
  const mainTs = fs.readFileSync(path.join(LAUNCHER_ROOT, 'src', 'main.ts'), 'utf8')
  const indexHtml = fs.readFileSync(path.join(LAUNCHER_ROOT, 'index.html'), 'utf8')
  assert.match(mainTs, /alt="Grand Theft Auto 6"/)
  assert.match(mainTs, /<h1 class="quick-play-title">Grand Theft Auto 6<\/h1>/)
  assert.doesNotMatch(mainTs, /alt="Grand Theft Auto VI"/)
  assert.doesNotMatch(mainTs, /<h1 class="quick-play-title">Grand Theft Auto VI<\/h1>/)
  assert.doesNotMatch(indexHtml, /Grand Theft Auto VI/i)

  const enEntries = flattenStrings(en)
  const arEntries = flattenStrings(ar)
  const enViLeaks = enEntries.filter(({ value }) => /Grand Theft Auto VI|\bGTA VI\b/.test(value))
  const arViLeaks = arEntries.filter(({ value }) => /Grand Theft Auto VI|\bGTA VI\b/.test(value))
  assert.deepEqual(enViLeaks, [], `Unexpected GTA VI strings in en.json: ${JSON.stringify(enViLeaks)}`)
  assert.deepEqual(arViLeaks, [], `Unexpected GTA VI strings in ar.json: ${JSON.stringify(arViLeaks)}`)
})
