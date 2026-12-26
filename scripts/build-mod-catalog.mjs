import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..');
const seedPath = path.join(repoRoot, 'presets', 'mod-catalog', 'mods-catalog.seed.json');
const outDir = path.join(repoRoot, 'dist', 'mod-catalog');

const ALLOWED_DOMAINS = new Set([
  'cdn.dukkangames.com',
  'github.com',
  'release-assets.githubusercontent.com',
  'objects.githubusercontent.com',
]);

const ALLOWED_LAYOUTS = new Set([
  'root',
  'vise_tree',
  'vise_root_luau',
  'single_luau',
]);

const ALLOWED_ARABIC_STATUSES = new Set([
  'ready',
  'en_only',
  'no_ui',
]);

const SHA256_RE = /^[0-9a-f]{64}$/i;

function isUnsafeRel(value) {
  return (
    value.includes('..') ||
    value.includes('\\') ||
    value.startsWith('/') ||
    /^[a-zA-Z]:/.test(value) ||
    value.includes('\0')
  );
}

function main() {
  let raw;
  try {
    raw = fs.readFileSync(seedPath, 'utf8');
  } catch (err) {
    console.error(`Failed to read ${seedPath}: ${err.message}`);
    process.exit(1);
  }
  let catalog;
  try {
    catalog = JSON.parse(raw);
  } catch (err) {
    console.error(`Failed to parse ${seedPath}: ${err.message}`);
    process.exit(1);
  }

  if (!catalog || typeof catalog !== 'object' || !Array.isArray(catalog.mods)) {
    console.error('Invalid catalog: expected object with a "mods" array.');
    process.exit(1);
  }

  if (catalog.schemaVersion !== 2) {
    console.error(`Invalid catalog schemaVersion: expected 2 (got ${String(catalog.schemaVersion)}).`);
    process.exit(1);
  }

  const outPath = path.join(outDir, 'mods-catalog-v2.json');

  const errors = [];
  const seenIds = new Set();
  const seenFileNames = new Set();

  for (let i = 0; i < catalog.mods.length; i += 1) {
    const mod = catalog.mods[i];
    const label = mod && typeof mod.id === 'string' && mod.id ? `mods[${i}] (${mod.id})` : `mods[${i}]`;

    if (!mod || typeof mod !== 'object') {
      errors.push(`${label}: entry must be an object`);
      continue;
    }

    if (typeof mod.id !== 'string' || mod.id.trim() === '') {
      errors.push(`${label}: missing or invalid id`);
    } else if (seenIds.has(mod.id)) {
      errors.push(`${label}: duplicate id "${mod.id}"`);
    } else {
      seenIds.add(mod.id);
    }

    if (typeof mod.fileName !== 'string' || mod.fileName.trim() === '') {
      errors.push(`${label}: missing or invalid fileName`);
    } else {
      if (isUnsafeRel(mod.fileName)) {
        errors.push(`${label}: unsafe fileName ("${mod.fileName}")`);
      }
      const lowerFileName = mod.fileName.toLowerCase();
      if (seenFileNames.has(lowerFileName)) {
        errors.push(`${label}: duplicate fileName "${mod.fileName}"`);
      } else {
        seenFileNames.add(lowerFileName);
      }
    }

    if (mod.stripPrefix !== undefined && mod.stripPrefix !== null) {
      if (typeof mod.stripPrefix !== 'string') {
        errors.push(`${label}: stripPrefix must be a string`);
      } else if (mod.stripPrefix !== '' && isUnsafeRel(mod.stripPrefix)) {
        errors.push(`${label}: unsafe stripPrefix ("${mod.stripPrefix}")`);
      }
    }

    if (typeof mod.layout !== 'string' || !ALLOWED_LAYOUTS.has(mod.layout)) {
      errors.push(`${label}: invalid layout "${String(mod.layout)}"`);
    }

    if (typeof mod.minLauncherVersion !== 'string' || mod.minLauncherVersion.trim() === '') {
      errors.push(`${label}: missing or invalid minLauncherVersion`);
    }

    if (typeof mod.license !== 'string' || mod.license.trim() === '') {
      errors.push(`${label}: missing or invalid license`);
    }

    if (typeof mod.arabicStatus !== 'string' || !ALLOWED_ARABIC_STATUSES.has(mod.arabicStatus)) {
      errors.push(
        `${label}: invalid arabicStatus "${String(mod.arabicStatus)}" (expected one of: ready, en_only, no_ui)`
      );
    }

    if (mod.delivery !== 'direct') {
      errors.push(`${label}: unsupported delivery "${String(mod.delivery)}" (expected "direct")`);
    } else {
      if (typeof mod.downloadUrl !== 'string' || mod.downloadUrl.trim() === '') {
        errors.push(`${label}: direct entry missing downloadUrl`);
      } else {
        try {
          const parsedUrl = new URL(mod.downloadUrl);
          if (parsedUrl.protocol !== 'https:') {
            errors.push(`${label}: downloadUrl must use https:// ("${mod.downloadUrl}")`);
          }
          if (!ALLOWED_DOMAINS.has(parsedUrl.hostname.toLowerCase())) {
            errors.push(`${label}: downloadUrl domain "${parsedUrl.hostname}" is not allowlisted`);
          }
        } catch {
          errors.push(`${label}: invalid downloadUrl "${mod.downloadUrl}"`);
        }
      }

      if (typeof mod.sha256 !== 'string' || !SHA256_RE.test(mod.sha256)) {
        errors.push(`${label}: invalid sha256 "${String(mod.sha256)}" (expected 64 hex chars)`);
      }

      if (typeof mod.sizeBytes !== 'number' || !Number.isSafeInteger(mod.sizeBytes) || mod.sizeBytes <= 0) {
        errors.push(`${label}: sizeBytes must be a positive safe integer (got ${String(mod.sizeBytes)})`);
      }
    }
  }

  if (errors.length > 0) {
    console.error(`Catalog validation failed with ${errors.length} error(s):`);
    for (const err of errors) {
      console.error(`  - ${err}`);
    }
    process.exit(1);
  }

  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, raw, 'utf8');

  console.log(`Validated ${catalog.mods.length} mod catalog entries -> ${path.relative(repoRoot, outPath)}`);
  for (const mod of catalog.mods) {
    const sizeLabel = typeof mod.sizeBytes === 'number' ? `${mod.sizeBytes} B` : 'n/a';
    console.log(`  - ${mod.id} | ${mod.fileName} | ${mod.layout} | ${mod.delivery} | ${sizeLabel}`);
  }
  console.log(`Reminder: sign ${path.relative(repoRoot, outPath)} with scripts/sign-ed25519.mjs before uploading to R2.`);
}

main();
