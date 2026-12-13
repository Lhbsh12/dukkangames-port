import { createPrivateKey, sign } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === '--input' && argv[i + 1]) args.input = argv[++i];
    else if (argv[i] === '--output' && argv[i + 1]) args.output = argv[++i];
    else if (argv[i] === '--key' && argv[i + 1]) args.key = argv[++i];
  }
  return args;
}

const args = parseArgs(process.argv.slice(2));
const inputPath = resolve(args.input || 'dist/SHA256SUMS.txt');
const outputPath = resolve(args.output || `${inputPath}.sig`);
const keyPem = args.key
  ? readFileSync(resolve(args.key), 'utf8')
  : String(process.env.RELEASE_SIGNING_PRIVATE_KEY || '').replace(/\\n/g, '\n');

if (!keyPem.includes('BEGIN PRIVATE KEY')) {
  throw new Error('Ed25519 PKCS#8 private key is required via --key or RELEASE_SIGNING_PRIVATE_KEY.');
}

const payload = readFileSync(inputPath);
const privateKey = createPrivateKey({ key: keyPem, format: 'pem' });
const signature = sign(null, payload, privateKey);
writeFileSync(outputPath, signature.toString('hex') + '\n', 'utf8');
console.log(`Signed ${inputPath} -> ${outputPath} (${signature.length} bytes Ed25519)`);
