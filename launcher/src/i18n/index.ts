import en from './en.json' with { type: 'json' }
import ar from './ar.json' with { type: 'json' }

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

  const presetSelected = /^Using selected preset (.+?) on (\d+ GB VRAM)\.$/.exec(englishText)
  if (presetSelected) {
    const target = map[presetSelected[1]] ?? presetSelected[1]
    return `يستخدم الإعداد المحدد ${target} على بطاقة ${presetSelected[2]}.`
  }

  const presetCustom = /^Using Custom preset on (\d+ GB VRAM)\.$/.exec(englishText)
  if (presetCustom) {
    return `يستخدم الإعداد المخصص على بطاقة ${presetCustom[1]}.`
  }

  const heapRaised = /^The driver's shader heap is raised \((\d+ MB)\) \(fewer 0x887A0005 device resets\)\.$/.exec(englishText)
  if (heapRaised) {
    return `تم رفع ذاكرة مظللات التعريف (${heapRaised[1]}) لتقليل أعطال 0x887A0005.`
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

  const shadersClean = /^Clean \((\d+) DukkanGames Port shader file(?:\(s\)|s?), no foreign shader packs\)\.$/.exec(englishText)
  if (shadersClean) {
    return `نظيف (${shadersClean[1]} ملف مظللات رسمي، بدون حزم خارجية).`
  }

  const shadersVictory = /^Found (\d+) foreign file\(s\) in shader-replace \(Victory \/ ReVictory shader pack detected via \.shader-pack-version\)\./.exec(englishText)
  if (shadersVictory) {
    return `تم العثور على ${shadersVictory[1]} ملف/ملفات غريبة من حزمة Victory داخل shader-replace، ما قد يسبب اختفاء المشاهد أو شاشة سوداء.`
  }

  const shadersDxil = /^Found (\d+) unrecognized file\(s\) in shader-replace \((\d+) foreign \.dxil\)\./.exec(englishText)
  if (shadersDxil) {
    return `تم العثور على ${shadersDxil[1]} ملفات غير معروفة في shader-replace (منها ${shadersDxil[2]} .dxil غريبة) قد تسبب شاشة سوداء.`
  }

  const shadersExtra = /^Found (\d+) unrecognized extra file\(s\) in shader-replace\./.exec(englishText)
  if (shadersExtra) {
    return `تم العثور على ${shadersExtra[1]} ملفات إضافية غير معروفة في shader-replace. يُنصح بتنظيفها.`
  }

  const shadersRemoved = /^Removed (\d+) foreign file\(s\) from shader-replace\./.exec(englishText)
  if (shadersRemoved) {
    return `تمت إزالة ${shadersRemoved[1]} ملف/ملفات غريبة من shader-replace.`
  }

  const remappersRun = /^(.+) running: it can swap triggers and bumpers/.exec(englishText)
  if (remappersRun) {
    return `البرنامج ${remappersRun[1]} يعمل بالخلفية: قد يبدّل الأزرار أو يرسل الضغطة مرتين. أغلقه أثناء اللعب.`
  }

  const overlaysRun = /^(.+) running: its overlay can crash Frame Generation/.exec(englishText)
  if (overlaysRun) {
    return `الواجهة ${overlaysRun[1]} تعمل بالخلفية: قد تسبب تعطل توليد الإطارات أو هبوط الأداء. أغلقها إذا واجهت مشاكل.`
  }

  const importedSaves = /^Imported (\d+) save files\.(?: Your previous DukkanGames Port saves were kept in (.+)\.)?$/.exec(englishText)
  if (importedSaves) {
    return importedSaves[2]
      ? `تم استيراد ${importedSaves[1]} ملفات حفظ بنجاح. تم حفظ نسخة احتياطية سابقة في ${importedSaves[2]}.`
      : `تم استيراد ${importedSaves[1]} ملفات حفظ بنجاح.`
  }

  if (englishText.includes(' GB RAM') || englishText.includes('on the shader cache drive.')) {
    const parts: string[] = []
    const lowRam = /(\d+) GB RAM: 16 GB or more is needed;/.exec(englishText)
    const okRam = /(\d+) GB RAM\./.exec(englishText)
    if (lowRam) {
      parts.push(`ذاكرة ${lowRam[1]} غيغابايت: يُنصح بـ 16 غيغابايت فأكثر؛ أبقِ الذاكرة الافتراضية تلقائية وأغلق البرامج الأخرى.`)
    } else if (okRam) {
      parts.push(`ذاكرة الوصول ${okRam[1]} غيغابايت.`)
    }
    const lowDisk = /Only (\d+) GB free on the shader cache drive:/.exec(englishText)
    const okDisk = /(\d+) GB free on the shader cache drive\./.exec(englishText)
    if (lowDisk) {
      parts.push(`المساحة الحرة على قرص المظللات ${lowDisk[1]} غيغابايت فقط: يُنصح بإبقاء 20 غيغابايت حرة.`)
    } else if (okDisk) {
      parts.push(`المساحة الحرة على قرص المظللات ${okDisk[1]} غيغابايت.`)
    }
    if (parts.length > 0) return parts.join(' ')
  }

  const dl = /^Downloading (.+)$/.exec(englishText)
  if (dl) return `جارٍ تنزيل ${dl[1]}`

  const inst = /^Installing (.+)$/.exec(englishText)
  if (inst) return `جارٍ تثبيت ${inst[1]}`

  const ver = /^Verifying (.+)$/.exec(englishText)
  if (ver) return `جارٍ التحقق من ${ver[1]}`

  const ext = /^Extracting (.+)$/.exec(englishText)
  if (ext) return `جارٍ فك ضغط ${ext[1]}`

  const gpuVram = /^(.+) · (\d+) GB VRAM$/.exec(englishText)
  if (gpuVram) return `${gpuVram[1]} · ${gpuVram[2]} غيغابايت VRAM`

  return englishText
}
