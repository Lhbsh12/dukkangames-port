import { invoke } from '@tauri-apps/api/core'
import { icons } from './controls'
import { t, trExact } from './i18n'
import type { Config, NativeProgress, NativeStage, NativeState } from './types'

/**
 * Locked v1.0 contract: NEVER allow launching or bypassing into Play during Stage 1 (`render.pack`)
 * or Stage 2 (`pipelines/pc`) preparation.
 */
export const ALLOW_STAGE2_PLAY_NOW = false as const

function esc(value: unknown): string {
  return String(value ?? '').replace(/[&<>"']/g, ch => ({
    '&': '&amp;',
    '<': '&lt;',
    '>': '&gt;',
    '"': '&quot;',
    "'": '&#39;',
  })[ch]!)
}

function formatGb(bytes: number): string {
  return `${(Math.max(0, bytes) / 1073741824).toFixed(1)} GB`
}

export async function fetchNativeState(config: Config): Promise<NativeState | undefined> {
  if (!config.paths.larpExe || !config.paths.gameDir || !config.paths.cacheDir) {
    return undefined
  }
  try {
    return await invoke<NativeState>('native_state', { config })
  } catch {
    return undefined
  }
}

export async function cancelNativePrep(): Promise<void> {
  await invoke<void>('native_progress_action', { action: 'quit' })
}

export async function cleanNativeFiles(config: Config): Promise<number> {
  return invoke<number>('clean_native', { config })
}

export function resolveNativeStage(
  state: NativeState | undefined,
  progress: NativeProgress | null,
): NativeStage {
  if (progress) {
    return progress.phase === 'waiting' ? 'stage2' : 'stage1'
  }
  if (state?.stage) return state.stage
  if (state?.made && (!state.missing || state.missing.length === 0)) return 'ready'
  if (state?.made && state.missing?.length > 0) return 'stage2'
  return 'idle'
}

export interface NativePrepRenderOptions {
  state: NativeState | undefined
  progress: NativeProgress | null
  active: boolean
  canceling: boolean
  compact?: boolean
}

