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
      en: 'Required background engine for Trainer and First-Person mods. Turns on/off automatically when needed.',
      ar: 'محرك خلفي مطلوب لإضافتَي قائمة الغش وكاميرا الشخص الأول. يعمل ويتوقف تلقائياً عند الحاجة.',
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
    hotkey: { en: 'Insert / F4', ar: 'Insert / F4' },
    description: {
      en: 'Spawn any car, God Mode, teleport, weapons, weather, and player cheats.',
      ar: 'استدعاء أي مركبة، عدم الموت، الانتقال السريع، الأسلحة، الطقس، وخدع اللاعب.',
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
    hotkey: { en: 'F4', ar: 'F4' },
    description: {
      en: 'Compact story-mode menu with player physics, vehicle/weapon workshops, outfits, FUN powers, and presets. Mutually exclusive with Trainer & Cheats Menu.',
      ar: 'قائمة طور قصة متكاملة مع تعديل المركبات والأسلحة والأزياء وقدرات المرح. تعمل بالتناوب مع قائمة الغش والتدريب (لا يعملان معاً).',
    },
  },
  {
    id: 'native-first-person',
    fileName: 'NativeFirstPerson.asi',
    displayName: {
      en: 'First-Person Camera',
      ar: 'كاميرا الشخص الأول',
    },
    author: '0xAuro',
    license: 'GPL-3.0',
    sourceUrl: 'https://github.com/0xAuro/NativeFirstPerson',
    defaultEnabled: false,
    requiresHost: 'xinput1_4.dll',
    hotkey: { en: 'Camera Menu → Y (Pause Menu for FOV)', ar: 'قائمة الكاميرا ← Y (زاوية الرؤية من الإيقاف)' },
    description: {
      en: 'First-person view on foot and in vehicles, with FOV settings in the Pause Menu.',
      ar: 'منظور الشخص الأول سيراً وفي المركبات، مع إعدادات زاوية الرؤية (FOV) في قائمة الإيقاف.',
    },
  },
  {
    id: 'minimap-speedometer',
    fileName: 'gtavi_minimap_speedometer.asi',
    displayName: {
      en: 'Minimap Speedometer',
      ar: 'عداد السرعة',
    },
    author: 'nvianin',
    license: 'MIT',
    sourceUrl: 'https://github.com/nvianin/GTA-VI-Minimap-Speedometer',
    defaultEnabled: false,
    requiresHost: 'xinput1_4.dll',
    hotkey: { en: 'Automatic (in vehicle)', ar: 'تلقائي (داخل المركبة)' },
    description: {
      en: 'Native digital speedometer next to the minimap. Matches km/h or mph in-game and hides in menus or aircraft.',
      ar: 'عداد سرعة رقمي أصلي بجانب الخريطة المصغرة. يتبع وحدة كم/س أو ميل/س داخل اللعبة ويختفي في القوائم والطائرات.',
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
