import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open } from '@tauri-apps/plugin-dialog'
import { icons } from './controls'
import { getLang, t } from './i18n'
import type { Config } from './types'
import './styles/mods.css'

export type ManagedOwner = 'arabic_localization' | 'mod_engine'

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

export interface CatalogModView {
  id: string
  fileName: string
  layout: string
  stripPrefix: string
  category: string
  version: string
  author: string
  license: string
  sourceUrl: string
  delivery: string
  downloadUrl?: string | null
  sha256?: string | null
  sizeBytes?: number | null
  requiresEngines: string[]
  exclusiveGroup?: string | null
  hotkeyEn: string
  hotkeyAr: string
  arabicStatus: string
  nameEn: string
  nameAr: string
  descEn: string
  descAr: string
  installed: boolean
  enabled: boolean
  installedVersion?: string | null
  updateAvailable: boolean
}

export interface CatalogSnapshot {
  catalogVersion: string
  source: string
  warning?: string | null
  mods: CatalogModView[]
  activeEngines: string[]
}

export interface BuiltinMenuStatus {
  id: string
  displayName: string
  asiName: string
  hotkey: string
  available: boolean
  installed: boolean
  enabled: boolean
  sha256Ok: boolean
  conflictGroup: string
  arabicStatus: string
  requiresViseHost: boolean
}

export interface BuiltinMenuSetResult {
  menus: BuiltinMenuStatus[]
  conflictSwitched: string | null
  warnings: string[]
}

export type HealthStatus = 'ok' | 'degraded' | 'failed' | 'pending'

export interface ModHealthIssue {
  severity: string
  source: string
  line: string
}

export interface ModHealthEntry {
  id: string
  status: HealthStatus
  launchSessionId: string
  issues: ModHealthIssue[]
  lastCheckedUnixMs: number
}

export interface HealthReport {
  launchSessionId: string
  preflightOk: boolean
  preflightIssues: ModHealthIssue[]
  mods: ModHealthEntry[]
}

export interface CatalogProgressPayload {
  id: string
  downloaded: number
  total: number
  phase: string
}

export interface MountModsOptions {
  container: HTMLElement
  getConfig: () => Config
  onNotice?: (message: string, isError?: boolean) => void
  onOpenArabicSelector?: () => void
  onCountChange?: (enabledCount: number, totalUserMods: number, allOff: boolean) => void
  onBusyChange?: (busy: boolean) => void
  initialHealthSession?: { id: string; startUnixMs: number; exited: boolean } | null
}

export interface ModsViewController {
  refresh(): Promise<void>
  unmount(): void
  onPlayStart?: (launchSessionId: string, launchStartUnixMs: number) => void
  onGameExit?: () => void
}

const ARABIC_MANAGED_NAMES = new Set([
  'gta6_arabic_fr.dll',
  'gta6_arabic_subs.dll',
  'gta6_arabic_fr.ini',
  'gta6_arabic_subs.ini',
])

const HIDDEN_ENGINE_NAMES = new Set([
  'xinput1_4.dll',
  'vise-luau.asi',
  'vicehook.dll',
  'vise_core.dll',
])

const CATALOG_CATEGORIES = [
  'all',
  'installed',
  'arabic',
  'trainer',
  'economy',
  'career',
  'gameplay',
  'vehicles',
  'camera',
  'character',
  'visuals',
  'audio',
  'fun',
  'utility',
] as const