export function renderNativePrepDock(opts: NativePrepRenderOptions): string {
  const { state, progress, active, canceling, compact = false } = opts
  const stage = resolveNativeStage(state, progress)
  const lacksRoom = Boolean(state?.lacksRoom)

  if (stage === 'ready' && !active && !progress && !lacksRoom) {
    return `
      <div class="hero-shader-ready-note" id="hero-shader-ready-note">
        <span class="hero-shader-ready-dot"></span>
        <span>${esc(t('nativePrep.readyLine'))}</span>
      </div>`
  }

  if (lacksRoom && !active) {
    const folderShort =
      state?.freeBytes != null && state?.neededBytes != null && state.freeBytes < state.neededBytes
    const cacheShort =
      !folderShort &&
      state?.cacheFreeBytes != null &&
      state?.cacheNeededBytes != null &&
      state.cacheFreeBytes < state.cacheNeededBytes
    const rawFree = cacheShort ? state?.cacheFreeBytes : state?.freeBytes
    const rawNeeded = cacheShort ? state?.cacheNeededBytes : state?.neededBytes
    const free = rawFree != null ? formatGb(rawFree) : '0.0 GB'
    const needed = rawNeeded != null ? formatGb(rawNeeded) : '8.0 GB'
    return `
      <div class="hero-shader-dock is-bad" id="native-prep-dock" role="region" aria-label="${esc(t('nativePrep.regionLabel'))}">
        <div class="hero-shader-head">
          <div class="hero-shader-title-wrap">
            <div class="hero-shader-title">${esc(t('nativePrep.lowSpaceTitle'))}</div>
            <div class="hero-shader-status">${esc(t('nativePrep.lowSpaceDesc', { free, needed }))}</div>
          </div>
          <div class="hero-shader-actions">
            <button type="button" class="btn sm primary" data-action="recheck-native-state">
              ${icons.refresh}<span>${esc(t('nativePrep.recheckBtn'))}</span>
            </button>
          </div>
        </div>
      </div>`
  }

  if (!active && !progress) {
    return `
      <div class="hero-shader-dock" id="native-prep-dock" role="region" aria-label="${esc(t('nativePrep.regionLabel'))}">
        <div class="hero-shader-head">
          <div class="hero-shader-title-wrap">
            <div class="hero-shader-title">${esc(stage === 'stage2' ? t('nativePrep.idleStage2Title') : t('nativePrep.idleStage1Title'))}</div>
            <div class="hero-shader-status">${esc(t('nativePrep.idleDesc'))}</div>
          </div>
        </div>
        ${
          compact
            ? ''
            : `<div class="hero-shader-explain" id="native-prep-explain" role="note">
                 <span class="hero-shader-explain-icon" aria-hidden="true">${icons.info}</span>
                 <div class="hero-shader-explain-copy">
                   <strong class="hero-shader-explain-title">${esc(t('nativePrep.explainTitle'))}</strong>
                   <p class="hero-shader-explain-body">${esc(t('nativePrep.explainBody'))}</p>
                 </div>
               </div>`
        }
      </div>`
  }

  const isStage2 = stage === 'stage2'
  const stageBadge = isStage2 ? t('nativePrep.stage2Badge') : t('nativePrep.stage1Badge')
  const titleText = progress?.title
    ? trExact(progress.title)
    : isStage2
      ? t('nativePrep.stage2Title')
      : t('nativePrep.stage1Title')
  const stepText = progress?.stepLine ? trExact(progress.stepLine) : t('nativePrep.preparingStep')
  const countText = progress?.countLine ? trExact(progress.countLine) : ''
  const doingText = progress?.doingLine ? trExact(progress.doingLine) : ''
  const aboutText = progress?.about ? trExact(progress.about) : ''
  const indeterminate = progress ? progress.indeterminate : true
  const pct = progress && !indeterminate ? Math.min(100, Math.max(0, Math.round(progress.percent))) : null
  const statusSummary = [stepText, countText, doingText].filter(Boolean).join(' · ')

  // Enforce ALLOW_STAGE2_PLAY_NOW = false strictly: never render any "Play Now" button.
  const canCancel = ALLOW_STAGE2_PLAY_NOW ? false : !progress?.begins

  return `
    <div class="hero-shader-dock native-prep-dock${compact ? ' is-compact' : ''}" id="native-prep-dock" role="region" aria-label="${esc(t('nativePrep.regionLabel'))}" aria-live="polite">
      <div class="hero-shader-head">
        <div class="hero-shader-title-wrap">
          <div class="native-prep-title-row">
            <span class="native-prep-stage-pill${isStage2 ? ' is-stage2' : ''}">${esc(stageBadge)}</span>
            <div class="hero-shader-title" id="native-prep-title">${esc(titleText)}</div>
          </div>
          <div class="hero-shader-status" id="native-prep-status">${esc(statusSummary || aboutText)}</div>
        </div>
        <div class="hero-shader-actions">
          <span class="shader-pct" id="native-prep-pct">${pct != null ? `${pct}%` : '…'}</span>
          ${
            canCancel
              ? `<button type="button" class="btn sm" id="native-prep-cancel" data-action="native-prep-cancel"${canceling ? ' disabled' : ''}>
                   ${icons.stop}<span>${esc(canceling ? t('actions.canceling') : t('actions.cancel'))}</span>
                 </button>`
              : ''
          }
        </div>
      </div>
      <progress
        class="native-prep-progress"
        id="native-prep-progress"
        aria-label="${esc(t('nativePrep.progressLabel'))}"
        ${pct != null ? `max="100" value="${pct}"` : ''}
      ></progress>
      ${
        compact
          ? `<p class="native-prep-unlock-note" id="native-prep-unlock-note">${esc(t('nativePrep.unlocksAfterBuild'))}</p>`
          : `<div class="hero-shader-explain" id="native-prep-explain" role="note">
               <span class="hero-shader-explain-icon" aria-hidden="true">${icons.info}</span>
               <div class="hero-shader-explain-copy">
                 <strong class="hero-shader-explain-title">${esc(t('nativePrep.explainTitle'))}</strong>
                 <p class="hero-shader-explain-body">${esc(aboutText || t('nativePrep.explainBody'))}</p>
                 <p class="native-prep-unlock-note">${esc(t('nativePrep.unlocksAfterBuild'))}</p>
               </div>
             </div>`
      }
    </div>`
}

export function updateNativePrepLive(opts: NativePrepRenderOptions): boolean {
  const dock = document.getElementById('native-prep-dock')
  if (!dock) return false
  const { progress, active, canceling } = opts
  if (!active || !progress) return false

  const isStage2 = progress.phase === 'waiting'
  const titleEl = document.getElementById('native-prep-title')
  const statusEl = document.getElementById('native-prep-status')
  const pctEl = document.getElementById('native-prep-pct')
  const bar = document.getElementById('native-prep-progress') as HTMLProgressElement | null
  const cancelBtn = document.getElementById('native-prep-cancel') as HTMLButtonElement | null

  if (titleEl) {
    titleEl.textContent = progress.title
      ? trExact(progress.title)
      : isStage2
        ? t('nativePrep.stage2Title')
        : t('nativePrep.stage1Title')
  }
  const summary = [
    progress.stepLine ? trExact(progress.stepLine) : '',
    progress.countLine ? trExact(progress.countLine) : '',
    progress.doingLine ? trExact(progress.doingLine) : '',
  ]
    .filter(Boolean)
    .join(' · ')
  if (statusEl && summary) statusEl.textContent = summary
  const pct = !progress.indeterminate ? Math.min(100, Math.max(0, Math.round(progress.percent))) : null
  if (pctEl) pctEl.textContent = pct != null ? `${pct}%` : '…'
  if (bar) {
    if (pct != null) {
      bar.max = 100
      bar.value = pct
    } else {
      bar.removeAttribute('value')
    }
  }
  if (cancelBtn) {
    cancelBtn.hidden = Boolean(progress.begins)
    cancelBtn.disabled = canceling
    const labelSpan = cancelBtn.querySelector('span')
    const nextLabel = canceling ? t('actions.canceling') : t('actions.cancel')
    if (labelSpan) {
      labelSpan.textContent = nextLabel
    } else {
      cancelBtn.textContent = nextLabel
    }
  }
  return true
}
