import { invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
import { icons } from './controls'
import { t } from './i18n'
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

function formatBytes(bytes: number): string {
  if (bytes >= 1024 ** 3) return (bytes / 1024 ** 3).toFixed(1).replace(/\.0$/, '') + ' GiB'
  if (bytes >= 1024 ** 2) return (bytes / 1024 ** 2).toFixed(1).replace(/\.0$/, '') + ' MiB'
  if (bytes >= 1024) return Math.round(bytes / 1024) + ' KiB'
  return bytes + ' B'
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
  let modsError: string | undefined
  let modsBusy = false
  let pendingReplace: string | undefined
  let modsRequest = 0
  let unmounted = false

  function notify(message: string, isError = false): void {
    onNotice?.(message, isError)
  }

  function emitCounts(): void {
    if (!modList) return
    const userMods = modList.mods.filter(mod => mod.managedBy === null)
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

  function renderModRow(mod: ModRow, enabledUserCount: number, locked: boolean, envOff: boolean): string {
    const safeName = esc(mod.name)
    const sizeHtml = `<span class="mods-ltr">${esc(formatBytes(mod.size))}</span>`

    if (mod.managedBy === 'arabic_localization') {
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
              <h2 class="mods-name mods-ltr" title="${esc(mod.path)}">${safeName}</h2>
              <span class="mods-kind-tag">${esc(mod.kind.toUpperCase())}</span>
              <span class="mods-arabic-badge">${esc(t('mods.arabicManagedBadge'))}</span>
            </div>
            <p class="mods-detail">${esc(t('mods.arabicManagedDetail'))} · ${sizeHtml}</p>
          </div>
          <div class="mods-actions">${jumpBtn}</div>
        </article>`
    }

    const lockAttr = locked ? 'disabled' : ''
    const pos = mod.position ?? 0
    const isHost = mod.name.toLowerCase() === 'vicehook.dll'
    const dotClass = !mod.enabled ? 'hollow' : envOff ? 'warn' : 'ok'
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
            <h2 class="mods-name mods-ltr" title="${esc(mod.path)}">${safeName}</h2>
            <span class="mods-kind-tag">${esc(mod.kind.toUpperCase())}</span>
            ${isHost ? `<span class="mods-host-badge">${esc(t('mods.pluginHostBadge'))}</span>` : ''}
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
    const userMods = list ? list.mods.filter(mod => mod.managedBy === null) : []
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

    let rows = `<div class="mods-empty-state">${esc(modsError ?? t('mods.summaryReading'))}</div>`
    if (list) {
      rows = list.mods.length
        ? list.mods.map(mod => renderModRow(mod, enabledUserCount, locked, list.envOff)).join('')
        : `<div class="mods-empty-state">${esc(t('mods.emptyState'))}</div>`
    }

    const replaceName = pendingReplace ? baseName(pendingReplace) : ''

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
        <section class="mods-list-card" aria-label="${esc(t('mods.listAriaLabel'))}">${rows}</section>
      </div>`
  }

  async function refresh(): Promise<void> {
    const request = ++modsRequest
    try {
      const next = await fetchModList(getConfig())
      if (unmounted || request !== modsRequest) return
      modList = next
      modsError = undefined
      emitCounts()
    } catch (error) {
      if (unmounted || request !== modsRequest) return
      modList = undefined
      modsError = String(error)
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
        emitCounts()
      }
    } catch (error) {
      notify(String(error), true)
    }
    modsBusy = false
    if (!changed && !unmounted) {
      await refresh()
    } else {
      render()
    }
    return changed
  }

  async function addMod(source: string, overwrite: boolean): Promise<void> {
    pendingReplace = undefined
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
        notify(t('mods.addedNotice', { name: baseName(source) }))
      }
    } catch (error) {
      const msg = String(error)
      if (!overwrite && /already installed/i.test(msg)) {
        pendingReplace = source
      } else {
        notify(msg, true)
      }
    }
    modsBusy = false
    render()
  }

  async function pickMod(): Promise<void> {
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
      render()
      return
    }
    await addMod(chosen, false)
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
            pendingReplace = undefined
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
        if (await change('mods_remove', { name })) {
          notify(t('mods.removedNotice', { name }))
        }
      }
    } catch (error) {
      notify(String(error), true)
    }
  }

  async function onChange(event: Event): Promise<void> {
    const target = event.target as HTMLInputElement | null
    if (!target || !target.dataset.modToggle || !container.contains(target)) return
    const command = target.checked ? 'mods_enable' : 'mods_disable'
    await change(command, { name: target.dataset.modToggle })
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
