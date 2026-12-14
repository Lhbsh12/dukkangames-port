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
  if (map[englishText]) return map[englishText]

  const driverOk = /^Version (\d+\.\d+)\.$/.exec(englishText)
  if (driverOk) return `الإصدار ${driverOk[1]}.`

  const driverOld = /^Version (\d+\.\d+)\. Older than (\d+\.\d+):/.exec(englishText)
  if (driverOld) {
    return `الإصدار ${driverOld[1]} أقدم من ${driverOld[2]}: حدّث التعريف لتشغيل DLSS 4 وتوليد الإطارات وتقليل توقف التعريف.`
  }

  const pfSmall = /^System managed, but only ([\d.]+ GB) free on (\S+)/.exec(englishText)
  if (pfSmall) {
    return `مُدار تلقائياً، ولكن تتوفر مساحة ${pfSmall[1]} فقط على ${pfSmall[2]} — يحتاج ويندوز ~20 غيغابايت حرة لتوسيع الذاكرة الافتراضية.`
  }

  const pfCustomOk = /^Custom, up to (\d+ GB)\.$/.exec(englishText)
  if (pfCustomOk) return `مخصص، حتى ${pfCustomOk[1]}.`

  const pfCustomBad = /^Custom and small \(up to (\d+ GB); commit limit ~(\d+ GB)\)/.exec(englishText)
  if (pfCustomBad) {
    return `مخصص وصغير (حتى ${pfCustomBad[1]}؛ الحد الإجمالي ~${pfCustomBad[2]}). اضبطه على «مُدار تلقائياً» لتجنب أخطاء os error 1455.`
  }

  const presetOk = /^Matches the recommendation for (\d+ GB): (.+)\.$/.exec(englishText)
  if (presetOk) {
    const target = map[presetOk[2]] ?? presetOk[2]
    return `يطابق الإعداد الموصى به لـ ${presetOk[1]}: ${target}.`
  }

  const presetWarn = /^Recommended for (\d+ GB): (.+)\.$/.exec(englishText)
  if (presetWarn) {
    const target = map[presetWarn[2]] ?? presetWarn[2]
    return `الموصى به لبطاقة ${presetWarn[1]}: ${target}.`
  }

  const missingGame = /^Missing: (.+?)\. Re-copy your game dump\.$/.exec(englishText)
  if (missingGame) return `ملفات ناقصة: ${missingGame[1]}. أعد فحص مجلد اللعبة من مثبّت دكّان الألعاب.`

  const amdWarn = /^(.+ · \d+ GB VRAM)\. DukkanGames Port is tuned and tested on NVIDIA GPUs/.exec(englishText)
  if (amdWarn) {
    return `${amdWarn[1]}. دكّان الألعاب بورت مضبوط ومختبر لبطاقات NVIDIA RTX؛ بطاقات AMD قد تواجه أعطالاً.`
  }

  const nonRtxWarn = /^(.+ · \d+ GB VRAM)\. DukkanGames Port is tuned and tested on NVIDIA only\./.exec(englishText)
  if (nonRtxWarn) {
    return `${nonRtxWarn[1]}. دكّان الألعاب بورت يتطلب بطاقة NVIDIA RTX مدعومة.`
  }

  return englishText
}
