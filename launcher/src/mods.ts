import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open } from '@tauri-apps/plugin-dialog'
import { icons } from './controls'
import { t } from './i18n'
import {
  findStandardMod,
  pickText,
  STANDARD_MODS,
  VISE_MANAGED_COMPANIONS,
  type StandardModSpec,
} from './standardMods'
import type { Config } from './types'
import './styles/mods.css'

export type ManagedOwner = 'arabic_localization'

export interface ModRow {
  name: string
  path: string
  kind: 'dll' | 'asi'
  size: number
  enabled: boolean
  position: number | null
  managedBy: ManagedOwner | null
}

export interface ModList {
  dir: string
  allOff: boolean
  envOff: boolean
  gameFolder: string | null
  mods: ModRow[]
}

interface StandardModsProgress {
  stage: string
  message: string
  bytes: number
  total: number | null
}

export interface MountModsOptions {
  container: HTMLElement
  getConfig: () => Config
  onNotice?: (message: string, isError?: boolean) => void
  onOpenArabicSelector?: () => void
  onCountChange?: (enabledCount: number, totalUserMods: number, allOff: boolean) => void
}

export interface ModsViewController {
  refresh(): Promise<void>
  unmount(): void
}

const ARABIC_MANAGED_NAMES = new Set([
  'gta6_arabic_fr.dll',
  'gta6_arabic_subs.dll',
  'gta6_arabic_fr.ini',
  'gta6_arabic_subs.ini',
])

const ICON_CHEVRON_UP =
  '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m4.5 9.8 3.5-3.6 3.5 3.6"/></svg>'

function esc(value: unknown): string {
  return String(value ?? '').replace(/[&<>"']/g, ch => ({
    '&': '&amp;',
    '<': '&lt;',
    '>': '&gt;',
    '"': '&quot;',
    "'": '&#39;',
  })[ch]!)
}

function baseName(path: string): string {
  const clean = path.replace(/[\\/]+$/, '')
  return clean.split(/[\\/]/).pop() || clean
}

function extractInstalledConflictName(msg: string): string | undefined {
  const match = msg.match(/^(?:.*:\s*)?(.+?)\s+is already installed\b/i)
  const extracted = match?.[1]?.trim()
  return extracted || undefined
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 ** 3) return (bytes / 1024 ** 3).toFixed(1).replace(/\.0$/, '') + '\u00A0GiB'
  if (bytes >= 1024 ** 2) return (bytes / 1024 ** 2).toFixed(1).replace(/\.0$/, '') + '\u00A0MiB'
  if (bytes >= 1024) return Math.round(bytes / 1024) + '\u00A0KiB'
  return bytes + '\u00A0B'
}

export async function fetchModList(config: Config): Promise<ModList> {
  return invoke<ModList>('mods_list', { config })
}

export async function isEnvModsOff(config: Config): Promise<boolean> {
  try {
    const list = await fetchModList(config)
    return list.envOff
  } catch {
    return false
  }
}

