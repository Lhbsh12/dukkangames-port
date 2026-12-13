import en from './en.json'
import ar from './ar.json'

export type Lang = 'en' | 'ar'

const DICTS: Record<Lang, typeof en> = { en, ar }
let currentLang: Lang = 'en'

export function normalizeLang(raw?: string | null): Lang {
  const lower = String(raw ?? '').trim().toLowerCase()
  return lower.startsWith('ar') ? 'ar' : 'en'
}

export function getLang(): Lang {
  return currentLang
}

export function setLang(lang: string): Lang {
  currentLang = normalizeLang(lang)
  applyDocumentLang()
  return currentLang
}

export function applyDocumentLang(): void {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  root.lang = currentLang
  root.dir = currentLang === 'ar' ? 'rtl' : 'ltr'
  document.title = t('brand.windowTitle')
}

function lookup(dict: unknown, path: string): string | undefined {
  let node: unknown = dict
  for (const part of path.split('.')) {
    if (!node || typeof node !== 'object' || !(part in node)) return undefined
    node = (node as Record<string, unknown>)[part]
  }
  return typeof node === 'string' ? node : undefined
}

export function t(key: string, vars?: Record<string, string | number>): string {
  const raw = lookup(DICTS[currentLang], key) ?? lookup(en, key) ?? key
  if (!vars) return raw
  return raw.replace(/\{([a-zA-Z0-9_]+)\}/g, (_, k) =>
    Object.prototype.hasOwnProperty.call(vars, k) ? String(vars[k]) : `{${k}}`,
  )
}

/** Translate dynamic backend-sourced English strings cleanly, falling back to original text. */
export function trExact(englishText: string): string {
  if (currentLang === 'en') return englishText
  const map = ar.exact as Record<string, string>
  return map[englishText] ?? englishText
}
