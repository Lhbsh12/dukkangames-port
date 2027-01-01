import test from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const launcherRoot = resolve(import.meta.dirname, '..');
const repoRoot = resolve(launcherRoot, '..');

function readText(relFromLauncher) {
  return readFileSync(resolve(launcherRoot, relFromLauncher), 'utf8');
}

function collectFiles(dir, ext) {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...collectFiles(full, ext));
    else if (entry.name.endsWith(ext)) out.push(full);
  }
  return out;
}

function makeDefaultLaunch() {
  return {
    console: 'pc',
    resolution: '1920x1080',
    skipIntro: true,
    streamBudget: null,
    cardBudget: null,
    ultimateEdition: false,
    viceCityPack: false,
    dlssPreset: 'auto',
    dlssInt8: 'auto',
    rt: 'high',
    mipBias: null,
    subrenderWorkers: 4,
    lazyPipelines: true,
    perfOverlay: false,
    ultrawide: false,
    allowTearing: true,
    vsync: false,
    asyncCompute: true,
    weatherFix: true,
    dsTriggers: true,
    dsTriggerStrength: 'medium',
    dsLightbar: 'auto',
    dsHaptics: true,
    dstorageCacheGb: null,
    useMfgUnlocker: false,
    mfgUnlocker: 'auto',
    keptMipsMb: null,
    prepareMode: 'balanced',
    hidePipelineBanner: false,
    autoMinimize: false,
    gameLanguage: 'en',
    rainFix: true,
    gpuCrashDiagnostics: false,
    dsInput: 'auto',
    shaderReplaceMode: 'auto',
    cpuCoresPolicy: 'fast',
    nvapiCvv: false,
    memoryMode: 'auto',
    frameGenerator: 'auto',
    dualsenseSpeaker: true,
    overlayLegacy: false,
  };
}

function invokeHasSettingsOverrides(fn, values, launch, defaultLaunch) {
  if (fn.length === 1) {
    return fn({ values, launch, defaultLaunch });
  }
  return fn(values, launch, defaultLaunch);
}

async function loadStartupGuard() {
  const mod = await import('../src/startupGuard.ts');
  assert.equal(typeof mod.shouldAutoTuneOnStartup, 'function', 'startupGuard.ts must export shouldAutoTuneOnStartup');
  assert.equal(typeof mod.hasSettingsOverrides, 'function', 'startupGuard.ts must export hasSettingsOverrides');
  return mod;
}

test('hasSettingsOverrides detects settings.ini keys and non-default config.launch differences', async () => {
  const { hasSettingsOverrides } = await loadStartupGuard();
  const baseDefault = makeDefaultLaunch();

  assert.equal(
    invokeHasSettingsOverrides(hasSettingsOverrides, {}, makeDefaultLaunch(), baseDefault),
    false,
    'Empty settings.ini and matching launch options must not count as overrides',
  );

  assert.equal(
    invokeHasSettingsOverrides(
      hasSettingsOverrides,
      { resolution_scale: '75%' },
      makeDefaultLaunch(),
      baseDefault,
    ),
    true,
    'Any key in settings.ini must be detected as a user settings override',
  );

  for (const [label, patch] of [
    ['string resolution', { resolution: '2560x1440' }],
    ['boolean rainFix', { rainFix: false }],
    ['enum dsInput', { dsInput: 'native' }],
    ['nullable streamBudget', { streamBudget: 4096 }],
    ['extra custom key', { customExtraFlag: true }],
  ]) {
    const modifiedLaunch = { ...makeDefaultLaunch(), ...patch };
    assert.equal(
      invokeHasSettingsOverrides(hasSettingsOverrides, {}, modifiedLaunch, baseDefault),
      true,
      `Non-default config.launch (${label}) must be detected as an override`,
    );
  }
});

