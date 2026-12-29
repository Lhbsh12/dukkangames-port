import { invoke } from '@tauri-apps/api/core'
import { icons } from './controls'
import { t } from './i18n'
import type { SaveProfileInfo } from './types'

export function escapeHtml(value: unknown): string {
  return String(value ?? '').replace(/[&<>"']/g, ch => ({
    '&': '&amp;',
    '<': '&lt;',
    '>': '&gt;',
    '"': '&quot;',
    "'": '&#39;',
  })[ch]!)
}

export function formatStoryPercent(percent: number | null | undefined): string {
  if (percent == null || !Number.isFinite(percent)) return ''
  const clamped = Math.min(100, Math.max(0, percent))
  return `${Number(clamped.toFixed(2))}%`
}

export function formatSaveDate(updatedUnix: number): string {
  if (!updatedUnix) return ''
  try {
    return new Date(updatedUnix * 1000).toLocaleDateString(undefined, {
      month: 'short',
      day: 'numeric',
    })
  } catch {
    return ''
  }
}

const ARABIC_SCRIPT_RE = /[\u0600-\u06FF\u0750-\u077F\u08A0-\u08FF\uFB50-\uFDFF\uFE70-\uFEFE]/

/** Omits Arabic/Presentation-Forms mission titles saved by the game (already visually reversed for LTR Scaleform). */
export function visibleMissionTitle(raw: string | null | undefined): string {
  const trimmed = String(raw ?? '').trim()
  if (!trimmed || ARABIC_SCRIPT_RE.test(trimmed)) return ''
  return trimmed
}

export async function listSaveProfiles(dataDir: string): Promise<SaveProfileInfo[]> {
  if (!dataDir) return []
  return invoke<SaveProfileInfo[]>('list_save_profiles', { dataDir })
}

export async function createSaveProfile(
  dataDir: string,
  name: string,
  carrySettings: boolean,
): Promise<SaveProfileInfo> {
  return invoke<SaveProfileInfo>('create_save_profile', { dataDir, name, carrySettings })
}

export async function switchSaveProfile(dataDir: string, id: string): Promise<SaveProfileInfo[]> {
  return invoke<SaveProfileInfo[]>('switch_save_profile', { dataDir, id })
}

export async function renameSaveProfile(dataDir: string, id: string, name: string): Promise<void> {
  await invoke<void>('rename_save_profile', { dataDir, id, name })
}

export async function deleteSaveProfile(dataDir: string, id: string): Promise<void> {
  await invoke<void>('delete_save_profile', { dataDir, id })
}

export type SaveDialogMode =
  | { kind: 'create' }
  | { kind: 'rename'; profile: SaveProfileInfo }
  | { kind: 'delete'; profile: SaveProfileInfo }

export interface SavePickerRenderOptions {
  profiles: SaveProfileInfo[]
  loading: boolean
  busy: boolean
  locked: boolean
  compact?: boolean
}

