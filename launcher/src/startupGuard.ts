export type StartupAutoTuneDecision = 'apply' | 'refresh-sig' | 'noop'

export interface StartupAutoTuneInput {
  hasSavedConfig: boolean
  autoTuneMode: string
  savedSignature: string
  currentSignature: string
  hasSettingsOverrides: boolean
}

export function hasSettingsOverrides(
  values: Record<string, string>,
  launch: Record<string, unknown>,
  defaultLaunch: Record<string, unknown>,
): boolean {
  if (Object.keys(values).length > 0) return true
  const keys = new Set([...Object.keys(launch), ...Object.keys(defaultLaunch)])
  for (const key of keys) {
    if (JSON.stringify(launch[key] ?? null) !== JSON.stringify(defaultLaunch[key] ?? null)) {
      return true
    }
  }
  return false
}

export function shouldAutoTuneOnStartup(input: StartupAutoTuneInput): StartupAutoTuneDecision {
  const sigChanged = input.savedSignature !== input.currentSignature
  if (input.autoTuneMode === 'custom') {
    return sigChanged ? 'refresh-sig' : 'noop'
  }
  if (input.hasSavedConfig || input.hasSettingsOverrides) {
    return sigChanged ? 'refresh-sig' : 'noop'
  }
  if (!input.savedSignature) {
    return 'apply'
  }
  return sigChanged ? 'refresh-sig' : 'noop'
}