test('shouldAutoTuneOnStartup resets v9-or-earlier to v10 once and preserves v10+ customized/saved settings across updates and rollbacks', async () => {
  const { shouldAutoTuneOnStartup, hasSettingsOverrides } = await loadStartupGuard();
  const sigV9 = 'v9|classic|NVIDIA GeForce RTX 4070|12884901888|16|AMD Ryzen 7 7800X3D';
  const sigV10Classic = 'v10|classic|NVIDIA GeForce RTX 4070|12884901888|16|AMD Ryzen 7 7800X3D';
  const sigV10Native = 'v10|native|NVIDIA GeForce RTX 4070|12884901888|16|AMD Ryzen 7 7800X3D';

  const cases = [
    {
      name: 'fresh install applies v10 auto-tune once',
      input: {
        hasSavedConfig: false,
        autoTuneMode: '8gb-vram',
        savedSignature: '',
        currentSignature: sigV10Native,
        hasSettingsOverrides: false,
      },
      expected: 'apply',
    },
    {
      name: 'first v1.1 launch resets v9| saved config to v10| once even with overrides',
      input: {
        hasSavedConfig: true,
        autoTuneMode: '12gb-vram',
        savedSignature: sigV9,
        currentSignature: sigV10Classic,
        hasSettingsOverrides: true,
      },
      expected: 'apply',
    },
    {
      name: 'first v1.1 launch resets v9| Custom mode to v10| once',
      input: {
        hasSavedConfig: true,
        autoTuneMode: 'custom',
        savedSignature: sigV9,
        currentSignature: sigV10Classic,
        hasSettingsOverrides: true,
      },
      expected: 'apply',
    },
    {
      name: 'post-update with v10| saved config and engine/HW change only refreshes signature',
      input: {
        hasSavedConfig: true,
        autoTuneMode: '12gb-vram',
        savedSignature: sigV10Classic,
        currentSignature: sigV10Native,
        hasSettingsOverrides: false,
      },
      expected: 'refresh-sig',
    },
    {
      name: 'post-rollback with v10| saved config only refreshes signature',
      input: {
        hasSavedConfig: true,
        autoTuneMode: '16gb-vram',
        savedSignature: sigV10Native,
        currentSignature: sigV10Classic,
        hasSettingsOverrides: false,
      },
      expected: 'refresh-sig',
    },
    {
      name: 'user with settings.ini override on v10| never auto-applies',
      input: {
        hasSavedConfig: false,
        autoTuneMode: '8gb-vram',
        savedSignature: sigV10Classic,
        currentSignature: sigV10Native,
        hasSettingsOverrides: invokeHasSettingsOverrides(
          hasSettingsOverrides,
          { frame_generation: 'off' },
          makeDefaultLaunch(),
          makeDefaultLaunch(),
        ),
      },
      expected: 'refresh-sig',
    },
    {
      name: 'user with non-default config.launch override on v10| never auto-applies on sig change',
      input: {
        hasSavedConfig: true,
        autoTuneMode: '16gb-vram',
        savedSignature: sigV10Classic,
        currentSignature: sigV10Native,
        hasSettingsOverrides: invokeHasSettingsOverrides(
          hasSettingsOverrides,
          {},
          { ...makeDefaultLaunch(), dsInput: 'sdl', rainFix: false },
          makeDefaultLaunch(),
        ),
      },
      expected: 'refresh-sig',
    },
    {
      name: 'custom autoTuneMode with v10| changed signature only refreshes signature',
      input: {
        hasSavedConfig: true,
        autoTuneMode: 'custom',
        savedSignature: sigV10Classic,
        currentSignature: sigV10Native,
        hasSettingsOverrides: true,
      },
      expected: 'refresh-sig',
    },
    {
      name: 'custom autoTuneMode with matching v10| signature is noop',
      input: {
        hasSavedConfig: true,
        autoTuneMode: 'custom',
        savedSignature: sigV10Native,
        currentSignature: sigV10Native,
        hasSettingsOverrides: true,
      },
      expected: 'noop',
    },
    {
      name: 'matching v10| signature with saved config is noop',
      input: {
        hasSavedConfig: true,
        autoTuneMode: '8gb-vram',
        savedSignature: sigV10Native,
        currentSignature: sigV10Native,
        hasSettingsOverrides: false,
      },
      expected: 'noop',
    },
    {
      name: 'matching v10| signature with overrides is noop',
      input: {
        hasSavedConfig: false,
        autoTuneMode: '8gb-vram',
        savedSignature: sigV10Native,
        currentSignature: sigV10Native,
        hasSettingsOverrides: true,
      },
      expected: 'noop',
    },
  ];

  for (const tc of cases) {
    const actual = shouldAutoTuneOnStartup(tc.input);
    assert.equal(actual, tc.expected, `${tc.name}: expected ${tc.expected}, got ${actual}`);
    if (tc.expected !== 'apply') {
      assert.notEqual(actual, 'apply', `${tc.name}: must NEVER return 'apply'`);
    }
  }
});

