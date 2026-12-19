import type { Theme } from './types'

const DUKKAN_CSS_VARS = [
  'bg',
  'bg-elevated',
  'surface',
  'surface-hover',
  'border',
  'border-strong',
  'fg',
  'fg-muted',
  'fg-subtle',
  'accent',
  'accent-text',
  'accent-fg',
  'ok',
  'warn',
  'danger',
] as const

export const SUPPORTED_THEME_PRESETS = ['dukkan'] as const

export type ThemePresetId = (typeof SUPPORTED_THEME_PRESETS)[number]

/** Always apply the unified 'dukkan' theme and clear any inline CSS overrides. */
export function applyThemeToDocument(_theme?: Theme): void {
  const root = document.documentElement
  root.dataset.theme = 'dukkan'
  for (const key of DUKKAN_CSS_VARS) {
    root.style.removeProperty('--' + key)
  }
}