export function mountModsView(options: MountModsOptions): ModsViewController {
  const { container, getConfig, onNotice, onOpenArabicSelector, onCountChange } = options

  let modList: ModList | undefined
  let standardBusy = false
  let standardProgress: StandardModsProgress | undefined
  let modsError: string | undefined
  let modsBusy = false
  let pendingRefresh = false
  let pickingMod = false
  let pendingReplace: string | undefined
  let pendingReplaceLabel: string | undefined
  let modsRequest = 0
  let unmounted = false
  const unlisteners: UnlistenFn[] = []

  function notify(message: string, isError = false): void {
    onNotice?.(message, isError)
  }

  function clearPendingReplace(): void {
    pendingReplace = undefined
    pendingReplaceLabel = undefined
  }

  function isHiddenSupportMod(mod: ModRow): boolean {
    if (mod.managedBy !== null) return false
    const lower = mod.name.toLowerCase()
    return !!findStandardMod(lower)?.isHost || VISE_MANAGED_COMPANIONS.has(lower)
  }

  function getVisibleUserMods(list: ModList | undefined): ModRow[] {
    if (!list) return []
    return list.mods.filter(mod => mod.managedBy === null && !isHiddenSupportMod(mod))
  }

  function emitCounts(): void {
    if (!modList) return
    const userMods = getVisibleUserMods(modList)
    const enabledCount = userMods.filter(mod => mod.enabled).length
    onCountChange?.(enabledCount, userMods.length, modList.allOff || modList.envOff)
  }

  function renderCallout(
    variant: 'neutral' | 'warn' | 'info' | 'replace',
    title: string,
    body: string,
    actions = '',
  ): string {
    const cls = variant === 'neutral' ? 'callout mods-callout' : `callout mods-callout is-${variant}`
    return `
      <div class="${cls}" role="note">
        <div class="callout-body">
          <span class="callout-icon">${icons.info}</span>
          <p class="callout-text"><strong>${title}</strong> ${body}</p>
        </div>
        ${actions ? `<div class="callout-actions">${actions}</div>` : ''}
      </div>`
  }

  function renderArabicRow(mod: ModRow, envOff: boolean): string {
    const safeName = esc(mod.name)
    const sizeHtml = `<span class="mods-ltr">${esc(formatBytes(mod.size))}</span>`
    const dotClass = envOff ? 'warn' : 'ok'
    const jumpBtn = onOpenArabicSelector
      ? `<button type="button" class="btn sm" data-mod-arabic-selector="1">
           ${icons.translate}<span>${esc(t('mods.arabicSelectorBtn'))}</span><span class="mods-arabic-link-icon">${icons.arrowRight}</span>
         </button>`
      : ''
    return `
      <article class="mods-row is-arabic-managed">
        <div class="mods-row-info">
          <div class="mods-title-line">
            <span class="dot ${dotClass}"></span>
            <h3 class="mods-name mods-ltr" title="${esc(mod.path)}">${safeName}</h3>
            <span class="mods-kind-tag">${esc(mod.kind.toUpperCase())}</span>
            <span class="mods-arabic-badge">${esc(t('mods.arabicManagedBadge'))}</span>
          </div>
          <p class="mods-detail">${esc(t('mods.arabicManagedDetail'))} · ${sizeHtml}</p>
        </div>
        <div class="mods-actions">${jumpBtn}</div>
      </article>`
  }

  function renderStandardCard(
    spec: StandardModSpec,
    mod: ModRow | undefined,
    toggleLocked: boolean,
    restoreLocked: boolean,
    envOff: boolean,
    allOff: boolean,
  ): string {
    const safeName = esc(spec.fileName)
    const isActive = !!mod?.enabled
    const title = esc(pickText(spec.displayName))
    const hotkeyText = pickText(spec.hotkey)
    const hotkeyChips = hotkeyText !== '—'
      ? hotkeyText
          .split(' · ')
          .map(part => part.trim())
          .filter(Boolean)
          .map(part => `<kbd class="mods-hotkey" dir="ltr">${esc(part)}</kbd>`)
          .join('')
      : ''
    const dotClass = !isActive ? 'hollow' : envOff || allOff ? 'warn' : 'ok'
    const toggleLockAttr = toggleLocked ? 'disabled' : ''
    const restoreLockAttr = restoreLocked ? 'disabled' : ''
    const peerSpec = spec.exclusiveGroup
      ? STANDARD_MODS.find(item => item.exclusiveGroup === spec.exclusiveGroup && item.id !== spec.id)
      : undefined
    const exclBadge = spec.exclusiveGroup === 'mod-menu' && mod
      ? isActive
        ? envOff || allOff
          ? `<span class="mods-excl-badge is-peer">${esc(t('mods.exclPaused'))}</span>`
          : `<span class="mods-excl-badge is-active">${esc(t('mods.exclActive'))}</span>`
        : `<span class="mods-excl-badge is-peer"${peerSpec ? ` title="${esc(t('mods.exclTooltip', { peer: pickText(peerSpec.displayName) }))}"` : ''}>${esc(t('mods.exclPeer'))}</span>`
      : ''
    const controls = mod
      ? `<label class="switch">
           <input type="checkbox" data-mod-toggle="${safeName}" aria-label="${esc(t('mods.enableAria', { name: mod.name }))}" ${isActive ? 'checked' : ''} ${toggleLockAttr}>
           <span class="switch-track"></span>
         </label>`
      : `<button type="button" class="btn sm mods-restore-btn" data-mod-restore="${safeName}" ${restoreLockAttr}>${esc(t('mods.restoreDefault'))}</button>`

    return `
      <article class="mods-builtin-card${isActive ? ' is-active' : ''}${mod ? '' : ' is-restorable'}">
        <div class="mods-card-head">
          <div class="mods-card-title-group">
            <div class="mods-title-line">
              <span class="dot ${dotClass}"></span>
              <h3 class="mods-name">${title}</h3>
              ${exclBadge}
            </div>
            ${hotkeyChips ? `<div class="mods-hotkey-row">${hotkeyChips}</div>` : ''}
          </div>
          <div class="mods-actions">${controls}</div>
        </div>
        <p class="mods-meta">${esc(pickText(spec.description))}</p>
        <p class="mods-detail mods-card-footer">
          <bdi dir="ltr" class="mods-ltr" title="${esc(mod?.path ?? spec.fileName)}">${safeName}</bdi> · <bdi dir="auto">${esc(t('mods.creditsLabel', { author: spec.author, license: spec.license }))}</bdi>${mod ? ` · <bdi dir="ltr" class="mods-ltr">${esc(formatBytes(mod.size))}</bdi>` : ''}
        </p>
      </article>`
  }

  function renderCustomRow(
    mod: ModRow,
    visiblePos: number,
    enabledUserCount: number,
    locked: boolean,
    envOff: boolean,
    allOff: boolean,
  ): string {
    const safeName = esc(mod.name)
    const sizeHtml = `<span class="mods-ltr">${esc(formatBytes(mod.size))}</span>`
    const lockAttr = locked ? 'disabled' : ''
    const pos = visiblePos
    const dotClass = !mod.enabled ? 'hollow' : envOff || allOff ? 'warn' : 'ok'
    const detail = mod.enabled
      ? esc(t('mods.loadsPosition', { position: pos, total: enabledUserCount }))
      : esc(t('mods.disabledDetail'))
    const orderBtns = mod.enabled
      ? `<button type="button" class="btn sm icon-only ghost" data-mod-move="${safeName}" data-mod-position="${pos - 1}"
           title="${esc(t('mods.moveEarlierTitle'))}" aria-label="${esc(t('mods.moveEarlierAria', { name: mod.name }))}" ${locked || pos <= 1 ? 'disabled' : ''}>${ICON_CHEVRON_UP}</button>
         <button type="button" class="btn sm icon-only ghost" data-mod-move="${safeName}" data-mod-position="${pos + 1}"
           title="${esc(t('mods.moveLaterTitle'))}" aria-label="${esc(t('mods.moveLaterAria', { name: mod.name }))}" ${locked || pos >= enabledUserCount ? 'disabled' : ''}>${icons.chevron}</button>`
      : ''

    return `
      <article class="mods-row">
        <div class="mods-row-info">
          <div class="mods-title-line">
            <span class="dot ${dotClass}"></span>
            <h3 class="mods-name mods-ltr" title="${esc(mod.path)}">${safeName}</h3>
            <span class="mods-kind-tag">${esc(mod.kind.toUpperCase())}</span>
          </div>
          <p class="mods-detail">${detail} · ${sizeHtml}</p>
        </div>
        <div class="mods-actions">
          ${orderBtns}
          <button type="button" class="btn sm ghost" data-mod-remove="${safeName}" ${lockAttr}>${esc(t('mods.removeBtn'))}</button>
          <label class="switch">
            <input type="checkbox" data-mod-toggle="${safeName}" aria-label="${esc(t('mods.enableAria', { name: mod.name }))}" ${mod.enabled ? 'checked' : ''} ${lockAttr}>
            <span class="switch-track"></span>
          </label>
        </div>
      </article>`
  }

  function render(): void {
    if (unmounted) return
    const list = modList
    const locked = modsBusy || !list || !!list.gameFolder
    const userMods = getVisibleUserMods(list)
    const arabicMods = list ? list.mods.filter(mod => mod.managedBy === 'arabic_localization') : []
    const enabledUserCount = userMods.filter(mod => mod.enabled).length
    const off = !!list && (list.allOff || list.envOff)

    let summary = modsError ? t('mods.summaryUnavailable') : t('mods.summaryReading')
    if (list) {
      if (list.envOff) summary = t('mods.summaryEnvOff')
      else if (list.allOff) summary = arabicMods.length > 0 ? t('mods.summaryAllOffArabic') : t('mods.summaryAllOff')
      else if (userMods.length === 0) summary = t('mods.summaryEmpty')
      else summary = t('mods.summaryCounts', { enabled: enabledUserCount, total: userMods.length })
    }

    let body = `<section class="mods-list-card" aria-label="${esc(t('mods.listAriaLabel'))}"><div class="mods-empty-state">${esc(modsError ?? t('mods.summaryReading'))}</div></section>`
    let recoveryBanner = ''
    if (list) {
      const installedByName = new Map(userMods.map(mod => [mod.name.toLowerCase(), mod]))
      const builtinEntries: { mod: ModRow | undefined; spec: StandardModSpec }[] = STANDARD_MODS
        .filter(spec => !spec.isHost)
        .map(spec => ({
          spec,
          mod: installedByName.get(spec.fileName.toLowerCase()),
        }))
      const missingBuiltins = builtinEntries.filter(({ mod }) => !mod)
      const restoringNow = standardBusy
        || (!!standardProgress && (standardProgress.stage === 'downloading' || standardProgress.stage === 'verifying' || standardProgress.stage === 'installing'))

      if (restoringNow) {
        const pct = standardProgress?.total && standardProgress.total > 0
          ? Math.min(100, Math.round((standardProgress.bytes / standardProgress.total) * 100))
          : null
        const detailText = standardProgress?.stage === 'verifying' || standardProgress?.stage === 'installing'
          ? t('mods.restoringVerifying')
          : standardProgress && standardProgress.bytes > 0
            ? t('mods.restoringDownloading', {
                progress: standardProgress.total
                  ? `${formatBytes(standardProgress.bytes)} / ${formatBytes(standardProgress.total)}`
                  : formatBytes(standardProgress.bytes),
              })
            : t('mods.restoringVerifying')
        const progressBar = pct !== null
          ? `<div class="mods-progress-track" aria-hidden="true"><div class="mods-progress-fill" style="width:${pct}%"></div></div>`
          : ''
        recoveryBanner = `
          <div class="callout mods-callout is-info" role="status">
            <div class="callout-body mods-progress-body">
              <span class="callout-icon">${icons.info}</span>
              <div class="mods-progress-copy">
                <p class="callout-text"><strong>${esc(t('mods.restoringTitle'))}</strong> ${esc(detailText)}</p>
                ${progressBar}
              </div>
            </div>
          </div>`
      } else if (!list.gameFolder && missingBuiltins.length > 0) {
        recoveryBanner = renderCallout(
          'warn',
          esc(t('mods.missingBuiltinTitle')),
          esc(t('mods.missingBuiltinBody')),
          `<button type="button" class="btn sm primary" data-mods-action="restore-standard" ${locked ? 'disabled' : ''}>${icons.refresh}<span>${esc(t('mods.restoreAllBtn'))}</span></button>`,
        )
      }

      const featureCards = builtinEntries
        .map(({ mod, spec }) => renderStandardCard(spec, mod, locked || off, locked || restoringNow, list.envOff, list.allOff))
      const customMods = userMods.filter(mod => !findStandardMod(mod.name))
      const enabledVisibleOrdered = userMods
        .filter(mod => mod.enabled)
        .sort((a, b) => (a.position ?? Number.MAX_SAFE_INTEGER) - (b.position ?? Number.MAX_SAFE_INTEGER))
      const visiblePosByName = new Map(
        enabledVisibleOrdered.map((mod, idx) => [mod.name.toLowerCase(), idx + 1]),
      )

      const builtinTitle = esc(t('mods.sectionBuiltin'))
      const builtinHint = esc(t('mods.sectionBuiltinHint'))
      const builtinSection = featureCards.length
        ? `<section class="mods-section" aria-label="${builtinTitle}">
             <div class="mods-section-head">
               <h2 class="mods-section-title">${builtinTitle}</h2>
               <span class="mods-section-hint">${builtinHint}</span>
             </div>
             <div class="mods-builtin-grid">${featureCards.join('')}</div>
           </section>`
        : ''

      const arabicTitle = esc(t('mods.sectionArabic'))
      const arabicSection = arabicMods.length
        ? `<section class="mods-section" aria-label="${arabicTitle}">
             <h2 class="mods-section-title">${arabicTitle}</h2>
             <div class="mods-arabic-list">${arabicMods.map(mod => renderArabicRow(mod, list.envOff)).join('')}</div>
           </section>`
        : ''

      const customTitle = esc(t('mods.sectionCustom'))
      const customRows = customMods.length
        ? customMods
            .map(mod =>
              renderCustomRow(
                mod,
                visiblePosByName.get(mod.name.toLowerCase()) ?? 0,
                enabledUserCount,
                locked,
                list.envOff,
                list.allOff,
              ),
            )
            .join('')
        : `<div class="mods-empty-state">${esc(t('mods.emptyState'))}</div>`
      const customSection = `
        <section class="mods-section" aria-label="${customTitle}">
          <h2 class="mods-section-title">${customTitle}</h2>
          <div class="mods-list-card">${customRows}</div>
        </section>`

      body = `${builtinSection}${arabicSection}${customSection}`
    }

    const replaceName = pendingReplace ? (pendingReplaceLabel ?? baseName(pendingReplace)) : ''

    container.innerHTML = `
      <div class="mods-stack">
        <section class="mods-header-bar">
          <div class="mods-summary">
            <div class="mods-summary-top">
              <span class="card-title">${esc(t('mods.title'))}</span>
              <span class="readiness-pill"><span class="dot ${list && !off ? 'ok' : 'warn'}"></span><span>${esc(summary)}</span></span>
            </div>
            ${list ? `<div class="mods-dir"><span class="mods-dir-text" title="${esc(list.dir)}">${esc(list.dir)}</span></div>` : ''}
          </div>
          <div class="mods-top-actions">
            <button type="button" class="btn sm primary" data-mods-action="add" ${locked ? 'disabled' : ''}>${icons.upload}<span>${esc(t('mods.addBtn'))}</span></button>
            <button type="button" class="btn sm" data-mods-action="folder" ${list ? '' : 'disabled'}>${icons.folder}<span>${esc(t('mods.openFolderBtn'))}</span></button>
            <button type="button" class="btn sm" data-mods-action="refresh" ${modsBusy ? 'disabled' : ''}>${icons.refresh}<span>${esc(t('mods.refreshBtn'))}</span></button>
            <button type="button" class="btn sm" data-mods-action="${list?.allOff ? 'all-on' : 'all-off'}" ${locked ? 'disabled' : ''}>${esc(list?.allOff ? t('mods.allOnBtn') : t('mods.allOffBtn'))}</button>
          </div>
        </section>
        ${renderCallout('neutral', esc(t('mods.securityTitle')), esc(t('mods.securityBody')))}
        ${list?.envOff ? renderCallout('warn', esc(t('mods.envOffTitle')), esc(t('mods.envOffBody'))) : ''}
        ${list && list.allOff && !list.envOff ? renderCallout('info', esc(t('mods.allOffTitle')), esc(t('mods.allOffBody'))) : ''}
        ${list?.gameFolder ? renderCallout('warn', esc(t('mods.readOnlyTitle')), esc(t('mods.readOnlyBody'))) : ''}
        ${recoveryBanner}
        ${pendingReplace ? renderCallout(
          'replace',
          esc(t('mods.replaceTitle', { name: replaceName })),
          esc(t('mods.replaceBody')),
          `<button type="button" class="btn sm primary" data-mods-action="replace-confirm" ${locked ? 'disabled' : ''}>${esc(t('mods.replaceBtn'))}</button>
           <button type="button" class="btn sm ghost" data-mods-action="replace-cancel">${esc(t('mods.cancelBtn'))}</button>`,
        ) : ''}
        ${body}
      </div>`
  }

  function clearStalePendingReplace(): void {
    if (!pendingReplace || !modList) return
    const label = pendingReplaceLabel ?? baseName(pendingReplace)
    if (label.includes('/') || label.includes('\\') || !/\.(?:dll|asi)$/i.test(label)) {
      return
    }
    const lower = label.toLowerCase()
    if (!getVisibleUserMods(modList).some(mod => mod.name.toLowerCase() === lower)) {
      clearPendingReplace()
    }
  }

  async function refresh(): Promise<void> {
    if (modsBusy) {
      pendingRefresh = true
      return
    }
    const request = ++modsRequest
    try {
      const config = getConfig()
      const [next, busy] = await Promise.all([
        fetchModList(config),
        invoke<boolean>('mods_standard_busy').catch(() => false),
      ])
      if (unmounted || request !== modsRequest) return
      modList = next
      standardBusy = busy
      if (!busy && standardProgress && (standardProgress.stage === 'ready' || standardProgress.stage === 'error')) {
        standardProgress = undefined
      }
      modsError = undefined
      clearStalePendingReplace()
      emitCounts()
    } catch (error) {
      if (unmounted || request !== modsRequest) return
      modList = undefined
      standardBusy = false
      clearPendingReplace()
      modsError = String(error)
      onCountChange?.(0, 0, true)
    }
    render()
  }

  async function change(command: string, args: Record<string, unknown>): Promise<boolean> {
    if (modsBusy || unmounted) return false
    modsBusy = true
    render()
    const request = ++modsRequest
    let changed = false
    try {
      const next = await invoke<ModList>(command, { config: getConfig(), ...args })
      changed = true
      if (!unmounted && request === modsRequest) {
        modList = next
        modsError = undefined
        clearStalePendingReplace()
        emitCounts()
      }
    } catch (error) {
      if (!unmounted) notify(String(error), true)
    }
    modsBusy = false
    if ((!changed || pendingRefresh) && !unmounted) {
      pendingRefresh = false
      await refresh()
    } else {
      render()
    }
    return changed
  }

  async function addMod(source: string, overwrite: boolean): Promise<void> {
    const previousLabel = pendingReplaceLabel
    clearPendingReplace()
    if (modsBusy || unmounted) return
    modsBusy = true
    render()
    const request = ++modsRequest
    try {
      const next = await invoke<ModList>('mods_add', { config: getConfig(), source, overwrite })
      if (!unmounted && request === modsRequest) {
        modList = next
        modsError = undefined
        emitCounts()
        notify(t('mods.addedNotice', { name: previousLabel ?? baseName(source) }))
      }
    } catch (error) {
      const msg = String(error)
      if (!overwrite && /already installed/i.test(msg)) {
        pendingReplace = source
        pendingReplaceLabel = extractInstalledConflictName(msg) ?? baseName(source)
      } else {
        if (!unmounted) notify(msg, true)
      }
    }
    modsBusy = false
    if (pendingRefresh && !unmounted) {
      pendingRefresh = false
      await refresh()
    } else {
      render()
    }
  }

  async function pickMod(): Promise<void> {
    if (pickingMod || modsBusy || unmounted) return
    pickingMod = true
    try {
      const chosen = await open({
        title: t('mods.dialogTitle'),
        directory: false,
        multiple: false,
        filters: [{ name: t('mods.dialogFilter'), extensions: ['dll', 'asi', 'zip'] }],
      })
      if (typeof chosen !== 'string' || unmounted) return
      const fileName = baseName(chosen)
      const lower = fileName.toLowerCase()
      if (ARABIC_MANAGED_NAMES.has(lower)) {
        notify(t('mods.arabicProtectedError', { name: fileName }), true)
        return
      }
      if (!!findStandardMod(lower) || VISE_MANAGED_COMPANIONS.has(lower)) {
        notify(t('mods.standardProtectedError', { name: fileName }), true)
        return
      }
      if (getVisibleUserMods(modList).some(mod => mod.name.toLowerCase() === lower)) {
        pendingReplace = chosen
        pendingReplaceLabel = fileName
        render()
        return
      }
      await addMod(chosen, false)
    } finally {
      pickingMod = false
    }
  }

  function exclusiveConflicts(name: string): ModRow[] {
    const std = findStandardMod(name)
    if (!std?.exclusiveGroup || !modList) return []
    const lower = name.toLowerCase()
    return modList.mods.filter(
      mod =>
        mod.enabled &&
        mod.managedBy === null &&
        mod.name.toLowerCase() !== lower &&
        findStandardMod(mod.name)?.exclusiveGroup === std.exclusiveGroup,
    )
  }

  async function onClick(event: MouseEvent): Promise<void> {
    const target = event.target as HTMLElement | null
    const button = target?.closest<HTMLButtonElement>('button')
    if (!button || !container.contains(button)) return

    try {
      if (button.dataset.modArabicSelector) {
        onOpenArabicSelector?.()
        return
      }
      const action = button.dataset.modsAction
      if (action) {
        switch (action) {
          case 'add':
            await pickMod()
            break
          case 'folder':
            try {
              await invoke<void>('mods_open_folder', { config: getConfig() })
            } catch (error) {
              notify(String(error), true)
            }
            break
          case 'refresh':
            await refresh()
            break
          case 'all-off':
            await change('mods_set_all_off', { off: true })
            break
          case 'all-on':
            await change('mods_set_all_off', { off: false })
            break
          case 'restore-standard':
            if (await change('mods_ensure_standard_mods', {})) {
              notify(t('mods.restoredAllNotice'))
            }
            break
          case 'replace-confirm':
            if (pendingReplace) await addMod(pendingReplace, true)
            break
          case 'replace-cancel':
            clearPendingReplace()
            render()
            break
        }
        return
      }
      if (button.dataset.modMove && button.dataset.modPosition !== undefined) {
        const position = Number.parseInt(button.dataset.modPosition, 10)
        if (Number.isFinite(position) && position >= 1) {
          await change('mods_set_order', { name: button.dataset.modMove, position })
        }
        return
      }
      if (button.dataset.modRemove) {
        const name = button.dataset.modRemove
        if (findStandardMod(name)) {
          notify(t('mods.standardProtectedError', { name }), true)
          return
        }
        if (await change('mods_remove', { name })) {
          notify(t('mods.removedNotice', { name }))
        }
        return
      }
      if (button.dataset.modRestore) {
        const name = button.dataset.modRestore
        if (await change('mods_restore_standard_mod', { name })) {
          notify(t('mods.restoredNotice', { name }))
        }
      }
    } catch (error) {
      if (!unmounted) notify(String(error), true)
    }
  }

  async function onChange(event: Event): Promise<void> {
    const target = event.target as HTMLInputElement | null
    if (!target || !target.dataset.modToggle || !container.contains(target)) return
    const name = target.dataset.modToggle
    if (target.checked) {
      const conflicts = exclusiveConflicts(name)
      const conflictNames = conflicts
        .map(c => {
          const cSpec = findStandardMod(c.name)
          return cSpec ? pickText(cSpec.displayName) : c.name
        })
        .join(', ')
      const switchedNotice = () => t('mods.switchedMenuNotice', { names: conflictNames })
      if (await change('mods_enable', { name }) && conflicts.length > 0) {
        notify(switchedNotice())
      }
    } else {
      await change('mods_disable', { name })
    }
  }

  const clickListener = (event: MouseEvent) => {
    void onClick(event)
  }
  const changeListener = (event: Event) => {
    void onChange(event)
  }

  container.addEventListener('click', clickListener)
  container.addEventListener('change', changeListener)

  function registerListener<T>(eventName: string, handler: (payload: T) => void): void {
    void listen<T>(eventName, ({ payload }) => {
      if (!unmounted) handler(payload)
    }).then(unlisten => {
      if (unmounted) {
        unlisten()
      } else {
        unlisteners.push(unlisten)
      }
    }).catch(() => {})
  }

  registerListener<StandardModsProgress>('standard-mods-progress', payload => {
    standardProgress = payload
    standardBusy = payload.stage === 'downloading' || payload.stage === 'verifying' || payload.stage === 'installing'
    if (payload.stage === 'ready') {
      standardProgress = undefined
      void refresh()
      return
    }
    if (payload.stage === 'error') {
      standardProgress = undefined
    }
    render()
  })
  registerListener<void>('standard-mods-updated', () => {
    standardBusy = false
    standardProgress = undefined
    void refresh()
  })
  registerListener<{ stage?: string }>('arabic-progress', payload => {
    if (payload?.stage === 'ready') {
      void refresh()
    }
  })

  render()
  void refresh()

  return {
    refresh,
    unmount() {
      unmounted = true
      container.removeEventListener('click', clickListener)
      container.removeEventListener('change', changeListener)
      while (unlisteners.length > 0) {
        unlisteners.pop()?.()
      }
    },
  }
}