test('titlebar one-click previous-update rollback is wired cleanly and distinct from classic rollback', () => {
  const mainTs = readText('src/main.ts');
  const css = readText('src/dukkan.css');

  const mountStart = mainTs.indexOf('function mountShell()');
  assert.notEqual(mountStart, -1, 'mountShell() must exist in src/main.ts');
  const titlebarStart = mainTs.indexOf('<div class="titlebar"', mountStart);
  const shellStart = mainTs.indexOf('<div class="shell">', titlebarStart);
  assert.ok(titlebarStart !== -1 && shellStart > titlebarStart, 'mountShell() must render .titlebar before .shell');
  const titlebarMarkup = mainTs.slice(titlebarStart, shellStart);

  assert.match(titlebarMarkup, /id="titlebar-rollback-btn"/, '#titlebar-rollback-btn must be rendered inside .titlebar');
  assert.match(
    titlebarMarkup,
    /data-action="open-v084-modal"/,
    'data-action="open-v084-modal" must be wired on the titlebar rollback/switch button',
  );
  assert.equal(
    titlebarMarkup.includes('classic-rollback'),
    false,
    'titlebar rollback button must remain distinct from classic-rollback',
  );

  assert.match(mainTs, /case\s+'previous-update-rollback'\s*:/, 'Action switch must handle previous-update-rollback');
  assert.match(mainTs, /case\s+'open-v084-modal'\s*:/, 'Action switch must handle open-v084-modal');
  assert.equal(
    mainTs.includes("case 'classic-rollback':"),
    false,
    'classic-rollback action case must be removed in v1.0 Native-only build',
  );
  assert.match(css, /\.titlebar-rollback\b/, 'dukkan.css must style .titlebar-rollback');
});

