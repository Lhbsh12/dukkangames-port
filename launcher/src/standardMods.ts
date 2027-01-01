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
      en: 'Mod Engine',
      ar: 'محرك الإضافات',
    },
    author: 'letilav0',
    license: 'MIT',
    sourceUrl: 'https://github.com/letilav0/VISE',
    defaultEnabled: false,
    isHost: true,
    hotkey: { en: 'Auto-managed', ar: 'مُدار تلقائياً' },
    description: {
      en: 'Required background loader for trainer menus.',
      ar: 'محرك خلفي مطلوب لقوائم التعديل.',
    },
  },
  {
    id: 'vise-menu',
    fileName: 'vise-menu.asi',
    displayName: {
      en: 'Trainer & Cheats Menu',
      ar: 'قائمة التعديل والتحكم',
    },
    author: 'letilav0',
    license: 'MIT',
    sourceUrl: 'https://github.com/letilav0/VISE',
    defaultEnabled: false,
    requiresHost: 'xinput1_4.dll',
    exclusiveGroup: 'mod-menu',
    hotkey: {
      en: 'Insert / F4 · PlayStation: L1 + R1 + D-Pad Left · Xbox: LB + RB + D-Pad Left',
      ar: 'Insert / F4 · PlayStation: L1 + R1 + D-Pad Left · Xbox: LB + RB + D-Pad Left',
    },
    description: {
      en: 'God Mode, vehicles, weapons, teleport, weather & noclip.',
      ar: 'عدم الموت، مركبات، أسلحة، انتقال، طقس واختراق جدران.',
    },
  },
  {
    id: 'mango-menu',
    fileName: 'MangoMenu.asi',
    displayName: {
      en: 'Mango Menu (Trainer)',
      ar: 'قائمة مانجو (تعديل)',
    },
    author: 'Lorkydey',
    license: 'MIT',
    sourceUrl: 'https://github.com/Lorkydey/MangoMenu',
    defaultEnabled: false,
    requiresHost: 'xinput1_4.dll',
    exclusiveGroup: 'mod-menu',
    hotkey: {
      en: 'F4 · PlayStation: L1 + R1 + D-Pad Down · Xbox: LB + RB + D-Pad Down',
      ar: 'F4 · PlayStation: L1 + R1 + D-Pad Down · Xbox: LB + RB + D-Pad Down',
    },
    description: {
      en: 'Story trainer: player, vehicles, weapons, teleport & noclip.',
      ar: 'قائمة تعديل للقصة: لاعب، مركبات، أسلحة، انتقال واختراق جدران.',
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
