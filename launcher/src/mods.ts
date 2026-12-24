import { invoke } from '@tauri-apps/api/core'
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
  let standardAvailable: string[] = []
  let modsError: string | undefined
  let modsBusy = false
  let pendingRefresh = false
  let pickingMod = false
  let pendingReplace: string | undefined
  let pendingReplaceLabel: string | undefined
  let modsRequest = 0
  let unmounted = false

  function notify(message: string, isError = false): void {
    onNotice?.(message, isError)
  }

  function clearPendingReplace(): void {
    pendingReplace = undefined
    pendingReplaceLabel = undefined
  }

  function getVisibleUserMods(list: ModList | undefined): ModRow[] {
    if (!list) return []
    const hasViseHost = list.mods.some(
      mod => mod.managedBy === null && mod.name.toLowerCase() === 'xinput1_4.dll',
    )
    return list.mods.filter(
      mod =>
        mod.managedBy === null &&
        !(hasViseHost && VISE_MANAGED_COMPANIONS.has(mod.name.toLowerCase())),
    )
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
    locked: boolean,
    envOff: boolean,
    allOff: boolean,
  ): string {
    const safeName = esc(spec.fileName)
    const isHost = !!spec.isHost
    const title = esc(pickText(spec.displayName))
    const hotkeyText = pickText(spec.hotkey)
    const showHotkey = hotkeyText !== '—'
    const dotClass = !mod || !mod.enabled ? 'hollow' : envOff || allOff ? 'warn' : 'ok'
    const lockAttr = locked ? 'disabled' : ''
    const peerSpec = spec.exclusiveGroup
      ? STANDARD_MODS.find(item => item.exclusiveGroup === spec.exclusiveGroup && item.id !== spec.id)
      : undefined
    const exclBadge = spec.exclusiveGroup === 'mod-menu'
      ? mod?.enabled
        ? `<span class="mods-excl-badge is-active">${esc(pickText({ en: 'Active', ar: 'نشط' }))}</span>`
        : `<span class="mods-excl-badge is-peer"${peerSpec ? ` title="${esc(pickText({ en: `Turns off ${peerSpec.displayName.en}`, ar: `يوقف ${peerSpec.displayName.ar}` }))}"` : ''}>${esc(pickText({ en: 'Exclusive', ar: 'بديل حصري' }))}</span>`
      : ''
    const controls = mod
      ? `<button type="button" class="btn sm ghost is-subtle-remove" data-mod-remove="${safeName}" ${lockAttr}>${esc(t('mods.removeBtn'))}</button>
         <label class="switch">
           <input type="checkbox" data-mod-toggle="${safeName}" aria-label="${esc(t('mods.enableAria', { name: mod.name }))}" ${mod.enabled ? 'checked' : ''} ${lockAttr}>
           <span class="switch-track"></span>
         </label>`
      : `<button type="button" class="btn sm mods-restore-btn" data-mod-restore="${safeName}" ${lockAttr}>${esc(t('mods.restoreDefault'))}</button>`

    return `
      <article class="mods-builtin-card${mod ? '' : ' is-restorable'}">
        <div class="mods-card-head">
          <div class="mods-card-title-group">
            <div class="mods-title-line">
              <span class="dot ${dotClass}"></span>
              <h3 class="mods-name">${title}</h3>
              <span class="mods-standard-badge">${esc(t('mods.standardBadge'))}</span>
              ${exclBadge}
              ${isHost ? `<span class="mods-host-badge">${esc(t('mods.pluginHostBadge'))}</span>` : ''}
            </div>
            ${showHotkey ? `<kbd class="mods-hotkey" dir="auto">${esc(hotkeyText)}</kbd>` : ''}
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
    enabledUserCount: number,
    locked: boolean,
    envOff: boolean,
    allOff: boolean,
  ): string {
    const safeName = esc(mod.name)
    const sizeHtml = `<span class="mods-ltr">${esc(formatBytes(mod.size))}</span>`
    const lockAttr = locked ? 'disabled' : ''
    const pos = mod.position ?? 0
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
    if (list) {
      const installedByName = new Map(userMods.map(mod => [mod.name.toLowerCase(), mod]))
      const restorableSet = new Set(standardAvailable.map(name => name.toLowerCase()))
      const builtinEntries: { mod: ModRow | undefined; spec: StandardModSpec }[] = STANDARD_MODS
        .map(spec => ({
          spec,
          mod: installedByName.get(spec.fileName.toLowerCase()),
        }))
        .filter(({ spec, mod }) => !!mod || restorableSet.has(spec.fileName.toLowerCase()))

      const hostCards = builtinEntries
        .filter(({ spec }) => !!spec.isHost)
        .map(({ mod, spec }) => renderStandardCard(spec, mod, locked, list.envOff, list.allOff))
      const featureCards = builtinEntries
        .filter(({ spec }) => !spec.isHost)
        .map(({ mod, spec }) => renderStandardCard(spec, mod, locked, list.envOff, list.allOff))
      const customMods = userMods.filter(mod => !findStandardMod(mod.name))

      const builtinTitle = esc(t('mods.sectionBuiltin'))
      const builtinSection = hostCards.length || featureCards.length
        ? `<section class="mods-section" aria-label="${builtinTitle}">
             <h2 class="mods-section-title">${builtinTitle}</h2>
             ${hostCards.length ? `<div class="mods-host-strip">${hostCards.join('')}</div>` : ''}
             ${featureCards.length ? `<div class="mods-builtin-grid">${featureCards.join('')}</div>` : ''}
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
        ? customMods.map(mod => renderCustomRow(mod, enabledUserCount, locked, list.envOff, list.allOff)).join('')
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
    if (!modList.mods.some(mod => mod.managedBy === null && mod.name.toLowerCase() === lower)) {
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
      const [next, available] = await Promise.all([
        fetchModList(config),
        invoke<string[]>('mods_standard_available', { config }).catch(() => [] as string[]),
      ])
      if (unmounted || request !== modsRequest) return
      modList = next
      standardAvailable = available
      modsError = undefined
      clearStalePendingReplace()
      emitCounts()
    } catch (error) {
      if (unmounted || request !== modsRequest) return
      modList = undefined
      standardAvailable = []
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
      notify(String(error), true)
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
        notify(msg, true)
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
      if (modList?.mods.some(mod => mod.managedBy === null && mod.name.toLowerCase() === lower)) {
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

  function isHostEnabled(list: ModList | undefined, hostName = 'xinput1_4.dll'): boolean {
    return !!list?.mods.some(
      mod => mod.managedBy === null && mod.name.toLowerCase() === hostName.toLowerCase() && mod.enabled,
    )
  }

  function enabledDependents(hostName: string): ModRow[] {
    const std = findStandardMod(hostName)
    if (!std?.isHost || !modList) return []
    const lowerHost = hostName.toLowerCase()
    return modList.mods.filter(
      mod =>
        mod.managedBy === null &&
        mod.enabled &&
        findStandardMod(mod.name)?.requiresHost?.toLowerCase() === lowerHost,
    )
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
        const deps = enabledDependents(name)
        if (deps.length > 0) {
          const depNames = deps.map(d => d.name)
          if (await change('mods_remove_with_dependents', { name, dependents: depNames })) {
            notify(t('mods.hostAutoDisabledNotice', { host: name, deps: depNames.join(', ') }))
          }
          return
        }
        const std = findStandardMod(name)
        const hostName = std?.requiresHost ?? 'xinput1_4.dll'
        const wasHostOn = !std?.isHost && isHostEnabled(modList, hostName)
        if (await change('mods_remove', { name })) {
          if (wasHostOn && !isHostEnabled(modList, hostName)) {
            notify(`${t('mods.removedNotice', { name })} ${t('mods.hostAutoDisabledIdleNotice', { host: hostName })}`)
          } else {
            notify(t('mods.removedNotice', { name }))
          }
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
      notify(String(error), true)
    }
  }

  async function onChange(event: Event): Promise<void> {
    const target = event.target as HTMLInputElement | null
    if (!target || !target.dataset.modToggle || !container.contains(target)) return
    const name = target.dataset.modToggle
    if (target.checked) {
      const std = findStandardMod(name)
      const conflicts = exclusiveConflicts(name)
      const conflictNames = conflicts
        .map(c => {
          const cSpec = findStandardMod(c.name)
          return cSpec ? pickText(cSpec.displayName) : c.name
        })
        .join(', ')
      const switchedNotice = () =>
        pickText({
          en: `Switched menu: turned off ${conflictNames} because only one mod menu can be active.`,
          ar: `تم التبديل: أُوقفت ${conflictNames} لأن قائمة واحدة فقط يمكن تفعيلها.`,
        })
      if (std?.requiresHost && modList) {
        const hostName = std.requiresHost
        const hostRow = modList.mods.find(
          mod => mod.managedBy === null && mod.name.toLowerCase() === hostName.toLowerCase(),
        )
        if (hostRow && !hostRow.enabled) {
          if (await change('mods_enable_many', { names: [hostRow.name, name] })) {
            notify(
              conflicts.length > 0
                ? `${t('mods.hostAutoEnabledNotice', { host: hostRow.name, name })} ${switchedNotice()}`
                : t('mods.hostAutoEnabledNotice', { host: hostRow.name, name }),
            )
          }
          return
        }
        if (!hostRow) {
          notify(t('mods.hostMissingError', { name, host: hostName }), true)
          target.checked = false
          return
        }
      }
      if (await change('mods_enable', { name }) && conflicts.length > 0) {
        notify(switchedNotice())
      }
    } else {
      const deps = enabledDependents(name)
      if (deps.length > 0) {
        const depNames = deps.map(d => d.name)
        if (await change('mods_disable_many', { names: [...depNames, name] })) {
          notify(t('mods.hostAutoDisabledNotice', { host: name, deps: depNames.join(', ') }))
        }
        return
      }
      const std = findStandardMod(name)
      const hostName = std?.requiresHost ?? 'xinput1_4.dll'
      const wasHostOn = !std?.isHost && isHostEnabled(modList, hostName)
      if (await change('mods_disable', { name })) {
        if (wasHostOn && !isHostEnabled(modList, hostName)) {
          notify(t('mods.hostAutoDisabledIdleNotice', { host: hostName }))
        }
      }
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
  render()
  void refresh()

  return {
    refresh,
    unmount() {
      unmounted = true
      container.removeEventListener('click', clickListener)
      container.removeEventListener('change', changeListener)
    },
  }
}