test('previous-update-rollback clears AUTO_UPDATE_KEY and flushes pending state before invoking backend', () => {
  const mainTs = readText('src/main.ts');

  assert.ok(
    /async\s+function\s+flushPendingStateBeforeRestart\s*\(/.test(mainTs),
    'flushPendingStateBeforeRestart() must be defined in src/main.ts',
  );
  const flushIdx = mainTs.indexOf('async function flushPendingStateBeforeRestart');
  const flushBody = mainTs.slice(flushIdx, flushIdx + 900);
  assert.match(flushBody, /flushSettingWrites/, 'flushPendingStateBeforeRestart must flush pending setting writes');
  assert.match(flushBody, /persistBindings/, 'flushPendingStateBeforeRestart must flush dirty bindings');

  const invokeIdx = mainTs.indexOf("switch_to_legacy_v084'");
  const invokeDoubleIdx = mainTs.indexOf('switch_to_legacy_v084"');
  const rollbackInvokeIdx = invokeIdx !== -1 ? invokeIdx : invokeDoubleIdx;
  assert.notEqual(rollbackInvokeIdx, -1, 'src/main.ts must invoke switch_to_legacy_v084');

  // Inspect the rollback/switch function containing switch_to_legacy_v084
  const fnStart = Math.max(
    mainTs.lastIndexOf('async function ', rollbackInvokeIdx),
    mainTs.lastIndexOf("case 'confirm-v084-switch'", rollbackInvokeIdx),
  );
  assert.notEqual(fnStart, -1, 'switch_to_legacy_v084 must be invoked inside an async rollback/switch handler');
  const rollbackBlock = mainTs.slice(fnStart, rollbackInvokeIdx + 120);

  const clearAutoUpdateIdx = rollbackBlock.search(/localStorage\.removeItem\(\s*AUTO_UPDATE_KEY\s*\)/);
  const flushAwaitIdx = rollbackBlock.search(/await\s+flushPendingStateBeforeRestart\s*\(/);
  const localInvokeIdx = rollbackBlock.indexOf('switch_to_legacy_v084');

  assert.notEqual(clearAutoUpdateIdx, -1, 'v0.8.4 rollback/switch must clear AUTO_UPDATE_KEY');
  assert.notEqual(flushAwaitIdx, -1, 'v0.8.4 rollback/switch must await flushPendingStateBeforeRestart()');
  assert.ok(
    clearAutoUpdateIdx < localInvokeIdx,
    'AUTO_UPDATE_KEY must be cleared before invoking switch_to_legacy_v084',
  );
  assert.ok(
    flushAwaitIdx < localInvokeIdx,
    'flushPendingStateBeforeRestart() must be awaited before invoking switch_to_legacy_v084',
  );

  // Startup auto-tune guard must be wired in main.ts
  assert.ok(/shouldAutoTuneOnStartup\s*\(/.test(mainTs), 'src/main.ts must call shouldAutoTuneOnStartup()');
  assert.ok(/hasSettingsOverrides\s*\(/.test(mainTs), 'src/main.ts must call hasSettingsOverrides()');
});

test('EN and AR i18n bundles define titlebar rollback keys with {version} placeholder', () => {
  const en = JSON.parse(readText('src/i18n/en.json'));
  const ar = JSON.parse(readText('src/i18n/ar.json'));

  for (const key of ['titlebarRollbackBtn', 'titlebarRollbackTip', 'titlebarRollbackBusy']) {
    const enVal = en?.updates?.[key];
    const arVal = ar?.updates?.[key];
    assert.equal(typeof enVal, 'string', `en.json updates.${key} must be a string`);
    assert.equal(typeof arVal, 'string', `ar.json updates.${key} must be a string`);
    assert.ok(enVal.trim().length > 0, `en.json updates.${key} must not be empty`);
    assert.ok(arVal.trim().length > 0, `ar.json updates.${key} must not be empty`);
    assert.ok(enVal.includes('{version}'), `en.json updates.${key} must include {version} placeholder`);
    assert.ok(arVal.includes('{version}'), `ar.json updates.${key} must include {version} placeholder`);
    assert.match(arVal, /[\u0600-\u06FF]/, `ar.json updates.${key} must contain Arabic text`);
  }
});

test('prior verified fixes remain intact (no Custom Profiles, 7 Smart Tune cards (6 VRAM presets + Custom), series-x/ps5-pro migrations, Xbox/PS menu labels)', () => {
  assert.equal(
    existsSync(resolve(repoRoot, 'launcher/src-tauri/src/profiles.rs')),
    false,
    'profiles.rs must remain absent',
  );

  for (const file of collectFiles(resolve(launcherRoot, 'src'), '.ts')) {
    const src = readFileSync(file, 'utf8');
    assert.equal(/Custom Profiles/i.test(src), false, `Custom Profiles must remain absent in ${file}`);
  }
  for (const locale of ['src/i18n/en.json', 'src/i18n/ar.json']) {
    const src = readText(locale);
    assert.equal(/Custom Profiles/i.test(src), false, `Custom Profiles must remain absent in ${locale}`);
  }

  const mainTs = readText('src/main.ts');
  const cardFnStart = mainTs.indexOf('function renderSmartTuneCard()');
  const cardFnEnd = mainTs.indexOf('function renderChoiceSelectHtml', cardFnStart);
  assert.ok(cardFnStart !== -1 && cardFnEnd > cardFnStart, 'renderSmartTuneCard() must exist');
  const cardHtml = mainTs.slice(cardFnStart, cardFnEnd);

  const presetMatches = [...cardHtml.matchAll(/\{\s*id:\s*'([^']+)'/g)].map(m => m[1]);
  assert.match(cardHtml, /data-tune-preset="\$\{c\.id\}"/);
  assert.match(cardHtml, /data-tune-preset="custom"/);
  assert.deepEqual(
    [...presetMatches, 'custom'],
    ['6gb-vram', '8gb-vram', '10gb-vram', '12gb-vram', '16gb-vram', '24gb-vram', 'custom'],
    'All 7 Smart PC Auto-Tune cards (6 VRAM presets + Custom) must be present in renderSmartTuneCard()',
  );

  // Verify legacy series-x -> 12gb-vram and ps5-pro -> 16gb-vram migrations are preserved in both Rust config.rs and TS main.ts
  const configRs = readText('src-tauri/src/config.rs');
  assert.match(configRs, /"series-x"[\s\S]*?"12gb-vram"/, 'config.rs must migrate series-x to 12gb-vram');
  assert.match(configRs, /"ps5-pro"[\s\S]*?"16gb-vram"/, 'config.rs must migrate ps5-pro to 16gb-vram');
  assert.match(mainTs, /case 'series-x':[\s\S]*?return '12gb-vram'/, 'main.ts must migrate series-x to 12gb-vram');
  assert.match(mainTs, /case 'ps5-pro':[\s\S]*?return '16gb-vram'/, 'main.ts must migrate ps5-pro to 16gb-vram');

  const modsTs = readText('src/standardMods.ts');
  assert.ok(modsTs.includes('vise-menu.asi'), 'vise-menu.asi must remain defined');
  assert.ok(modsTs.includes('MangoMenu.asi'), 'MangoMenu.asi must remain defined');
  assert.ok(modsTs.includes('Xbox: LB + RB + D-Pad Left'), 'VISE Xbox label must remain preserved');
  assert.ok(modsTs.includes('PlayStation: L1 + R1 + D-Pad Left'), 'VISE PlayStation label must remain preserved');
  assert.ok(modsTs.includes('Xbox: LB + RB + D-Pad Down'), 'MangoMenu Xbox label must remain preserved');
  assert.ok(modsTs.includes('PlayStation: L1 + R1 + D-Pad Down'), 'MangoMenu PlayStation label must remain preserved');
});