export function renderSavePickerStrip(opts: SavePickerRenderOptions): string {
  const { profiles, loading, busy, locked, compact = false } = opts
  const disabled = busy || locked || loading
  const active = profiles.find(p => p.active) ?? profiles[0]

  if (loading && profiles.length === 0) {
    return `
      <section class="save-picker-card${compact ? ' is-compact' : ''}" id="save-picker-card" aria-label="${escapeHtml(t('saves.pickYourSave'))}">
        <div class="save-picker-row">
          <span class="save-picker-label">${escapeHtml(t('saves.pickYourSave'))}</span>
          <span class="save-picker-empty">${escapeHtml(t('saves.loadingProfiles'))}</span>
        </div>
      </section>`
  }

  const cleanMission = visibleMissionTitle(active?.lastMission)
  const missionHtml = cleanMission
    ? `<span class="save-meta-mission" title="${escapeHtml(cleanMission)}">${escapeHtml(cleanMission)}</span>`
    : active && active.slots > 0
      ? `<span class="save-meta-mission">${escapeHtml(t('saves.progressSaved'))}</span>`
      : `<span class="save-meta-mission is-empty">${escapeHtml(t('saves.freshSlot'))}</span>`

  const pctText = formatStoryPercent(active?.storyPercent)
  const pctBadge = pctText
    ? `<span class="save-meta-pill is-pct" dir="ltr">${escapeHtml(pctText)}</span>`
    : ''

  const kindBadge = active && active.slots > 0
    ? `<span class="save-meta-pill ${active.isAutosave ? 'is-auto' : 'is-manual'}">${escapeHtml(
        active.isAutosave ? t('saves.autosaveBadge') : t('saves.manualBadge'),
      )}</span>`
    : ''

  const slotsBadge = active
    ? `<span class="save-meta-slots">${escapeHtml(
        active.slots === 1
          ? t('setup.saveSlotsSingular')
          : t('setup.saveSlotsPlural', { count: active.slots }),
      )}</span>`
    : ''

  const optionsHtml = profiles.length
    ? profiles
        .map(p => {
          const pPct = formatStoryPercent(p.storyPercent)
          const pCleanMission = visibleMissionTitle(p.lastMission)
          const pMission = pCleanMission ? ` · ${pCleanMission}` : ''
          const pPctPart = pPct ? ` (${pPct})` : ''
          const label = `${p.name}${pMission}${pPctPart}`
          return `<option value="${escapeHtml(p.id)}"${p.active ? ' selected' : ''}>${escapeHtml(label)}</option>`
        })
        .join('')
    : `<option value="">${escapeHtml(t('saves.defaultProfileName'))}</option>`

  const canModifySelected = Boolean(active) && !disabled
  const canDeleteSelected = Boolean(active) && profiles.length > 1 && !disabled

  if (compact) {
    return `
      <section class="save-picker-card is-compact" id="save-picker-card" aria-label="${escapeHtml(t('saves.pickYourSave'))}">
        <div class="save-picker-compact-top">
          <span class="save-picker-title">${escapeHtml(t('saves.pickYourSave'))}</span>
          <div class="save-picker-meta-inline">
            ${kindBadge}
            ${pctBadge}
            ${slotsBadge}
          </div>
        </div>
        <div class="save-picker-compact-row">
          <div class="select-wrap save-picker-select-wrap">
            <select id="save-profile-select" class="select-native" data-save-select="1" aria-label="${escapeHtml(t('saves.pickYourSave'))}"${disabled || profiles.length === 0 ? ' disabled' : ''}>
              ${optionsHtml}
            </select>
            <span class="select-chevron">${icons.chevron}</span>
          </div>
          <button type="button" class="btn sm" data-save-action="open-create"${disabled ? ' disabled' : ''} title="${escapeHtml(t('saves.newSaveBtn'))}">
            <span>${escapeHtml(t('saves.newSaveBtn'))}</span>
          </button>
        </div>
        <div class="save-picker-mission-line">${missionHtml}</div>
      </section>`
  }

  return `
    <section class="save-picker-card" id="save-picker-card" aria-label="${escapeHtml(t('saves.pickYourSave'))}">
      <div class="save-picker-head">
        <div class="save-picker-title-group">
          <span class="save-picker-icon" aria-hidden="true">${icons.folder}</span>
          <strong class="save-picker-title">${escapeHtml(t('saves.pickYourSave'))}</strong>
          ${kindBadge}
          ${pctBadge}
          ${slotsBadge}
        </div>
        <div class="save-picker-actions">
          <div class="select-wrap save-picker-select-wrap">
            <select id="save-profile-select" class="select-native" data-save-select="1" aria-label="${escapeHtml(t('saves.selectProfileAria'))}"${disabled || profiles.length === 0 ? ' disabled' : ''}>
              ${optionsHtml}
            </select>
            <span class="select-chevron">${icons.chevron}</span>
          </div>
          <button type="button" class="btn sm primary" data-save-action="open-create"${disabled ? ' disabled' : ''}>
            <span>${escapeHtml(t('saves.newSaveBtn'))}</span>
          </button>
          <button type="button" class="btn sm" data-save-action="open-rename"${canModifySelected ? '' : ' disabled'}>
            <span>${escapeHtml(t('saves.renameBtn'))}</span>
          </button>
          <button type="button" class="btn sm ghost" data-save-action="open-delete"${canDeleteSelected ? '' : ' disabled'}>
            <span>${escapeHtml(t('saves.deleteBtn'))}</span>
          </button>
        </div>
      </div>
      <div class="save-picker-detail-row">
        ${missionHtml}
        ${
          active?.updatedUnix
            ? `<span class="save-meta-date">${escapeHtml(formatSaveDate(active.updatedUnix))}</span>`
            : ''
        }
      </div>
    </section>`
}

