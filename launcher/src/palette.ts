import type { Theme } from './types'

export const DUKKAN_TOKENS: Record<string, string> = {
  bg: '#070b14',
  'bg-elevated': '#0b1428',
  surface: '#101a2a',
  'surface-hover': '#162237',
  border: '#28384f',
  'border-strong': '#3b5273',
  fg: '#f3f6fc',
  'fg-muted': '#a8b7cc',
  'fg-subtle': '#7e93ae',
  accent: '#1f65f2',
  'accent-fg': '#ffffff',
  ok: '#7addbb',
  warn: '#f3c18a',
  danger: '#ff647c',
}

/** Force the locked official Dukkan Games midnight-navy & royal-blue theme. */
export function applyThemeToDocument(_theme?: Theme): void {
  const root = document.documentElement
  root.dataset.theme = 'dukkan'
  for (const key of Object.keys(DUKKAN_TOKENS)) {
    root.style.removeProperty('--' + key)
  }
}