type CatalogCategory = (typeof CATALOG_CATEGORIES)[number]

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
  const { container, getConfig, onNotice, onOpenArabicSelector, onCountChange, onBusyChange, initialHealthSession } = options

  let modList: ModList | undefined
  let builtinMenus: BuiltinMenuStatus[] = []
  let builtinError: string | undefined
  let catalog: CatalogSnapshot | undefined
  let catalogError: string | undefined
  let modsError: string | undefined
  let busy = false
  let pendingRefresh = false
  let pickingMod = false
  let pendingReplace: string | undefined
  let modsRequest = 0
  let builtinRequest = 0
  let catalogRequest = 0
  let healthRequest = 0
  let unmounted = false
  let activeCategory: CatalogCategory = 'all'
  let searchQuery = ''
  let activeLaunchSessionId: string | undefined
  let activeLaunchStartUnixMs: number | undefined
  let healthPending = false
  let healthChecked = false
  let healthInFlightSessionId: string | undefined
  let healthCompletedSessionId: string | undefined
  const healthByModId = new Map<string, ModHealthEntry>()
  const installingIds = new Set<string>()
  const progressById = new Map<string, CatalogProgressPayload>()
  let unlistenProgress: UnlistenFn | undefined

  function isBusy(): boolean {
    return busy
  }

  function setBusy(next: boolean): void {
    if (busy === next) return
    busy = next
    onBusyChange?.(next)
  }

  function notify(message: string, isError = false): void {
    onNotice?.(message, isError)
  }

  function healthStatusLabel(status: HealthStatus): string {
    switch (status) {
      case 'ok':
        return t('mods.healthOk')
      case 'degraded':
        return t('mods.healthDegraded')
      case 'failed':
        return t('mods.healthFailed')
      case 'pending':
      default:
        return t('mods.healthPending')
    }
  }

  function getModHealthEntry(id: string): ModHealthEntry | undefined {
    const entry = healthByModId.get(id.toLowerCase())
    if (!entry) return undefined
    if (activeLaunchSessionId && entry.launchSessionId !== activeLaunchSessionId) return undefined
    return entry
  }

  function renderHealthMarkup(id: string, isActive: boolean): string {
    const entry = getModHealthEntry(id)
    let status: HealthStatus
    if (healthPending && isActive) {
      status = 'pending'
    } else if (entry) {
      status = entry.status
    } else if (healthChecked && isActive) {
      status = 'ok'
    } else {
      return ''
    }
    const issues = entry && !healthPending ? entry.issues : []
    const badge = `<span class="mods-health-badge is-${esc(status)}">${esc(healthStatusLabel(status))}</span>`
    if (issues.length === 0) {
      return `<div class="mods-health-wrap" data-health-mod="${esc(id)}">${badge}</div>`
    }
    const items = issues
      .map(
        issue =>
          `<li class="mods-health-issue is-${esc(issue.severity || 'degraded')}"><span class="mods-health-source">${esc(issue.source)}</span><code class="mods-health-line" dir="ltr">${esc(issue.line)}</code></li>`,
      )
      .join('')
    return `
      <div class="mods-health-wrap" data-health-mod="${esc(id)}">
        ${badge}
        <details class="mods-health-details">
          <summary>${esc(t('mods.healthDetailsToggle'))} (${issues.length})</summary>
          <ul class="mods-health-issues">${items}</ul>
        </details>
      </div>`
  }

  function updateHealthBadgesInPlace(): void {
    const nodes = container.querySelectorAll<HTMLElement>('[data-health-slot]')
    nodes.forEach(slot => {
      const id = slot.dataset.healthSlot
      const isActive = slot.dataset.healthActive === '1'
      if (!id) return
      slot.innerHTML = renderHealthMarkup(id, isActive)
    })
  }

  function renderBuiltinCard(menu: BuiltinMenuStatus, locked: boolean, envOff: boolean): string {
    const safeId = esc(menu.id)
    const displayName = menu.displayName || menu.id
    const cardLocked = locked || !menu.available
    const lockAttr = cardLocked ? 'disabled' : ''
    const lockTitle = isBusy() ? ` title="${esc(t('mods.busyLockNote'))}"` : ''
    const dotClass = !menu.enabled ? 'hollow' : envOff ? 'warn' : 'ok'
    const hotkeyBadge = menu.hotkey
      ? `<span class="mods-hotkey-badge" dir="auto">${esc(t('mods.builtinHotkeyBadge', { key: '__KEY__' })).replace('__KEY__', () => `<bdi dir="ltr">${esc(menu.hotkey)}</bdi>`)}</span>`
      : ''
    const oneActiveBadge = menu.conflictGroup
      ? `<span class="mods-excl-badge${menu.enabled ? ' is-active' : ' is-peer'}">${esc(t('mods.oneMenuActiveBadge'))}</span>`
      : ''

    return `
      <article class="mods-builtin-card${menu.enabled ? ' is-enabled' : ''}${!menu.available ? ' is-unavailable' : ''}" data-builtin-card="${safeId}">
        <div class="mods-card-head">
          <div class="mods-card-title-group">
            <div class="mods-title-line">
              <span class="dot ${dotClass}"></span>
              <h3 class="mods-name" dir="auto">${esc(displayName)}</h3>
              <span class="mods-kind-tag">${esc(menu.asiName)}</span>
            </div>
            <div class="mods-catalog-badges">
              <span class="mods-local-badge">${esc(t('mods.builtinLocalBadge'))}</span>
              ${oneActiveBadge}
              ${hotkeyBadge}
              ${renderArabicBadge(menu.arabicStatus)}
            </div>
          </div>
          <label class="switch"${lockTitle}>
            <input type="checkbox" data-builtin-toggle="${safeId}" aria-label="${esc(t('mods.enableAria', { name: displayName }))}" ${menu.enabled ? 'checked' : ''} ${lockAttr}>
            <span class="switch-track"></span>
          </label>
        </div>
        <div data-health-slot="${esc(menu.id)}" data-health-active="${menu.enabled ? '1' : '0'}">${renderHealthMarkup(menu.id, menu.enabled)}</div>
      </article>`
  }

  function modDisplayName(mod: CatalogModView): string {
    return getLang() === 'ar' ? mod.nameAr : mod.nameEn
  }

  function modDescription(mod: CatalogModView): string {
    return getLang() === 'ar' ? mod.descAr : mod.descEn
  }

  function modHotkey(mod: CatalogModView): string {
    return getLang() === 'ar' ? mod.hotkeyAr : mod.hotkeyEn
  }

  function getInstalledCatalogFileNames(): Set<string> {
    const set = new Set<string>()
    if (!catalog) return set
    for (const mod of catalog.mods) {
      if (mod.installed) set.add(mod.fileName.toLowerCase())
    }
    return set
  }

  function getVisibleUserMods(list: ModList | undefined): ModRow[] {
    if (!list) return []
    const catalogFiles = getInstalledCatalogFileNames()
    return list.mods.filter(mod => {
      if (mod.managedBy !== null) return false
      const lower = mod.name.toLowerCase()
      if (HIDDEN_ENGINE_NAMES.has(lower)) return false
      if (catalogFiles.has(lower)) return false
      return true
    })
  }

  function emitCounts(): void {
    if (!modList) return
    const customMods = getVisibleUserMods(modList)
    const builtinInstalled = builtinMenus.filter(m => m.installed || m.enabled)
    const builtinEnabled = builtinInstalled.filter(m => m.enabled).length
    const catalogInstalled = catalog ? catalog.mods.filter(m => m.installed) : []
    const catalogEnabled = catalogInstalled.filter(m => m.enabled).length
    const customEnabled = customMods.filter(m => m.enabled).length
    onCountChange?.(
      builtinEnabled + catalogEnabled + customEnabled,
      builtinInstalled.length + catalogInstalled.length + customMods.length,
      modList.allOff || modList.envOff,
    )
  }

  function matchesCategory(mod: CatalogModView, cat: CatalogCategory): boolean {
    if (cat === 'all') return true
    if (cat === 'installed') return mod.installed
    if (cat === 'arabic') return mod.arabicStatus === 'ready'
    return mod.category === cat
  }

  function matchesSearch(mod: CatalogModView, query: string): boolean {
    if (!query) return true
    const q = query.toLowerCase()
    return (
      mod.nameEn.toLowerCase().includes(q) ||
      mod.nameAr.toLowerCase().includes(q) ||
      mod.descEn.toLowerCase().includes(q) ||
      mod.descAr.toLowerCase().includes(q) ||
      mod.author.toLowerCase().includes(q) ||
      mod.fileName.toLowerCase().includes(q)
    )
  }

  function getFilteredCatalogMods(): CatalogModView[] {
    if (!catalog) return []
    const q = searchQuery.trim()
    return catalog.mods.filter(mod => matchesCategory(mod, activeCategory) && matchesSearch(mod, q))
  }

  function countForCategory(cat: CatalogCategory): number {
    if (!catalog) return 0
    return catalog.mods.filter(mod => matchesCategory(mod, cat)).length
  }

  function phaseLabel(phase: string): string {
    switch (phase.toLowerCase()) {
      case 'downloading':
      case 'download':
        return t('mods.catalog.phaseDownloading')
      case 'extracting':
      case 'extract':
        return t('mods.catalog.phaseExtracting')
      case 'verifying':
      case 'verify':
        return t('mods.catalog.phaseVerifying')
      case 'installing':
      case 'install':
        return t('mods.catalog.phaseInstalling')
      default:
        return phase || t('mods.catalog.installingLabel')
    }
  }

  function conflictBadgeLabel(group: string): string {
    switch (group) {
      case 'mod-menu':
        return t('mods.catalog.badges.conflictTrainer')
      case 'music-radio':
        return t('mods.catalog.badges.conflictRadio')
      case 'ride-job':
        return t('mods.catalog.badges.conflictRideJob')
      default:
        return t('mods.catalog.badges.conflictDefault')
    }
  }

  function renderArabicBadge(status: string): string {
    if (status === 'ready') {
      return `<span class="mods-badge-ar">${esc(t('mods.catalog.badges.arReady'))}</span>`
    }
    if (status === 'no_ui') {
      return `<span class="mods-badge-noui">${esc(t('mods.catalog.badges.arNoUi'))}</span>`
    }
    return `<span class="mods-badge-en">${esc(t('mods.catalog.badges.arEnOnly'))}</span>`
  }

  function renderProgressMarkup(id: string): string {
    const progress = progressById.get(id)
    const hasTotal = progress && progress.total > 0
    const pct = hasTotal ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100)) : 0
    const label = progress ? phaseLabel(progress.phase) : t('mods.catalog.installingLabel')
    const detail = hasTotal
      ? `${pct}% · ${formatBytes(progress.downloaded)} / ${formatBytes(progress.total)}`
      : progress && progress.downloaded > 0
        ? formatBytes(progress.downloaded)
        : ''
    const widthPct = hasTotal ? pct : 35
    return `
      <div class="mods-progress" data-catalog-progress="${esc(id)}">
        <div class="mods-progress-track">
          <div class="mods-progress-fill" style="width:${widthPct}%"></div>
        </div>
        <div class="mods-progress-label">
          <span>${esc(label)}</span>
          ${detail ? `<span class="mods-ltr">${esc(detail)}</span>` : ''}
        </div>
      </div>`
  }

  function renderCatalogCard(mod: CatalogModView, locked: boolean, envOff: boolean): string {
    const safeId = esc(mod.id)
    const name = modDisplayName(mod)
    const desc = modDescription(mod)
    const hotkey = modHotkey(mod)
    const showHotkey = hotkey && hotkey !== '—'
    const isInstalling = installingIds.has(mod.id)
    const cardLocked = locked || isBusy() || isInstalling
    const lockAttr = cardLocked ? 'disabled' : ''
    const lockTitle = isBusy() ? ` title="${esc(t('mods.busyLockNote'))}"` : ''
    const dotClass = !mod.installed || !mod.enabled ? 'hollow' : envOff ? 'warn' : 'ok'
    const sizeText = mod.sizeBytes && mod.sizeBytes > 0 ? formatBytes(mod.sizeBytes) : ''
    const conflictHtml = mod.exclusiveGroup
      ? `<span class="mods-badge-conflict">${esc(conflictBadgeLabel(mod.exclusiveGroup))}</span>`
      : ''
    const updateBadge = mod.installed && mod.updateAvailable
      ? `<span class="mods-badge-update">${esc(t('mods.catalog.badges.updateAvailable'))}</span>`
      : ''
    const sourceBtn = mod.sourceUrl
      ? `<button type="button" class="btn sm ghost mods-source-btn" data-catalog-source="${esc(mod.sourceUrl)}">${esc(t('mods.catalog.sourceBtn'))}</button>`
      : ''

    let actionsHtml: string
    if (mod.installed) {
      const updateBtn = mod.updateAvailable
        ? `<button type="button" class="btn sm primary" data-catalog-install="${safeId}" ${lockAttr}${lockTitle}>${esc(isInstalling ? t('mods.catalog.updatingLabel') : t('mods.catalog.updateBtn'))}</button>`
        : ''
      actionsHtml = `
        ${sourceBtn}
        ${updateBtn}
        <button type="button" class="btn sm ghost" data-catalog-remove="${safeId}" ${lockAttr}${lockTitle}>${esc(t('mods.catalog.removeBtn'))}</button>
        <label class="switch"${lockTitle}>
          <input type="checkbox" data-catalog-toggle="${safeId}" aria-label="${esc(t('mods.enableAria', { name }))}" ${mod.enabled ? 'checked' : ''} ${lockAttr}>
          <span class="switch-track"></span>
        </label>`
    } else {
      actionsHtml = `
        ${sourceBtn}
        <button type="button" class="btn sm primary" data-catalog-install="${safeId}" ${lockAttr}${lockTitle}>${esc(isInstalling ? t('mods.catalog.installingLabel') : t('mods.catalog.installBtn'))}</button>`
    }

    const cardClasses = [
      'mods-catalog-card',
      mod.installed ? 'is-installed' : '',
      mod.installed && mod.enabled ? 'is-enabled' : '',
      isInstalling ? 'is-installing' : '',
    ].filter(Boolean).join(' ')

    return `
      <article class="${cardClasses}" data-catalog-card="${safeId}">
        <div class="mods-catalog-card-head">
          <div class="mods-catalog-card-title">
            <div class="mods-title-line">
              <span class="dot ${dotClass}"></span>
              <h3 class="mods-name" dir="auto">${esc(name)}</h3>
            </div>
            <div class="mods-catalog-badges">
              ${renderArabicBadge(mod.arabicStatus)}
              <span class="mods-badge-license">${esc(mod.license)}</span>
              ${conflictHtml}
              ${updateBadge}
            </div>
          </div>
          ${showHotkey ? `<kbd class="mods-hotkey" dir="auto">${esc(hotkey)}</kbd>` : ''}
        </div>
        <p class="mods-catalog-desc" dir="auto">${esc(desc)}</p>
        <div data-health-slot="${safeId}" data-health-active="${mod.installed && mod.enabled ? '1' : '0'}">${renderHealthMarkup(mod.id, mod.installed && mod.enabled)}</div>
        ${isInstalling ? renderProgressMarkup(mod.id) : ''}
        <div class="mods-catalog-footer">
          <div class="mods-catalog-meta">
            <bdi dir="ltr" class="mods-ltr">v${esc(mod.installed && mod.installedVersion ? mod.installedVersion : mod.version)}</bdi>
            ${sizeText ? `· <bdi dir="ltr" class="mods-ltr">${esc(sizeText)}</bdi>` : ''}
            ${mod.author ? `· <bdi dir="auto">${esc(mod.author)}</bdi>` : ''}
          </div>
          <div class="mods-catalog-actions">${actionsHtml}</div>
        </div>
      </article>`
  }

  function renderCatalogGridHtml(locked: boolean, envOff: boolean): string {
    if (catalogError && !catalog) {
      return `<div class="mods-empty-state">${esc(catalogError)}</div>`
    }
    if (!catalog) {
      return `<div class="mods-empty-state">${esc(t('mods.summaryReading'))}</div>`
    }
    const filtered = getFilteredCatalogMods()
    if (filtered.length === 0) {
      return `<div class="mods-empty-state">${esc(t('mods.catalog.emptyFilter'))}</div>`
    }
    return filtered.map(mod => renderCatalogCard(mod, locked, envOff)).join('')
  }

  function updateCatalogGridOnly(): void {
    const grid = container.querySelector<HTMLElement>('[data-catalog-grid]')
    if (!grid) return
    const locked = isBusy() || !modList || !!modList.gameFolder
    const envOff = !!modList?.envOff
    grid.innerHTML = renderCatalogGridHtml(locked, envOff)
  }

  function updateProgressNodeOnly(id: string): void {
    const card = container.querySelector<HTMLElement>(`[data-catalog-card="${CSS.escape(id)}"]`)
    if (!card) return
    const existing = card.querySelector<HTMLElement>('[data-catalog-progress]')
    const wrapper = document.createElement('div')
    wrapper.innerHTML = renderProgressMarkup(id)
    const next = wrapper.firstElementChild as HTMLElement | null
    if (!next) return
    if (existing) {
      existing.replaceWith(next)
    } else {
      const footer = card.querySelector('.mods-catalog-footer')
      if (footer) card.insertBefore(next, footer)
    }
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

  function renderCustomRow(mod: ModRow, enabledCustomCount: number, locked: boolean, envOff: boolean): string {
    const safeName = esc(mod.name)
    const sizeHtml = `<span class="mods-ltr">${esc(formatBytes(mod.size))}</span>`
    const lockAttr = locked ? 'disabled' : ''
    const lockTitle = isBusy() ? ` title="${esc(t('mods.busyLockNote'))}"` : ''
    const pos = mod.position ?? 0
    const dotClass = !mod.enabled ? 'hollow' : envOff ? 'warn' : 'ok'
    const detail = mod.enabled
      ? esc(t('mods.loadsPosition', { position: pos, total: enabledCustomCount }))
      : esc(t('mods.disabledDetail'))
    const orderBtns = mod.enabled
      ? `<button type="button" class="btn sm icon-only ghost" data-mod-move="${safeName}" data-mod-position="${pos - 1}"
           title="${esc(isBusy() ? t('mods.busyLockNote') : t('mods.moveEarlierTitle'))}" aria-label="${esc(t('mods.moveEarlierAria', { name: mod.name }))}" ${locked || pos <= 1 ? 'disabled' : ''}>${ICON_CHEVRON_UP}</button>
         <button type="button" class="btn sm icon-only ghost" data-mod-move="${safeName}" data-mod-position="${pos + 1}"
           title="${esc(isBusy() ? t('mods.busyLockNote') : t('mods.moveLaterTitle'))}" aria-label="${esc(t('mods.moveLaterAria', { name: mod.name }))}" ${locked || pos >= enabledCustomCount ? 'disabled' : ''}>${icons.chevron}</button>`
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
          <button type="button" class="btn sm ghost" data-mod-remove="${safeName}" ${lockAttr}${lockTitle}>${esc(t('mods.removeBtn'))}</button>
          <label class="switch"${lockTitle}>
            <input type="checkbox" data-mod-toggle="${safeName}" aria-label="${esc(t('mods.enableAria', { name: mod.name }))}" ${mod.enabled ? 'checked' : ''} ${lockAttr}>
            <span class="switch-track"></span>
          </label>
        </div>
      </article>`
  }

  function render(): void {
    if (unmounted) return
    const activeEl = document.activeElement
    const restoreSearchFocus =
      activeEl instanceof HTMLInputElement &&
      activeEl.dataset.catalogSearch === '1' &&
      container.contains(activeEl)
    const selectionStart = restoreSearchFocus ? activeEl.selectionStart : null
    const selectionEnd = restoreSearchFocus ? activeEl.selectionEnd : null

    const list = modList
    const locked = isBusy() || !list || !!list.gameFolder
    const customMods = getVisibleUserMods(list)
    const arabicMods = list ? list.mods.filter(mod => mod.managedBy === 'arabic_localization') : []
    const catalogInstalled = catalog ? catalog.mods.filter(m => m.installed) : []
    const enabledCatalogCount = catalogInstalled.filter(m => m.enabled).length
    const enabledCustomCount = customMods.filter(mod => mod.enabled).length
    const builtinInstalled = builtinMenus.filter(m => m.installed || m.enabled)
    const builtinEnabled = builtinInstalled.filter(m => m.enabled).length
    const totalInstalled = builtinInstalled.length + catalogInstalled.length + customMods.length
    const totalEnabled = builtinEnabled + enabledCatalogCount + enabledCustomCount
    const off = !!list && (list.allOff || list.envOff)

    let summary = modsError ? t('mods.summaryUnavailable') : t('mods.summaryReading')
    if (list) {
      if (list.envOff) summary = t('mods.summaryEnvOff')
      else if (list.allOff) summary = arabicMods.length > 0 ? t('mods.summaryAllOffArabic') : t('mods.summaryAllOff')
      else if (totalInstalled === 0) summary = t('mods.summaryEmpty')
      else summary = t('mods.summaryCounts', { enabled: totalEnabled, total: totalInstalled })
    }

    const chipsHtml = CATALOG_CATEGORIES.map(cat => {
      const count = countForCategory(cat)
      const isActive = activeCategory === cat
      const label = t(`mods.catalog.categories.${cat}`)
      return `<button type="button" class="mods-chip${isActive ? ' is-active' : ''}" data-catalog-cat="${cat}" aria-pressed="${isActive ? 'true' : 'false'}">${esc(label)}${catalog ? ` <span class="mods-chip-count">${count}</span>` : ''}</button>`
    }).join('')

    const builtinErrorHtml = builtinError
      ? renderCallout('warn', esc(t('mods.builtinTitle')), esc(builtinError))
      : ''

    const builtinSection = builtinMenus.length > 0 || builtinError
      ? `<section class="mods-section" aria-label="${esc(t('mods.builtinTitle'))}">
           <div class="mods-section-head">
             <h2 class="mods-section-title">${esc(t('mods.builtinTitle'))}</h2>
             <p class="mods-section-sub">${esc(t('mods.builtinSub'))}</p>
           </div>
           ${builtinErrorHtml}
           ${builtinMenus.length > 0 ? `<div class="mods-builtin-grid">${builtinMenus.map(menu => renderBuiltinCard(menu, locked, !!list?.envOff)).join('')}</div>` : ''}
         </section>`
      : ''

    const catalogErrorBannerHtml = catalogError && catalog
      ? renderCallout('warn', esc(t('mods.catalogSectionTitle')), esc(catalogError))
      : ''

    const catalogWarningHtml = catalog?.warning
      ? renderCallout('info', esc(t('mods.catalog.warningFallback')), esc(catalog.warning))
      : ''

    const catalogSection = `
      <section class="mods-section" aria-label="${esc(t('mods.catalogSectionTitle'))}">
        <h2 class="mods-section-title">${esc(t('mods.catalogSectionTitle'))}</h2>
        ${catalogErrorBannerHtml}
        ${catalogWarningHtml}
        <div class="mods-catalog-toolbar">
          <div class="mods-chip-row" role="group" aria-label="${esc(t('mods.catalogSectionTitle'))}">
            ${chipsHtml}
          </div>
          <div class="mods-search">
            <input type="search" class="mods-search-input" data-catalog-search="1" value="${esc(searchQuery)}" placeholder="${esc(t('mods.catalog.searchPlaceholder'))}" aria-label="${esc(t('mods.catalog.searchAria'))}" />
          </div>
        </div>
        <div class="mods-catalog-grid" data-catalog-grid="1">
          ${renderCatalogGridHtml(locked, !!list?.envOff)}
        </div>
      </section>`

    let body = `${builtinSection}<section class="mods-list-card" aria-label="${esc(t('mods.listAriaLabel'))}"><div class="mods-empty-state">${esc(modsError ?? t('mods.summaryReading'))}</div></section>`
    if (list) {
      const arabicSection = arabicMods.length
        ? `<section class="mods-section" aria-label="${esc(t('mods.catalog.sectionArabicTitle'))}">
             <h2 class="mods-section-title">${esc(t('mods.catalog.sectionArabicTitle'))}</h2>
             <div class="mods-arabic-list">${arabicMods.map(mod => renderArabicRow(mod, list.envOff)).join('')}</div>
           </section>`
        : ''

      const customRows = customMods.length
        ? customMods.map(mod => renderCustomRow(mod, enabledCustomCount, locked, list.envOff)).join('')
        : `<div class="mods-empty-state">${esc(t('mods.emptyState'))}</div>`
      const customSection = `
        <section class="mods-section" aria-label="${esc(t('mods.catalog.sectionCustomTitle'))}">
          <h2 class="mods-section-title">${esc(t('mods.catalog.sectionCustomTitle'))}</h2>
          <div class="mods-list-card">${customRows}</div>
        </section>`

      body = `${builtinSection}${catalogSection}${arabicSection}${customSection}`
    }

    const replaceName = pendingReplace ? baseName(pendingReplace) : ''

    container.innerHTML = `
      <div class="mods-stack">
        <section class="mods-header-bar">
          <div class="mods-summary">
            <div class="mods-summary-top">
              <span class="card-title">${esc(t('mods.title'))}</span>
              <span class="readiness-pill"><span class="dot ${list && !off ? 'ok' : 'warn'}"></span><span>${esc(summary)}</span></span>
              <span class="mods-engine-badge" title="${esc(t('mods.catalog.engineAutoTip'))}">${esc(t('mods.catalog.engineAutoBadge'))}</span>
            </div>
            ${list ? `<div class="mods-dir"><span class="mods-dir-text" title="${esc(list.dir)}">${esc(list.dir)}</span></div>` : ''}
          </div>
          <div class="mods-top-actions">
            <button type="button" class="btn sm primary" data-mods-action="add" ${locked ? 'disabled' : ''}${isBusy() ? ` title="${esc(t('mods.busyLockNote'))}"` : ''}>${icons.upload}<span>${esc(t('mods.addBtn'))}</span></button>
            <button type="button" class="btn sm" data-mods-action="folder" ${list ? '' : 'disabled'}>${icons.folder}<span>${esc(t('mods.openFolderBtn'))}</span></button>
            <button type="button" class="btn sm" data-mods-action="refresh" ${isBusy() ? `disabled title="${esc(t('mods.busyLockNote'))}"` : ''}>${icons.refresh}<span>${esc(t('mods.refreshBtn'))}</span></button>
            <button type="button" class="btn sm" data-mods-action="${list?.allOff ? 'all-on' : 'all-off'}" ${locked ? 'disabled' : ''}${isBusy() ? ` title="${esc(t('mods.busyLockNote'))}"` : ''}>${esc(list?.allOff ? t('mods.allOnBtn') : t('mods.allOffBtn'))}</button>
          </div>
        </section>
        ${isBusy() ? renderCallout('info', esc(t('mods.busyLockNote')), '') : ''}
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

    if (restoreSearchFocus) {
      const nextInput = container.querySelector<HTMLInputElement>('[data-catalog-search="1"]')
      if (nextInput) {
        nextInput.focus()
        if (selectionStart !== null && selectionEnd !== null) {
          nextInput.setSelectionRange(selectionStart, selectionEnd)
        }
      }
    }
  }

  function clearStalePendingReplace(): void {
    if (!pendingReplace || !modList) return
    const lower = baseName(pendingReplace).toLowerCase()
    if (!modList.mods.some(mod => mod.managedBy === null && mod.name.toLowerCase() === lower)) {
      pendingReplace = undefined
    }
  }

  async function fetchHealthReport(sessionId: string, startUnixMs?: number): Promise<void> {
    if (healthInFlightSessionId === sessionId || healthCompletedSessionId === sessionId) return
    const reqId = ++healthRequest
    healthInFlightSessionId = sessionId
    try {
      const report = await invoke<HealthReport>('mod_catalog_health', {
        config: getConfig(),
        launchSessionId: sessionId,
        launchStartUnixMs: startUnixMs ?? null,
      })
      if (healthInFlightSessionId === sessionId) healthInFlightSessionId = undefined
      if (unmounted || reqId !== healthRequest || report.launchSessionId !== activeLaunchSessionId) return
      healthPending = false
      healthChecked = true
      healthCompletedSessionId = sessionId
      healthByModId.clear()
      for (const entry of report.mods) {
        healthByModId.set(entry.id.toLowerCase(), entry)
      }
      updateHealthBadgesInPlace()
    } catch (error) {
      if (healthInFlightSessionId === sessionId) healthInFlightSessionId = undefined
      if (unmounted || reqId !== healthRequest) return
      healthPending = false
      notify(String(error), true)
      updateHealthBadgesInPlace()
    }
  }

  async function refresh(forceRefresh = false): Promise<void> {
    if (isBusy()) {
      pendingRefresh = true
      return
    }
    const reqList = ++modsRequest
    const reqBuiltin = ++builtinRequest
    const reqCatalog = ++catalogRequest
    try {
      const config = getConfig()
      const [nextList, nextBuiltin, nextCatalog] = await Promise.all([
        fetchModList(config),
        invoke<BuiltinMenuStatus[]>('builtin_menus_list', { config }).catch(error => {
          builtinError = String(error)
          return undefined
        }),
        invoke<CatalogSnapshot>('mod_catalog_list', { config, forceRefresh }).catch(error => {
          catalogError = String(error)
          return undefined
        }),
      ])
      if (unmounted) return
      if (reqList === modsRequest) {
        modList = nextList
        modsError = undefined
        clearStalePendingReplace()
      }
      if (reqBuiltin === builtinRequest && nextBuiltin) {
        builtinMenus = nextBuiltin
        builtinError = undefined
      }
      if (reqCatalog === catalogRequest && nextCatalog) {
        catalog = nextCatalog
        catalogError = undefined
      }
      emitCounts()
    } catch (error) {
      if (unmounted || reqList !== modsRequest) return
      modList = undefined
      pendingReplace = undefined
      modsError = String(error)
      onCountChange?.(0, 0, true)
    }
    render()
  }

  async function refreshListOnly(): Promise<void> {
    if (unmounted) return
    const reqList = ++modsRequest
    try {
      const nextList = await fetchModList(getConfig())
      if (!unmounted && reqList === modsRequest) {
        modList = nextList
        modsError = undefined
        clearStalePendingReplace()
        emitCounts()
      }
    } catch (error) {
      if (!unmounted && reqList === modsRequest) {
        const msg = String(error)
        modsError = msg
        notify(msg, true)
      }
    }
  }

  function notifyAllOffAutoExited(): void {
    notify(
      getLang() === 'ar'
        ? 'تم إيقاف وضع الأداء النظيف تلقائياً لتفعيل الإضافة.'
        : 'Clean Performance Mode turned off automatically so your mod can load.',
    )
  }

  async function exitAllOffIfActive(): Promise<boolean> {
    if (!modList?.allOff || modList.envOff) return false
    const next = await invoke<ModList>('mods_set_all_off', { config: getConfig(), off: false })
    if (!unmounted) {
      modList = next
      modsError = undefined
      clearStalePendingReplace()
      emitCounts()
    }
    notifyAllOffAutoExited()
    return true
  }

  async function handleAllOffAfterEnable(wasAllOff: boolean): Promise<boolean> {
    if (!wasAllOff || unmounted) return false
    if (modList && !modList.allOff) {
      notifyAllOffAutoExited()
      return false
    }
    return exitAllOffIfActive()
  }

  async function setBuiltinMenuEnabled(id: string, enabled: boolean): Promise<void> {
    if (isBusy() || unmounted) return
    const targetMenu = builtinMenus.find(m => m.id === id)
    const activeName = targetMenu?.displayName || id
    const wasAllOff = enabled && Boolean(modList?.allOff && !modList.envOff)
    setBusy(true)
    render()
    const reqBuiltin = ++builtinRequest
    try {
      const result = await invoke<BuiltinMenuSetResult>('builtin_menu_set_enabled', {
        config: getConfig(),
        id,
        enabled,
      })
      if (!unmounted && reqBuiltin === builtinRequest) {
        builtinMenus = result.menus
        builtinError = undefined
        if (result.conflictSwitched) {
          const peerMenu = result.menus.find(
            m => m.asiName.toLowerCase() === result.conflictSwitched!.toLowerCase(),
          )
          const peerName = peerMenu?.displayName || result.conflictSwitched
          notify(t('mods.conflictSwitched', { active: activeName, peer: peerName }))
        }
        for (const warning of result.warnings) {
          notify(warning, true)
        }
      }
      await refreshListOnly()
      await handleAllOffAfterEnable(wasAllOff)
    } catch (error) {
      notify(String(error), true)
    } finally {
      setBusy(false)
    }
    if (pendingRefresh && !unmounted) {
      pendingRefresh = false
      await refresh(false)
    } else {
      render()
    }
  }

  async function change(command: string, args: Record<string, unknown>): Promise<boolean> {
    if (isBusy() || unmounted) return false
    setBusy(true)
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
    } finally {
      setBusy(false)
    }
    if ((!changed || pendingRefresh) && !unmounted) {
      pendingRefresh = false
      await refresh(false)
    } else {
      render()
    }
    return changed
  }

  function notifyCatalogConflictSwitched(
    activeId: string,
    activeDisplayName: string,
    prevEnabledInGroup: CatalogModView[],
    nextCatalog: CatalogSnapshot,
  ): void {
    if (prevEnabledInGroup.length === 0) return
    const turnedOffNames = prevEnabledInGroup
      .filter(prev => {
        if (prev.id === activeId) return false
        const after = nextCatalog.mods.find(m => m.id === prev.id)
        return after && !after.enabled
      })
      .map(modDisplayName)
    if (turnedOffNames.length > 0) {
      notify(
        t('mods.conflictSwitched', {
          active: activeDisplayName,
          peer: turnedOffNames.join(getLang() === 'ar' ? '، ' : ', '),
        }),
      )
    }
  }

  async function installCatalogMod(id: string): Promise<void> {
    if (isBusy() || installingIds.has(id) || unmounted) return
    const existing = catalog?.mods.find(m => m.id === id)
    const wasUpdate = !!(existing?.installed && existing.updateAvailable)
    const wasAllOff = Boolean(modList?.allOff && !modList.envOff)
    const prevEnabledInGroup = existing?.exclusiveGroup
      ? (catalog?.mods ?? []).filter(
          m => m.id !== id && m.installed && m.enabled && m.exclusiveGroup === existing.exclusiveGroup,
        )
      : []
    installingIds.add(id)
    setBusy(true)
    progressById.set(id, { id, downloaded: 0, total: 0, phase: 'downloading' })
    render()
    const reqCatalog = ++catalogRequest
    try {
      const nextCatalog = await invoke<CatalogSnapshot>('mod_catalog_install', {
        config: getConfig(),
        id,
        enableAfter: true,
      })
      if (!unmounted && reqCatalog === catalogRequest) {
        catalog = nextCatalog
        catalogError = undefined
        const updatedMod = nextCatalog.mods.find(m => m.id === id)
        const displayName = updatedMod ? modDisplayName(updatedMod) : id
        notify(
          wasUpdate
            ? t('mods.catalog.updatedNotice', { name: displayName })
            : t('mods.catalog.installedNotice', { name: displayName }),
        )
        notifyCatalogConflictSwitched(id, displayName, prevEnabledInGroup, nextCatalog)
      }
      await refreshListOnly()
      await handleAllOffAfterEnable(wasAllOff)
    } catch (error) {
      notify(String(error), true)
    } finally {
      installingIds.delete(id)
      progressById.delete(id)
      setBusy(false)
    }
    if (pendingRefresh && !unmounted) {
      pendingRefresh = false
      await refresh(false)
    } else {
      render()
    }
  }

  async function setCatalogModEnabled(id: string, enabled: boolean): Promise<void> {
    if (isBusy() || installingIds.has(id) || unmounted) return
    const targetMod = catalog?.mods.find(m => m.id === id)
    const wasAllOff = enabled && Boolean(modList?.allOff && !modList.envOff)
    const prevEnabledInGroup = enabled && targetMod?.exclusiveGroup
      ? (catalog?.mods ?? []).filter(
          m => m.id !== id && m.installed && m.enabled && m.exclusiveGroup === targetMod.exclusiveGroup,
        )
      : []
    setBusy(true)
    render()
    const reqCatalog = ++catalogRequest
    try {
      const nextCatalog = await invoke<CatalogSnapshot>('mod_catalog_set_enabled', {
        config: getConfig(),
        id,
        enabled,
      })
      if (!unmounted && reqCatalog === catalogRequest) {
        catalog = nextCatalog
        catalogError = undefined
        const updatedMod = nextCatalog.mods.find(m => m.id === id)
        const displayName = updatedMod ? modDisplayName(updatedMod) : id
        notifyCatalogConflictSwitched(id, displayName, prevEnabledInGroup, nextCatalog)
      }
      await refreshListOnly()
      await handleAllOffAfterEnable(wasAllOff)
    } catch (error) {
      notify(String(error), true)
    } finally {
      setBusy(false)
    }
    if (pendingRefresh && !unmounted) {
      pendingRefresh = false
      await refresh(false)
    } else {
      render()
    }
  }

  async function removeCatalogMod(id: string): Promise<void> {
    if (isBusy() || installingIds.has(id) || unmounted) return
    const existing = catalog?.mods.find(m => m.id === id)
    const displayName = existing ? modDisplayName(existing) : id
    setBusy(true)
    render()
    const reqCatalog = ++catalogRequest
    try {
      const nextCatalog = await invoke<CatalogSnapshot>('mod_catalog_remove', {
        config: getConfig(),
        id,
      })
      if (!unmounted && reqCatalog === catalogRequest) {
        catalog = nextCatalog
        catalogError = undefined
        notify(t('mods.catalog.removedNotice', { name: displayName }))
      }
      await refreshListOnly()
    } catch (error) {
      notify(String(error), true)
    } finally {
      setBusy(false)
    }
    if (pendingRefresh && !unmounted) {
      pendingRefresh = false
      await refresh(false)
    } else {
      render()
    }
  }

  async function addMod(source: string, overwrite: boolean): Promise<void> {
    pendingReplace = undefined
    if (isBusy() || unmounted) return
    const wasAllOff = Boolean(modList?.allOff && !modList.envOff)
    setBusy(true)
    render()
    const request = ++modsRequest
    try {
      const next = await invoke<ModList>('mods_add', { config: getConfig(), source, overwrite })
      if (!unmounted && request === modsRequest) {
        modList = next
        modsError = undefined
        emitCounts()
        notify(t('mods.addedNotice', { name: baseName(source) }))
        await handleAllOffAfterEnable(wasAllOff)
      }
    } catch (error) {
      const msg = String(error)
      if (!overwrite && /already installed/i.test(msg)) {
        pendingReplace = source
      } else {
        notify(msg, true)
      }
    } finally {
      setBusy(false)
    }
    if (pendingRefresh && !unmounted) {
      pendingRefresh = false
      void refresh(false)
    } else {
      render()
    }
  }

  async function pickMod(): Promise<void> {
    if (pickingMod || isBusy() || unmounted) return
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
        render()
        return
      }
      await addMod(chosen, false)
    } finally {
      pickingMod = false
    }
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
      if (button.dataset.catalogCat) {
        const nextCat = button.dataset.catalogCat as CatalogCategory
        if (nextCat !== activeCategory) {
          activeCategory = nextCat
          container.querySelectorAll<HTMLButtonElement>('[data-catalog-cat]').forEach(chip => {
            const active = chip.dataset.catalogCat === activeCategory
            chip.classList.toggle('is-active', active)
            chip.setAttribute('aria-pressed', active ? 'true' : 'false')
          })
          updateCatalogGridOnly()
        }
        return
      }
      if (button.dataset.catalogSource) {
        await invoke<void>('mod_catalog_open_source', { url: button.dataset.catalogSource })
        return
      }
      if (button.dataset.catalogInstall) {
        await installCatalogMod(button.dataset.catalogInstall)
        return
      }
      if (button.dataset.catalogRemove) {
        await removeCatalogMod(button.dataset.catalogRemove)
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
            await refresh(true)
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
    if (!target || !container.contains(target)) return
    if (target.dataset.builtinToggle) {
      await setBuiltinMenuEnabled(target.dataset.builtinToggle, target.checked)
      return
    }
    if (target.dataset.catalogToggle) {
      await setCatalogModEnabled(target.dataset.catalogToggle, target.checked)
      return
    }
    if (!target.dataset.modToggle) return
    const name = target.dataset.modToggle
    if (target.checked) {
      const wasAllOff = Boolean(modList?.allOff && !modList.envOff)
      const ok = await change('mods_enable', { name })
      if (ok && await handleAllOffAfterEnable(wasAllOff)) {
        render()
      }
    } else {
      await change('mods_disable', { name })
    }
  }

  function onInput(event: Event): void {
    const target = event.target as HTMLInputElement | null
    if (!target || target.dataset.catalogSearch !== '1' || !container.contains(target)) return
    searchQuery = target.value
    updateCatalogGridOnly()
  }

  const clickListener = (event: MouseEvent) => {
    void onClick(event)
  }
  const changeListener = (event: Event) => {
    void onChange(event)
  }
  const inputListener = (event: Event) => {
    onInput(event)
  }

  container.addEventListener('click', clickListener)
  container.addEventListener('change', changeListener)
  container.addEventListener('input', inputListener)

  void listen<CatalogProgressPayload>('mod-catalog-progress', event => {
    if (unmounted) return
    const payload = event.payload
    if (!payload?.id) return
    progressById.set(payload.id, payload)
    if (installingIds.has(payload.id)) {
      updateProgressNodeOnly(payload.id)
    }
  }).then(fn => {
    if (unmounted) {
      fn()
    } else {
      unlistenProgress = fn
    }
  }).catch(() => {
    // Event listener unavailable outside Tauri runtime.
  })

  if (initialHealthSession) {
    activeLaunchSessionId = initialHealthSession.id
    activeLaunchStartUnixMs = initialHealthSession.startUnixMs
    if (!initialHealthSession.exited) {
      healthPending = true
      healthChecked = false
    } else {
      healthPending = false
    }
  }

  render()
  void refresh(false).then(() => {
    if (!unmounted && initialHealthSession?.exited && activeLaunchSessionId === initialHealthSession.id) {
      void fetchHealthReport(initialHealthSession.id, initialHealthSession.startUnixMs)
    }
  })

  return {
    refresh: () => refresh(false),
    onPlayStart(launchSessionId: string, launchStartUnixMs: number) {
      if (unmounted) return
      activeLaunchSessionId = launchSessionId
      activeLaunchStartUnixMs = launchStartUnixMs
      healthPending = true
      healthChecked = false
      healthInFlightSessionId = undefined
      healthCompletedSessionId = undefined
      healthByModId.clear()
      healthRequest++
      updateHealthBadgesInPlace()
    },
    onGameExit() {
      if (unmounted || !activeLaunchSessionId) return
      if (healthInFlightSessionId === activeLaunchSessionId || healthCompletedSessionId === activeLaunchSessionId) return
      void fetchHealthReport(activeLaunchSessionId, activeLaunchStartUnixMs)
    },
    unmount() {
      unmounted = true
      unlistenProgress?.()
      unlistenProgress = undefined
      container.removeEventListener('click', clickListener)
      container.removeEventListener('change', changeListener)
      container.removeEventListener('input', inputListener)
    },
  }
}
