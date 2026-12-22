import { createHash, createPublicKey, verify } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--sums' && argv[i + 1]) args.sums = argv[++i];
    else if (argv[i] === '--sig' && argv[i + 1]) args.sig = argv[++i];
    else if (argv[i] === '--pub' && argv[i + 1]) args.pub = argv[++i];
    else if (argv[i] === '--asset' && argv[i + 1]) args.asset = argv[++i];
    else if (argv[i] === '--name' && argv[i + 1]) args.name = argv[++i];
  }
  return args;
}

const args = parseArgs(process.argv.slice(2));
const sumsBytes = readFileSync(resolve(args.sums || 'SHA256SUMS.txt'));
const sigHex = readFileSync(resolve(args.sig || `${args.sums || 'SHA256SUMS.txt'}.sig`), 'utf8').trim();
const pubRaw = readFileSync(resolve(args.pub || 'launcher/src-tauri/dukkan-update-ed25519.pub'));

if (pubRaw.length !== 32) {
  throw new Error(`Expected 32-byte raw Ed25519 public key, got ${pubRaw.length} bytes.`);
}

if (!/^[0-9a-f]{128}$/i.test(sigHex)) {
  throw new Error(`Expected 128-character hex Ed25519 signature, got ${sigHex.length} characters.`);
}

const spki = Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), pubRaw]);
const publicKey = createPublicKey({ key: spki, format: 'der', type: 'spki' });
if (!verify(null, sumsBytes, publicKey, Buffer.from(sigHex, 'hex'))) {
  throw new Error('Ed25519 signature verification failed for SHA256SUMS.txt.');
}

if (args.asset) {
  const assetName = args.name || 'dukkangames-port-win64.zip';
  const actual = createHash('sha256').update(readFileSync(resolve(args.asset))).digest('hex');
  const line = sumsBytes.toString('utf8').split(/\r?\n/).find((l) => {
    const parts = l.trim().split(/\s+/);
    return parts.length >= 2 && parts[1].replace(/^\*/, '') === assetName;
  });
  if (!line || line.split(/\s+/)[0].toLowerCase() !== actual.toLowerCase()) {
    throw new Error(`SHA-256 mismatch for ${assetName}: expected ${line ?? 'missing'}, got ${actual}.`);
  }
  console.log(`Verified Ed25519 signature and SHA-256 (${actual}) for ${assetName}`);
} else {
  console.log('Verified Ed25519 signature for SHA256SUMS.txt');
}
