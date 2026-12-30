import fs from 'node:fs'
import { createRequire, registerHooks } from 'node:module'
import path from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const INSTALLED = Symbol.for('dukkan.test.assetStubsInstalled')
const g = globalThis as Record<symbol, unknown>

function isExistingFile(filePath: string): boolean {
  return Boolean(fs.statSync(filePath, { throwIfNoEntry: false })?.isFile())
}

function resolveTsRelative(specifier: string, parentURL?: string): string | null {
  if (!parentURL || !parentURL.startsWith('file:')) return null
  if (!specifier.startsWith('./') && !specifier.startsWith('../')) return null
  const cleanSpec = specifier.split(/[?#]/, 1)[0]
  const baseDir = path.dirname(fileURLToPath(parentURL))
  const candidate = path.resolve(baseDir, cleanSpec)

  if (isExistingFile(candidate)) {
    return pathToFileURL(candidate).href
  }
  if (!path.extname(candidate)) {
    const withTs = `${candidate}.ts`
    if (isExistingFile(withTs)) return pathToFileURL(withTs).href
    const withMts = `${candidate}.mts`
    if (isExistingFile(withMts)) return pathToFileURL(withMts).href
    const indexTs = path.join(candidate, 'index.ts')
    if (isExistingFile(indexTs)) return pathToFileURL(indexTs).href
  }
  return null
}

export function ensureAssetStubs(): void {
  if (g[INSTALLED]) return
  g[INSTALLED] = true

  const req = createRequire(import.meta.url)
  for (const ext of ['.png', '.jpg', '.jpeg', '.webp', '.wav', '.mp3', '.woff2', '.css']) {
    req.extensions[ext] = (m) => {
      m.exports = `stub:${ext}`
    }
  }

  registerHooks({
    resolve(specifier, context, nextResolve) {
      if (/\.(png|jpe?g|webp|wav|mp3|woff2|css)(\?.*)?$/i.test(specifier)) {
        return {
          shortCircuit: true,
          url: `asset-stub:///${encodeURIComponent(specifier)}`,
        }
      }
      const tsUrl = resolveTsRelative(specifier, context.parentURL)
      if (tsUrl) {
        return {
          shortCircuit: true,
          url: tsUrl,
        }
      }
      return nextResolve(specifier, context)
    },
    load(url, context, nextLoad) {
      if (url.startsWith('asset-stub:///')) {
        const name = decodeURIComponent(url.slice('asset-stub:///'.length))
        return {
          shortCircuit: true,
          format: 'module',
          source: `export default ${JSON.stringify(`asset:${name}`)};`,
        }
      }
      if (url.startsWith('file:') && /\.json(\?.*)?$/i.test(url)) {
        if (context.importAttributes?.type === 'json') {
          return nextLoad(url, context)
        }
        const raw = fs.readFileSync(fileURLToPath(new URL(url)), 'utf8')
        return {
          shortCircuit: true,
          format: 'module',
          source: `export default ${raw};`,
        }
      }
      return nextLoad(url, context)
    },
  })
}

ensureAssetStubs()
