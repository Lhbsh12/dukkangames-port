import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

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

let arabicGlyphs = 0;
for (const [key, value] of arFlat) {
  if (/[\u0600-\u06FF]/.test(value)) arabicGlyphs += 1;
}
assert.ok(arabicGlyphs >= 90, `Expected comprehensive Arabic translations, got ${arabicGlyphs} Arabic entries`);
assert.ok(Object.keys(ar.exact || {}).length >= 30, 'Expected Arabic dictionary for dynamic setting labels');

console.log(`verify-i18n PASSED: ${enFlat.size} base keys verified in EN/AR, ${Object.keys(ar.exact).length} dynamic exact terms.`);
