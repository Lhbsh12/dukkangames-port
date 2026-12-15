import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { resolve, join } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const en = JSON.parse(readFileSync(resolve(root, 'src/i18n/en.json'), 'utf8'));
const ar = JSON.parse(readFileSync(resolve(root, 'src/i18n/ar.json'), 'utf8'));

function flattenKeys(obj, prefix = '') {
  const out = new Map();
  for (const [key, value] of Object.entries(obj)) {
    const path = prefix ? `${prefix}.${key}` : key;
    if (value && typeof value === 'object' && !Array.isArray(value)) {
      for (const [k, v] of flattenKeys(value, path)) out.set(k, v);
    } else {
      out.set(path, String(value));
    }
  }
  return out;
}

function placeholdersOf(text) {
  return [...String(text).matchAll(/\{([a-zA-Z0-9_]+)\}/g)].map((m) => m[1]).sort();
}

const enFlat = flattenKeys(en);
const arFlat = flattenKeys(ar);

const missingInAr = [];
for (const [key] of enFlat) {
  if (key.startsWith('exact.')) continue;
  if (!arFlat.has(key) || !arFlat.get(key).trim()) {
    missingInAr.push(key);
  }
}

const extraInAr = [];
for (const [key] of arFlat) {
  if (key.startsWith('exact.')) continue;
  if (!enFlat.has(key)) {
    extraInAr.push(key);
  }
}

assert.deepEqual(missingInAr, [], `Missing or empty Arabic keys: ${missingInAr.join(', ')}`);
assert.deepEqual(extraInAr, [], `Unexpected extra Arabic keys: ${extraInAr.join(', ')}`);

const placeholderMismatches = [];
for (const [key, enVal] of enFlat) {
  if (key.startsWith('exact.')) continue;
  const arVal = arFlat.get(key) ?? '';
  const ep = placeholdersOf(enVal);
  const ap = placeholdersOf(arVal);
  if (JSON.stringify(ep) !== JSON.stringify(ap)) {
    placeholderMismatches.push(`${key}: en={${ep.join(',')}} ar={${ap.join(',')}}`);
  }
}
assert.deepEqual(placeholderMismatches, [], `Placeholder mismatches: ${placeholderMismatches.join('; ')}`);

const tsFiles = [];
function collectTs(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) collectTs(full);
    else if (entry.name.endsWith('.ts')) tsFiles.push(full);
  }
}
collectTs(resolve(root, 'src'));

const missingTsKeys = [];
for (const file of tsFiles) {
  const src = readFileSync(file, 'utf8');
  for (const match of src.matchAll(/\bt\(\s*'([a-zA-Z0-9_.-]+)'\s*[,)]/g)) {
    const key = match[1];
    if (!enFlat.has(key)) missingTsKeys.push(`${key} (${file})`);
  }
}
assert.deepEqual(missingTsKeys, [], `Undefined t() keys referenced in TS: ${missingTsKeys.join(', ')}`);

let arabicGlyphs = 0;
for (const [, value] of arFlat) {
  if (/[\u0600-\u06FF]/.test(value)) arabicGlyphs += 1;
}
assert.ok(arabicGlyphs >= 180, `Expected comprehensive Arabic translations, got ${arabicGlyphs} Arabic entries`);
assert.ok(Object.keys(ar.exact || {}).length >= 300, 'Expected Arabic dictionary for dynamic setting labels');

// Enforce complete parity against controls.ts, crates/larp-game/src/settings.rs, pcsetup.rs, and runtimes.rs
const exact = ar.exact || {};
const TECHNICAL_TOKEN = /^(\d+(\.\d+)?[%×]?|DLSS|FSR|XeSS|RCAS|CAS)$/;
const unescapeRust = (s) => s.replace(/\\"/g, '"').replace(/\\n/g, '\n').replace(/\\\\/g, '\\');
const unescapeJs = (s) => s.replace(/\\'/g, "'").replace(/\\\\/g, '\\');

const controlsSrc = readFileSync(resolve(root, 'src/controls.ts'), 'utf8');
const controlsMissing = [];
for (const match of controlsSrc.matchAll(/(?:title|label|description):\s*'((?:[^'\\]|\\.)*)'/g)) {
  const s = unescapeJs(match[1]);
  if (TECHNICAL_TOKEN.test(s)) continue;
  if (!exact[s] || !/[\u0600-\u06FF]/.test(exact[s])) controlsMissing.push(s);
}
for (const block of controlsSrc.matchAll(/choices:\s*\[([\s\S]*?)\]/g)) {
  for (const pair of block[1].matchAll(/\[\s*'[^']+'\s*,\s*'((?:[^'\\]|\\.)*)'\s*\]/g)) {
    const s = unescapeJs(pair[1]);
    if (TECHNICAL_TOKEN.test(s)) continue;
    if (!exact[s] || !/[\u0600-\u06FF]/.test(exact[s])) controlsMissing.push(s);
  }
}
assert.deepEqual(controlsMissing, [], `Untranslated controls.ts strings in ar.exact: ${controlsMissing.join(' | ')}`);

const settingsRsPath = resolve(root, '..', 'crates/larp-game/src/settings.rs');
const settingsRs = readFileSync(settingsRsPath, 'utf8');
const rsMissing = [];
for (const re of [/label:\s*"((?:[^"\\]|\\.)*)"/g, /about:\s*"((?:[^"\\]|\\.)*)"/g, /Target::[A-Za-z]+\("((?:[^"\\]|\\.)*)"\)/g]) {
  for (const match of settingsRs.matchAll(re)) {
    const s = unescapeRust(match[1]);
    if (TECHNICAL_TOKEN.test(s)) continue;
    if (!exact[s] || !/[\u0600-\u06FF]/.test(exact[s])) rsMissing.push(s);
  }
}
assert.deepEqual(rsMissing, [], `Untranslated crates/larp-game/src/settings.rs strings in ar.exact: ${rsMissing.join(' | ')}`);

const staticBackendRequired = [
  'Shader replacements',
  'Controller remappers',
  'Overlays',
  'Memory and disk',
  'Remove foreign shaders',
  'Set to System Managed',
  'Open Dukkan Guide',
  'Get the latest driver',
  'Apply recommended',
  'Apply NVIDIA profile',
  'Use High performance GPU',
  'Turn on',
  'Series S',
  'Series X',
  'Chosen folder',
  'Downloading official archive',
  'Verifying archive files',
  'Installing verified files',
];
const backendMissing = staticBackendRequired.filter((s) => !exact[s] || !/[\u0600-\u06FF]/.test(exact[s]));
assert.deepEqual(backendMissing, [], `Untranslated pcsetup/runtimes strings in ar.exact: ${backendMissing.join(' | ')}`);

console.log(`verify-i18n PASSED: ${enFlat.size} base keys verified in EN/AR, ${Object.keys(ar.exact).length} dynamic exact terms.`);
