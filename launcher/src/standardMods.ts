import { getLang } from './i18n'

export interface BilingualText {
  en: string
  ar: string
}

export const VISE_MANAGED_COMPANIONS = new Set(['vicehook.dll', 'vise_core.dll'])

export interface StandardModSpec {
  id: string
  fileName: string
  displayName: BilingualText
  author: string
  license: string
  sourceUrl: string
  defaultEnabled: false
  isHost?: boolean
  requiresHost?: string
  exclusiveGroup?: string
  hotkey: BilingualText
  description: BilingualText
}

export const STANDARD_MODS: readonly StandardModSpec[] = [
  {
    id: 'vise-host',
    fileName: 'xinput1_4.dll',
    displayName: {
      en: 'Mod Engine (VISE)',
      ar: 'محرك الإضافات (VISE)',
    },
    author: 'letilav0',
    license: 'MIT',
    sourceUrl: 'https://github.com/letilav0/VISE',
    defaultEnabled: false,
    isHost: true,
    hotkey: { en: 'Auto-managed', ar: 'مُدار تلقائياً' },
    description: {
      en: 'Required background engine for Trainer and Mod Menus. Turns on and off automatically when needed.',
      ar: 'محرك خلفي مطلوب لقوائم الغش والتدريب. يعمل ويتوقف تلقائياً عند الحاجة.',
    },
  },
  {
    id: 'vise-menu',
    fileName: 'vise-menu.asi',
    displayName: {
      en: 'Trainer & Cheats Menu',
      ar: 'قائمة الغش والتدريب',
    },
    author: 'letilav0',
    license: 'MIT',
    sourceUrl: 'https://github.com/letilav0/VISE',
    defaultEnabled: false,
    requiresHost: 'xinput1_4.dll',
    exclusiveGroup: 'mod-menu',
    hotkey: { en: 'Insert / F4 · RB + D-Pad Left', ar: 'Insert / F4 · RB + يسار' },
    description: {
      en: 'Spawn any car, God Mode, teleport, weapons, weather, and player cheats. Open with Insert / F4 on keyboard or RB + D-Pad Left (L1 + Right) on controller. Mutually exclusive with Mango Menu.',
      ar: 'استدعاء أي مركبة، عدم الموت، الانتقال السريع، الأسلحة، الطقس، وخدع اللاعب. تُفتح عبر Insert / F4 أو RB + يسار (أو L1 + يمين) على يد التحكم. تعمل بالتناوب مع قائمة مانجو (لا يعملان معاً).',
    },
  },
  {
    id: 'mango-menu',
    fileName: 'MangoMenu.asi',
    displayName: {
      en: 'Mango Menu (Trainer)',
      ar: 'قائمة مانجو (غش وتدريب)',
    },
    author: 'Lorkydey',
    license: 'MIT',
    sourceUrl: 'https://github.com/Lorkydey/MangoMenu',
    defaultEnabled: false,
    requiresHost: 'xinput1_4.dll',
    exclusiveGroup: 'mod-menu',
    hotkey: { en: 'F4 · LB + RB + D-Pad Down', ar: 'F4 · LB + RB + أسفل' },
    description: {
      en: 'Compact story-mode menu with player physics, vehicle/weapon workshops, outfits, FUN powers, and presets. Open with F4 or LB + RB + D-Pad Down. Mutually exclusive with Trainer & Cheats Menu.',
      ar: 'قائمة طور قصة متكاملة مع تعديل المركبات والأسلحة والأزياء وقدرات المرح. تُفتح عبر F4 أو LB + RB + أسفل على يد التحكم. تعمل بالتناوب مع قائمة الغش والتدريب (لا يعملان معاً).',
    },
  },
] as const

const BY_FILE_NAME = new Map<string, StandardModSpec>(
  STANDARD_MODS.map(spec => [spec.fileName.toLowerCase(), spec]),
)

export function findStandardMod(fileName: string): StandardModSpec | undefined {
  return BY_FILE_NAME.get(fileName.toLowerCase())
}

export function pickText(text: BilingualText): string {
  return getLang() === 'ar' ? text.ar : text.en
}
