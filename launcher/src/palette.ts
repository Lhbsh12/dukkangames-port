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

/** Force the locked official Dukkan Games midnight-navy & royal-blue theme. */
export function applyThemeToDocument(_theme?: Theme): void {
  const root = document.documentElement
  root.dataset.theme = 'dukkan'
  for (const key of DUKKAN_CSS_VARS) {
    root.style.removeProperty('--' + key)
  }
}