export function renderSaveProfileDialog(mode: SaveDialogMode, busy: boolean): string {
  if (mode.kind === 'create') {
    return `
      <dialog class="save-dialog" id="save-profile-dialog" closedby="closerequest" aria-labelledby="save-dialog-title">
        <form method="dialog" class="save-dialog-form" id="save-dialog-form">
          <header class="save-dialog-head">
            <h1 class="save-dialog-title" id="save-dialog-title">${escapeHtml(t('saves.newSaveTitle'))}</h1>
            <button type="submit" value="cancel" class="btn sm icon-only ghost" formnovalidate aria-label="${escapeHtml(t('actions.cancel'))}">${icons.close}</button>
          </header>
          <div class="save-dialog-body">
            <label class="save-dialog-label" for="save-name-input">${escapeHtml(t('saves.profileNameLabel'))}</label>
            <input
              type="text"
              id="save-name-input"
              class="input"
              maxlength="40"
              required
              autofocus
              placeholder="${escapeHtml(t('saves.profileNamePlaceholder'))}"
            >
            <label class="save-dialog-check">
              <input type="checkbox" id="save-carry-settings" checked>
              <span>${escapeHtml(t('saves.carrySettingsLabel'))}</span>
            </label>
          </div>
          <footer class="save-dialog-foot">
            <button type="submit" value="cancel" class="btn sm" formnovalidate${busy ? ' disabled' : ''}>${escapeHtml(t('actions.cancel'))}</button>
            <button type="submit" value="confirm" class="btn sm primary"${busy ? ' disabled' : ''}>${escapeHtml(t('saves.createBtn'))}</button>
          </footer>
        </form>
      </dialog>`
  }

  if (mode.kind === 'rename') {
    return `
      <dialog class="save-dialog" id="save-profile-dialog" closedby="closerequest" aria-labelledby="save-dialog-title">
        <form method="dialog" class="save-dialog-form" id="save-dialog-form">
          <header class="save-dialog-head">
            <h1 class="save-dialog-title" id="save-dialog-title">${escapeHtml(t('saves.renameTitle'))}</h1>
            <button type="submit" value="cancel" class="btn sm icon-only ghost" formnovalidate aria-label="${escapeHtml(t('actions.cancel'))}">${icons.close}</button>
          </header>
          <div class="save-dialog-body">
            <label class="save-dialog-label" for="save-name-input">${escapeHtml(t('saves.profileNameLabel'))}</label>
            <input
              type="text"
              id="save-name-input"
              class="input"
              maxlength="40"
              required
              autofocus
              value="${escapeHtml(mode.profile.name)}"
            >
          </div>
          <footer class="save-dialog-foot">
            <button type="submit" value="cancel" class="btn sm" formnovalidate${busy ? ' disabled' : ''}>${escapeHtml(t('actions.cancel'))}</button>
            <button type="submit" value="confirm" class="btn sm primary"${busy ? ' disabled' : ''}>${escapeHtml(t('saves.saveNameBtn'))}</button>
          </footer>
        </form>
      </dialog>`
  }

  return `
    <dialog class="save-dialog" id="save-profile-dialog" closedby="closerequest" aria-labelledby="save-dialog-title">
      <form method="dialog" class="save-dialog-form" id="save-dialog-form">
        <header class="save-dialog-head">
          <h1 class="save-dialog-title" id="save-dialog-title">${escapeHtml(t('saves.deleteTitle'))}</h1>
          <button type="submit" value="cancel" class="btn sm icon-only ghost" aria-label="${escapeHtml(t('actions.cancel'))}">${icons.close}</button>
        </header>
        <div class="save-dialog-body">
          <p class="save-dialog-desc">${escapeHtml(t('saves.deleteConfirm', { name: mode.profile.name }))}</p>
        </div>
        <footer class="save-dialog-foot">
          <button type="submit" value="confirm" class="btn sm" data-danger="true"${busy ? ' disabled' : ''}>${escapeHtml(t('saves.deleteBtn'))}</button>
          <button type="submit" value="cancel" class="btn sm primary" autofocus${busy ? ' disabled' : ''}>${escapeHtml(t('actions.cancel'))}</button>
        </footer>
      </form>
    </dialog>`
}
