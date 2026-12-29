import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { open, save } from '@tauri-apps/plugin-dialog'
import {
  advancedEngineFields,
  advancedGroup,
  advancedGroups,
  advancedOverrideFields,
  arabicFontOptions,
  autoCenterOptions,
  defaultUpscalerMode,
  fitBadges,
  fovSetting,
  fovSlider,
  friendlyDescriptions,
  gameTabLaunchFields,
  dualsenseFields,
  gameTabPathKeys,
  graphicsTabFields,
  hdrSliderFields,
  icons,
  isBinarySwitchDef,
  allowsNative,
  autoPadLayoutControl,
  keybindGroups,
  launchFields,
  pathFields,
  postfxFields,
  worldFields,
  promptStyleOptions,
  renderDimensions,
  runtimeHighlights,
  segmentedTitleControls,
  settingsTabs,
  sprintModeOptions,
  upscalingTabFields,
  type LaunchFieldMeta,
  type SegmentedOption,
} from './controls'
import { presetAdvice, type ConfigFit } from './budget'
import {
  clearFitTrimUndo,
  computeTrimPlan,
  currentFit,
  dismissFitWarning,
  formatFitReason,
  getLastFitTrim,
  renderCompactFitMeter,
  renderFitBar,
  renderFitHint,
  renderHomeFitPill,
  setLastFitTrim,
} from './vram-fit'
import { applyThemeToDocument } from './palette'
import dukkanMarkUrl from './assets/dukkan-mark.png'
import themeHypeUrl from './assets/theme-hype.mp3'
import type {
  ActivationStatus,
  ArabicFont,
  ArabicMode,
  ArabicModStatus,
  ArabicProgress,
  AutoCenterMode,
  BatchFixReport,
  Bindings,
  BindingsPayload,
  Bootstrap,
  ChannelReleaseInfo,
  ClassicRollbackStatus,
  Config,
  Definition,
  GameUpdateStatus,
  Hardware,
  HardwareProfile,
  LaunchOptions,
  LiveTelemetry,
  LogFilter,
  LogLine,
  NativeRebarStatus,
  Package,
  PathCheckState,
  Paths,
  PlayGateReason,
  PortActivationResult,
  PreviousUpdateStatus,
  ProcessKind,
  ProcessStatus,
  PromptStyle,
  RuntimeProgress,
  SaveSource,
  SetupCheck,
  SettingsTab,
  ShaderPrepStatus,
  ShaderStats,
  SpacePreflight,
  SprintMode,
  StoredLogLine,
  Tab,
  TuneMode,
  TunePresetId,
  UpdateDiskPreflight,
  UpdateInfo,
  UpdateProgress,
  Values,
} from './types'
import './theme.css'
import './style.css'
import './shell.css'
import './dukkan.css'
import { getLang, setLang, t, trExact } from './i18n'
import { isEnvModsOff, mountModsView, type ModsViewController } from './mods'
import { doesConfigMatchPreset, NON_TUNE_SETTING_KEYS, hasSettingsOverrides, shouldAutoTuneOnStartup } from './startupGuard'

const TABS: { id: Tab; icon: string }[] = [
  { id: 'Play', icon: icons.home },
  { id: 'Setup', icon: icons.setup },
  { id: 'Settings', icon: icons.settings },
  { id: 'Runtimes', icon: icons.runtimes },
  { id: 'Mods', icon: icons.mods },
  { id: 'Console', icon: icons.console },
]

const TITLE_CASE: Values = {
  default: 'Auto',
  auto: 'Auto',
  borderless: 'Borderless',
  windowed: 'Windowed',
  dlss: 'DLSS',
  fsr: 'FSR',
  xess: 'XeSS',
  dittosr: 'DittoSR',
  ditto: 'DittoSR',
  mvfg: 'MVFG',
  skodar: 'MVFG Streamline',
  rcas: 'RCAS',
  cas: 'CAS',
  off: 'Off',
  on: 'On',
  boost: 'Boost',
  hardware: 'Hardware',
  native: 'Native / DLAA (Experimental)',
  quality: 'Quality',
  balanced: 'Balanced',
  performance: 'Perf',
  'ultra quality': 'Ultra Quality (Experimental)',
  'ultra performance': 'Ultra Perf',
  '2x': '2×',
  '3x': '3×',
  '4x': '4×',
  low: 'Low',
  medium: 'Medium',
  high: 'High',
  ultra: 'Ultra',
  full: 'Full',
}

const MAX_LOG_LINES = 8000
const app = document.querySelector<HTMLDivElement>('#app')!

/* Application State */
let boot: Bootstrap
let config: Config
let tab: Tab = 'Play'
let hardware: Hardware | undefined
let hardwareProfile: HardwareProfile | undefined
let activationStatus: ActivationStatus = {
  valid: true,
  reason: 'unchecked',
  codePrefix: null,
  activatedAt: null,
  receiptPath: '',
}
let activationCodeDraft = ''
let activationSubmitting = false
let activationResultMsg = ''
let activationResultError = false
let activationWhatsappPrefix: string | null = null
let savesZipBusy = false
let autoRuntimeError = ''
let autoRuntimeAttempted = false
let settingsLoaded = false
let hardwarePending = true
let activeSettingsFit: ConfigFit | undefined
let values: Values = {}
let definitions = new Map<string, Definition>()
let process: ProcessStatus | undefined
let starting = false
let launchingKind: ProcessKind | null = null
let stopping = false
let runtimeBusy = false
let runtimeLoading = false
let runtimeProgress: RuntimeProgress | undefined
let shaderPrep: ShaderPrepStatus = {
  verified: false,
  reason: 'never_prepared',
  cacheHasEntries: false,
  completedAtUnix: null,
  spaceOk: true,
}
let shaderPrepChecked = false
let shaderPrepChecking = false
let shaderPrepRequest = 0
let shaderAutoAttempted = false
let shaderUserCanceled = false
let scrollStepperFrame = 0
let lastRenderedGateReason: PlayGateReason | null = null
let updateInfo: UpdateInfo | undefined
let updateChecking = false
let updateInstalling = false
let updateProgress: UpdateProgress | undefined
let updateDismissed = false
let classicRollbackStatus: ClassicRollbackStatus | undefined
let classicModalOpen = false
let classicModalError = ''
let classicRollbackBusy = false
let previousUpdateStatus: PreviousUpdateStatus | undefined
let previousRollbackBusy = false
let releaseNotesModalOpen = false
let updateDiskModal: UpdateDiskPreflight | null = null
let updateSpaceCheck: SpacePreflight | null = null
let checkingUpdateSpace = false
let rebarStatus: NativeRebarStatus | null = null
let rebarChecking = false
let rebarAutoEnabling = false
let v1BridgeCountdownSec = 0
let v1BridgeCountdownTimer: number | null = null
const V1_BRIDGE_STAY_KEY = 'dukkan-v1-bridge-stayed-version'
let gameUpdateInfo: GameUpdateStatus | undefined
let gameUpdateDismissed = false
let audioMuted = false
let hypeAudio: HTMLAudioElement | undefined
let hypePlayed = false
let hypeFadeTimer: number | undefined
let packages: Package[] = []
let runtimesChecked = false
let runtimeRequest = 0
let arabicStatus: ArabicModStatus | undefined
let arabicBusy = false
let arabicProgress: ArabicProgress | undefined
let arabicRequest = 0
let modsController: ModsViewController | null = null
let modsEnvOff = false
let settingsRequest = 0
let configQueue: Promise<void> = Promise.resolve()
let settingsQueue: Promise<void> = Promise.resolve()
let bindingsQueue: Promise<void> = Promise.resolve()
let pendingSettingWrites: Values = {}
let settingFlushTimer: number | undefined
let savingCount = 0
let saveFlashText = ''
let saveFlashTimer: number | undefined
let ready = false
let pathStates: Record<keyof Paths, PathCheckState> = {
  gameDir: { state: 'missing', detail: 'Checking…' },
  larpExe: { state: 'missing', detail: 'Checking…' },
  dataDir: { state: 'missing', detail: 'Checking…' },
  cacheDir: { state: 'missing', detail: 'Checking…' },
  bindings: { state: 'optional', detail: 'Optional' },
  shaderReplace: { state: 'optional', detail: 'Auto' },
  modsDir: { state: 'optional', detail: 'Optional' },
}
const pathStatusCodes: Record<keyof Paths, 'checkingShort' | 'optional' | 'auto' | 'readyShort' | 'active' | 'notSet' | 'raw'> = {
  gameDir: 'checkingShort',
  larpExe: 'checkingShort',
  dataDir: 'checkingShort',
  cacheDir: 'checkingShort',
  bindings: 'optional',
  shaderReplace: 'auto',
  modsDir: 'optional',
}

function formatPathDetail(key: keyof Paths): string {
  const code = pathStatusCodes[key]
  return code === 'raw' ? trExact(pathStates[key].detail) : t('status.' + code)
}

type NoticeAction = { label: string; action: string; primary?: boolean }
let notice: { text: string; error: boolean; actions?: NoticeAction[] } | undefined
let logLines: StoredLogLine[] = []
let logFilter: LogFilter = 'all'
let autoScroll = true
let search = ''
let settingsTab: SettingsTab = 'graphics'
let untestedOpen = false
let copyFeedbackTimer: number | undefined
let bindingsState: Bindings | undefined
let bindingsPath = ''
let bindingsExists = false
let bindingsLoading = false
let bindingsError: string | undefined
let bindingsSaveTimer: number | undefined
let capturingBind: { action: string; index: number | null } | null = null
let lookKeysOpen = false
let quickModalOpen = false

let experimentalUnlocked = false
let experimentalUnlockClicks = 0
let experimentalUnlockTimer: number | null = null
let experimentalChannelInfo: ChannelReleaseInfo | null = null
let experimentalChannelModalOpen = false
let experimentalChannelBusy = false
let experimentalChannelError = ''

let telemetry: LiveTelemetry = { startedAt: null, fps: null, frameMs: null }
let shaderStats: ShaderStats = { translated: null, total: null, cached: null, pipelines: null, pipelinesTotal: null }
let shaderPipelineSum = 0

/* ============================================================================
 * Utilities
 * ============================================================================ */

function el<T extends HTMLElement = HTMLElement>(id: string): T | null {
  return document.getElementById(id) as T | null
}

function esc(value: unknown): string {
  return String(value ?? '').replace(/[&<>"']/g, ch => ({
    '&': '&amp;',
    '<': '&lt;',
    '>': '&gt;',
    '"': '&quot;',
    "'": '&#39;',
  })[ch]!)
}

function displayToken(value: string): string {
  const mapped = TITLE_CASE[value] ?? value
  return trExact(mapped)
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

function formatDuration(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000))
  const hours = Math.floor(totalSec / 3600)
  const mins = Math.floor((totalSec % 3600) / 60)
  const secs = totalSec % 60
  const pad = (n: number) => String(n).padStart(2, '0')
  return hours > 0 ? `${pad(hours)}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`
}

function formatTimestamp(): string {
  const d = new Date()
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
}

function compactGpuName(gpu: string | null | undefined): string {
  if (!gpu) return hardware ? t('status.noGpu') : t('status.detectingGpu')
  return gpu
    .replace(/\bNVIDIA\s+GeForce\s+/i, '')
    .replace(/\bAMD\s+Radeon\s+/i, 'Radeon ')
    .replace(/\bIntel\(R\)\s+/i, 'Intel ')
    .replace(/\(TM\)|\(R\)/g, '')
    .replace(/\s+/g, ' ')
    .trim()
}

function isNvidiaGpu(): boolean {
  return !hardware?.gpu || /nvidia|geforce|rtx|gtx/i.test(hardware.gpu)
}

function isIntelGpu(): boolean {
  return Boolean(hardware?.gpu && /\bintel\b|\barc\b/i.test(hardware.gpu))
}

function frameGenerationOptions(): SegmentedOption[] {
  const gen = settingValue('frame_generator')
  const xessNonIntel = gen === 'xess' && !isIntelGpu()
  const fsrOnly2x = gen === 'fsr'
  const rtx2030 = Boolean(hardwareProfile?.isRtx && !hardwareProfile?.supportsMfgSelector)
  if (!xessNonIntel && !fsrOnly2x && !rtx2030) return segmentedTitleControls.frame_generation
  const reason = fsrOnly2x
    ? t('play.fgFsrOnlyTip')
    : t('play.fgXessOnlyTip')
  return segmentedTitleControls.frame_generation.map(opt =>
    opt.value === '3x' || opt.value === '4x' ? { ...opt, disabled: true, title: reason } : opt,
  )
}

function larpRootDir(): string {
  return config.paths.larpExe.replace(/[\\/][^\\/]+$/, '')
}

function isBusyProcess(): boolean {
  return starting || !!process?.active
}

function settingValue(key: string): string {
  return pendingSettingWrites[key] ?? values[key] ?? 'default'
}

function isTitleModified(key: string): boolean {
  return settingValue(key) !== 'default'
}

function isLaunchModified(key: keyof LaunchOptions): boolean {
  return config.launch[key] !== boot.defaultLaunch[key]
}

function isFieldModified(key: string): boolean {
  if (key === 'resolution') return config.launch.resolution !== boot.defaultLaunch.resolution
  const def = definitions.get(key)
  if (def && !def.launchOnly) return isTitleModified(key)
  return isLaunchModified(key as keyof LaunchOptions)
}

function dlssFgStackState(): {
  checked: boolean
  dlssReady: boolean
  streamlineReady: boolean
  mfgReady: boolean
  missingIds: string[]
} {
  if (!runtimesChecked || packages.length === 0) {
    return { checked: false, dlssReady: false, streamlineReady: false, mfgReady: false, missingIds: [] }
  }
  const ok = (id: string) => {
    const p = packages.find(pkg => pkg.id === id)
    return !!p && p.status !== 'Missing'
  }
  const dlssReady = ok('dlss')
  const streamlineReady = ok('streamline')
  const mfgReady = ok('mfg')
  const missingIds: string[] = []
  if (!dlssReady) missingIds.push('dlss')
  if (!streamlineReady) missingIds.push('streamline')
  if (!mfgReady) missingIds.push('mfg')
  return { checked: true, dlssReady, streamlineReady, mfgReady, missingIds }
}

/** Contextual dimming rules inspired by Downhill Revived (`when` + `offHint`). */
function getFieldDimState(key: string): { disabled: boolean; offHint?: string } {
  const up = settingValue('upscaler')
  const fg = settingValue('frame_generation')
  const fgOff = fg === 'default' || fg === 'off'
  const gen = settingValue('frame_generator')

  if (key === 'upscaler_mode' || key === 'upscaler_sharpening') {
    if (up === 'off') return { disabled: true, offHint: t('settings.upscalerEnabledHint') }
  }
  if (key === 'dlssPreset' || key === 'ray_reconstruction' || key === 'rr_mode' || key === 'rr_preset' || key === 'dlssInt8') {
    if (up === 'off' || up === 'fsr' || up === 'xess' || up === 'dittosr') {
      return { disabled: true, offHint: t('settings.dlssOnlyHint') }
    }
  }
  if (key === 'frame_generator') {
    if (fgOff) return { disabled: true, offHint: t('settings.fgFirstHint') }
  }
  if (key === 'useMfgUnlocker') {
    if (fgOff) return { disabled: true, offHint: t('settings.mfgFgFirstHint') }
    if (gen !== 'default' && gen !== 'dlss') return { disabled: true, offHint: t('settings.mfgDlssOnlyHint') }
  }
  if (hdrSliderFields.includes(key) && settingValue('hdr') !== 'on') {
    return { disabled: true, offHint: t('settings.hdrEnabledHint') }
  }
  return { disabled: false }
}

/* ============================================================================
 * Notices & Instant Auto-Save Persistence
 * ============================================================================ */

function setNotice(text?: unknown, error = false, actions?: NoticeAction[]): void {
  notice = text === undefined || text === '' ? undefined : { text: String(text), error, actions }
  renderNotice()
}

function refineFailureNotice(raw: string): { text: string; actions: NoticeAction[] } {
  const isPagefileOom = /os error 1455|virtual memory \/ pagefile|paging file is too small/i.test(raw)
  const isGpuReset = /0x887a000[567]|gpu driver reset|device removed/i.test(raw)
  const isVramOrOom = !isPagefileOom && /0xc0000409|out of vram/i.test(raw)
  const isAccessViolation = /0xc0000005/i.test(raw)
  const isAssertion = /0x80000003/i.test(raw)
  const isCppException = /0xe06d7363/i.test(raw)
  const isUnsupportedGpu = /unsupported gpu \(exit 78\)|exit 78/i.test(raw)
  const missingFixes = setupChecks.filter(c => c.fix && c.id !== 'gpu' && c.id !== 'driver')
  const warnings = setupChecks.filter(c => (c.status === 'bad' || c.status === 'warn') && !c.fix)

  const actions: NoticeAction[] = []
  if (missingFixes.length > 0) {
    actions.push({ label: t('errors.applyFixes', { count: missingFixes.length }), action: 'setup-apply-all', primary: true })
    actions.push({ label: t('errors.openPcSetup'), action: 'notice-open-setup' })
  }

  if (isPagefileOom) {
    const pf = setupChecks.find(c => c.id === 'pagefile')
    if (pf?.fix) {
      return {
        text: t('errors.pagefileFixable'),
        actions: [
          { label: t('errors.setPagefileBtn'), action: 'setup-apply-all', primary: true },
          { label: t('errors.openPcSetup'), action: 'notice-open-setup' },
          { label: t('actions.openLogs'), action: 'open-logs' },
        ],
      }
    }
    const extra = pf?.status === 'warn' ? ` ${trExact(pf.detail)}` : ''
    return {
      text: t('errors.pagefileExhausted', { extra }),
      actions: [
        { label: t('errors.openPcSetup'), action: 'notice-open-setup' },
        { label: t('actions.openLogs'), action: 'open-logs' },
      ],
    }
  }

  if (isGpuReset || isVramOrOom) {
    const code = /0x887a0006/i.test(raw)
      ? '0x887A0006'
      : /0x887a0007/i.test(raw)
        ? '0x887A0007'
        : isVramOrOom
          ? '0xC0000409'
          : '0x887A0005'
    const prefix = `${isVramOrOom ? t('errors.outOfVramPrefix') : t('errors.gpuResetPrefix')} (${code})`

    if (missingFixes.length > 0) {
      const names = missingFixes.map(c => trExact(c.title)).join(', ')
      return {
        text: t('errors.fixesPendingBody', { prefix, count: missingFixes.length, names }),
        actions: [...actions, { label: t('actions.openLogs'), action: 'open-logs' }],
      }
    }

    // All PC Setup fixes are already applied — only suggest settings not yet lowered.
    const tips: string[] = []
    const tex = String(settingValue('texture_detail') ?? 'default').toLowerCase()
    if (tex === 'default' || tex === 'full' || tex === '0') tips.push(t('errors.tipLowerTex'))
    const fg = String(settingValue('frame_generation') ?? 'off').toLowerCase()
    if (fg !== 'off' && fg !== 'default' && fg !== '0') tips.push(t('errors.tipFgOff'))
    const requested = String(settingValue('upscaler_mode') ?? 'default').toLowerCase()
    const mode = requested === 'default' || requested === 'auto'
      ? defaultUpscalerMode(config.launch.console)
      : requested
    if (String(settingValue('upscaler') ?? 'default').toLowerCase() !== 'off' && ['native', 'ultra quality', 'quality'].includes(mode)) {
      tips.push(t('errors.tipUpscalerPerf'))
    }
    if (config.launch.console === 'series-x') {
      tips.push(t('errors.tipSeriesS'))
    }
    if (warnings.length > 0) {
      tips.push(t('errors.tipCheckWarn', { names: warnings.map(w => trExact(w.title)).join(', ') }))
    }
    tips.push(t('errors.tipCloseApps'))

    const nextStep = tips.length > 0 ? t('errors.reduceVramTips', { tips: tips.join('; ') }) : ''
    return {
      text: t('errors.checksPassTipsBody', { prefix, tips: nextStep }),
      actions: [
        { label: t('errors.openGraphics'), action: 'notice-open-graphics', primary: true },
        { label: t('actions.openLogs'), action: 'open-logs' },
      ],
    }
  }

  if (isUnsupportedGpu) {
    actions.push({ label: t('actions.openLogs'), action: 'open-logs' })
    return { text: t('errors.unsupportedGpuExit78'), actions }
  }

  if (isAccessViolation) {
    actions.push({ label: t('actions.openLogs'), action: 'open-logs' })
    if (/hang watchdog/i.test(raw)) return { text: t('errors.watchdogTimeout0005'), actions }
    if (/shader preparation crashed/i.test(raw)) return { text: t('errors.shaderPrepCrashed0005'), actions }
    if (/amd shader compiler|amdxc64/i.test(raw)) return { text: t('errors.amdShaderCrash0005'), actions }
    if (/frame gen|mfgunlocker|nvwgf2umx|sl\.interposer/i.test(raw)) return { text: t('errors.nvidiaFgCrash0005'), actions }
    if (/inside game code|larp-image/i.test(raw)) return { text: t('errors.gameCodeCrash0005'), actions }
    return { text: t('errors.genericCrash0005'), actions }
  }

  if (isAssertion) {
    if (/0x2279daa/i.test(raw)) {
      return {
        text: t('errors.streamingPauseAssert'),
        actions: [
          { label: t('errors.openPcSetup'), action: 'notice-open-setup', primary: true },
          { label: t('actions.openLogs'), action: 'open-logs' },
        ],
      }
    }
    actions.push({ label: t('actions.openLogs'), action: 'open-logs' })
    if (/series s does not support native|dlaa/i.test(raw)) return { text: t('errors.seriesSNativeAssert'), actions }
    if (/30-second hang watchdog/i.test(raw)) return { text: t('errors.watchdogAssert'), actions }
    if (/ttdb_graphics|appdata0\.rpf|truncated \.rpf/i.test(raw)) return { text: t('errors.missingCorruptFilesAssert'), actions }
    const offset = (raw.match(/\+0x[0-9a-f]+/i) ?? ['unknown'])[0]
    return { text: t('errors.genericAssert', { offset }), actions }
  }

  if (isCppException) {
    actions.push({ label: t('actions.openLogs'), action: 'open-logs' })
    return { text: t('errors.cppException0e06'), actions }
  }

  actions.push({ label: t('actions.openLogs'), action: 'open-logs' })
  return { text: raw, actions }
}

function renderNotice(): void {
  const host = el('notice')
  if (!host) return
  if (!notice) {
    host.hidden = true
    return
  }
  host.hidden = false
  host.classList.toggle('error', notice.error)
  host.setAttribute('role', notice.error ? 'alert' : 'status')
  const actionsHtml = notice.actions?.length
    ? `<div class="notice-actions">${notice.actions
        .map(a => `<button type="button" class="btn sm${a.primary ? ' primary' : ''}" data-action="${esc(a.action)}"><span>${esc(a.label)}</span></button>`)
        .join('')}</div>`
    : ''
  host.innerHTML = `<div class="notice-body"><span>${esc(notice.text)}</span>${actionsHtml}</div>
    <button type="button" class="notice-close" data-action="dismiss-notice" aria-label="${esc(t('actions.dismissNotice'))}">${icons.close}</button>`
}

function flashSaved(label: string): void {
  saveFlashText = label
  window.clearTimeout(saveFlashTimer)
  updateSyncPill()
  saveFlashTimer = window.setTimeout(() => {
    saveFlashText = ''
    updateSyncPill()
  }, 2400)
}

function updateSyncPill(): void {
  const pill = el('settings-sync-pill')
  if (!pill) return
  if (savingCount > 0) {
    pill.classList.add('is-busy')
    pill.innerHTML = `<span class="dot live"></span><span>${esc(t('status.saving'))}</span>`
  } else if (saveFlashText) {
    pill.classList.remove('is-busy')
    pill.innerHTML = `<span class="dot ok"></span><span>${esc(saveFlashText)}</span>`
  } else {
    pill.classList.remove('is-busy')
    pill.innerHTML = `<span class="dot ok"></span><span>${esc(t('status.autoSaved'))}</span>`
  }
  pill.classList.toggle('is-flash', savingCount === 0 && !!saveFlashText)
  pill.title = t('status.changesSaveAuto')
}

function saveConfig(flashLabel?: string): Promise<void> {
  const snapshot = structuredClone(config)
  savingCount++
  updateSyncPill()
  const write = configQueue.then(() => invoke<void>('save_config', { config: snapshot }))
  configQueue = write
    .then(() => {
      if (flashLabel) flashSaved(t('status.savedPrefix', { label: flashLabel }))
    })
    .catch(error => setNotice(error, true))
    .finally(() => {
      savingCount = Math.max(0, savingCount - 1)
      updateSyncPill()
    })
  return write
}

function flushSettingWrites(flashLabel?: string): Promise<void> {
  window.clearTimeout(settingFlushTimer)
  settingFlushTimer = undefined
  const batch = { ...pendingSettingWrites }
  const keys = Object.keys(batch)
  if (!keys.length) return settingsQueue
  pendingSettingWrites = {}

  if (!config.paths.dataDir) {
    setNotice(t('settings.missingDataDir'), true)
    return Promise.resolve()
  }

  savingCount++
  settingsRequest++
  updateSyncPill()
  const dataDir = config.paths.dataDir
  const write = settingsQueue.then(() => invoke<Values>('save_settings', { dataDir, changes: batch }))
  settingsQueue = write
    .then(result => {
      values = result
      if (flashLabel) flashSaved(t('status.savedPrefix', { label: flashLabel }))
    })
    .catch(error => {
      setNotice(error, true)
      void refreshSettings()
    })
    .finally(() => {
      savingCount = Math.max(0, savingCount - 1)
      updateSyncPill()
    })
  return settingsQueue
}

function saveTitleSetting(key: string, nextValue: string, label?: string, debounceMs = 0): void {
  if (nextValue === 'default') delete values[key]
  else values[key] = nextValue
  pendingSettingWrites[key] = nextValue
  let configDirty = false
  if (!NON_TUNE_SETTING_KEYS.has(key) && config.autoTuneMode !== 'custom') {
    config.autoTuneMode = 'custom'
    configDirty = true
  }

  // Clamp 3x/4x down to 2x and keep MFG-Unlocker enabled only for RTX 40 3x/4x.
  if (key === 'frame_generator' || key === 'frame_generation') {
    if (key === 'frame_generator' && (nextValue === 'fsr' || nextValue === 'ditto' || (nextValue === 'xess' && !isIntelGpu()))) {
      const fg = settingValue('frame_generation')
      if (fg === '3x' || fg === '4x') {
        values.frame_generation = '2x'
        pendingSettingWrites.frame_generation = '2x'
      }
    }
    const effectiveGen = key === 'frame_generator' ? nextValue : settingValue('frame_generator')
    const effectiveFg = key === 'frame_generation' ? nextValue : settingValue('frame_generation')
    const wantsUnlocker =
      (effectiveFg === '3x' || effectiveFg === '4x') &&
      hardwareProfile?.tier === 'rtx40' &&
      (effectiveGen === 'default' || effectiveGen === 'dlss')
    if (Boolean(config.launch.useMfgUnlocker) !== wantsUnlocker) {
      config.launch.useMfgUnlocker = wantsUnlocker
      configDirty = true
    }
  }

  if (configDirty) {
    void saveConfig()
  }
  if (key === 'upscaler') {
    dropNativeOnSeriesS()
  }

  const readable = label ?? trExact(definitions.get(key)?.label ?? key)
  const valLabel = nextValue === 'default' ? t('settings.auto') : formatChoiceLabel(nextValue)
  const flashMsg = `${readable}: ${valLabel}`

  if (debounceMs > 0) {
    window.clearTimeout(settingFlushTimer)
    settingFlushTimer = window.setTimeout(() => {
      void flushSettingWrites(flashMsg)
    }, debounceMs)
  } else {
    void flushSettingWrites(flashMsg)
  }
}

/* ============================================================================
 * Live Process Log Parsing (FPS & Shader Prep Counters)
 * ============================================================================ */

function resetLiveMetrics(kind: ProcessKind): void {
  telemetry = { startedAt: Date.now(), fps: null, frameMs: null }
  if (kind === 'shaders') {
    shaderStats = { translated: null, total: null, cached: null, pipelines: null, pipelinesTotal: null }
    shaderPipelineSum = 0
  }
}

function ingestLogMetrics(line: LogLine): void {
  const text = line.text
  if (process?.active && process.kind === 'play') {
    const fpsMatch = text.match(/\b(\d+(?:\.\d+)?)\s*fps(?:,\s*(\d+(?:\.\d+)?)\s*ms\/frame)?/i)
    if (fpsMatch) {
      const fps = Number.parseFloat(fpsMatch[1])
      if (Number.isFinite(fps)) telemetry.fps = fps
      if (fpsMatch[2]) {
        const ms = Number.parseFloat(fpsMatch[2])
        if (Number.isFinite(ms)) telemetry.frameMs = ms
      }
      updateHeroLiveReadout()
      updateTopbarLiveChip()
    }
  }

  if (process?.active && process.kind === 'shaders') {
    let changed = false
    const prog = text.match(/PROGRESS\s+(\d+)\/(\d+)/i)
    if (prog) {
      shaderStats.translated = Number.parseInt(prog[1], 10)
      shaderStats.total = Number.parseInt(prog[2], 10)
      changed = true
    }
    const progs = text.match(/programs\s+(\d+)\s+translated\s+of\s+(\d+)/i)
    if (progs) {
      shaderStats.translated = Number.parseInt(progs[1], 10)
      shaderStats.total = Number.parseInt(progs[2], 10)
      changed = true
    }
    const cachedKv = text.match(/(?:cached|cache\s*hits?)[=:\s]+(\d+)/i)
    if (cachedKv) {
      shaderStats.cached = Number.parseInt(cachedKv[1], 10)
      changed = true
    } else {
      const dups = text.match(/containers\s+\d+\s+\((\d+)\s+duplicates?\s+skipped\)/i)
      if (dups) {
        shaderStats.cached = Number.parseInt(dups[1], 10)
        changed = true
      }
    }
    const pipeKv = text.match(/pipelines[=:\s]+(\d+)/i)
    if (pipeKv) {
      shaderStats.pipelines = Number.parseInt(pipeKv[1], 10)
      changed = true
    } else {
      const precompileProg = text.match(/precompile:\s*(\d+)\/(\d+)\s+compiled\b/i)
      if (precompileProg) {
        shaderStats.pipelines = Number.parseInt(precompileProg[1], 10)
        shaderStats.pipelinesTotal = Number.parseInt(precompileProg[2], 10)
        changed = true
      } else {
        const precompilePlan = text.match(/precompile:\s*\d+\s+recipes listed,\s*\d+\s+chosen,\s*\d+\s+already compiled,\s*(\d+)\s+to compile\b/i)
        if (precompilePlan) {
          const toCompile = Number.parseInt(precompilePlan[1], 10)
          if (toCompile > 0) {
            shaderStats.pipelines = 0
            shaderStats.pipelinesTotal = toCompile
            changed = true
          }
        } else {
          const dxilPipe = text.match(/(\d+)\s+pipelines\b/i)
          if (dxilPipe) {
            shaderPipelineSum += Number.parseInt(dxilPipe[1], 10)
            shaderStats.pipelines = shaderPipelineSum
            changed = true
          }
        }
      }
    }
    if (changed) updateHeroShaderDock()
  }
}

/* ============================================================================
 * Chrome, Navigation & Live Indicator Updates
 * ============================================================================ */

function getPageTitleHtml(): string {
  if (tab === 'Setup') return t('titles.setup')
  if (tab !== 'Play') return esc(t('nav.' + tab))
  if (process?.active && process.kind === 'play') return t('titles.playing')
  if (process?.active && process.kind === 'shaders') return t('titles.shaders')
  if (!ready) return t('titles.firstRun')
  return t('titles.readyTitle')
}

function getTopbarSubtitle(): string {
  switch (tab) {
    case 'Play':
      return ready ? t('titles.subPlayReady') : t('titles.subPlayFirstRun')
    case 'Setup':
      return t('titles.subSetup')
    case 'Settings':
      return t('titles.subSettings')
    case 'Runtimes': {
      const core = corePackages()
      const verified = core.filter(p => p.status === 'Verified').length
      return runtimesChecked
        ? t('titles.subRuntimesVerified', { verified, total: core.length })
        : t('titles.subRuntimesDefault')
    }
    case 'Mods':
      return t('titles.subMods')
    case 'Console':
      return t('titles.subConsole', { count: logLines.length.toLocaleString() })
  }
}

function corePackages(): Package[] {
  return packages.filter(p => !p.optional)
}

function areRuntimesReady(): boolean {
  const core = corePackages()
  return runtimesChecked && core.length > 0 && core.every(p => p.status === 'Verified')
}

function isPlayingGameNow(): boolean {
  return (!!process?.active && process.kind === 'play') || (starting && launchingKind === 'play')
}

function localizeProcessMessage(status: ProcessStatus): string {
  const code = status.code
  if (code && code !== 'failed') {
    const kindLabel =
      status.kind === 'play'
        ? t('process.kindPlay')
        : status.kind === 'shaders'
          ? t('process.kindShaders')
          : t('process.kindProfile')
    const key = `process.${code}`
    const localized = t(key, { label: kindLabel })
    if (localized !== key) return localized
  }
  return status.message ? trExact(status.message) : ''
}

function shaderReasonSummary(reason: ShaderPrepStatus['reason']): string {
  switch (reason) {
    case 'gpu_changed':
      return t('play.shaderReasonGpu')
    case 'driver_changed':
      return t('play.shaderReasonDriver')
    case 'engine_updated':
      return t('play.shaderReasonEngine')
    case 'shader_replace_changed':
      return t('play.shaderReasonPacks')
    case 'game_changed':
      return t('play.shaderReasonGame')
    case 'cache_empty':
      return t('play.shaderReasonEmpty')
    case 'cache_dir_changed':
      return t('play.shaderReasonCacheDir')
    default:
      return t('play.shaderReasonNever')
  }
}

function getPlayGateState(): {
  canLaunchPlay: boolean
  canStopActive: boolean
  activeKind: ProcessKind | null
  reason: PlayGateReason
  statusText: string
  buttonLabel: string
  heroTitle: string
  heroSub: string
  dotClass: 'live' | 'ok' | 'warn' | 'danger'
} {
  const isRunning = !!process?.active
  const runtimesReady = areRuntimesReady()
  if (isRunning && process?.kind === 'play') {
    const elapsed = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
    return {
      canLaunchPlay: false,
      canStopActive: !stopping,
      activeKind: 'play',
      reason: 'playing',
      statusText: stopping ? t('actions.stopping') : t('status.running', { elapsed }),
      buttonLabel: stopping ? t('actions.stopping') : t('actions.stop'),
      heroTitle: t('play.heroRunningTitle'),
      heroSub: t('play.heroRunningSub'),
      dotClass: stopping ? 'warn' : 'live',
    }
  }
  if (isRunning && process?.kind === 'shaders') {
    return {
      canLaunchPlay: false,
      canStopActive: !stopping,
      activeKind: 'shaders',
      reason: 'shaders_compiling',
      statusText: stopping ? t('actions.canceling') : t('status.shaders', { pct: '' }),
      buttonLabel: stopping ? t('actions.canceling') : t('play.shaderBlockedBtn'),
      heroTitle: t('play.heroShadersTitle'),
      heroSub: t('play.heroShadersSub'),
      dotClass: stopping ? 'warn' : 'live',
    }
  }
  if (isRunning && process?.kind === 'profile') {
    return {
      canLaunchPlay: false,
      canStopActive: !stopping,
      activeKind: 'profile',
      reason: 'profile_running',
      statusText: stopping ? t('actions.stopping') : t('status.nvProfile'),
      buttonLabel: t('play.prepLockedBtn'),
      heroTitle: t('play.heroProfileTitle'),
      heroSub: t('play.heroProfileSub'),
      dotClass: 'live',
    }
  }
  if (starting && launchingKind === 'play') {
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason: 'playing',
      statusText: t('actions.starting'),
      buttonLabel: t('actions.starting'),
      heroTitle: t('play.heroTitle'),
      heroSub: t('play.heroSub'),
      dotClass: 'live',
    }
  }
  if (starting && launchingKind === 'shaders') {
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason: 'shaders_compiling',
      statusText: t('actions.starting'),
      buttonLabel: t('play.shaderBlockedBtn'),
      heroTitle: t('play.heroShadersTitle'),
      heroSub: t('play.heroShadersSub'),
      dotClass: 'live',
    }
  }
  if (!ready) {
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason: 'missing_paths',
      statusText: t('status.setupRequired'),
      buttonLabel: t('actions.play'),
      heroTitle: t('play.heroTitle'),
      heroSub: t('play.heroSub'),
      dotClass: 'warn',
    }
  }
  if (!activationStatus.valid) {
    const mismatch = activationStatus.reason === 'pc_mismatch'
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason: mismatch ? 'activation_pc_mismatch' : 'activation_required',
      statusText: mismatch ? t('play.activationMismatchBtn') : t('play.activationBlockedBtn'),
      buttonLabel: mismatch ? t('play.activationMismatchBtn') : t('play.activationBlockedBtn'),
      heroTitle: mismatch ? t('play.activationMismatchTitle') : t('play.activationNeededTitle'),
      heroSub: mismatch ? t('play.activationMismatchSub') : t('play.activationNeededSub'),
      dotClass: 'danger',
    }
  }
  if (runtimeBusy || !runtimesChecked) {
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason: 'runtimes_installing',
      statusText: t('status.installing'),
      buttonLabel: t('play.prepLockedBtn'),
      heroTitle: t('play.heroTitle'),
      heroSub: t('play.heroSub'),
      dotClass: 'live',
    }
  }
  if (!runtimesReady) {
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason: 'runtimes_missing',
      statusText: t('status.setupRequired'),
      buttonLabel: t('play.prepLockedBtn'),
      heroTitle: t('play.heroTitle'),
      heroSub: t('play.heroSub'),
      dotClass: 'warn',
    }
  }
  if (arabicBusy) {
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason: 'arabic_installing',
      statusText: t('play.arabicInstallingSimple'),
      buttonLabel: t('play.prepLockedBtn'),
      heroTitle: t('play.heroTitle'),
      heroSub: t('play.heroSub'),
      dotClass: 'live',
    }
  }
  if (!shaderPrepChecked) {
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason: 'shaders_checking',
      statusText: t('actions.checking'),
      buttonLabel: t('play.prepLockedBtn'),
      heroTitle: t('play.heroLockedShadersTitle'),
      heroSub: t('play.heroLockedShadersSub'),
      dotClass: 'live',
    }
  }
  if (!shaderPrep.verified) {
    if (shaderPrep.spaceOk === false) {
      const drive = shaderPrep.spaceDrive ?? 'C:'
      const free = formatGbShort(shaderPrep.spaceFreeBytes ?? 0)
      const required = formatGbShort(shaderPrep.spaceRequiredBytes ?? 0)
      const shortage = formatGbShort(shaderPrep.spaceShortageBytes ?? 0)
      return {
        canLaunchPlay: false,
        canStopActive: false,
        activeKind: null,
        reason: 'shaders_low_space',
        statusText: t('play.shaderGateLowSpaceTitle'),
        buttonLabel: t('play.shaderCheckSpaceBtn'),
        heroTitle: t('play.shaderGateLowSpaceTitle'),
        heroSub: t('play.shaderGateLowSpaceDesc', { drive, free, required, shortage }),
        dotClass: 'danger',
      }
    }
    const failedShaderRun =
      !!process &&
      !process.active &&
      process.kind === 'shaders' &&
      (process.failed ||
        process.code === 'shaders_empty_cache' ||
        process.code === 'shaders_compat_finished' ||
        process.code === 'shaders_receipt_failed')
    const reason: PlayGateReason = shaderUserCanceled
      ? 'shaders_canceled'
      : failedShaderRun
        ? 'shaders_failed'
        : 'shaders_needed'
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason,
      statusText: reason === 'shaders_failed' ? t('status.lastRunFailed') : t('play.heroLockedShadersTitle'),
      buttonLabel: t('play.shaderBlockedResumeBtn'),
      heroTitle: t('play.heroLockedShadersTitle'),
      heroSub: t('play.heroLockedShadersSub'),
      dotClass: reason === 'shaders_failed' ? 'danger' : 'warn',
    }
  }
  return {
    canLaunchPlay: !updateInstalling,
    canStopActive: false,
    activeKind: null,
    reason: 'ready',
    statusText: process?.failed ? t('status.lastRunFailed') : t('status.ready'),
    buttonLabel: t('actions.play'),
    heroTitle: t('play.heroTitle'),
    heroSub: t('play.heroSub'),
    dotClass: process?.failed ? 'danger' : 'ok',
  }
}

function updateTitlebarRollbackUi(): void {
  const btn = el<HTMLButtonElement>('titlebar-rollback-btn')
  if (!btn) return
  if (!previousUpdateStatus?.available) {
    btn.hidden = true
    btn.disabled = true
    btn.classList.remove('is-busy')
    return
  }
  const version = previousUpdateStatus.previousVersion
  const label = previousRollbackBusy
    ? t('updates.titlebarRollbackBusy', { version })
    : t('updates.titlebarRollbackBtn', { version })
  const tip = t('updates.titlebarRollbackTip', { version })
  const stateKey = `${previousRollbackBusy ? '1' : '0'}|${version}|${label}`
  if (btn.dataset.stateKey !== stateKey) {
    btn.dataset.stateKey = stateKey
    btn.innerHTML = `${icons.revert}<span>${esc(label)}</span>`
  }
  btn.hidden = false
  btn.title = tip
  btn.setAttribute('aria-label', tip)
  btn.classList.toggle('is-busy', previousRollbackBusy)
  btn.disabled =
    previousRollbackBusy || isBusyProcess() || runtimeBusy || updateInstalling || classicRollbackBusy
}

function updateAudioButtonUi(): void {
  const btn = el<HTMLButtonElement>('titlebar-audio-btn')
  if (!btn) return
  btn.innerHTML = audioMuted ? icons.volumeOff : icons.volumeOn
  btn.classList.toggle('is-muted', audioMuted)
  const label = audioMuted ? t('audio.unmute') : t('audio.mute')
  btn.title = label
  btn.setAttribute('aria-label', label)
  btn.setAttribute('aria-pressed', String(audioMuted))
}

function fadeStopHypeAudio(durationMs = 350): void {
  window.clearInterval(hypeFadeTimer)
  hypeFadeTimer = undefined
  const audio = hypeAudio
  if (!audio || audio.paused) return
  if (durationMs <= 0) {
    audio.pause()
    audio.currentTime = 0
    return
  }
  const startVol = audio.volume
  const steps = 10
  let step = 0
  hypeFadeTimer = window.setInterval(() => {
    step++
    if (!hypeAudio || step >= steps) {
      window.clearInterval(hypeFadeTimer)
      hypeFadeTimer = undefined
      if (hypeAudio) {
        hypeAudio.pause()
        hypeAudio.currentTime = 0
      }
      return
    }
    hypeAudio.volume = Math.max(0, startVol * (1 - step / steps))
  }, Math.max(20, Math.round(durationMs / steps)))
}

function startHypeAudioOnce(): void {
  if (audioMuted || hypePlayed || isPlayingGameNow()) return
  if (!hypeAudio) {
    hypeAudio = new Audio(themeHypeUrl)
    hypeAudio.preload = 'auto'
    hypeAudio.loop = false
  }
  const TARGET_VOL = 0.26
  hypeAudio.volume = 0
  const fadeUp = () => {
    window.clearInterval(hypeFadeTimer)
    let step = 0
    hypeFadeTimer = window.setInterval(() => {
      step++
      if (!hypeAudio || audioMuted || hypeAudio.paused) {
        window.clearInterval(hypeFadeTimer)
        hypeFadeTimer = undefined
        return
      }
      hypeAudio.volume = Math.min(TARGET_VOL, (TARGET_VOL * step) / 10)
      if (step >= 10) {
        window.clearInterval(hypeFadeTimer)
        hypeFadeTimer = undefined
      }
    }, 55)
  }
  void hypeAudio
    .play()
    .then(() => {
      hypePlayed = true
      fadeUp()
    })
    .catch(() => {
      const resumeOnInput = () => {
        window.removeEventListener('pointerdown', resumeOnInput, true)
        window.removeEventListener('keydown', resumeOnInput, true)
        if (!audioMuted && !hypePlayed && !isPlayingGameNow() && hypeAudio) {
          hypeAudio.volume = 0
          void hypeAudio.play().then(() => {
            hypePlayed = true
            fadeUp()
          }).catch(() => {})
        }
      }
      window.addEventListener('pointerdown', resumeOnInput, true)
      window.addEventListener('keydown', resumeOnInput, true)
    })
}

async function toggleAudioMuted(): Promise<void> {
  const next = !audioMuted
  audioMuted = next
  updateAudioButtonUi()
  if (next) {
    fadeStopHypeAudio(240)
  } else if (!hypePlayed && !isPlayingGameNow()) {
    startHypeAudioOnce()
  }
  try {
    await invoke<boolean>('set_audio_muted', { muted: next })
  } catch {}
}

function updateTopbarLiveChip(): void {
  const chip = el('topbar-live-chip')
  if (!chip) return
  if (process?.active) {
    chip.hidden = false
    const label = el('topbar-live-label')
    if (label) {
      if (process.kind === 'play') {
        const elapsed = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
        const fpsPart = telemetry.fps != null ? ` · ${telemetry.fps.toFixed(0)} FPS` : ''
        label.textContent = `${t('status.running', { elapsed })}${fpsPart}`
      } else if (process.kind === 'shaders') {
        const { pct, inPipelines, inFinalizing } = resolveShaderDockProgress()
        const pctPart = pct != null ? ` ${pct}%` : ''
        label.textContent = inFinalizing
          ? t('status.pipelinesFinalizing')
          : inPipelines
            ? t('status.pipelines', { pct: pctPart })
            : t('status.shaders', { pct: pctPart })
      } else {
        label.textContent = t('status.nvProfile')
      }
    }
  } else if (runtimeBusy) {
    chip.hidden = false
    const label = el('topbar-live-label')
    if (label) label.textContent = runtimeProgress?.message ? `${t('status.installing')} · ${trExact(runtimeProgress.message)}` : t('status.installing')
  } else {
    chip.hidden = true
  }
}

function updateChrome(): void {
  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-tab]')) {
    const selected = btn.dataset.tab === tab
    btn.setAttribute('aria-selected', String(selected))
    btn.tabIndex = selected ? 0 : -1
  }

  const runtimesBadge = el('nav-badge-runtimes')
  if (runtimesBadge) {
    const core = corePackages()
    const missing = core.filter(p => p.status !== 'Verified').length
    if (!runtimesChecked || core.length === 0 || missing === 0) {
      runtimesBadge.hidden = true
    } else {
      runtimesBadge.hidden = false
      runtimesBadge.textContent = String(missing)
    }
  }

  const consoleDot = el('nav-dot-console')
  if (consoleDot) consoleDot.hidden = !process?.active

  const statusDot = el('rail-status-dot')
  const statusText = el('rail-status-text')
  if (statusDot && statusText) {
    statusDot.className = 'dot'
    if (stopping) {
      statusDot.classList.add('warn')
      statusText.textContent = t('actions.stopping')
    } else if (process?.active) {
      statusDot.classList.add('live')
      if (process.kind === 'play') {
        const elapsed = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
        statusText.textContent = t('status.running', { elapsed })
      } else if (process.kind === 'shaders') {
        const { pct, inPipelines, inFinalizing } = resolveShaderDockProgress()
        const pctPart = pct != null ? ` · ${pct}%` : ''
        statusText.textContent = inFinalizing
          ? t('status.pipelinesFinalizing')
          : inPipelines
            ? t('status.pipelines', { pct: pctPart })
            : t('status.shaders', { pct: pctPart })
      } else {
        statusText.textContent = t('status.nvProfile')
      }
    } else if (starting) {
      statusDot.classList.add('live')
      statusText.textContent = t('actions.starting')
    } else if (updateInstalling) {
      statusDot.classList.add('live')
      statusText.textContent = t('actions.updating')
    } else if (runtimeBusy) {
      statusDot.classList.add('live')
      statusText.textContent = t('status.installing')
    } else if (process?.failed) {
      statusDot.classList.add('danger')
      statusText.textContent = t('status.lastRunFailed')
    } else if (ready && !activationStatus.valid) {
      statusDot.classList.add('danger')
      statusText.textContent =
        activationStatus.reason === 'pc_mismatch' ? t('play.activationMismatchBtn') : t('play.activationBlockedBtn')
    } else if (ready) {
      statusDot.classList.add('ok')
      statusText.textContent = t('status.ready')
    } else {
      statusDot.classList.add('warn')
      statusText.textContent = t('status.setupRequired')
    }
  }

  const titleEl = el('topbar-title')
  const metaEl = el('topbar-meta')
  if (titleEl) titleEl.innerHTML = getPageTitleHtml()
  if (metaEl) metaEl.textContent = getTopbarSubtitle()
  updateTopbarLiveChip()

  const gate = getPlayGateState()
  const quickLaunch = el<HTMLButtonElement>('topbar-launch')
  if (quickLaunch) {
    const isPlaying = !!process?.active && process.kind === 'play'
    const icon = isPlaying ? icons.stop : icons.play
    const stateKey = `${isPlaying ? '1' : '0'}|${gate.buttonLabel}`
    if (quickLaunch.dataset.stateKey !== stateKey) {
      quickLaunch.dataset.stateKey = stateKey
      quickLaunch.innerHTML = `${icon}<span>${esc(gate.buttonLabel)}</span>`
    }
    quickLaunch.classList.toggle('is-running', isPlaying)
    quickLaunch.hidden = tab === 'Play' && ready
    quickLaunch.disabled = isPlaying ? !gate.canStopActive : !gate.canLaunchPlay
    quickLaunch.title = !ready ? t('actions.finishSetupFirst') : ''
  }

  updateHeroButtons()
  updateHeroShaderDock()
  updateSyncPill()
  updateSetupBadge()
  updateTitlebarRollbackUi()
  drawUpdateUi()

  const footShaders = document.querySelector<HTMLButtonElement>('.actionbar [data-process="shaders"]')
  if (footShaders) footShaders.hidden = config.simpleMode || (tab === 'Play' && ready)

  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-process]')) {
    const kind = btn.dataset.process
    btn.disabled =
      isBusyProcess() ||
      runtimeBusy ||
      updateInstalling ||
      !config.paths.larpExe ||
      (kind === 'shaders' && !ready) ||
      (kind === 'profile' && !isNvidiaGpu())
  }
  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-runtime]')) {
    btn.disabled = isBusyProcess() || runtimeBusy || updateInstalling || btn.dataset.unavailable === 'true'
  }
  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-action="install-dlss-fg"]')) {
    btn.disabled = isBusyProcess() || runtimeBusy || updateInstalling || !config.paths.larpExe
  }
}

/* ============================================================================
 * Shared Control Renderers (Clean Flat Hairline Rows)
 * ============================================================================ */

function formatChoiceLabel(value: string): string {
  if (TITLE_CASE[value]) return trExact(TITLE_CASE[value])
  if (/^\d+x\d+$/.test(value)) return value.replace('x', '×')
  const raw = value.charAt(0).toUpperCase() + value.slice(1)
  return trExact(raw)
}

function renderSegmentedHtml(
  kind: 'setting' | 'option',
  key: string,
  current: string,
  options: SegmentedOption[],
  disabled = false,
  ariaLabel?: string,
): string {
  const groupLabel = ariaLabel ?? trExact(definitions.get(key)?.label ?? key)
  return `<div class="segmented" role="group" aria-label="${esc(groupLabel)}">${options
    .map(opt => {
      const pressed = opt.matches ? opt.matches.includes(current) : current === opt.value
      const isDisabled = disabled || Boolean(opt.disabled)
      const titleAttr = opt.title ? ` title="${esc(opt.title)}"` : ''
      return `<button type="button" class="seg-btn" data-seg-kind="${kind}" data-seg-key="${esc(key)}" data-seg-value="${esc(opt.value)}" aria-pressed="${pressed}"${titleAttr}${isDisabled ? ' disabled' : ''}>${esc(trExact(opt.label))}</button>`
    })
    .join('')}</div>`
}

function formatSliderReadout(
  key: string,
  val: string,
): { text: string; isDefault: boolean; index: number; min: number; max: number; pct: number } {
  if (key === 'first_person_fov') {
    return fovSlider(definitions.get(key)?.choices ?? [], val, t('settings.auto'))
  }
  if (hdrSliderFields.includes(key)) {
    const def = definitions.get(key)
    const nits = key === 'hdr_peak_brightness' || key === 'hdr_paper_white'
    const format = (choice: string) => (nits ? t('settings.nitsValue', { value: choice }) : choice)
    const defaultLabel = def?.defaultDetail ? `${t('settings.auto')} (${format(def.defaultDetail)})` : t('settings.auto')
    return fovSlider(def?.choices ?? [], val, defaultLabel, format)
  }
  if (key === 'upscaler_sharpening') {
    const steps = ['off', '0.1', '0.2', '0.3', '0.4', '0.5', '0.6', '0.7', '0.8', '0.9', '1']
    if (val === 'default') return { text: `${t('settings.auto')} (0.2)`, isDefault: true, index: 2, min: 0, max: 10, pct: 20 }
    if (val === 'off') return { text: t('settings.off'), isDefault: false, index: 0, min: 0, max: 10, pct: 0 }
    const idx = Math.max(0, steps.indexOf(val))
    const numeric = Number.parseFloat(val)
    return {
      text: Number.isFinite(numeric) ? numeric.toFixed(1) : val,
      isDefault: false,
      index: idx,
      min: 0,
      max: 10,
      pct: (idx / 10) * 100,
    }
  }
  if (val === 'default') {
    return { text: `${t('settings.auto')} (2.40)`, isDefault: true, index: 15, min: 0, max: 30, pct: 50 }
  }
  const num = Number.parseInt(val, 10)
  const clamped = Number.isFinite(num) ? Math.min(30, Math.max(0, num)) : 15
  const gammaVal = (clamped * 0.0533 + 1.6).toFixed(2)
  return {
    text: `${clamped} · ${gammaVal}γ`,
    isDefault: false,
    index: clamped,
    min: 0,
    max: 30,
    pct: (clamped / 30) * 100,
  }
}

function renderResolutionSelectHtml(id: string): string {
  const resDef = definitions.get('resolution')
  const choices = resDef?.choices ?? ['1280x720', '1600x900', '1920x1080', '2560x1440', '3840x2160']
  const current = config.launch.resolution
  const maxW = hardware?.monitorMaxWidth ?? 0
  const maxH = hardware?.monitorMaxHeight ?? 0
  const hasLimit = maxW > 0 && maxH > 0
  const alwaysAllowed: Record<string, true> = {
    default: true,
    '1280x720': true,
    '1600x900': true,
    '1920x1080': true,
  }
  const isAboveMonitor = (res: string): boolean => {
    if (!hasLimit || alwaysAllowed[res]) return false
    const match = /^(\d+)x(\d+)$/.exec(res)
    if (!match) return false
    return Number(match[1]) > maxW || Number(match[2]) > maxH
  }
  const filtered = choices.filter(c => c === current || !isAboveMonitor(c))
  if (current && current !== 'default' && !filtered.includes(current)) {
    filtered.push(current)
  }
  const opts: [string, string][] = [
    ['default', t('settings.autoDesktop')],
    ...filtered.map(c => [c, formatChoiceLabel(c)] as [string, string]),
  ]
  return `
    <div class="select-wrap">
      <select id="${id}" class="select-native" data-option="resolution">
        ${opts.map(([v, l]) => `<option value="${esc(v)}"${current === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
      </select>
      <span class="select-chevron">${icons.chevron}</span>
    </div>`
}

/** Native / DLAA runs on Series X and on Series S up to 2560x1440 with NVIDIA DLSS. */
function isSeriesS(): boolean {
  return config.launch.console === 'series-s'
}

/** A setting's choices as this console and display profile can take them. */
function choicesFor(key: string, choices: string[]): string[] {
  if (key !== 'upscaler_mode') return choices
  return allowsNative(config.launch.console, config.launch.resolution, settingValue('upscaler'), isNvidiaGpu())
    ? choices
    : choices.filter(c => c !== 'native')
}

/** Clamp Native / DLAA to Quality when the current profile or output resolution disallows it. */
function dropNativeOnSeriesS(): void {
  if (
    settingValue('upscaler_mode') === 'native' &&
    !allowsNative(config.launch.console, config.launch.resolution, settingValue('upscaler'), isNvidiaGpu())
  ) {
    saveTitleSetting('upscaler_mode', 'quality', trExact('Upscaler mode'))
  }
}

function renderUpscalerModeSelectHtml(id: string, disabled = false): string {
  const def = definitions.get('upscaler_mode')
  const choices = choicesFor('upscaler_mode', def?.choices ?? ['native', 'ultra quality', 'quality', 'balanced', 'performance', 'ultra performance'])
  const current = settingValue('upscaler_mode')
  const { console: profile, resolution } = config.launch
  const backend = settingValue('upscaler')
  const opts: [string, string][] = ['default', ...choices].map(mode => {
    const size = renderDimensions(profile, resolution, mode, backend, isNvidiaGpu())
    const label =
      mode === 'default'
        ? size
          ? `${t('settings.auto')} (${formatChoiceLabel(defaultUpscalerMode(profile))})`
          : t('settings.auto')
        : formatChoiceLabel(mode)
    return [mode, size ? `${label} · \u2066${size}\u2069` : label]
  })
  return `
    <div class="select-wrap">
      <select id="${id}" class="select-native" data-setting="upscaler_mode"${disabled ? ' disabled' : ''}>
        ${opts.map(([v, l]) => `<option value="${esc(v)}"${current === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
      </select>
      <span class="select-chevron">${icons.chevron}</span>
    </div>`
}

/* ============================================================================
 * PLAY VIEW (First-Run 2-Step Setup OR Ready Quick-Launch + Quick Graphics)
 * ============================================================================ */

function updateHeroButtons(): void {
  const gate = getPlayGateState()
  const isPlaying = !!process?.active && process.kind === 'play'
  const heroLaunch = el<HTMLButtonElement>('hero-launch')
  if (heroLaunch) {
    const icon = isPlaying ? icons.stop : icons.play
    const stateKey = `${isPlaying ? '1' : '0'}|${gate.buttonLabel}`
    if (heroLaunch.dataset.stateKey !== stateKey) {
      heroLaunch.dataset.stateKey = stateKey
      heroLaunch.innerHTML = `${icon}<span>${esc(gate.buttonLabel)}</span>`
    }
    heroLaunch.classList.toggle('is-running', isPlaying)
    heroLaunch.disabled = isPlaying ? !gate.canStopActive : !gate.canLaunchPlay
  }

  const pill = el('hero-status-pill')
  if (pill) {
    pill.innerHTML = `<span class="dot ${gate.dotClass}"></span><span>${esc(gate.statusText)}</span>`
  }

  const title = el('hero-title')
  const sub = el('hero-sub')
  if (title) title.textContent = gate.heroTitle
  if (sub) sub.textContent = gate.heroSub

  updateHeroLiveReadout()
}

function updateHeroLiveReadout(): void {
  const box = el('hero-telemetry')
  if (!box) return
  const show = !!process?.active && process.kind === 'play'
  box.hidden = !show
  if (!show) return

  const elapsedEl = el('telemetry-elapsed')
  const fpsEl = el('telemetry-fps')
  const msEl = el('telemetry-ms')
  if (elapsedEl) {
    elapsedEl.textContent = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
  }
  if (fpsEl) {
    fpsEl.innerHTML = telemetry.fps != null ? `${telemetry.fps.toFixed(1)}<small>fps</small>` : '—'
  }
  if (msEl) {
    msEl.innerHTML = telemetry.frameMs != null ? `${telemetry.frameMs.toFixed(1)}<small>ms</small>` : '—'
  }
}

function renderHeroShaderArea(gate = getPlayGateState()): string {
  if (!ready) return ''
  if (gate.reason === 'activation_required' || gate.reason === 'activation_pc_mismatch') {
    const supportAction = activationWhatsappPrefix ? 'dukkan-whatsapp-reset' : 'dukkan-support'
    const supportLabel = activationWhatsappPrefix ? t('play.activationResetWhatsappBtn') : t('play.activationSupportBtn')
    return `
      <div class="hero-shader-dock is-bad hero-activation-dock" id="hero-shader-dock" role="region" aria-label="${esc(gate.heroTitle)}">
        <div class="hero-activation-row">
          <input
            type="text"
            class="input hero-activation-input"
            id="activation-code-input"
            dir="ltr"
            autocomplete="off"
            spellcheck="false"
            maxlength="64"
            placeholder="${esc(t('play.activationCodePlaceholder'))}"
            aria-label="${esc(t('play.activationCodeAria'))}"
            value="${esc(activationCodeDraft)}"
            ${activationSubmitting ? 'disabled' : ''}
          >
          <button type="button" class="btn sm" data-action="paste-activation-code"${activationSubmitting ? ' disabled' : ''}>${icons.copy}<span>${esc(t('play.activationPaste'))}</span></button>
          <button type="button" class="btn sm primary" id="activation-submit-btn" data-action="submit-activation-code"${activationSubmitting ? ' disabled' : ''}>${icons.check}<span>${esc(activationSubmitting ? t('play.activationActivating') : t('play.activationActivateBtn'))}</span></button>
          <button type="button" class="btn sm icon-only-btn" data-action="recheck-activation" title="${esc(t('play.activationRecheck'))}" aria-label="${esc(t('play.activationRecheck'))}"${activationSubmitting ? ' disabled' : ''}>${icons.refresh}</button>
          <button type="button" class="btn sm" data-action="${supportAction}"${activationSubmitting ? ' disabled' : ''}>${esc(supportLabel)}</button>
        </div>
        ${
          activationResultMsg
            ? `<div class="hero-activation-msg${activationResultError ? ' is-error' : ''}" id="hero-activation-msg" role="alert">${esc(activationResultMsg)}</div>`
            : ''
        }
      </div>`
  }
  if (!areRuntimesReady()) return ''

  if (shaderPrepChecked && shaderPrep.verified && gate.reason !== 'shaders_compiling') {
    return `
      <div class="hero-shader-ready-note" id="hero-shader-ready-note">
        <span class="hero-shader-ready-dot"></span>
        <span>${esc(t('play.shaderGateReadyLine'))}</span>
      </div>`
  }

  const compiling = gate.reason === 'shaders_compiling'
  const lowSpace = gate.reason === 'shaders_low_space'
  const canceled = gate.reason === 'shaders_canceled'
  const failed = gate.reason === 'shaders_failed'
  const checking = gate.reason === 'shaders_checking'

  const dockClass = failed || lowSpace ? ' is-bad' : canceled ? ' is-warn' : ''
  const title = compiling
    ? t('play.shaderGateRunningTitle')
    : lowSpace
      ? t('play.shaderGateLowSpaceTitle')
      : canceled
        ? t('play.shaderGateCanceledTitle')
        : failed
          ? t('play.shaderGateFailedTitle')
          : checking
            ? t('play.shaderGateCheckingTitle')
            : t('play.shaderGateNeededTitle')

  const {
    inPipelines,
    inFinalizing,
    done,
    total,
    hasDeterminate,
    pct,
    statusLine,
    translatedText,
    pipelinesText,
  } = resolveShaderDockProgress({ compiling, lowSpace, canceled, failed })

  const actionHtml = compiling
    ? `<button type="button" class="btn sm" id="hero-shader-pause-btn" data-action="pause-shaders"${stopping || !process?.active ? ' disabled' : ''}>${icons.stop}<span>${esc(t('actions.pauseShaders'))}</span></button>`
    : lowSpace
      ? `<button type="button" class="btn sm primary" data-action="recheck-shaders">${icons.refresh}<span>${esc(t('play.shaderCheckSpaceBtn'))}</span></button>`
      : canceled
        ? `<button type="button" class="btn sm primary" data-action="resume-shaders">${icons.play}<span>${esc(t('actions.resumeShaders'))}</span></button>`
        : failed || gate.reason === 'shaders_needed'
          ? `<button type="button" class="btn sm primary" data-action="retry-shaders">${icons.refresh}<span>${esc(failed ? t('actions.retryShaders') : t('actions.prepareShaders'))}</span></button>`
          : ''

  const showCounters = compiling || shaderStats.translated != null || shaderStats.cached != null || shaderStats.pipelines != null
  const fillClasses = ['hero-shader-progress-fill']
  if (!hasDeterminate && (compiling || checking || inFinalizing)) fillClasses.push('is-indeterminate')
  else if (compiling && hasDeterminate) fillClasses.push('is-active')

  return `
    <div class="hero-shader-dock${dockClass}" id="hero-shader-dock" role="region" aria-label="${esc(t('status.shaderPrepLabel'))}">
      <div class="hero-shader-head">
        <div class="hero-shader-title-wrap">
          <div class="hero-shader-title">${esc(title)}</div>
          <div class="hero-shader-status" id="hero-shader-msg">${esc(statusLine)}</div>
        </div>
        <div class="hero-shader-actions">
          <span class="shader-pct" id="hero-shader-pct">${pct != null ? `${pct}%` : compiling ? '…' : ''}</span>
          ${actionHtml}
        </div>
      </div>
      <div class="hero-shader-progress" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${pct ?? 0}" aria-label="${esc(t('status.shaderProgressLabel'))}">
        <div class="${fillClasses.join(' ')}" id="hero-shader-fill" style="width:${pct != null ? `${pct}%` : '0%'}"></div>
      </div>
      ${
        showCounters
          ? `<div class="hero-shader-stats">
              <span>${esc(t('play.translated'))}: <strong id="hero-shader-c-translated">${translatedText}</strong></span>
              <span>${esc(t('play.cached'))}: <strong id="hero-shader-c-cached">${shaderStats.cached != null ? shaderStats.cached.toLocaleString() : '—'}</strong></span>
              <span>${esc(t('play.pipelines'))}: <strong id="hero-shader-c-pipelines">${pipelinesText}</strong></span>
              <span>${esc(t('play.elapsed'))}: <strong id="hero-shader-c-elapsed">${telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'}</strong></span>
            </div>`
          : ''
      }
      <div class="hero-shader-explain" id="hero-shader-explain" role="note">
        <span class="hero-shader-explain-icon" aria-hidden="true">${icons.info}</span>
        <div class="hero-shader-explain-copy">
          <strong class="hero-shader-explain-title">${esc(t('play.shaderGateExplainTitle'))}</strong>
          <p class="hero-shader-explain-body">${esc(t('play.shaderGateExplainBody'))}</p>
        </div>
      </div>
    </div>`
}

function resolveShaderDockProgress(opts: {
  compiling?: boolean
  lowSpace?: boolean
  canceled?: boolean
  failed?: boolean
} = {}) {
  const code = process?.kind === 'shaders' ? process.code : undefined
  const inFinalizing = code === 'shaders_finalizing'
  const inPipelines = code === 'shaders_pipelines_running'
  const done = inFinalizing
    ? null
    : inPipelines
      ? (process?.done ?? shaderStats.pipelines)
      : (process?.kind === 'shaders' ? (process.done ?? shaderStats.translated) : shaderStats.translated)
  const total = inFinalizing
    ? null
    : inPipelines
      ? (process?.total ?? shaderStats.pipelinesTotal)
      : (process?.kind === 'shaders' ? (process.total ?? shaderStats.total) : shaderStats.total)
  const hasDeterminate = !inFinalizing && done != null && total != null && total > 0
  const pct = hasDeterminate ? Math.min(100, Math.round((Math.min(done, total) / total) * 100)) : null

  let statusLine = shaderReasonSummary(shaderPrep.reason)
  if (opts.lowSpace) {
    statusLine = t('play.shaderGateLowSpaceDesc', {
      drive: shaderPrep.spaceDrive ?? 'C:',
      free: formatGbShort(shaderPrep.spaceFreeBytes ?? 0),
      required: formatGbShort(shaderPrep.spaceRequiredBytes ?? 0),
      shortage: formatGbShort(shaderPrep.spaceShortageBytes ?? 0),
    })
  } else if (opts.compiling) {
    if (inFinalizing) {
      statusLine = t('play.finalizingPipelines')
    } else if (inPipelines) {
      statusLine = hasDeterminate
        ? t('play.compilingPipelines', { done: done.toLocaleString(), total: total.toLocaleString() })
        : t('play.startingPipelines')
    } else if (hasDeterminate) {
      statusLine = t('play.translatingShaders', { done: done.toLocaleString(), total: total.toLocaleString() })
    } else if (code === 'shaders_compat_running') {
      statusLine = t('process.shaders_compat_running')
    } else if (!process?.message || /^(?:preparing shaders|starting)/i.test(process.message.trim())) {
      statusLine = t('play.shaderGateStartingStatus')
    } else {
      statusLine = trExact(process.message)
    }
  } else if (opts.canceled) {
    statusLine = t('process.canceled')
  } else if (opts.failed && process) {
    statusLine = localizeProcessMessage(process)
  }

  const sDone = shaderStats.translated
  const sTotal = shaderStats.total
  const translatedText = sDone != null && sTotal != null
    ? `${sDone.toLocaleString()} / ${sTotal.toLocaleString()}`
    : sDone != null
      ? sDone.toLocaleString()
      : !inPipelines && !inFinalizing && done != null && total != null
        ? `${done.toLocaleString()} / ${total.toLocaleString()}`
        : '—'
  const pDone = shaderStats.pipelines ?? (inPipelines ? done : null)
  const pTotal = shaderStats.pipelinesTotal ?? (inPipelines ? total : null)
  const pipelinesText = pDone != null && pTotal != null
    ? `${pDone.toLocaleString()} / ${pTotal.toLocaleString()}`
    : pDone != null
      ? pDone.toLocaleString()
      : '—'

  return { inPipelines, inFinalizing, done, total, hasDeterminate, pct, statusLine, translatedText, pipelinesText }
}

function updateHeroShaderDock(): void {
  const host = el('hero-shader-area')
  if (!host) return
  const gate = getPlayGateState()
  const spaceSig = `${shaderPrep.spaceOk === false ? '0' : '1'}:${shaderPrep.spaceFreeBytes ?? ''}`
  const stateSig = `${gate.reason}|${ready ? '1' : '0'}|${areRuntimesReady() ? '1' : '0'}|${shaderPrepChecked ? '1' : '0'}|${shaderPrep.verified ? '1' : '0'}|${stopping ? '1' : '0'}|${spaceSig}`
  if (host.dataset.stateSig !== stateSig || lastRenderedGateReason !== gate.reason) {
    lastRenderedGateReason = gate.reason
    host.dataset.stateSig = stateSig
    host.innerHTML = renderHeroShaderArea(gate)
    return
  }

  const pauseBtn = el<HTMLButtonElement>('hero-shader-pause-btn')
  if (pauseBtn) pauseBtn.disabled = stopping || !process?.active

  if (gate.reason !== 'shaders_compiling') return

  const { inFinalizing, hasDeterminate, pct, statusLine, translatedText, pipelinesText } = resolveShaderDockProgress({ compiling: true })

  const msgEl = el('hero-shader-msg')
  if (msgEl) msgEl.textContent = statusLine
  const pctEl = el('hero-shader-pct')
  if (pctEl) pctEl.textContent = pct != null ? `${pct}%` : '…'
  const fill = el('hero-shader-fill')
  if (fill) {
    fill.classList.toggle('is-indeterminate', !hasDeterminate || inFinalizing)
    fill.classList.toggle('is-active', hasDeterminate && !inFinalizing)
    fill.style.width = pct != null ? `${pct}%` : '34%'
  }
  const bar = fill?.parentElement
  if (bar) bar.setAttribute('aria-valuenow', String(pct ?? 0))
  const cTrans = el('hero-shader-c-translated')
  if (cTrans) cTrans.textContent = translatedText
  const cCached = el('hero-shader-c-cached')
  if (cCached) cCached.textContent = shaderStats.cached != null ? shaderStats.cached.toLocaleString() : '—'
  const cPipes = el('hero-shader-c-pipelines')
  if (cPipes) cPipes.textContent = pipelinesText
  const cElapsed = el('hero-shader-c-elapsed')
  if (cElapsed) cElapsed.textContent = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
}

function renderFirstRunSetup(): string {
  const step1Done = pathStates.gameDir.state === 'ok'
  const step2Done = pathStates.larpExe.state === 'ok'
  const extraIssue =
    pathStates.dataDir.state !== 'ok'
      ? t('status.dataDirHint', { detail: formatPathDetail('dataDir') })
      : pathStates.cacheDir.state !== 'ok'
        ? t('status.cacheDirHint', { detail: formatPathDetail('cacheDir') })
        : ''

  return `
    <section class="onboarding-card" aria-label="${esc(t('status.firstRunLabel'))}">
      <ol class="setup-steps">
        <li class="setup-step ${step1Done ? 'done' : 'now'}">
          <span class="step-num">${step1Done ? icons.check : '1'}</span>
          <div class="step-copy">
            <strong>${esc(t('play.step1Title'))}</strong>
            <small class="${step1Done ? 'is-ltr-path' : pathStates.gameDir.state === 'error' ? 'bad' : ''}">${esc(
              step1Done ? config.paths.gameDir : pathStates.gameDir.state === 'error' ? formatPathDetail('gameDir') : t('play.step1Default'),
            )}</small>
          </div>
          <button type="button" class="btn sm" data-action="auto-find-game">
            <span>${esc(t('setup.autoFindBtn'))}</span>
          </button>
          <button type="button" class="btn ${step1Done ? 'sm' : 'primary sm'}" data-pick="gameDir">
            ${icons.folder}<span>${esc(step1Done ? t('actions.change') : t('actions.chooseFolder'))}</span>
          </button>
        </li>
        <li class="setup-step ${step2Done ? 'done' : step1Done ? 'now' : ''}">
          <span class="step-num">${step2Done ? icons.check : '2'}</span>
          <div class="step-copy">
            <strong>${esc(t('play.step2Title'))}</strong>
            <small class="${step2Done ? 'is-ltr-path' : pathStates.larpExe.state === 'error' ? 'bad' : ''}">${esc(
              step2Done ? config.paths.larpExe : pathStates.larpExe.state === 'error' ? formatPathDetail('larpExe') : t('play.step2Default'),
            )}</small>
          </div>
          <button type="button" class="btn ${step2Done ? 'sm' : step1Done ? 'primary sm' : 'sm'}" data-pick="larpExe">
            ${icons.folder}<span>${esc(step2Done ? t('actions.change') : t('actions.browse'))}</span>
          </button>
        </li>
      </ol>
      ${
        extraIssue
          ? `<div class="setup-extra-issue">
              <span class="dot warn"></span>
              <span>${esc(extraIssue)}</span>
              <button type="button" class="link-btn" data-jump-settings="game">${esc(t('play.fixInGamePaths'))}</button>
            </div>`
          : ''
      }
    </section>`
}

function renderSectionJumpBar(items: { target: string; label: string }[]): string {
  return `<nav class="section-jump-bar" aria-label="${esc(t('nav.Settings'))}">${items
    .map(
      item =>
        `<button type="button" class="section-jump-pill" data-scroll-target="${esc(item.target)}">${esc(item.label)}</button>`,
    )
    .join('')}</nav>`
}

function updateScrollStepper(): void {
  const nav = el('canvas-scroll-nav')
  const canvas = el('canvas')
  if (!nav || !canvas) return
  const canScroll = !canvas.classList.contains('is-console') && canvas.scrollHeight > canvas.clientHeight + 48
  nav.hidden = !canScroll
  if (!canScroll) return
  const upBtn = el<HTMLButtonElement>('scroll-nav-up')
  const topBtn = el<HTMLButtonElement>('scroll-nav-top')
  const downBtn = el<HTMLButtonElement>('scroll-nav-down')
  const atTop = canvas.scrollTop <= 8
  const atBottom = canvas.scrollTop + canvas.clientHeight >= canvas.scrollHeight - 8
  if (upBtn) upBtn.disabled = atTop
  if (topBtn) topBtn.disabled = atTop
  if (downBtn) downBtn.disabled = atBottom
}

function scheduleScrollStepperUpdate(): void {
  if (scrollStepperFrame) return
  scrollStepperFrame = window.requestAnimationFrame(() => {
    scrollStepperFrame = 0
    updateScrollStepper()
  })
}

function updateQuickGraphics(): void {
  const pill = el('tune-summary-pill')
  if (pill) pill.innerHTML = tuneSummaryLabelHtml()
  const fit = getCurrentFit()
  const homeMeter = el('home-vram-meter')
  if (homeMeter) homeMeter.innerHTML = renderCompactFitMeter(fit)
  const quickMeter = el('quick-modal-vram-meter')
  if (quickMeter) quickMeter.innerHTML = renderCompactFitMeter(fit)
  updateFactsBar()
  updateChrome()
  scheduleScrollStepperUpdate()
}

function getCombinedValues(): Values {
  return { ...values, ...pendingSettingWrites }
}

function getCurrentFit(): ConfigFit {
  return currentFit(hardware, hardwarePending, settingsLoaded, config, getCombinedValues())
}

function renderRowFitBadges(key: string): string {
  const fit = activeSettingsFit ?? getCurrentFit()
  const flagged = fit.flagged_controls.includes(key)
  return fitBadges(key, config.launch)
    .map(badge => `<span class="fit-badge${flagged ? ' flagged' : ''}">${esc(trExact(badge))}</span>`)
    .join('')
}

function renderRowFitAdvice(key: string): string {
  if (key !== 'dlssPreset' && key !== 'dlssInt8') return ''
  const fit = activeSettingsFit ?? getCurrentFit()
  if (!fit.flagged_controls.includes(key)) return ''
  const advice = fit.reasons.find(reason => reason.key === presetAdvice)
  return advice ? `<p class="setting-desc fit-advice">${esc(formatFitReason(advice))}</p>` : ''
}

function renderFactsBarInner(): string {
  const gpuShort = compactGpuName(hardware?.gpu)
  const vram = hardware?.vramBytes != null ? formatBytes(hardware.vramBytes) : ''
  const gpuLine = vram ? `${gpuShort} · ${vram}` : gpuShort
  const folder = baseName(config.paths.gameDir)
  const gameName = !folder ? t('status.notSet') : /^grand theft auto vi$/i.test(folder) ? trExact('Game Folder') : folder
  const core = corePackages()
  const verifiedCount = core.filter(p => p.status === 'Verified').length
  const totalCount = core.length || 9
  const rtOk = runtimesChecked && verifiedCount === totalCount
  const rtLabel = !runtimesChecked
    ? t('status.checkingRuntimes')
    : rtOk
      ? t('status.runtimesVerified', { verified: verifiedCount, total: totalCount })
      : t('status.runtimesMissing', { count: totalCount - verifiedCount })

  return `
    <span class="fact-item" title="${esc(hardware?.gpu ?? '')}">
      <span class="dot ok"></span>
      <span>${esc(gpuLine)}</span>
    </span>
    <button type="button" class="fact-item clickable" data-jump-settings="game" title="${esc(config.paths.gameDir)}">
      ${icons.folder}
      <span>${esc(gameName)}</span>
    </button>
    <button type="button" class="fact-item clickable" data-tab="Runtimes">
      <span class="dot ${!runtimesChecked ? 'hollow' : rtOk ? 'ok' : 'warn'}"></span>
      <span>${esc(rtLabel)}</span>
    </button>
    ${renderHomeFitPill(getCurrentFit())}`
}

function updateFactsBar(): void {
  const bar = el('play-facts')
  if (bar) bar.innerHTML = renderFactsBarInner()
}

function autoPrepPct(): number {
  const core = corePackages()
  const totalCount = core.length || 9
  const verifiedCount = core.filter(p => p.status === 'Verified').length
  if (verifiedCount >= totalCount) return 100
  const stepShare = 100 / totalCount
  const fileFrac =
    runtimeProgress?.total && runtimeProgress.total > 0
      ? Math.min(1, runtimeProgress.bytes / runtimeProgress.total)
      : runtimeBusy
        ? 0.25
        : 0
  return Math.max(4, Math.min(99, Math.round((verifiedCount + fileFrac) * stepShare)))
}

function updateAutoPrepBannerLive(): void {
  const fill = el('auto-prep-fill')
  const msg = el('auto-prep-msg')
  const tag = el('auto-prep-tag')
  const core = corePackages()
  const totalCount = core.length || 9
  const verifiedCount = core.filter(p => p.status === 'Verified').length
  const pct = autoPrepPct()
  if (fill) fill.style.width = `${pct}%`
  if (msg) {
    msg.textContent = runtimeProgress?.message
      ? trExact(runtimeProgress.message)
      : t('play.prepSub', { verified: verifiedCount, total: totalCount })
  }
  if (tag) tag.textContent = t('play.prepProgress', { pct, verified: verifiedCount, total: totalCount })
}

function renderAutoPrepBanner(): string {
  if (!config.paths.larpExe) return ''
  const core = corePackages()
  const totalCount = core.length || 9
  const verifiedCount = core.filter(p => p.status === 'Verified').length
  if (runtimeBusy || (!runtimesChecked && ready)) {
    const pct = autoPrepPct()
    const msg = runtimeProgress?.message
      ? trExact(runtimeProgress.message)
      : t('play.prepSub', { verified: verifiedCount, total: totalCount })
    return `
      <section class="auto-prep-banner" id="auto-prep-banner" aria-live="polite">
        <div class="auto-prep-head">
          <div class="tune-title-wrap">
            <span class="dot live"></span>
            <strong>${esc(t('play.prepTitle'))}</strong>
          </div>
          <span class="runtime-tag" id="auto-prep-tag">${esc(t('play.prepProgress', { pct, verified: verifiedCount, total: totalCount }))}</span>
        </div>
        <p class="setting-desc" id="auto-prep-msg">${esc(msg)}</p>
        <div class="progress-track" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${pct}">
          <div class="progress-fill" id="auto-prep-fill" style="width:${pct}%"></div>
        </div>
      </section>`
  }
  if (runtimesChecked && verifiedCount < totalCount) {
    return `
      <section class="auto-prep-banner" id="auto-prep-banner" aria-live="polite">
        <div class="auto-prep-head">
          <div class="tune-title-wrap">
            <span class="dot warn"></span>
            <strong>${esc(t('play.prepNeedInternet'))}</strong>
          </div>
          <button type="button" class="btn sm primary" data-action="retry-auto-runtimes">
            ${icons.refresh}<span>${esc(t('actions.retry'))}</span>
          </button>
        </div>
        <p class="setting-desc">${esc(autoRuntimeError ? autoRuntimeError : t('play.prepNeedInternetSub', { count: totalCount - verifiedCount }))}</p>
      </section>`
  }
  return ''
}

function renderGameUpdateBanner(): string {
  if (!gameUpdateInfo?.updateAvailable || gameUpdateDismissed) return ''
  const btnLabel = gameUpdateInfo.setupExeFound ? t('play.gameUpdateBtn') : t('play.gameUpdateGuideBtn')
  return `
    <section class="game-update-banner" id="game-update-banner" aria-live="polite">
      <div class="home-fix-row">
        <div class="tune-title-wrap">
          <span class="dot live"></span>
          <div>
            <strong>${esc(t('play.gameUpdateTitle', { version: gameUpdateInfo.latestVersion }))}</strong>
            <p class="setting-desc">${esc(t('play.gameUpdateDesc'))}</p>
          </div>
        </div>
        <div class="update-banner-actions">
          <button type="button" class="btn sm ghost" data-action="dismiss-game-update">${esc(t('actions.later'))}</button>
          <button type="button" class="btn sm primary" data-action="update-game-files">${esc(btnLabel)}</button>
        </div>
      </div>
    </section>`
}

function friendlyHomeCheck(check: SetupCheck): { title: string; desc: string; fixLabel: string; action: 'fix' | 'link' | 'none' } | null {
  if (check.status !== 'warn' && check.status !== 'bad') return null
  switch (check.id) {
    case 'pagefile':
      return {
        title: t('play.pcFixPagefileTitle'),
        desc: t('play.pcFixPagefileDesc'),
        fixLabel: check.fix ? t('play.pcFixBtn') : '',
        action: check.fix ? 'fix' : 'none',
      }
    case 'driver':
      return {
        title: t('play.pcFixDriverTitle'),
        desc: t('play.pcFixDriverDesc'),
        fixLabel: t('play.pcFixOpenGuide'),
        action: 'link',
      }
    case 'gpupref':
      return {
        title: t('play.pcFixGpuPrefTitle'),
        desc: t('play.pcFixGpuPrefDesc'),
        fixLabel: t('play.pcFixBtn'),
        action: 'fix',
      }
    case 'hags':
      return {
        title: t('play.pcFixHagsTitle'),
        desc: t('play.pcFixHagsDesc'),
        fixLabel: t('play.pcFixBtn'),
        action: 'fix',
      }
    case 'nvprofile':
      return {
        title: t('play.pcFixNvProfileTitle'),
        desc: t('play.pcFixNvProfileDesc'),
        fixLabel: t('play.pcFixBtn'),
        action: 'fix',
      }
    case 'shaders':
      return {
        title: t('play.pcFixShaderPackTitle'),
        desc: t('play.pcFixShaderPackDesc'),
        fixLabel: check.fix ? trExact(check.fix) : '',
        action: check.fix ? 'fix' : 'none',
      }
    case 'gpu':
      return {
        title: t('play.pcFixGpuWarnTitle'),
        desc: t('play.pcFixGpuWarnDesc'),
        fixLabel: check.fix ? trExact(check.fix) : '',
        action: check.fix ? 'fix' : 'none',
      }
    default:
      return null
  }
}

function renderHomePcFixAlert(): string {
  const actionable = setupChecks
    .map(check => ({ check, friendly: friendlyHomeCheck(check) }))
    .filter((entry): entry is { check: SetupCheck; friendly: NonNullable<ReturnType<typeof friendlyHomeCheck>> } =>
      Boolean(entry.friendly),
    )
    .sort((a, b) => {
      const sev = (s: SetupCheck['status']) => (s === 'bad' ? 0 : 1)
      const act = (f: typeof a.friendly) => (f.action === 'fix' ? 0 : 1)
      return sev(a.check.status) - sev(b.check.status) || act(a.friendly) - act(b.friendly)
    })
  if (!actionable.length) return ''

  const lead = actionable[0]
  const fixable = actionable.filter(e => e.friendly.action === 'fix')
  const hasBad = actionable.some(e => e.check.status === 'bad')
  const busyAll = setupBusy === 'all'
  const busyLead = setupBusy === lead.check.id
  const busyAny = Boolean(setupBusy) || setupLoading

  let title = lead.friendly.title
  let desc = lead.friendly.desc
  let actionsHtml = ''

  if (fixable.length > 1) {
    title = t('play.pcFixMultiTitle', { count: fixable.length })
    desc = fixable.map(e => e.friendly.title).join(' · ')
    const detailsLink = config.simpleMode
      ? ''
      : `<button type="button" class="link-btn" data-tab="Setup"><span>${esc(t('play.pcFixMoreDetails'))}</span>${icons.arrowRight}</button>`
    actionsHtml = `
      ${detailsLink}
      <button type="button" class="btn sm primary" data-action="setup-apply-all" data-scope="home"${busyAny ? ' disabled' : ''}>
        ${busyAll ? icons.refresh : icons.check}<span>${esc(busyAll ? t('actions.applying') : t('actions.applyAll', { count: fixable.length }))}</span>
      </button>`
  } else {
    const restCount = actionable.length - 1
    const moreLink =
      restCount > 0 && !config.simpleMode
        ? `<button type="button" class="link-btn" data-tab="Setup"><span>${esc(t('play.pcFixMoreCount', { count: restCount }))}</span>${icons.arrowRight}</button>`
        : ''
    const fixBtn =
      lead.friendly.action !== 'none' && lead.friendly.fixLabel
        ? `<button type="button" class="btn sm ${lead.check.status === 'bad' ? 'primary' : ''}" data-action="home-setup-fix" data-fix="${esc(lead.check.id)}"${busyAny ? ' disabled' : ''}>
            <span>${esc(busyLead ? t('actions.applying') : lead.friendly.fixLabel)}</span>
          </button>`
        : ''
    actionsHtml = `${moreLink}${fixBtn}`
  }

  return `
    <section class="home-fix-strip" id="home-fix-card" aria-label="${esc(t('play.pcFixCardTitle'))}">
      <div class="home-fix-copy">
        <span class="dot ${hasBad ? 'danger' : 'warn'}"></span>
        <div class="home-fix-text">
          <strong class="home-fix-title">${esc(title)}</strong>
          <span class="home-fix-desc" title="${esc(desc)}">${esc(desc)}</span>
        </div>
      </div>
      <div class="home-fix-actions">
        ${actionsHtml}
      </div>
    </section>`
}

function syncHomePcFixSlot(): void {
  const slot = el('home-fix-slot')
  if (slot) slot.innerHTML = renderHomePcFixAlert()
}

function renderHomeQuickStrip(): string {
  const currentPrompt: PromptStyle = bindingsState?.prompts ?? 'auto'
  const arMode: ArabicMode = arabicStatus?.installed
    ? arabicStatus.activeMode
    : (config.arabicMode || 'off')
  const arDisabled = arabicBusy || !!process?.active
  const pct =
    arabicProgress?.total && arabicProgress.total > 0
      ? Math.min(100, Math.round((arabicProgress.bytes / arabicProgress.total) * 100))
      : arabicBusy
        ? 18
        : 0
  const statusPill = arabicBusy
    ? t('play.arabicInstalling', { pct })
    : arabicStatus?.installed
      ? t('play.arabicReady')
      : t('play.arabicNotInstalled')
  const arSub =
    arabicBusy && arabicProgress
      ? t('play.arabicDownloadingHint', {
          detail:
            arabicProgress.total && arabicProgress.total > 0
              ? `${formatBytes(arabicProgress.bytes)} / ${formatBytes(arabicProgress.total)}`
              : arabicProgress.bytes > 0
                ? formatBytes(arabicProgress.bytes)
                : t('play.arabicInstallingSimple'),
        })
      : arMode === 'full'
        ? t('play.arabicSubFull')
        : arMode === 'subtitles'
          ? t('play.arabicSubSubs')
          : t('play.arabicSubOff')

  return `
    <section class="home-quick-grid" aria-label="${esc(t('play.quickSettings'))}">
      <article class="home-quick-card" id="home-prompts-card">
        <div class="home-quick-head">
          <div class="home-quick-title-wrap">
            <span class="home-quick-icon">${icons.gamepad}</span>
            <strong>${esc(t('play.promptsTitle'))}</strong>
          </div>
        </div>
        <div class="segmented home-seg" role="group" aria-label="${esc(t('play.promptsTitle'))}">
          ${([
            ['auto', t('play.promptAuto')],
            ['keys', t('play.promptKeys')],
            ['playstation', t('play.promptPlaystation')],
            ['xbox', t('play.promptXbox')],
          ] as [PromptStyle, string][])
            .map(
              ([val, lbl]) =>
                `<button type="button" class="seg-btn" data-home-prompts="${esc(val)}" aria-pressed="${currentPrompt === val}">${esc(lbl)}</button>`,
            )
            .join('')}
        </div>
        <p class="home-quick-sub">${esc(t('play.promptsSub'))}</p>
      </article>

      <article class="home-quick-card" id="home-arabic-card">
        <div class="home-quick-head">
          <div class="home-quick-title-wrap">
            <span class="home-quick-icon">${icons.translate}</span>
            <strong>${esc(t('play.arabicTitle'))}</strong>
          </div>
          <span class="home-quick-badge${arabicBusy ? ' is-live' : arabicStatus?.installed ? ' is-ok' : ''}" id="home-ar-badge">${esc(statusPill)}</span>
        </div>
        <div class="segmented home-seg" role="group" aria-label="${esc(t('play.arabicTitle'))}">
          ${([
            ['off', t('play.arabicOff')],
            ['subtitles', t('play.arabicSubs')],
            ['full', t('play.arabicFull')],
          ] as [ArabicMode, string][])
            .map(
              ([val, lbl]) =>
                `<button type="button" class="seg-btn" data-home-arabic="${esc(val)}" aria-pressed="${arMode === val}"${arDisabled ? ' disabled' : ''}>${esc(lbl)}</button>`,
            )
            .join('')}
        </div>
        ${
          arabicBusy
            ? `<div class="home-ar-progress" id="home-ar-progress" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="${pct}">
                 <div class="home-ar-progress-fill" id="home-ar-progress-fill" style="width:${pct}%"></div>
               </div>`
            : ''
        }
        ${
          modsEnvOff && (arMode === 'subtitles' || arMode === 'full')
            ? `<div class="arabic-mods-warn" role="alert">
                <span>${esc(t('mods.envOffTitle'))} ${esc(t('mods.envOffBody'))}</span>
                <button type="button" class="btn sm" data-action="open-mods-tab">${esc(t('play.openModsBtn'))}</button>
              </div>`
            : `<p class="home-quick-sub" id="home-ar-sub">${esc(arSub)}</p>`
        }
      </article>
    </section>`
}

function upscalerBadgeLabel(): string {
  const rawUp = settingValue('upscaler')
  const upKey = rawUp === 'default' ? (isNvidiaGpu() ? 'dlss' : 'fsr') : rawUp
  return formatChoiceLabel(upKey)
}

function tuneSummaryLabel(): string {
  if (!hardware) return t('play.tuneSummaryPending')
  const gpuShort = compactGpuName(hardware.gpu)
  const profile = config.launch.console === 'series-x' ? 'Series X' : 'Series S'
  const up = upscalerBadgeLabel()
  const fgVal = settingValue('frame_generation')
  const gen = settingValue('frame_generator')
  const fgLabel =
    fgVal === 'off' || fgVal === 'default'
      ? `${t('play.frameGeneration')}: ${t('settings.off')}`
      : `${formatChoiceLabel(gen)} ${formatChoiceLabel(fgVal)}`
  return t('play.tuneSummary', { gpu: gpuShort, profile, upscaler: up, fg: fgLabel })
}

function tuneSummaryLabelHtml(): string {
  if (!hardware) return esc(t('play.tuneSummaryPending'))
  const gpuShort = compactGpuName(hardware.gpu)
  const profile = config.launch.console === 'series-x' ? 'Series X' : 'Series S'
  const up = upscalerBadgeLabel()
  const fgVal = settingValue('frame_generation')
  const gen = settingValue('frame_generator')
  const fgLabel =
    fgVal === 'off' || fgVal === 'default'
      ? `${t('play.frameGeneration')}: ${t('settings.off')}`
      : `${formatChoiceLabel(gen)} ${formatChoiceLabel(fgVal)}`
  return esc(t('play.tuneSummary', { gpu: '__GPU__', profile: '__PROF__', upscaler: '__UP__', fg: '__FG__' }))
    .replace('__GPU__', `<bdi dir="ltr">${esc(gpuShort)}</bdi>`)
    .replace('__PROF__', `<bdi dir="ltr">${esc(profile)}</bdi>`)
    .replace('__UP__', `<bdi dir="ltr">${esc(up)}</bdi>`)
    .replace('__FG__', `<bdi dir="ltr">${esc(fgLabel)}</bdi>`)
}

function normalizeTuneMode(raw?: string): TuneMode {
  switch ((raw ?? '').trim().toLowerCase()) {
    case 'smooth':
    case 'dukkan-special':
    case 'dukkan_special':
    case 'dukkan-enhanced':
    case 'dukkan-enhanced-1':
    case 'dukkan_enhanced_1':
    case 'enhanced-1':
    case 'enhanced1':
    case 'dukkan-classic':
    case 'dukkan_classic':
    case 'dukkan enhanced':
    case 'dukkan enhanced 1':
    case 'dukkan classic':
      return 'dukkan-enhanced'
    case 'dukkan-enhanced-2':
    case 'dukkan_enhanced_2':
    case 'dukkan-enhanced-performance':
    case 'dukkan_enhanced_performance':
    case 'dukkan enhanced 2':
    case 'dukkan enhanced performance':
    case 'enhanced-2':
    case 'enhanced2':
    case 'low-pc':
    case 'low_pc':
    case 'low-end':
    case 'low':
    case '6gb':
    case '6gb-vram':
    case '6gb_vram':
      return 'dukkan-enhanced-2'
    case 'dukkan-enhanced-visuals':
    case 'dukkan_enhanced_visuals':
    case 'dukkan-enhanced-3':
    case 'dukkan_enhanced_3':
    case 'enhanced-3':
    case 'enhanced3':
    case 'dukkan enhanced visuals':
    case 'dukkan enhanced 3':
    case '1080p balanced':
    case '1080p-balanced':
    case 'balanced':
    case 'auto':
    case 'optimized':
    case 'series-s':
    case 'xss':
    case 'xbox-s':
      return 'dukkan-enhanced-visuals'
    case 'series-x':
    case 'xsx':
    case 'xbox-x':
      return 'series-x'
    case 'ps5-pro':
    case 'ps5_pro':
    case 'ps5pro':
      return 'ps5-pro'
    case 'quality':
    case 'cinematic':
    case 'high-end':
    case 'high_end':
      return 'cinematic'
    case 'custom':
      return 'custom'
    default:
      return 'dukkan-enhanced'
  }
}

function renderSmartTuneCard(): string {
  const mode = normalizeTuneMode(config.autoTuneMode)
  // Dukkan Enhanced Performance & Dukkan Enhanced Visuals strictly use XeSS 2x FG on ALL GPUs including RTX 40 / RTX 50.
  const supportsMfg =
    Boolean(hardwareProfile?.supportsMfgSelector) &&
    mode !== 'dukkan-enhanced-2' &&
    mode !== 'dukkan-enhanced-visuals'
  const activeFg = settingValue('frame_generation')
  const currentGen = settingValue('frame_generator')
  const mfgActiveBoost =
    currentGen === 'dlss' ||
    (currentGen === 'default' && Boolean(hardwareProfile?.isRtx && hardwareProfile?.supportsMfgSelector))
      ? activeFg
      : ''

  return `
    <section class="tune-card" id="smart-tune-card" aria-label="${esc(t('play.smartTuneTitle'))}">
      <div class="tune-head">
        <div class="tune-title-wrap">
          <h2 class="section-title" style="margin:0;">${esc(t('play.smartTuneTitle'))}</h2>
          <span class="tune-gpu-pill" id="tune-summary-pill" dir="auto">${tuneSummaryLabelHtml()}</span>
        </div>
      </div>
      <div class="tune-presets" role="group" aria-label="${esc(t('play.smartTuneTitle'))}">
        <button type="button" class="tune-preset-btn is-enhanced" data-tune-preset="dukkan-enhanced" aria-pressed="${mode === 'dukkan-enhanced'}">
          <div class="tune-preset-top">
            <strong>${esc(t('play.tuneEnhanced'))}</strong>
            <span class="tune-preset-badge">${esc(t('play.tuneEnhancedBadge'))}</span>
          </div>
          <span>${esc(t('play.tuneEnhancedDesc'))}</span>
        </button>
        <button type="button" class="tune-preset-btn is-recommended" data-tune-preset="dukkan-enhanced-2" aria-pressed="${mode === 'dukkan-enhanced-2'}">
          <div class="tune-preset-top">
            <strong>${esc(t('play.tuneEnhanced2'))}</strong>
            <span class="tune-preset-badge is-recommended">${esc(t('play.tuneEnhanced2Badge'))}</span>
          </div>
          <span>${esc(t('play.tuneEnhanced2Desc'))}</span>
        </button>
        <button type="button" class="tune-preset-btn is-visuals" data-tune-preset="dukkan-enhanced-visuals" aria-pressed="${mode === 'dukkan-enhanced-visuals'}">
          <div class="tune-preset-top">
            <strong>${esc(t('play.tuneEnhancedVisuals'))}</strong>
            <span class="tune-preset-badge is-visuals">${esc(t('play.tuneEnhancedVisualsBadge'))}</span>
          </div>
          <span>${esc(t('play.tuneEnhancedVisualsDesc'))}</span>
        </button>
        <button type="button" class="tune-preset-btn" data-tune-preset="series-x" aria-pressed="${mode === 'series-x'}">
          <strong>${esc(t('play.tuneSeriesX'))}</strong>
          <span>${esc(t('play.tuneSeriesXDesc'))}</span>
        </button>
        <button type="button" class="tune-preset-btn" data-tune-preset="ps5-pro" aria-pressed="${mode === 'ps5-pro'}">
          <strong>${esc(t('play.tunePs5Pro'))}</strong>
          <span>${esc(t('play.tunePs5ProDesc'))}</span>
        </button>
        <button type="button" class="tune-preset-btn" data-tune-preset="cinematic" aria-pressed="${mode === 'cinematic'}">
          <strong>${esc(t('play.tuneCinematic'))}</strong>
          <span>${esc(t('play.tuneCinematicDesc'))}</span>
        </button>
        <button type="button" class="tune-preset-btn is-custom" data-tune-preset="custom" aria-pressed="${mode === 'custom'}">
          <strong>${esc(t('play.tuneCustom'))}</strong>
          <span>${esc(t('play.tuneCustomDesc'))}</span>
        </button>
      </div>
      <div class="tune-subrow">
        <p class="setting-desc" style="margin:0;">${esc(t('play.tuneAutoSave'))}</p>
        <div class="tune-subrow-actions">
          <button type="button" class="btn sm ghost" data-action="reset-auto-tune">
            ${icons.revert}<span>${esc(t('play.tuneReset'))}</span>
          </button>
        </div>
      </div>
      ${
        supportsMfg
          ? `<div class="tune-boost-row">
              <span class="quick-label">${esc(t('play.frameBoostLabel'))}</span>
              <div class="segmented" dir="ltr" role="group" aria-label="${esc(t('play.frameBoostLabel'))}">
                ${(['2x', '3x', '4x'] as const)
                  .map(
                    b =>
                      `<button type="button" class="seg-btn" data-frame-boost="${b}" aria-pressed="${mfgActiveBoost === b}">${esc(formatChoiceLabel(b))}</button>`,
                  )
                  .join('')}
              </div>
            </div>`
          : ''
      }
      <div class="home-vram-slot" id="home-vram-meter">${renderCompactFitMeter(getCurrentFit())}</div>
    </section>`
}

function renderDrawScaleSelectHtml(id: string): string {
  const def = definitions.get('draw_scale')
  const choices = def?.choices ?? ['20%', '30%', '40%', '50%', '60%', '70%', '80%', '90%', '100%', '125%', '150%']
  const current = settingValue('draw_scale')
  const opts: [string, string][] = [
    ['default', t('settings.auto')],
    ...choices.map(c => [c, formatChoiceLabel(c)] as [string, string]),
  ]
  return `
    <div class="select-wrap">
      <select id="${id}" class="select-native" data-setting="draw_scale">
        ${opts.map(([v, l]) => `<option value="${esc(v)}"${current === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
      </select>
      <span class="select-chevron">${icons.chevron}</span>
    </div>`
}

function renderQuickSettingsModal(): string {
  const upscalerModeDim = getFieldDimState('upscaler_mode').disabled
  const fgDim = getFieldDimState('frame_generation').disabled
  const fgGenDim = getFieldDimState('frame_generator').disabled
  const sharpDim = getFieldDimState('upscaler_sharpening').disabled
  const sharpSl = formatSliderReadout('upscaler_sharpening', settingValue('upscaler_sharpening'))

  return `
    <div class="quick-modal-backdrop" id="quick-modal-backdrop">
      <section class="quick-modal-dialog" role="dialog" aria-modal="true" aria-labelledby="quick-modal-title">
        <header class="quick-modal-head">
          <div class="quick-modal-head-copy">
            <h2 class="quick-modal-title" id="quick-modal-title">${esc(t('quickModal.title'))}</h2>
            <p class="quick-modal-sub">${esc(t('quickModal.subtitle'))}</p>
          </div>
          <button type="button" class="btn sm icon-only ghost" id="quick-modal-close" data-action="close-quick-modal" aria-label="${esc(t('quickModal.done'))}">
            ${icons.close}
          </button>
        </header>
        <div class="quick-vram-slot" id="quick-modal-vram-meter">${renderCompactFitMeter(getCurrentFit())}</div>
        <div class="quick-modal-grid">
          <div class="quick-modal-tile">
            <span class="quick-tile-label">${esc(trExact('Console Profile'))}</span>
            ${renderSegmentedHtml('option', 'console', config.launch.console, [
              { value: 'series-s', label: 'Series S' },
              { value: 'series-x', label: 'Series X' },
            ])}
          </div>
          <div class="quick-modal-tile">
            <label class="quick-tile-label" for="quick-resolution">${esc(trExact('Resolution'))}</label>
            ${renderResolutionSelectHtml('quick-resolution')}
          </div>
          <div class="quick-modal-tile">
            <span class="quick-tile-label">${esc(trExact('Upscaler'))}</span>
            ${renderSegmentedHtml('setting', 'upscaler', settingValue('upscaler'), segmentedTitleControls.upscaler)}
          </div>
          <div class="quick-modal-tile${upscalerModeDim ? ' is-dimmed' : ''}">
            <label class="quick-tile-label" for="quick-upscaler-mode">${esc(trExact('Upscaler mode'))}</label>
            ${renderUpscalerModeSelectHtml('quick-upscaler-mode', upscalerModeDim)}
          </div>
          <div class="quick-modal-tile quick-modal-tile-fg">
            <span class="quick-tile-label">${esc(trExact('Frame generation'))}</span>
            <div class="quick-modal-fg-pair">
              ${renderSegmentedHtml('setting', 'frame_generation', settingValue('frame_generation'), frameGenerationOptions(), fgDim)}
              ${renderSegmentedHtml('setting', 'frame_generator', settingValue('frame_generator'), segmentedTitleControls.frame_generator, fgGenDim)}
            </div>
          </div>
          <div class="quick-modal-tile">
            <label class="quick-tile-label" for="quick-dlss-preset">${esc(trExact('DLSS Render Preset'))}</label>
            <div class="select-wrap">
              <select id="quick-dlss-preset" class="select-native" data-option="dlssPreset">
                ${([
                  ['default', trExact('Default (K)')],
                  ['K', 'K'],
                  ['L', 'L'],
                  ['M', 'M'],
                  ['J', 'J'],
                ] as [string, string][])
                  .map(([v, l]) => `<option value="${esc(v)}"${config.launch.dlssPreset === v ? ' selected' : ''}>${esc(l)}</option>`)
                  .join('')}
              </select>
              <span class="select-chevron">${icons.chevron}</span>
            </div>
          </div>
          <div class="quick-modal-tile">
            <label class="quick-tile-label" for="quick-draw-scale">${esc(trExact('Draw distance scale'))}</label>
            ${renderDrawScaleSelectHtml('quick-draw-scale')}
          </div>
          <div class="quick-modal-tile">
            <span class="quick-tile-label">${esc(trExact('Texture detail'))}</span>
            ${renderSegmentedHtml('setting', 'texture_detail', settingValue('texture_detail'), segmentedTitleControls.texture_detail)}
          </div>
          <div class="quick-modal-tile">
            <span class="quick-tile-label">${esc(trExact('Motion blur'))}</span>
            ${renderSegmentedHtml('setting', 'motion_blur', settingValue('motion_blur'), segmentedTitleControls.motion_blur)}
          </div>
          <div class="quick-modal-tile${sharpDim ? ' is-dimmed' : ''}">
            <label class="quick-tile-label" for="quick-sharpening">${esc(trExact('Upscaler sharpening'))}</label>
            <div class="slider-control">
              <input type="range" id="quick-sharpening" class="slider-input ${sharpSl.isDefault ? 'is-default' : ''}"
                data-slider="upscaler_sharpening" min="${sharpSl.min}" max="${sharpSl.max}" step="1" value="${sharpSl.index}"
                style="--fill:${sharpSl.pct}%" aria-label="${esc(trExact('Upscaler sharpening'))}"${sharpDim ? ' disabled' : ''}>
              <span class="slider-readout ${sharpSl.isDefault ? 'is-default' : ''}" id="slider-readout-upscaler_sharpening">${esc(sharpSl.text)}</span>
            </div>
          </div>
          <div class="quick-modal-tile quick-modal-tile-row">
            <div class="quick-tile-copy">
              <label class="quick-tile-label" for="quick-rain-fix">${esc(trExact('Rain Fix (Experimental)'))}</label>
              <small class="quick-tile-hint">${esc(t('quickModal.rainFixHint'))}</small>
            </div>
            <label class="switch">
              <input id="quick-rain-fix" type="checkbox" data-option="rainFix"${config.launch.rainFix ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>
        <footer class="quick-modal-foot">
          <button type="button" class="btn sm ghost" data-action="reset-auto-tune">
            ${icons.revert}<span>${esc(t('quickModal.resetOptimized'))}</span>
          </button>
          <div class="quick-modal-foot-right">
            <button type="button" class="btn sm" data-action="quick-open-advanced">
              ${icons.settings}<span>${esc(t('quickModal.openAdvanced'))}</span>
            </button>
            <button type="button" class="btn sm primary" data-action="close-quick-modal">
              ${icons.check}<span>${esc(t('quickModal.done'))}</span>
            </button>
          </div>
        </footer>
      </section>
    </div>`
}

function renderClassicUpgradeModal(): string {
  const classicVersion = classicRollbackStatus?.classicVersion ?? ''
  const busy = classicRollbackBusy || isBusyProcess() || runtimeBusy
  return `
    <div class="quick-modal-backdrop" id="classic-modal-backdrop">
      <section class="port-modal-dialog" role="dialog" aria-modal="true" aria-labelledby="classic-modal-title">
        <header class="quick-modal-head">
          <div class="quick-modal-head-copy">
            <h2 class="quick-modal-title" id="classic-modal-title">${esc(t('updates.classicTitle'))}</h2>
            <p class="quick-modal-sub">${esc(t('updates.classicSub'))}</p>
          </div>
        </header>
        <ul class="port-modal-features">
          <li>${esc(t('updates.classicFeatureEngine'))}</li>
          <li>${esc(t('updates.classicFeatureUi'))}</li>
          <li>${esc(t('updates.classicFeatureInput'))}</li>
          <li>${esc(t('updates.classicFeatureMods'))}</li>
        </ul>
        <div class="port-caution-box" role="note">
          <h3 class="port-caution-title">${esc(t('updates.classicCautionTitle'))}</h3>
          <p class="port-caution-body">${esc(t('updates.classicCautionBody', { version: classicVersion }))}</p>
        </div>
        ${classicModalError ? `<p class="hero-activation-msg is-error" role="alert">${esc(classicModalError)}</p>` : ''}
        <div class="port-modal-actions">
          <button type="button" class="btn" data-action="classic-rollback"${busy ? ' disabled' : ''}>
            ${esc(classicRollbackBusy ? t('updates.classicRollbackBusy', { version: classicVersion }) : t('updates.classicRollbackBtn'))}
          </button>
          <button type="button" class="btn primary" id="classic-continue-btn" data-action="classic-continue"${classicRollbackBusy ? ' disabled' : ''}>
            ${esc(t('updates.classicContinueBtn'))}
          </button>
        </div>
      </section>
    </div>`
}

function formatGbShort(bytes: number): string {
  const gb = Math.max(0, bytes) / 1073741824
  return `${gb.toFixed(1)} GB`
}

function activeUpdateSpace(): SpacePreflight | null {
  return updateSpaceCheck ?? updateInfo?.spaceCheck ?? null
}

function isMajorV1Target(version: string | undefined | null): boolean {
  if (!version) return false
  const clean = version.trim().replace(/^v/i, '')
  const major = Number.parseInt(clean.split('.')[0] ?? '0', 10)
  return Number.isFinite(major) && major >= 1
}

function isV1BridgeRebarReady(): boolean {
  return (
    rebarStatus?.status === 'ready' ||
    rebarStatus?.status === 'compat_only' ||
    rebarStatus?.status === 'dev_mode_needed' ||
    rebarStatus?.status === 'dev_mode_off'
  )
}

function clearV1BridgeCountdown(): void {
  if (v1BridgeCountdownTimer !== null) {
    window.clearInterval(v1BridgeCountdownTimer)
    v1BridgeCountdownTimer = null
  }
}

function startV1BridgeCountdown(seconds = 5): void {
  clearV1BridgeCountdown()
  v1BridgeCountdownSec = seconds
  v1BridgeCountdownTimer = window.setInterval(() => {
    if (v1BridgeCountdownSec > 0) {
      v1BridgeCountdownSec -= 1
      if (releaseNotesModalOpen) {
        updateV1BridgeAcceptButton()
      }
    }
    if (v1BridgeCountdownSec <= 0) {
      clearV1BridgeCountdown()
    }
  }, 1000)
}

function updateV1BridgeAcceptButton(): void {
  const btn = el<HTMLButtonElement>('v1-bridge-accept-btn')
  if (!btn || !updateInfo) return
  const space = activeUpdateSpace()
  const spaceBlocked = Boolean(space && !space.ok)
  const rebarReady = isV1BridgeRebarReady()
  const busy = isBusyProcess() || runtimeBusy || updateInstalling || checkingUpdateSpace || rebarChecking || rebarAutoEnabling
  if (v1BridgeCountdownSec > 0) {
    btn.disabled = true
    btn.textContent = t('v1Bridge.acceptCountdown', { sec: v1BridgeCountdownSec })
  } else if (!rebarReady) {
    btn.disabled = true
    btn.textContent = t('v1Bridge.acceptBlockedRebar')
  } else if (spaceBlocked) {
    btn.disabled = true
    btn.textContent = t('v1Bridge.acceptBlockedSpace')
  } else {
    btn.disabled = busy
    btn.textContent = t('v1Bridge.acceptBtn', { version: updateInfo.latestVersion })
  }
}

function renderV1BridgeModal(): string {
  if (!updateInfo) return ''
  const sizeText = updateInfo.assetSize ? ` · ${formatBytes(updateInfo.assetSize)}` : ''
  const currentVer = updateInfo.currentVersion
  const targetVer = updateInfo.latestVersion
  const space = activeUpdateSpace()
  const spaceBlocked = Boolean(space && !space.ok)
  const rebar = rebarStatus
  const rebarReady = rebar?.status === 'ready'
  const isCompatOnly = rebar?.status === 'compat_only'
  const isDevOff = rebar?.status === 'dev_mode_needed' || rebar?.status === 'dev_mode_off'
  const isUnsupported = rebar?.status === 'unsupported_gpu'
  const isNonNvidia = rebar?.status === 'non_nvidia'
  const busy = isBusyProcess() || runtimeBusy || updateInstalling || checkingUpdateSpace || rebarChecking || rebarAutoEnabling

  const suppressOptionalRebarTip =
    rebar?.isLaptop === true && (rebar?.routingCase === 3 || Boolean(rebar?.showOptionalRebarTip))
  let rebarHtml = ''
  if (rebarReady) {
    rebarHtml = `
      <div class="v1-bridge-rebar-box is-ready" role="status">
        <h3 class="v1-bridge-rebar-title">${esc(t('v1Bridge.rebarReadyTitle'))}</h3>
        <p class="v1-bridge-rebar-why">${esc(t('v1Bridge.rebarReadyBody'))}</p>
        ${rebar?.reason ? `<p class="v1-bridge-rebar-tech" dir="ltr">${esc(rebar.reason)}</p>` : ''}
      </div>`
  } else if (isCompatOnly) {
    rebarHtml = `
      <div class="v1-bridge-rebar-box is-ready" role="status">
        <h3 class="v1-bridge-rebar-title">${esc(t('v1Bridge.compatOnlyTitle'))}</h3>
        <p class="v1-bridge-rebar-why">${esc(t('v1Bridge.compatOnlyBody', { current: currentVer }))}</p>
        <div class="v1-bridge-rebar-actions">
          <button type="button" class="btn sm" data-action="recheck-rebar"${rebarChecking || rebarAutoEnabling ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('v1Bridge.recheckRebarBtn'))}</span></button>
        </div>
      </div>`
  } else if (!suppressOptionalRebarTip) {
    const why = isDevOff
      ? t('v1Bridge.rebarWhyDev')
      : isUnsupported
        ? t('v1Bridge.rebarWhyUnsupported', { current: currentVer })
        : isNonNvidia
          ? t('v1Bridge.rebarWhyNonNvidia')
          : t('v1Bridge.rebarWhyOff')
    const steps: string[] = []
    if (isDevOff) {
      steps.push(t('v1Bridge.rebarStepDev'))
    } else if (!isUnsupported) {
      steps.push(t('v1Bridge.rebarStepDriver'))
    }
    steps.push(t('v1Bridge.rebarStepStay', { current: currentVer }))
    rebarHtml = `
      <div class="v1-bridge-rebar-box" role="status">
        <h3 class="v1-bridge-rebar-title">${esc(t('v1Bridge.rebarBlockedTitle'))}</h3>
        <p class="v1-bridge-rebar-why">${esc(why)}</p>
        <p class="v1-bridge-rebar-steps-label">${esc(t('v1Bridge.rebarStepsTitle'))}</p>
        <ol class="v1-bridge-rebar-steps">
          ${steps.map(step => `<li>${esc(step)}</li>`).join('')}
        </ol>
        ${rebar?.reason ? `<p class="v1-bridge-rebar-tech" dir="ltr">${esc(rebar.reason)}</p>` : ''}
        <div class="v1-bridge-rebar-actions">
          ${
            isDevOff || (!isUnsupported && Boolean(rebar?.needsDevMode) && !rebar?.devModeEnabled)
              ? `<button type="button" class="btn sm primary" data-action="auto-enable-rebar"${rebarAutoEnabling || rebarChecking ? ' disabled' : ''}>${esc(rebarAutoEnabling ? t('v1Bridge.autoEnableBusy') : t('v1Bridge.autoEnableBtn'))}</button>`
              : ''
          }
          ${
            isDevOff || (!isUnsupported && Boolean(rebar?.needsDevMode) && !rebar?.devModeEnabled)
              ? `<button type="button" class="btn sm" data-action="open-dev-settings"${rebarAutoEnabling ? ' disabled' : ''}>${esc(t('v1Bridge.openDevSettingsBtn'))}</button>`
              : ''
          }
          <button type="button" class="btn sm" data-action="recheck-rebar"${rebarChecking || rebarAutoEnabling ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('v1Bridge.recheckRebarBtn'))}</span></button>
        </div>
      </div>`
  }

  const spaceBoxHtml = space
    ? `<div class="port-space-box${spaceBlocked ? ' is-blocked' : ''}" role="${spaceBlocked ? 'alert' : 'status'}">
        <h3 class="port-space-title">${esc(spaceBlocked ? t('updates.spaceBlockedTitle') : t('updates.spaceReadyTitle'))}</h3>
        <ul class="port-space-list">
          ${space.drives
            .map(d =>
              `<li>${esc(
                d.ok
                  ? t('updates.spaceReadyLine', {
                      drive: d.drive,
                      free: formatGbShort(d.freeBytes),
                      required: formatGbShort(d.requiredBytes),
                    })
                  : t('updates.spaceBlockedLine', {
                      drive: d.drive,
                      free: formatGbShort(d.freeBytes),
                      required: formatGbShort(d.requiredBytes),
                      shortage: formatGbShort(d.shortageBytes),
                    }),
              )}</li>`,
            )
            .join('')}
        </ul>
        ${spaceBlocked ? `<p class="port-space-hint">${esc(t('updates.spaceBlockedHint'))}</p>` : ''}
      </div>`
    : ''

  let acceptLabel = t('v1Bridge.acceptBtn', { version: targetVer })
  let acceptDisabled = busy
  if (v1BridgeCountdownSec > 0) {
    acceptLabel = t('v1Bridge.acceptCountdown', { sec: v1BridgeCountdownSec })
    acceptDisabled = true
  } else if (!isV1BridgeRebarReady()) {
    acceptLabel = t('v1Bridge.acceptBlockedRebar')
    acceptDisabled = true
  } else if (spaceBlocked) {
    acceptLabel = t('v1Bridge.acceptBlockedSpace')
    acceptDisabled = true
  }

  return `
    <div class="quick-modal-backdrop" id="release-notes-backdrop">
      <section class="port-modal-dialog v1-bridge-dialog" role="dialog" aria-modal="true" aria-labelledby="release-notes-title">
        <header class="quick-modal-head">
          <div class="quick-modal-head-copy">
            <span class="v1-bridge-kicker">${esc(t('v1Bridge.kicker'))}</span>
            <h2 class="quick-modal-title" id="release-notes-title">${esc(t('v1Bridge.title', { version: targetVer }))}</h2>
            <p class="quick-modal-sub">${esc(t('v1Bridge.sub', { current: currentVer, size: sizeText }))}</p>
          </div>
          <button type="button" class="btn sm icon-only ghost" id="release-notes-close" data-action="v1-bridge-stay" aria-label="${esc(t('v1Bridge.stayBtn', { current: currentVer }))}">
            ${icons.close}
          </button>
        </header>
        <div class="v1-bridge-body">
          <div class="port-caution-box" role="note">
            <h3 class="port-caution-title">${esc(t('v1Bridge.shaderWarnTitle'))}</h3>
            <p class="port-caution-body">${esc(t('v1Bridge.shaderWarnBody', { current: currentVer }))}</p>
          </div>
          <div class="v1-bridge-grid">
            <div class="v1-bridge-panel">
              <h3>${esc(t('v1Bridge.featuresTitle'))}</h3>
              <ul class="port-modal-features">
                <li>${esc(t('v1Bridge.featurePerf'))}</li>
                <li>${esc(t('v1Bridge.featureVisuals'))}</li>
                <li>${esc(t('v1Bridge.featureQol'))}</li>
              </ul>
            </div>
            <div class="v1-bridge-panel is-safe">
              <h3>${esc(t('v1Bridge.safeTitle'))}</h3>
              <p>${esc(t('v1Bridge.safeBody', { current: currentVer }))}</p>
            </div>
          </div>
          ${rebarHtml}
          ${spaceBoxHtml}
        </div>
        <div class="port-modal-actions">
          <button type="button" class="btn" id="v1-bridge-stay-btn" data-action="v1-bridge-stay">${esc(t('v1Bridge.stayBtn', { current: currentVer }))}</button>
          <button type="button" class="btn" data-action="recheck-update-space"${checkingUpdateSpace || updateInstalling ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('updates.checkSpaceAgain'))}</span></button>
          <button type="button" class="btn primary" id="v1-bridge-accept-btn" data-action="confirm-install-update"${acceptDisabled ? ' disabled' : ''}>
            ${esc(acceptLabel)}
          </button>
        </div>
      </section>
    </div>`
}

function renderReleaseNotesModal(): string {
  if (!updateInfo) return ''
  if (isMajorV1Target(updateInfo.latestVersion)) {
    return renderV1BridgeModal()
  }
  const sizeText = updateInfo.assetSize ? ` · ${formatBytes(updateInfo.assetSize)}` : ''
  const space = activeUpdateSpace()
  const spaceBlocked = Boolean(space && !space.ok)
  const busy = isBusyProcess() || runtimeBusy || updateInstalling || checkingUpdateSpace || spaceBlocked
  const notesText = updateInfo.notes?.trim() || t('updates.releaseNotesEmpty')
  const spaceBoxHtml = space
    ? `<div class="port-space-box${spaceBlocked ? ' is-blocked' : ''}" role="${spaceBlocked ? 'alert' : 'status'}">
        <h3 class="port-space-title">${esc(spaceBlocked ? t('updates.spaceBlockedTitle') : t('updates.spaceReadyTitle'))}</h3>
        <ul class="port-space-list">
          ${space.drives
            .map(d =>
              `<li>${esc(
                d.ok
                  ? t('updates.spaceReadyLine', {
                      drive: d.drive,
                      free: formatGbShort(d.freeBytes),
                      required: formatGbShort(d.requiredBytes),
                    })
                  : t('updates.spaceBlockedLine', {
                      drive: d.drive,
                      free: formatGbShort(d.freeBytes),
                      required: formatGbShort(d.requiredBytes),
                      shortage: formatGbShort(d.shortageBytes),
                    }),
              )}</li>`,
            )
            .join('')}
        </ul>
        ${spaceBlocked ? `<p class="port-space-hint">${esc(t('updates.spaceBlockedHint'))}</p>` : ''}
      </div>`
    : ''
  return `
    <div class="quick-modal-backdrop" id="release-notes-backdrop">
      <section class="port-modal-dialog" role="dialog" aria-modal="true" aria-labelledby="release-notes-title">
        <header class="quick-modal-head">
          <div class="quick-modal-head-copy">
            <h2 class="quick-modal-title" id="release-notes-title">${esc(t('updates.releaseNotesTitle', { version: updateInfo.latestVersion }))}</h2>
            <p class="quick-modal-sub">${esc(t('updates.releaseNotesSub', { current: updateInfo.currentVersion, size: sizeText, source: updateInfo.source ?? 'GitHub' }))}</p>
          </div>
          <button type="button" class="btn sm icon-only ghost" id="release-notes-close" data-action="close-release-notes" aria-label="${esc(t('updates.releaseNotesLater'))}">
            ${icons.close}
          </button>
        </header>
        <div class="port-safe-pill" role="note">
          ${icons.check}<span>${esc(t('updates.savesProtectedPill'))}</span>
        </div>
        ${spaceBoxHtml}
        <div class="port-release-notes-box">${esc(notesText)}</div>
        <div class="port-modal-actions">
          <button type="button" class="btn" data-action="close-release-notes">${esc(t('updates.releaseNotesLater'))}</button>
          <button type="button" class="btn" data-action="recheck-update-space"${checkingUpdateSpace || updateInstalling ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('updates.checkSpaceAgain'))}</span></button>
          <button type="button" class="btn primary" id="release-notes-proceed-btn" data-action="confirm-install-update"${busy ? ' disabled' : ''}>
            ${esc(t('updates.releaseNotesProceed'))}
          </button>
        </div>
      </section>
    </div>`
}

function renderUpdateDiskModal(preflight: UpdateDiskPreflight): string {
  if (preflight.status === 'needs_v06_cleanup') {
    const drive = preflight.drive
    const requiredGb = formatGbShort(preflight.requiredBytes)
    const freeGb = formatGbShort(preflight.freeBytes)
    const cacheGb = formatGbShort(preflight.v06CacheBytes)
    return `
      <div class="quick-modal-backdrop" id="update-disk-backdrop">
        <section class="port-modal-dialog update-disk-dialog" id="update-disk-cleanup-modal" role="dialog" aria-modal="true" aria-labelledby="update-disk-cleanup-title">
          <header class="quick-modal-head">
            <div class="quick-modal-head-copy">
              <h2 class="quick-modal-title" id="update-disk-cleanup-title">${esc(t('updateDiskGate.cleanupTitle'))}</h2>
            </div>
            <button type="button" class="btn sm icon-only ghost" data-action="close-update-disk-modal" aria-label="${esc(t('updateDiskGate.stayOnCurrentBtn'))}">
              ${icons.close}
            </button>
          </header>
          <div class="update-disk-body">
            <p class="update-disk-text">${esc(t('updateDiskGate.cleanupBody', { drive, requiredGb, freeGb, cacheGb }))}</p>
            <div class="update-disk-stats" role="status">
              <div class="update-disk-stat"><span class="update-disk-stat-label">${esc(drive)}</span><strong dir="ltr">${esc(freeGb)} / ${esc(requiredGb)} GB</strong></div>
              <div class="update-disk-stat is-cache"><span class="update-disk-stat-label">cache-v06/</span><strong dir="ltr">${esc(cacheGb)} GB</strong></div>
            </div>
          </div>
          <div class="port-modal-actions">
            <button type="button" class="btn" id="update-disk-stay-btn" data-action="close-update-disk-modal">${esc(t('updateDiskGate.stayOnCurrentBtn'))}</button>
            <button type="button" class="btn primary" id="update-disk-delete-btn" data-action="confirm-delete-cache-update">${esc(t('updateDiskGate.deleteAndUpdateBtn'))}</button>
          </div>
        </section>
      </div>`
  }

  const drive = preflight.drive
  const shortageGb = formatGbShort(preflight.shortageBytes)
  return `
    <div class="quick-modal-backdrop" id="update-disk-backdrop">
      <section class="port-modal-dialog update-disk-dialog is-blocked" id="update-disk-insufficient-modal" role="alertdialog" aria-modal="true" aria-labelledby="update-disk-insufficient-title">
        <header class="quick-modal-head">
          <div class="quick-modal-head-copy">
            <h2 class="quick-modal-title" id="update-disk-insufficient-title">${esc(t('updateDiskGate.insufficientTitle'))}</h2>
          </div>
          <button type="button" class="btn sm icon-only ghost" data-action="close-update-disk-modal" aria-label="${esc(t('updateDiskGate.closeBtn'))}">
            ${icons.close}
          </button>
        </header>
        <div class="update-disk-body">
          <p class="update-disk-text">${esc(t('updateDiskGate.insufficientBody', { drive, shortageGb }))}</p>
        </div>
        <div class="port-modal-actions">
          <button type="button" class="btn primary" id="update-disk-close-btn" data-action="close-update-disk-modal">${esc(t('updateDiskGate.closeBtn'))}</button>
        </div>
      </section>
    </div>`
}

function syncQuickModal(preserveFocus = false): void {
  const root = el('modal-root')
  if (!root) return

  if (classicModalOpen && classicRollbackStatus?.available && !classicRollbackStatus.confirmedUpgrade) {
    root.hidden = false
    root.innerHTML = renderClassicUpgradeModal()
    if (!preserveFocus) el('classic-continue-btn')?.focus({ preventScroll: true })
    return
  }

  if (updateDiskModal) {
    root.hidden = false
    root.innerHTML = renderUpdateDiskModal(updateDiskModal)
    if (!preserveFocus) {
      const targetId = updateDiskModal.status === 'needs_v06_cleanup' ? 'update-disk-stay-btn' : 'update-disk-close-btn'
      el(targetId)?.focus({ preventScroll: true })
    }
    return
  }

  if (releaseNotesModalOpen && updateInfo?.updateAvailable) {
    root.hidden = false
    root.innerHTML = renderReleaseNotesModal()
    if (!preserveFocus) {
      if (isMajorV1Target(updateInfo.latestVersion)) {
        el('v1-bridge-stay-btn')?.focus({ preventScroll: true })
      } else {
        el('release-notes-proceed-btn')?.focus({ preventScroll: true })
      }
    }
    return
  }

  if (experimentalUnlocked && experimentalChannelModalOpen && experimentalChannelInfo) {
    root.hidden = false
    root.innerHTML = renderExperimentalChannelModal()
    if (!preserveFocus) el('channel-modal-confirm-btn')?.focus({ preventScroll: true })
    return
  }

  if (!quickModalOpen || tab !== 'Play') {
    root.hidden = true
    root.innerHTML = ''
    return
  }
  const activeEl = preserveFocus ? document.activeElement : null
  const activeId = activeEl instanceof HTMLElement ? activeEl.id : ''
  const activeSegKind = activeEl instanceof HTMLElement ? activeEl.dataset.segKind : undefined
  const activeSegKey = activeEl instanceof HTMLElement ? activeEl.dataset.segKey : undefined
  const activeSegValue = activeEl instanceof HTMLElement ? activeEl.dataset.segValue : undefined

  root.hidden = false
  root.innerHTML = renderQuickSettingsModal()

  if (preserveFocus) {
    const nextFocus = activeSegKey && activeSegValue !== undefined
      ? root.querySelector<HTMLElement>(
          `button[data-seg-kind="${CSS.escape(activeSegKind ?? '')}"][data-seg-key="${CSS.escape(activeSegKey)}"][data-seg-value="${CSS.escape(activeSegValue)}"]`,
        )
      : activeId
        ? el(activeId)
        : null
    nextFocus?.focus({ preventScroll: true })
  }
}

function renderHeroPlayCard(): string {
  const gate = getPlayGateState()
  const isPlaying = !!process?.active && process.kind === 'play'
  const btnDisabled = isPlaying ? !gate.canStopActive : !gate.canLaunchPlay
  lastRenderedGateReason = gate.reason
  const stateSig = `${gate.reason}|${ready ? '1' : '0'}|${areRuntimesReady() ? '1' : '0'}|${shaderPrepChecked ? '1' : '0'}|${shaderPrep.verified ? '1' : '0'}|${stopping ? '1' : '0'}`

  return `
    <section class="dukkan-hero-card" aria-label="${esc(t('brand.wordmark'))}">
      <div class="dukkan-hero-row">
        <div class="dukkan-hero-copy">
          <div class="dukkan-hero-top">
            <span class="dukkan-hero-eyebrow">
              <img src="${dukkanMarkUrl}" alt="" aria-hidden="true">
              <span>${esc(t('brand.heroBadge'))}</span>
            </span>
            <span class="dukkan-hero-status" id="hero-status-pill">
              <span class="dot ${gate.dotClass}"></span>
              <span>${esc(gate.statusText)}</span>
            </span>
          </div>
          <h2 class="dukkan-hero-title" id="hero-title">${esc(gate.heroTitle)}</h2>
          <p class="dukkan-hero-sub" id="hero-sub">${esc(gate.heroSub)}</p>
        </div>
        <div class="dukkan-hero-actions">
          <button type="button" class="btn primary btn-launch btn-hero-play${isPlaying ? ' is-running' : ''}" id="hero-launch" data-action="hero-play" data-state-key="${esc(`${isPlaying ? '1' : '0'}|${gate.buttonLabel}`)}"${btnDisabled ? ' disabled' : ''}>
            ${isPlaying ? icons.stop : icons.play}<span>${esc(gate.buttonLabel)}</span>
          </button>
          ${config.simpleMode ? '' : `<button type="button" class="btn sm" id="hero-graphics-btn" data-jump-settings="graphics">
            ${icons.settings}<span>${esc(t('actions.openGraphicsEngine'))}</span>
          </button>`}
        </div>
      </div>
      <div id="hero-shader-area" data-state-sig="${esc(stateSig)}">${renderHeroShaderArea(gate)}</div>
    </section>`
}

function renderPlay(): string {
  if (!ready) {
    return `
      <div class="play-stack">
        ${renderFirstRunSetup()}
        <footer class="facts-bar" id="play-facts">${renderFactsBarInner()}</footer>
      </div>`
  }

  return `
    <div class="play-stack">
      ${renderAutoPrepBanner()}
      ${renderGameUpdateBanner()}
      ${renderHeroPlayCard()}
      <div class="home-fix-slot" id="home-fix-slot">${renderHomePcFixAlert()}</div>
      ${renderHomeQuickStrip()}
      ${renderSmartTuneCard()}
      <div class="facts-bar" id="play-facts">${renderFactsBarInner()}</div>
      <section class="live-panel" id="hero-telemetry" aria-label="${esc(t('status.liveStatsLabel'))}" hidden>
        <div class="live-stat">
          <span class="live-stat-label">${esc(t('play.frameRateLabel'))}</span>
          <span class="live-stat-val" id="telemetry-fps">—</span>
        </div>
        <div class="live-stat">
          <span class="live-stat-label">${esc(t('play.frameTimeLabel'))}</span>
          <span class="live-stat-val" id="telemetry-ms">—</span>
        </div>
        <div class="live-stat">
          <span class="live-stat-label">${esc(t('play.sessionLabel'))}</span>
          <span class="live-stat-val" id="telemetry-elapsed">00:00</span>
        </div>
      </section>
    </div>`
}

/* ============================================================================
 * SETTINGS VIEW (Downhill Revived Style: Clean Tabs, Flat Rows, Auto-Save)
 * ============================================================================ */

function renderTitleSettingRow(def: Definition): string {
  const isRes = def.launchOnly && def.key === 'resolution'
  const current = isRes ? config.launch.resolution : settingValue(def.key)
  const modified = isRes ? isLaunchModified('resolution') : isTitleModified(def.key)
  const dim = getFieldDimState(def.key)
  const id = 'setting-' + def.key
  const desc = dim.disabled && dim.offHint ? dim.offHint : friendlyDescriptions[def.key] ?? def.description

  let controlHtml = ''
  let cellClass = 'setting-control-cell'

  if (!isRes && (def.key === 'upscaler_sharpening' || def.key === 'gamma' || def.key === 'first_person_fov' || hdrSliderFields.includes(def.key))) {
    const sl = formatSliderReadout(def.key, current)
    controlHtml = `
      <div class="slider-control">
        <input type="range" id="${id}" class="slider-input ${sl.isDefault ? 'is-default' : ''}"
          data-slider="${esc(def.key)}" min="${sl.min}" max="${sl.max}" step="1" value="${sl.index}"
          style="--fill:${sl.pct}%" aria-label="${esc(trExact(def.label))}"${dim.disabled ? ' disabled' : ''}>
        <span class="slider-readout ${sl.isDefault ? 'is-default' : ''}" id="slider-readout-${esc(def.key)}">${esc(sl.text)}</span>
      </div>`
  } else if (!isRes && segmentedTitleControls[def.key]) {
    const segOptions = def.key === 'frame_generation' ? frameGenerationOptions() : segmentedTitleControls[def.key]
    controlHtml = renderSegmentedHtml('setting', def.key, current, segOptions, dim.disabled)
  } else if (!isRes && isBinarySwitchDef(def)) {
    controlHtml = renderSegmentedHtml(
      'setting',
      def.key,
      current,
      [
        { value: 'default', label: t('settings.auto') },
        { value: 'off', label: t('settings.off') },
        { value: 'on', label: t('settings.on') },
      ],
      dim.disabled,
    )
  } else if (!isRes && def.key === 'upscaler_mode') {
    cellClass += ' wide'
    controlHtml = renderUpscalerModeSelectHtml(id, dim.disabled)
  } else {
    cellClass += ' wide'
    const defaultLabel = isRes
      ? t('settings.autoDesktop')
      : def.defaultDetail
        ? `${t('settings.auto')} (${formatChoiceLabel(def.defaultDetail)})`
        : t('settings.auto')
    const opts: [string, string][] = [
      ['default', defaultLabel],
      ...choicesFor(def.key, def.choices).map(choice => [choice, formatChoiceLabel(choice)] as [string, string]),
    ]
    const attr = isRes ? 'data-option="resolution"' : `data-setting="${esc(def.key)}"`
    controlHtml = `
      <div class="select-wrap">
        <select id="${id}" class="select-native" ${attr}${dim.disabled ? ' disabled' : ''}>
          ${opts.map(([v, l]) => `<option value="${esc(v)}"${current === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
        </select>
        <span class="select-chevron">${icons.chevron}</span>
      </div>`
  }

  const defLabel = trExact(def.label)
  const resetTitle = t('actions.resetField', { label: defLabel })
  return `
    <div class="setting-row ${modified ? 'is-modified' : ''} ${dim.disabled ? 'is-dimmed' : ''}" data-row-key="${esc(def.key)}">
      <div class="setting-info">
        <div class="setting-label-row">
          <label class="setting-label" for="${id}">${esc(defLabel)}</label>
          ${renderRowFitBadges(def.key)}
          <span class="mod-dot" title="${esc(t('status.modifiedTip'))}"></span>
        </div>
        <p class="setting-desc">${esc(trExact(desc))}</p>
        ${renderRowFitAdvice(def.key)}
      </div>
      <div class="${cellClass}">
        <button type="button" class="btn sm icon-only ghost revert-btn"
          data-revert-kind="${isRes ? 'option' : 'setting'}" data-revert-key="${esc(def.key)}"
          title="${esc(resetTitle)}" aria-label="${esc(resetTitle)}"${dim.disabled ? ' disabled' : ''}>${icons.revert}</button>
        ${controlHtml}
      </div>
    </div>`
}

function renderLaunchFieldRow(field: LaunchFieldMeta): string {
  const id = field.control === 'dll' ? 'path-mfgUnlocker' : 'option-' + field.key
  const val = config.launch[field.key]
  const modified = isLaunchModified(field.key)
  const dim = getFieldDimState(field.key)

  let desc = dim.disabled && dim.offHint ? dim.offHint : field.description
  let extraAction = ''

  if (field.key === 'useMfgUnlocker' && !dim.disabled) {
    const stack = dlssFgStackState()
    if (stack.checked) {
      if (stack.streamlineReady && stack.mfgReady) {
        desc = t('settings.mfgVerifiedDesc')
      } else {
        desc = t('settings.mfgNeedsRuntimeDesc')
        extraAction = `<button type="button" class="btn sm primary" data-action="install-dlss-fg">${icons.download}<span>${esc(t('actions.install'))}</span></button>`
      }
    }
  }

  if (field.control === 'dll') {
    const strVal = String(val ?? '')
    const fieldLabel = trExact(field.label)
    const clearLabel = t('actions.clearField', { label: fieldLabel })
    return `
      <div class="setting-row is-path-row ${modified ? 'is-modified' : ''}" data-row-key="${esc(field.key)}">
        <div class="setting-path-head">
          <div class="setting-info">
            <div class="setting-label-row">
              <label class="setting-label" for="${id}">${esc(fieldLabel)}</label>
              ${renderRowFitBadges(field.key)}
              <span class="mod-dot" title="${esc(t('status.modifiedTip'))}"></span>
            </div>
            <p class="setting-desc">${esc(trExact(desc))}</p>
            ${renderRowFitAdvice(field.key)}
          </div>
          <button type="button" class="btn sm icon-only ghost revert-btn"
            data-revert-kind="option" data-revert-key="${esc(field.key)}"
            title="${esc(clearLabel)}" aria-label="${esc(clearLabel)}">${icons.revert}</button>
        </div>
        <div class="path-input-group">
          <input class="input" id="${id}" data-path="mfgUnlocker" spellcheck="false"
            value="${esc(strVal)}" placeholder="${esc(t('settings.mfgCustomPlaceholder'))}" title="${esc(strVal)}">
          ${strVal ? `<button type="button" class="btn sm icon-only ghost" data-clear-path="mfgUnlocker" title="${esc(t('actions.clearOverride'))}" aria-label="${esc(t('actions.clearOverride'))}">${icons.close}</button>` : ''}
          <button type="button" class="btn sm" data-pick="mfgUnlocker">${icons.folder}<span>${esc(t('actions.browse'))}</span></button>
        </div>
      </div>`
  }

  let controlHtml = ''
  let cellClass = 'setting-control-cell'

  if (field.control === 'segmented' && field.choices) {
    controlHtml = renderSegmentedHtml(
      'option',
      field.key,
      String(val),
      field.choices.map(([v, l]) => ({ value: v, label: l })),
      dim.disabled,
      trExact(field.label),
    )
  } else if (field.control === 'select' && field.choices) {
    cellClass += ' wide'
    controlHtml = `
      <div class="select-wrap">
        <select id="${id}" class="select-native" data-option="${esc(field.key)}"${dim.disabled ? ' disabled' : ''}>
          ${field.choices.map(([v, l]) => `<option value="${esc(v)}"${String(val) === v ? ' selected' : ''}>${esc(trExact(l))}</option>`).join('')}
        </select>
        <span class="select-chevron">${icons.chevron}</span>
      </div>`
  } else if (field.control === 'toggle') {
    controlHtml = `
      ${extraAction}
      <label class="switch">
        <input id="${id}" type="checkbox" data-option="${esc(field.key)}"${val ? ' checked' : ''}${dim.disabled ? ' disabled' : ''}>
        <span class="switch-track"></span>
      </label>`
  } else {
    cellClass += ' num-cell'
    controlHtml = `
      <div class="num-wrap ${field.unit ? 'has-unit' : ''}">
        <input id="${id}" class="input" type="number" data-option="${esc(field.key)}"
          value="${val == null ? '' : esc(val)}"
          ${field.min != null ? `min="${field.min}"` : ''}
          ${field.max != null ? `max="${field.max}"` : ''}
          step="${field.control === 'integer' ? '1' : 'any'}"
          placeholder="${esc(trExact(field.placeholder ?? ''))}"${dim.disabled ? ' disabled' : ''}>
        ${field.unit ? `<span class="num-unit">${esc(field.unit)}</span>` : ''}
      </div>`
  }

  const fieldLabel = trExact(field.label)
  const resetTitle = t('actions.resetField', { label: fieldLabel })
  return `
    <div class="setting-row ${modified ? 'is-modified' : ''} ${dim.disabled ? 'is-dimmed' : ''}" data-row-key="${esc(field.key)}">
      <div class="setting-info">
        <div class="setting-label-row">
          <label class="setting-label" for="${id}">${esc(fieldLabel)}</label>
          ${renderRowFitBadges(field.key)}
          <span class="mod-dot" title="${esc(t('status.modifiedTip'))}"></span>
        </div>
        <p class="setting-desc">${esc(trExact(desc))}</p>
        ${renderRowFitAdvice(field.key)}
      </div>
      <div class="${cellClass}">
        <button type="button" class="btn sm icon-only ghost revert-btn"
          data-revert-kind="option" data-revert-key="${esc(field.key)}"
          title="${esc(resetTitle)}" aria-label="${esc(resetTitle)}"${dim.disabled ? ' disabled' : ''}>${icons.revert}</button>
        ${controlHtml}
      </div>
    </div>`
}

function renderPathSettingRow(key: keyof Paths): string {
  const field = pathFields.find(f => f.key === key)!
  const val = config.paths[key]
  const st = pathStates[key]
  const dotCls = st.state === 'ok' ? 'ok' : st.state === 'optional' ? 'hollow' : 'warn'
  const stateCls = st.state === 'ok' ? 'ok' : st.state === 'optional' ? '' : 'warn'
  const fieldLabel = trExact(field.label)
  const fieldHelp = trExact(field.help)
  const clearLabel = t('actions.clearField', { label: fieldLabel })
  const clearBtn =
    field.optional && val
      ? `<button type="button" class="btn sm icon-only ghost" data-clear-path="${field.key}" title="${esc(clearLabel)}" aria-label="${esc(clearLabel)}">${icons.close}</button>`
      : ''

  return `
    <div class="setting-row is-path-row" data-path-row="${field.key}">
      <div class="setting-path-head">
        <div class="setting-info">
          <div class="setting-label-row">
            <span class="dot ${dotCls}" id="path-dot-${field.key}"></span>
            <label class="setting-label" for="path-${field.key}">${esc(fieldLabel)}</label>
            <span class="path-state-inline ${stateCls}" id="path-state-${field.key}">${esc(formatPathDetail(field.key))}</span>
          </div>
          <p class="setting-desc">${esc(fieldHelp)}</p>
        </div>
      </div>
      <div class="path-input-group">
        <input class="input" id="path-${field.key}" data-path="${field.key}" spellcheck="false"
          value="${esc(val)}" placeholder="${esc(fieldHelp)}" title="${esc(val)}">
        ${clearBtn}
        ${field.key === 'gameDir' ? `<button type="button" class="btn sm" data-action="auto-find-game"><span>${esc(t('setup.autoFindBtn'))}</span></button>` : ''}
        <button type="button" class="btn sm" data-pick="${field.key}">${icons.folder}<span>${esc(t('actions.browse'))}</span></button>
      </div>
    </div>`
}

function renderFieldByKey(key: string): string {
  const def = definitions.get(key)
  if (def) return renderTitleSettingRow(def)
  const lf = launchFields.find(f => f.key === key)
  if (lf) return renderLaunchFieldRow(lf)
  return ''
}

function renderUpscalingCallout(): string {
  const nvidia = isNvidiaGpu()
  const stack = dlssFgStackState()

  if (!nvidia) {
    return `
      <div class="callout" role="note">
        <div class="callout-body">
          <span class="callout-icon">${icons.info}</span>
          <p class="callout-text">
            <strong>${esc(t('play.upscalingFsrTitle'))}</strong> ${esc(t('play.upscalingFsrBody'))}
          </p>
        </div>
        <div class="callout-actions">
          <button type="button" class="btn sm primary" data-action="apply-best-preset">${esc(t('play.applyFsrSetup'))}</button>
        </div>
      </div>`
  }

  const needsInstall = stack.checked && (!stack.streamlineReady || !stack.mfgReady)
  return `
    <div class="callout" role="note">
      <div class="callout-body">
        <span class="callout-icon">${icons.spark}</span>
        <p class="callout-text">
          <strong>${esc(t('play.upscalingRtxTitle'))}</strong> ${esc(t('play.upscalingRtxBody'))}
        </p>
      </div>
      <div class="callout-actions">
        ${
          needsInstall
            ? `<button type="button" class="btn sm primary" data-action="install-dlss-fg">${icons.download}<span>${esc(t('play.installDlssFgMfg'))}</span></button>`
            : ''
        }
        <button type="button" class="btn sm ${needsInstall ? '' : 'primary'}" data-action="apply-best-preset">${esc(t('play.applyBestRtxSetup'))}</button>
      </div>
    </div>`
}

function renderDlssRuntimeCallouts(): string {
  if (!runtimesChecked) return ''
  const dlssAvailable = !getFieldDimState('dlssInt8').disabled
  const fg = settingValue('frame_generation')
  const fgActive = fg !== 'default' && fg !== 'off'
  const wantsXess = settingValue('upscaler') === 'xess' || (fgActive && settingValue('frame_generator') === 'xess')
  const features = [
    { enabled: wantsXess, id: 'xess', label: 'Intel XeSS 3.0.2' },
    { enabled: dlssAvailable && settingValue('ray_reconstruction') === 'on', id: 'dlss-rr', label: 'DLSS Ray Reconstruction' },
    { enabled: dlssAvailable && config.launch.dlssInt8 !== 'off', id: 'dlss-int8', label: 'DLSS INT8 Accelerator' },
  ]
  const unavailable = !config.paths.larpExe
  const disabled = unavailable || runtimeBusy || isBusyProcess() || updateInstalling
  return features
    .map(f => ({ ...f, pkg: packages.find(pkg => pkg.id === f.id && pkg.status !== 'Verified') }))
    .filter(({ enabled, pkg }) => enabled && !!pkg)
    .map(({ id, label, pkg }) => `
      <div class="callout" role="note">
        <div class="callout-body">
          <span class="callout-icon">${icons.info}</span>
          <p class="callout-text">${esc(t('play.installRuntimeForSetting', { label }))}</p>
        </div>
        <div class="callout-actions">
          <button type="button" class="btn sm primary" data-runtime="${esc(id)}" data-unavailable="${unavailable}"${disabled ? ' disabled' : ''}>
            ${icons.download}<span>${esc(pkg?.status === 'Installed' ? t('actions.repair') : t('actions.install'))} ${esc(label)}</span>
          </button>
        </div>
      </div>`)
    .join('')
}

function formatKeyLabel(token: string): string {
  const map: Record<string, string> = {
    Mouse1: 'LMB',
    Mouse2: 'RMB',
    Mouse3: 'MMB',
    Mouse4: 'MB4',
    Mouse5: 'MB5',
    WheelUp: 'Wheel ↑',
    WheelDown: 'Wheel ↓',
    CapsLock: 'Caps',
    Backspace: 'Bksp',
    Left: '←',
    Up: '↑',
    Right: '→',
    Down: '↓',
  }
  if (map[token]) return map[token]
  if (/^0x[0-9a-f]{2}$/i.test(token)) {
    const code = Number.parseInt(token.slice(2), 16)
    if (code >= 0x70 && code <= 0x7b) return `F${code - 0x6f}`
    if (code >= 0x60 && code <= 0x69) return `Num${code - 0x60}`
    const vkNames: Record<number, string> = {
      0x14: 'Caps',
      0x21: 'PgUp',
      0x22: 'PgDn',
      0x23: 'End',
      0x24: 'Home',
      0x2d: 'Ins',
      0x2e: 'Del',
      0xa0: 'LShift',
      0xa1: 'RShift',
      0xa2: 'LCtrl',
      0xa3: 'RCtrl',
      0xa4: 'LAlt',
      0xa5: 'RAlt',
      0xba: ';',
      0xbb: '=',
      0xbc: ',',
      0xbd: '-',
      0xbe: '.',
      0xbf: '/',
      0xc0: '`',
      0xdb: '[',
      0xdc: '\\',
      0xdd: ']',
      0xde: "'",
    }
    if (vkNames[code]) return vkNames[code]
  }
  return token
}

function domKeyToToken(event: KeyboardEvent): string | null {
  const { code, key } = event
  if (/^Key([A-Z])$/.test(code)) return code.slice(3)
  if (/^Digit([0-9])$/.test(code)) return code.slice(5)
  if (key.length === 1 && /^[a-z0-9]$/i.test(key)) return key.toUpperCase()
  const named: Record<string, string> = {
    Backspace: 'Backspace',
    Tab: 'Tab',
    Enter: 'Enter',
    NumpadEnter: 'Enter',
    ShiftLeft: 'Shift',
    ShiftRight: 'Shift',
    ControlLeft: 'Ctrl',
    ControlRight: 'Ctrl',
    AltLeft: 'Alt',
    AltRight: 'Alt',
    CapsLock: 'CapsLock',
    Space: 'Space',
    ArrowLeft: 'Left',
    ArrowUp: 'Up',
    ArrowRight: 'Right',
    ArrowDown: 'Down',
  }
  if (named[code]) return named[code]
  if (/^F([1-9]|1[0-2])$/.test(code)) {
    return code
  }
  if (/^Numpad([0-9])$/.test(code)) {
    return 'Num' + code.slice(6)
  }
  const extraVk: Record<string, number> = {
    PageUp: 0x21,
    PageDown: 0x22,
    End: 0x23,
    Home: 0x24,
    Insert: 0x2d,
    Delete: 0x2e,
    Semicolon: 0xba,
    Equal: 0xbb,
    Comma: 0xbc,
    Minus: 0xbd,
    Period: 0xbe,
    Slash: 0xbf,
    Backquote: 0xc0,
    BracketLeft: 0xdb,
    Backslash: 0xdc,
    BracketRight: 0xdd,
    Quote: 0xde,
  }
  if (extraVk[code] != null) {
    return '0x' + extraVk[code].toString(16).toUpperCase().padStart(2, '0')
  }
  return null
}

function mouseButtonToToken(button: number): string | null {
  switch (button) {
    case 0:
      return 'Mouse1'
    case 2:
      return 'Mouse2'
    case 1:
      return 'Mouse3'
    case 3:
      return 'Mouse4'
    case 4:
      return 'Mouse5'
    default:
      return null
  }
}

async function refreshBindings(notify = false): Promise<void> {
  bindingsLoading = true
  bindingsError = undefined
  try {
    const payload = await invoke<BindingsPayload>('load_bindings', {
      bindingsPath: config.paths.bindings,
      gameDir: config.paths.gameDir,
    })
    if (!payload?.bindings) {
      throw new Error(t('keybinds.loadError'))
    }
    bindingsState = payload.bindings
    bindingsPath = payload.path
    bindingsExists = payload.exists
    if (notify) setNotice(t('settings.bindingsReloaded'))
  } catch (error) {
    bindingsError = error instanceof Error ? error.message : String(error)
    if (notify) setNotice(error, true)
  } finally {
    bindingsLoading = false
    if (tab === 'Settings' && settingsTab === 'keybinds') drawSettingsTabContent()
    else if (tab === 'Play' && ready) {
      const card = el('home-prompts-card')
      if (card) renderPane()
    }
  }
}

async function persistBindings(label = t('status.autoSaved')): Promise<void> {
  if (!bindingsState) return
  savingCount++
  updateSyncPill()
  const write = bindingsQueue.then(async () => {
    if (!bindingsState) return
    const payload = await invoke<BindingsPayload>('save_bindings', {
      bindingsPath: config.paths.bindings,
      gameDir: config.paths.gameDir,
      bindings: bindingsState,
    })
    bindingsState = payload.bindings
    bindingsPath = payload.path
    bindingsExists = payload.exists
    bindingsError = undefined
    if (!config.paths.bindings && payload.path) {
      config.paths.bindings = payload.path
      await saveConfig()
      void refreshReady()
    }
    flashSaved(label)
  })
  bindingsQueue = write.catch(error => {
    setNotice(error, true)
  })
  try {
    await bindingsQueue
  } finally {
    savingCount = Math.max(0, savingCount - 1)
    updateSyncPill()
  }
}

async function flushPendingStateBeforeRestart(): Promise<void> {
  if (bindingsSaveTimer !== undefined) {
    window.clearTimeout(bindingsSaveTimer)
    bindingsSaveTimer = undefined
    await persistBindings(t('status.autoSaved'))
  }
  await bindingsQueue
  await flushSettingWrites()
  await Promise.all([configQueue, settingsQueue, bindingsQueue])
}

function scheduleBindingsSave(label = t('status.saved'), delay = 180): void {
  window.clearTimeout(bindingsSaveTimer)
  bindingsSaveTimer = window.setTimeout(() => {
    bindingsSaveTimer = undefined
    void persistBindings(label)
  }, delay)
}

function commitCapturedKey(token: string): void {
  if (!capturingBind || !bindingsState) return
  const { action, index } = capturingBind
  capturingBind = null
  const current = [...(bindingsState.keys[action] ?? [])]
  const existingIdx = current.findIndex(k => k.toLowerCase() === token.toLowerCase())
  if (index === null) {
    if (existingIdx === -1) current.push(token)
  } else {
    if (existingIdx !== -1 && existingIdx !== index) {
      current.splice(existingIdx, 1)
    }
    const targetIdx = Math.min(index, current.length)
    if (targetIdx < current.length) current[targetIdx] = token
    else current.push(token)
  }
  bindingsState.keys[action] = current
  drawSettingsTabContent()
  void persistBindings(t('status.autoSaved'))
}

function renderAppearanceSection(): string {
  const activeFont: ArabicFont = arabicStatus?.activeFont ?? config.arabicFont ?? 'ibm_plex'
  const arMode: ArabicMode = arabicStatus?.installed
    ? arabicStatus.activeMode
    : (config.arabicMode || 'off')
  return `
    <div class="adv-section">
      <h3 class="adv-section-title">${esc(t('settings.launcherSection'))}</h3>
      <div class="flat-rows">
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('brand.languageLabel'))}</span>
            </div>
            <p class="setting-desc">${esc(t('brand.languageDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="segmented" role="group" aria-label="${esc(t('brand.languageLabel'))}">
              <button type="button" class="seg-btn" data-set-lang="ar" aria-pressed="${getLang() === 'ar'}">${esc(t('brand.langArabic'))}</button>
              <button type="button" class="seg-btn" data-set-lang="en" aria-pressed="${getLang() === 'en'}">${esc(t('brand.langEnglish'))}</button>
            </div>
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('settings.arabicFontLabel'))}</span>
            </div>
            <p class="setting-desc">${esc(t('settings.arabicFontDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="segmented" role="group" aria-label="${esc(t('settings.arabicFontLabel'))}">
              ${arabicFontOptions
                .map(
                  opt =>
                    `<button type="button" class="seg-btn" data-arabic-font="${esc(opt.value)}" aria-pressed="${activeFont === opt.value}"${arabicBusy || !!process?.active || !config.paths.larpExe ? ' disabled' : ''}>${esc(trExact(opt.label))}</button>`,
                )
                .join('')}
            </div>
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('play.arabicTitle'))}</span>
            </div>
            <p class="setting-desc">${esc(arMode === 'full' ? t('play.arabicSubFull') : arMode === 'subtitles' ? t('play.arabicSubSubs') : t('play.arabicSubOff'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="segmented" role="group" aria-label="${esc(t('play.arabicTitle'))}">
              ${([
                ['off', t('play.arabicOff')],
                ['subtitles', t('play.arabicSubs')],
                ['full', t('play.arabicFull')],
              ] as [ArabicMode, string][])
                .map(
                  ([val, lbl]) =>
                    `<button type="button" class="seg-btn" data-home-arabic="${esc(val)}" aria-pressed="${arMode === val}"${arabicBusy || !!process?.active || !config.paths.larpExe ? ' disabled' : ''}>${esc(lbl)}</button>`,
                )
                .join('')}
            </div>
          </div>
          ${
            modsEnvOff && (arMode === 'subtitles' || arMode === 'full')
              ? `<div class="arabic-mods-warn" role="alert">
                  <span>${esc(t('mods.envOffTitle'))} ${esc(t('mods.envOffBody'))}</span>
                  <button type="button" class="btn sm" data-action="open-mods-tab">${esc(t('play.openModsBtn'))}</button>
                </div>`
              : ''
          }
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <label for="auto-update" class="setting-label">${esc(t('settings.autoUpdate'))}</label>
            </div>
            <p class="setting-desc">${esc(boot.updatesEnabled ? t('settings.autoUpdateOnDesc') : t('settings.autoUpdateOffDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input id="auto-update" type="checkbox"${boot.updatesEnabled ? (autoUpdateEnabled() ? ' checked' : '') : ' disabled'}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>
        ${
          classicRollbackStatus?.available
            ? `<div class="setting-row">
                <div class="setting-info">
                  <div class="setting-label-row">
                    <span class="setting-label">${esc(t('updates.classicRollbackSettingsTitle'))}</span>
                  </div>
                  <p class="setting-desc">${esc(t('updates.classicRollbackSettingsDesc', { version: classicRollbackStatus.classicVersion }))}</p>
                </div>
                <div class="setting-control-cell">
                  <button type="button" class="btn sm" data-action="classic-rollback"${classicRollbackBusy || isBusyProcess() || runtimeBusy ? ' disabled' : ''}>
                    ${esc(classicRollbackBusy ? t('updates.classicRollbackBusy', { version: classicRollbackStatus.classicVersion }) : t('updates.classicRollbackSettingsBtn'))}
                  </button>
                </div>
              </div>`
            : ''
        }
      </div>
      <details class="dukkan-legal-details">
        <summary>${esc(t('settings.legalTitle'))}</summary>
        <p class="dukkan-legal-body">${esc(t('settings.legalBody'))}</p>
      </details>
    </div>`
}

function renderKeybindsTab(): string {
  if (bindingsLoading && !bindingsState) {
    return `<div class="empty-state">${esc(t('keybinds.loading'))}</div>`
  }
  if (!bindingsState) {
    return `<div class="empty-state">${esc(bindingsError || t('keybinds.loadError'))}
      <div style="margin-top:10px"><button type="button" class="btn sm" data-action="reload-bindings">${icons.refresh}<span>${esc(t('actions.retry'))}</span></button></div>
    </div>`
  }
  const b = bindingsState
  const aimSliderPct = Math.max(0, Math.min(100, ((b.aimSensitivity - 0.0001) / (0.01 - 0.0001)) * 100))
  const stickSliderPct = Math.max(0, Math.min(100, ((b.sensitivity - 0.01) / (0.5 - 0.01)) * 100))

  const groupsHtml = keybindGroups
    .map(group => {
      const rowsHtml = group.actions
        .map(action => {
          const bound = b.keys[action.key] ?? []
          const isCapturingHere = capturingBind?.action === action.key
          const actionLabel = trExact(action.label)
          const actionDesc = trExact(action.description)
          const pillsHtml = bound
            .map((token, idx) => {
              if (isCapturingHere && capturingBind?.index === idx) {
                return `<span class="kb-capture-box">
                  <span class="kb-capture-prompt">${esc(t('keybinds.pressKey'))}</span>
                  <button type="button" class="btn sm ghost" data-kb-bind-esc="1" title="${esc(t('actions.bindEscTip'))}">Esc</button>
                  <button type="button" class="btn sm ghost" data-kb-cancel="1">${esc(t('actions.cancel'))}</button>
                </span>`
              }
              return `<span class="kb-pill">
                <button type="button" class="kb-pill-key" data-kb-capture="${esc(action.key)}" data-kb-index="${idx}" title="${esc(t('actions.rebindTip', { token }))}">${esc(formatKeyLabel(token))}</button>
                <button type="button" class="kb-pill-remove" data-kb-remove="${esc(action.key)}" data-kb-index="${idx}" aria-label="${esc(t('actions.removeBinding', { token, label: actionLabel }))}">${icons.close}</button>
              </span>`
            })
            .join('')

          const addCaptureHtml =
            isCapturingHere && capturingBind?.index === null
              ? `<span class="kb-capture-box">
                  <span class="kb-capture-prompt">${esc(t('keybinds.pressKey'))}</span>
                  <button type="button" class="btn sm ghost" data-kb-bind-esc="1" title="${esc(t('actions.bindEscTip'))}">Esc</button>
                  <button type="button" class="btn sm ghost" data-kb-cancel="1">${esc(t('actions.cancel'))}</button>
                </span>`
              : `<button type="button" class="kb-add-btn" data-kb-capture="${esc(action.key)}">${esc(bound.length ? t('actions.addBind') : t('actions.newBind'))}</button>`

          return `
            <div class="setting-row">
              <div class="setting-info">
                <div class="setting-label-row">
                  <span class="setting-label">${esc(actionLabel)}</span>
                  <span class="kb-pad-tag">${esc(action.pad)}</span>
                </div>
                <p class="setting-desc">${esc(actionDesc)}</p>
              </div>
              <div class="setting-control-cell">
                <div class="kb-pills">${pillsHtml}${addCaptureHtml}</div>
              </div>
            </div>`
        })
        .join('')

      if (group.collapsible) {
        return `
          <details class="card adv-disclosure" id="kb-look-disclosure"${lookKeysOpen ? ' open' : ''}>
            <summary>
              <span class="card-head-left">
                <span class="card-title">${esc(trExact(group.title))}</span>
                <span class="card-subtitle">${esc(t('keybinds.minigameSub'))}</span>
              </span>
              <span class="chevron">${icons.chevron}</span>
            </summary>
            <div class="flat-rows inset">${rowsHtml}</div>
          </details>`
      }

      return `
        <div class="adv-section">
          <h3 class="adv-section-title">${esc(trExact(group.title))}</h3>
          <div class="flat-rows">${rowsHtml}</div>
        </div>`
    })
    .join('')

  return `
    ${renderSectionJumpBar([
      { target: 'kb-sec-dualsense', label: t('keybinds.sectionDualSense') },
      { target: 'kb-sec-mouse', label: t('keybinds.sectionMouseAim') },
      { target: 'kb-sec-actions', label: t('settings.jumpActions') },
    ])}
    <div class="kb-toolbar">
      <div class="kb-toolbar-meta">
        <span class="kb-toolbar-path" title="${esc(bindingsPath)}">${esc(bindingsPath || 'bindings.ini')}${bindingsExists ? '' : ` ${t('keybinds.willCreate')}`}</span>
        <span class="kb-toolbar-hint">${esc(t('keybinds.toolbarHint'))}</span>
      </div>
      <button type="button" class="btn sm ghost" data-action="reload-bindings" title="${esc(t('actions.reload'))}">
        ${icons.refresh}<span>${esc(t('actions.reload'))}</span>
      </button>
    </div>

    <div class="callout" role="note">
      <div class="callout-body">
        <span class="callout-icon">${icons.info}</span>
        <span class="callout-text"><strong>${esc(t('keybinds.calloutTitle'))}</strong> ${esc(t('keybinds.calloutBody'))}</span>
      </div>
    </div>

    <div class="adv-section" id="kb-sec-dualsense">
      <h3 class="adv-section-title">${esc(t('keybinds.sectionDualSense'))}</h3>
      <div class="flat-rows">${dualsenseFields.map(renderFieldByKey).join('')}</div>
    </div>

    <div class="adv-section" id="kb-sec-mouse">
      <h3 class="adv-section-title">${esc(t('keybinds.sectionMouseAim'))}</h3>
      <div class="flat-rows">
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><label class="setting-label" for="kb-native-aim">${esc(t('keybinds.nativeAim'))}</label></div>
            <p class="setting-desc">${esc(t('keybinds.nativeAimDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input id="kb-native-aim" type="checkbox" data-kb-bool="nativeAim"${b.nativeAim ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><label class="setting-label" for="kb-aim-sens">${esc(t('keybinds.aimSens'))}</label></div>
            <p class="setting-desc">${esc(t('keybinds.aimSensDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="kb-sens-control">
              <input id="kb-aim-sens" type="range" class="slider-input" data-kb-range="aimSensitivity" min="0.0001" max="0.01" step="0.0001"
                value="${Math.min(0.01, Math.max(0.0001, b.aimSensitivity))}" style="--fill:${aimSliderPct}%">
              <input type="number" class="input num" data-kb-num="aimSensitivity" min="0.00005" max="0.05" step="0.0001"
                aria-label="${esc(t('keybinds.aimSens'))}" value="${b.aimSensitivity}">
            </div>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><label class="setting-label" for="kb-stick-sens">${esc(t('keybinds.stickSens'))}</label></div>
            <p class="setting-desc">${esc(t('keybinds.stickSensDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="kb-sens-control">
              <input id="kb-stick-sens" type="range" class="slider-input" data-kb-range="sensitivity" min="0.01" max="0.5" step="0.005"
                value="${Math.min(0.5, Math.max(0.01, b.sensitivity))}" style="--fill:${stickSliderPct}%">
              <input type="number" class="input num" data-kb-num="sensitivity" min="0.005" max="5" step="0.005"
                aria-label="${esc(t('keybinds.stickSens'))}" value="${b.sensitivity}">
            </div>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><label class="setting-label" for="kb-invert-y">${esc(t('keybinds.invertY'))}</label></div>
            <p class="setting-desc">${esc(t('keybinds.invertYDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input id="kb-invert-y" type="checkbox" data-kb-bool="invertY"${b.invertY ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><label class="setting-label" for="kb-menu-mouse">${esc(t('keybinds.menuMouse'))}</label></div>
            <p class="setting-desc">${esc(t('keybinds.menuMouseDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input id="kb-menu-mouse" type="checkbox" data-kb-bool="menuMouse"${b.menuMouse ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('keybinds.prompts'))}</span></div>
            <p class="setting-desc">${esc(t('keybinds.promptsDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="segmented" role="group" aria-label="${esc(t('keybinds.prompts'))}">${promptStyleOptions
              .map(
                opt =>
                  `<button type="button" class="seg-btn" data-kb-prompts="${esc(opt.value)}" aria-pressed="${b.prompts === opt.value}">${esc(trExact(opt.label))}</button>`,
              )
              .join('')}</div>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><label class="setting-label" for="kb-native-actions">${esc(t('keybinds.nativeActions'))}</label></div>
            <p class="setting-desc">${esc(t('keybinds.nativeActionsDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input id="kb-native-actions" type="checkbox" data-kb-bool="nativeActions"${b.nativeActions ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><label class="setting-label" for="kb-wheel-weapon">${esc(t('keybinds.wheelWeapon'))}</label></div>
            <p class="setting-desc">${esc(t('keybinds.wheelWeaponDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input id="kb-wheel-weapon" type="checkbox" data-kb-bool="wheelWeaponSwitch"${b.wheelWeaponSwitch ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><label class="setting-label" for="kb-auto-pad-layout">${esc(trExact(autoPadLayoutControl.label))}</label></div>
            <p class="setting-desc">${esc(trExact(autoPadLayoutControl.description))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input id="kb-auto-pad-layout" type="checkbox" data-kb-bool="autoPadLayout"${b.autoPadLayout !== false ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><label class="setting-label" for="kb-driving">${esc(t('keybinds.kbDriving'))}</label></div>
            <p class="setting-desc">${esc(t('keybinds.kbDrivingDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <label class="switch">
              <input id="kb-driving" type="checkbox" data-kb-bool="keyboardDriving"${b.keyboardDriving ? ' checked' : ''}>
              <span class="switch-track"></span>
            </label>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('keybinds.autoCenter'))}</span></div>
            <p class="setting-desc">${esc(t('keybinds.autoCenterDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="segmented" role="group" aria-label="${esc(t('keybinds.autoCenter'))}">${autoCenterOptions
              .map(
                opt =>
                  `<button type="button" class="seg-btn" data-kb-autocenter="${esc(opt.value)}" aria-pressed="${b.vehicleAutoCenter === opt.value}">${esc(trExact(opt.label))}</button>`,
              )
              .join('')}</div>
          </div>
        </div>

        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row"><span class="setting-label">${esc(t('keybinds.sprintMode'))}</span></div>
            <p class="setting-desc">${esc(t('keybinds.sprintModeDesc'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="segmented" role="group" aria-label="${esc(t('keybinds.sprintMode'))}">${sprintModeOptions
              .map(
                opt =>
                  `<button type="button" class="seg-btn" data-kb-sprint="${esc(opt.value)}" aria-pressed="${b.sprintMode === opt.value}">${esc(trExact(opt.label))}</button>`,
              )
              .join('')}</div>
          </div>
        </div>
      </div>
    </div>

    <div class="adv-section" id="kb-sec-actions">
      ${groupsHtml}
    </div>`
}

function renderAdvancedResultsHtml(): string {
  const words = search.toLowerCase().trim().split(/\s+/).filter(Boolean)
  const matches = (...parts: string[]): boolean => {
    if (!words.length) return true
    const hay = parts
      .flatMap(p => [p, trExact(p)])
      .join(' ')
      .toLowerCase()
    return words.every(w => hay.includes(w))
  }

  const filterKeys = (keys: string[], groupLabel: string): string =>
    keys
      .map(key => {
        const def = definitions.get(key)
        if (def && matches(groupLabel, key, def.label, def.description, ...def.choices)) {
          return renderTitleSettingRow(def)
        }
        const lf = launchFields.find(f => f.key === key)
        if (lf && matches(groupLabel, key, lf.label, lf.description, ...(lf.choices?.map(c => c[1]) ?? []))) {
          return renderLaunchFieldRow(lf)
        }
        return ''
      })
      .join('')

  const engineHtml = filterKeys(advancedEngineFields, `${t('settings.engineSection')} engine performance tuning`)
  const overridesHtml =
    filterKeys(advancedOverrideFields, `${t('settings.overridesSection')} overrides entitlements mfg unlocker`) +
    (matches('shader replacements folder override', t('settings.jumpEngine'), 'shaderReplace') ? renderPathSettingRow('shaderReplace') : '') +
    (matches('extra mods folder override', t('settings.jumpOverrides'), 'modsDir') ? renderPathSettingRow('modsDir') : '')

  const advancedDefs = [...definitions.values()].filter(def => def.advanced && !advancedEngineFields.includes(def.key))
  let untestedCount = 0
  const untestedGroupsHtml = advancedGroups
    .map(group => {
      const defs = advancedDefs.filter(
        def =>
          advancedGroup(def) === group &&
          matches('untested engine graphics', t('settings.untestedTitle'), group, def.key, def.label, def.description, ...def.choices),
      )
      if (!defs.length) return ''
      untestedCount += defs.length
      return `<div class="adv-group-title">${esc(trExact(group))} · ${defs.length}</div>
        <div class="flat-rows inset">${defs.map(renderTitleSettingRow).join('')}</div>`
    })
    .join('')

  let sections = ''
  if (engineHtml) {
    sections += `
      <div class="adv-section" id="adv-engine">
        <h3 class="adv-section-title">${esc(t('settings.engineSection'))}</h3>
        <div class="flat-rows">${engineHtml}</div>
      </div>`
  }
  if (overridesHtml) {
    sections += `
      <div class="adv-section" id="adv-overrides">
        <h3 class="adv-section-title">${esc(t('settings.overridesSection'))}</h3>
        <div class="flat-rows">${overridesHtml}</div>
      </div>`
  }
  if (untestedGroupsHtml) {
    const isOpen = words.length > 0 || untestedOpen
    sections += `
      <div id="adv-untested">
        <details class="card adv-disclosure" id="advanced-disclosure"${isOpen ? ' open' : ''}>
          <summary>
            <span class="card-head-left">
              <span class="card-title">${esc(t('settings.untestedTitle'))}</span>
              <span class="card-subtitle">${esc(t('settings.untestedSubtitle', { count: untestedCount }))}</span>
            </span>
            <span class="chevron">${icons.chevron}</span>
          </summary>
          ${untestedGroupsHtml}
        </details>
      </div>`
  }

  return sections || `<div class="empty-state">${esc(t('settings.searchEmpty', { query: search.trim() }))}</div>`
}

function renderAdvancedResultsOnly(): void {
  const resHost = el('adv-results')
  if (resHost) resHost.innerHTML = renderAdvancedResultsHtml()
  const clearBtn = el<HTMLButtonElement>('search-clear')
  if (clearBtn) clearBtn.hidden = !search
  scheduleScrollStepperUpdate()
}

function drawSettingsTabContent(): void {
  const host = el('settings-content')
  if (!host) return

  activeSettingsFit = getCurrentFit()

  // Update underline tabs active state
  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-settings-tab]')) {
    const active = btn.dataset.settingsTab === settingsTab
    btn.setAttribute('aria-selected', String(active))
    btn.tabIndex = active ? 0 : -1
  }

  // Update Reset Tab button label/visibility
  const resetBtn = el<HTMLButtonElement>('reset-tab-btn')
  if (resetBtn) {
    resetBtn.hidden = settingsTab === 'game'
  }

  if (settingsTab === 'graphics') {
    const fit = activeSettingsFit ?? getCurrentFit()
    host.innerHTML = `
      ${renderFitBar(fit)}
      ${renderFitHint(fit)}
      ${renderSectionJumpBar([
        { target: 'gfx-display', label: t('settings.jumpDisplay') },
        { target: 'gfx-postfx', label: t('settings.jumpPostfx') },
        { target: 'gfx-world', label: t('settings.jumpWorld') },
      ])}
      <div class="flat-rows" id="gfx-display">${graphicsTabFields.map(renderFieldByKey).join('')}</div>
      <div class="adv-section" id="gfx-postfx">
        <h3 class="adv-section-title">${esc(t('settings.postfxSection'))}</h3>
        <div class="flat-rows">${postfxFields.map(renderFieldByKey).join('')}</div>
      </div>
      <div class="adv-section" id="gfx-world">
        <h3 class="adv-section-title">${esc(t('settings.worldSection'))}</h3>
        <div class="flat-rows">${worldFields.map(renderFieldByKey).join('')}</div>
      </div>`
    scheduleScrollStepperUpdate()
    return
  }

  if (settingsTab === 'upscaling') {
    host.innerHTML = `
      ${renderUpscalingCallout()}
      ${renderDlssRuntimeCallouts()}
      <div class="flat-rows">${upscalingTabFields.map(renderFieldByKey).join('')}</div>`
    scheduleScrollStepperUpdate()
    return
  }

  if (settingsTab === 'keybinds') {
    if (!bindingsState && !bindingsLoading && !bindingsError) {
      void refreshBindings()
    }
    host.innerHTML = renderKeybindsTab()
    scheduleScrollStepperUpdate()
    return
  }

  if (settingsTab === 'game') {
    host.innerHTML = `
      ${renderSectionJumpBar([
        { target: 'game-general', label: t('settings.jumpSystem') },
        { target: 'game-paths', label: t('settings.jumpPaths') },
      ])}
      <div class="flat-rows" id="game-general">
        ${gameTabLaunchFields.map(renderFieldByKey).join('')}
      </div>
      ${renderAppearanceSection()}
      <div class="adv-section" id="game-paths">
        <h3 class="adv-section-title">${esc(t('settings.pathsSection'))}</h3>
        <div class="flat-rows">
          ${gameTabPathKeys.map(renderPathSettingRow).join('')}
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label-row">
                <span class="setting-label">${esc(t('settings.nvProfileTitle'))}</span>
              </div>
              <p class="setting-desc">${esc(t('settings.nvProfileDesc'))}</p>
            </div>
            <div class="setting-control-cell">
              <button type="button" class="btn sm" data-process="profile">${icons.spark}<span>${esc(t('settings.nvProfileBtn'))}</span></button>
            </div>
          </div>
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label-row">
                <span class="setting-label">${esc(t('settings.licenseRowTitle'))}</span>
              </div>
              <p class="setting-desc">${esc(
                activationStatus.valid
                  ? activationStatus.codePrefix
                    ? t('play.activationBadgeActive', { prefix: activationStatus.codePrefix })
                    : t('status.ready')
                  : t('play.activationBadgeInvalid'),
              )}</p>
              ${
                !activationStatus.valid && activationResultMsg
                  ? `<p class="settings-activation-msg${activationResultError ? ' is-error' : ''}" id="settings-activation-msg" role="alert">${esc(activationResultMsg)}</p>`
                  : ''
              }
            </div>
            <div class="setting-control-cell settings-license-controls">
              ${
                !activationStatus.valid
                  ? `<input type="text" class="input hero-activation-input settings-activation-input" id="settings-activation-code-input" dir="ltr" autocomplete="off" spellcheck="false" maxlength="64" placeholder="${esc(t('play.activationCodePlaceholder'))}" aria-label="${esc(t('play.activationCodeAria'))}" value="${esc(activationCodeDraft)}"${activationSubmitting ? ' disabled' : ''}>
                     <button type="button" class="btn sm primary" data-action="submit-activation-code"${activationSubmitting ? ' disabled' : ''}>${icons.check}<span>${esc(activationSubmitting ? t('play.activationActivating') : t('play.activationActivateBtn'))}</span></button>
                     ${activationWhatsappPrefix ? `<button type="button" class="btn sm" data-action="dukkan-whatsapp-reset"${activationSubmitting ? ' disabled' : ''}>${esc(t('play.activationResetWhatsappBtn'))}</button>` : ''}`
                  : ''
              }
              <button type="button" class="btn sm" data-action="recheck-activation"${activationSubmitting ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('play.activationRecheck'))}</span></button>
            </div>
          </div>
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label-row">
                <span class="setting-label">${esc(t('settings.savesSection'))}</span>
              </div>
              <p class="setting-desc">${esc(config.paths.dataDir ? t('settings.savesDesc') : t('settings.savesMissingDataDir'))}</p>
            </div>
            <div class="setting-control-cell" style="display:flex;gap:8px;flex-wrap:wrap;justify-content:flex-end;">
              <button type="button" class="btn sm" data-action="backup-saves"${!config.paths.dataDir || savesZipBusy ? ' disabled' : ''}>${icons.download}<span>${esc(t('settings.backupSavesBtn'))}</span></button>
              <button type="button" class="btn sm" data-action="restore-saves"${!config.paths.dataDir || savesZipBusy ? ' disabled' : ''}>${icons.folder}<span>${esc(t('settings.restoreSavesBtn'))}</span></button>
            </div>
          </div>
        </div>
        ${experimentalUnlocked ? renderExperimentalChannelCard() : ''}
        <div class="settings-version-footer" id="settings-version-footer">DukkanGames Port v${esc(boot.appVersion)}</div>
      </div>`
    updateChrome()
    scheduleScrollStepperUpdate()
    return
  }

  host.innerHTML = `
    <div class="adv-toolbar" id="adv-toolbar">
      <div class="adv-toolbar-row">
        <div class="search-wrap">
          <span class="search-icon">${icons.search}</span>
          <input type="text" class="input" id="setting-search" value="${esc(search)}"
            placeholder="${esc(t('settings.searchPlaceholder'))}" autocomplete="off" spellcheck="false" aria-label="${esc(t('settings.searchPlaceholder'))}">
          <button type="button" class="search-clear" id="search-clear" data-action="clear-search" aria-label="${esc(t('actions.clear'))}"${search ? '' : ' hidden'}>${icons.close}</button>
        </div>
        <button type="button" class="btn sm ghost" data-action="reload-settings" title="${esc(t('actions.reloadIni'))}">
          ${icons.refresh}<span>${esc(t('actions.reloadIni'))}</span>
        </button>
      </div>
      <div class="adv-toolbar-jumps">
        <button type="button" class="section-jump-pill" data-scroll-target="adv-engine">${esc(t('settings.jumpEngine'))}</button>
        <button type="button" class="section-jump-pill" data-scroll-target="adv-overrides">${esc(t('settings.jumpOverrides'))}</button>
        <button type="button" class="section-jump-pill" data-scroll-target="adv-untested">${esc(t('settings.jumpUntested'))}</button>
      </div>
    </div>
    <div id="adv-results">${renderAdvancedResultsHtml()}</div>`
  scheduleScrollStepperUpdate()
}

function visibleSettingsTabs() {
  return config.simpleMode ? settingsTabs.filter(item => item.id === 'keybinds' || item.id === 'game') : settingsTabs
}

function renderSettings(): string {
  const activeTabs = visibleSettingsTabs()
  if (!activeTabs.some(item => item.id === settingsTab)) {
    settingsTab = activeTabs[0].id
  }
  return `
    <div class="settings-shell">
      <div class="tabs-row">
        <div class="underline-tabs" role="tablist" aria-label="${esc(t('nav.Settings'))}">
          ${activeTabs
            .map(
              tabItem => `<button type="button" class="underline-tab" role="tab" data-settings-tab="${tabItem.id}" aria-selected="${settingsTab === tabItem.id}" tabindex="${settingsTab === tabItem.id ? '0' : '-1'}">${esc(t('settings.' + tabItem.id))}</button>`,
            )
            .join('')}
        </div>
        <div class="settings-header-right">
          <span class="sync-pill" id="settings-sync-pill"><span class="dot ok"></span><span>${esc(t('status.autoSaved'))}</span></span>
          <button type="button" class="link-btn quiet" id="reset-tab-btn" data-action="reset-tab">
            ${icons.revert}<span>${esc(t('actions.resetTab'))}</span>
          </button>
        </div>
      </div>
      <div class="settings-content" id="settings-content"></div>
    </div>`
}

function syncSliderInPlace(key: string): void {
  const current = settingValue(key)
  const slider = document.querySelector<HTMLInputElement>(`input[data-slider="${CSS.escape(key)}"]`)
  if (!slider) return
  const sl = formatSliderReadout(key, current)
  slider.value = String(sl.index)
  slider.style.setProperty('--fill', `${sl.pct}%`)
  slider.classList.toggle('is-default', sl.isDefault)
  const readout = el('slider-readout-' + key)
  if (readout) {
    readout.textContent = sl.text
    readout.classList.toggle('is-default', sl.isDefault)
  }
  const row = slider.closest<HTMLElement>('.setting-row')
  if (row) row.classList.toggle('is-modified', isTitleModified(key))
}

function refreshSettingsViewPreservingFocus(): void {
  if (tab === 'Play') {
    updateQuickGraphics()
    const activeTune = normalizeTuneMode(config.autoTuneMode)
    for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-tune-preset]')) {
      btn.setAttribute('aria-pressed', String(btn.dataset.tunePreset === activeTune))
    }
    if (quickModalOpen) syncQuickModal(true)
    return
  }
  if (tab !== 'Settings') return
  const activeEl = document.activeElement
  const activeKey =
    activeEl instanceof HTMLElement
      ? activeEl.id || activeEl.dataset.segKey || activeEl.dataset.option || activeEl.dataset.setting
      : undefined
  const activeSegVal = activeEl instanceof HTMLElement ? activeEl.dataset.segValue : undefined
  drawSettingsTabContent()
  if (activeKey) {
    const nextFocus = activeSegVal
      ? document.querySelector<HTMLElement>(
          `button[data-seg-key="${CSS.escape(activeKey)}"][data-seg-value="${CSS.escape(activeSegVal)}"]`,
        )
      : el(activeKey)
    nextFocus?.focus({ preventScroll: true })
  }
}

/* ============================================================================
 * RUNTIMES VIEW
 * ============================================================================ */

function runtimeFolderFor(pkg: Package): string {
  const root = larpRootDir()
  if (!root) return ''
  return pkg.folder ? `${root}\\${pkg.folder}` : root
}

function renderRuntimeBadgeHtml(status: string): string {
  if (status === 'Verified') return `${icons.shieldCheck}<span>${esc(t('runtimes.badgeVerified'))}</span>`
  if (status === 'Downloading') return `<span class="dot live"></span><span>${esc(t('runtimes.badgeDownloading'))}</span>`
  if (status === 'Installed') return `<span class="dot warn"></span><span>${esc(t('runtimes.badgeMismatch'))}</span>`
  return `<span class="dot hollow"></span><span>${esc(t('runtimes.badgeMissing'))}</span>`
}

function renderRuntimeCard(pkg: Package, root: string): string {
  const isDownloading = runtimeBusy && runtimeProgress?.id === pkg.id
  const status = isDownloading ? 'Downloading' : pkg.status
  const installLabel = pkg.status === 'Installed' ? t('actions.repair') : t('actions.install')
  const highlight = runtimeHighlights[pkg.id]
  const folderDisp = pkg.folder ? `${pkg.folder}\\` : '.\\'
  const dotCls =
    status === 'Verified'
      ? 'ok'
      : status === 'Downloading'
        ? 'live'
        : status === 'Installed'
          ? 'warn'
          : 'hollow'
  const missingNote = pkg.missing.length ? t('runtimes.missingPrefix', { files: pkg.missing.join(', ') }) : ''
  const mismatchNote = pkg.mismatched.length ? t('runtimes.mismatchPrefix', { files: pkg.mismatched.join(', ') }) : ''

  return `
    <article class="runtime-row">
      <div class="runtime-info">
        <div class="runtime-title-line">
          <span class="dot ${dotCls}" id="rt-dot-${esc(pkg.id)}"></span>
          <h2 class="runtime-title">${esc(trExact(pkg.title))}</h2>
          ${highlight ? `<span class="runtime-tag">${esc(trExact(highlight))}</span>` : ''}
          <span class="runtime-folder-tag">${esc(folderDisp)}</span>
        </div>
        <p class="runtime-detail">${esc(trExact(pkg.detail))}</p>
        ${missingNote ? `<p class="runtime-files-note">${esc(missingNote)}</p>` : ''}
        ${mismatchNote ? `<p class="runtime-files-note">${esc(mismatchNote)}</p>` : ''}
      </div>
      <div class="runtime-actions">
        <span class="verify-badge" id="badge-${esc(pkg.id)}" data-status="${esc(status)}">${renderRuntimeBadgeHtml(status)}</span>
        ${
          pkg.status !== 'Verified'
            ? `<button type="button" class="btn sm primary" data-runtime="${esc(pkg.id)}" data-unavailable="${!config.paths.larpExe}">${icons.download}<span>${esc(installLabel)}</span></button>`
            : ''
        }
        <button type="button" class="btn sm" data-runtime="import" data-package="${esc(pkg.id)}" data-unavailable="${!config.paths.larpExe}" title="${esc(t('actions.importRuntimeTip'))}">
          ${icons.upload}<span>${esc(t('actions.import'))}</span>
        </button>
        <button type="button" class="btn sm ghost" data-open-runtime-folder="${esc(pkg.id)}" ${!root ? 'disabled' : ''} title="${esc(t('actions.openTargetFolderTip', { target: runtimeFolderFor(pkg) || t('actions.runtimeFolderLabel') }))}">
          ${icons.folder}<span>${esc(t('actions.folder'))}</span>
        </button>
      </div>
      <div class="runtime-progress-slot" id="progress-${esc(pkg.id)}" hidden>
        <div class="runtime-progress-meta">
          <span id="progress-label-${esc(pkg.id)}"></span>
          <span id="progress-pct-${esc(pkg.id)}"></span>
        </div>
        <div class="progress-track indeterminate" id="progress-track-${esc(pkg.id)}">
          <div class="progress-fill" id="progress-fill-${esc(pkg.id)}"></div>
        </div>
      </div>
    </article>`
}

function renderRuntimes(): string {
  const root = larpRootDir()
  const core = corePackages()
  const optional = packages.filter(p => p.optional)
  const needCount = core.filter(p => p.status !== 'Verified').length
  const verifiedCount = core.filter(p => p.status === 'Verified').length
  const totalCore = core.length || 9
  const canInstallAll = needCount > 0 && !!config.paths.larpExe

  const listHtml = core.length
    ? core.map(pkg => renderRuntimeCard(pkg, root)).join('')
    : `<div class="empty-state">${esc(runtimeLoading ? t('runtimes.emptyLoading') : t('runtimes.emptyNoExe'))}</div>`

  const optionalHtml = optional.length
    ? `
      <section class="card runtime-optional-card" id="runtime-optional-list" aria-label="${esc(t('runtimes.optionalTitle'))}">
        <div class="runtime-optional-head">
          <span class="card-title">${esc(t('runtimes.optionalTitle'))}</span>
          <p class="setting-desc">${esc(t('runtimes.optionalSub'))}</p>
        </div>
        ${optional.map(pkg => renderRuntimeCard(pkg, root)).join('')}
      </section>`
    : ''

  return `
    <div class="runtimes-stack">
      <section class="runtimes-header-bar">
        <div class="runtimes-summary">
          <div class="runtimes-summary-top">
            <span class="card-title">${esc(t('runtimes.headerTitle'))}</span>
            <span class="readiness-pill">
              <span class="dot ${verifiedCount === totalCore && core.length > 0 ? 'ok' : 'warn'}"></span>
              <span>${esc(t('runtimes.verifiedSummary', { verified: verifiedCount, total: totalCore }))}</span>
            </span>
          </div>
          <div class="runtimes-dir">
            <span class="runtimes-dir-text${root ? ' is-ltr-path' : ''}" title="${esc(root || t('status.notSet'))}">${esc(root || t('runtimes.dirMissing'))}</span>
            ${root ? `<button type="button" class="btn sm icon-only ghost" data-action="copy-runtime-dir" title="${esc(t('actions.copy'))}" aria-label="${esc(t('actions.copy'))}">${icons.copy}</button>` : ''}
          </div>
        </div>
        <div class="runtimes-top-actions">
          <button type="button" class="btn sm" data-action="refresh-runtimes"${runtimeLoading ? ' disabled' : ''}>
            ${icons.refresh}<span>${esc(t('actions.recheck'))}</span>
          </button>
          <button type="button" class="btn sm" data-open-runtime-folder="" ${!root ? 'disabled' : ''}>
            ${icons.folder}<span>${esc(t('actions.openFolder'))}</span>
          </button>
          <button type="button" class="btn primary" data-runtime="all" data-unavailable="${!canInstallAll}">
            ${icons.download}<span>${esc(needCount > 0 ? t('runtimes.installAllMissing', { count: needCount }) : t('runtimes.allVerified'))}</span>
          </button>
        </div>
      </section>

      <section class="card" id="runtime-list" aria-label="${esc(t('status.runtimePackagesLabel'))}">
        ${listHtml}
      </section>
      ${optionalHtml}
    </div>`
}

function drawRuntimeProgress(): void {
  for (const pkg of packages) {
    const slot = el('progress-' + pkg.id)
    const badge = el('badge-' + pkg.id)
    const dot = el('rt-dot-' + pkg.id)
    if (!slot || !badge) continue

    const update = runtimeProgress
    if (runtimeBusy && update?.id === pkg.id) {
      slot.hidden = false
      badge.dataset.status = 'Downloading'
      badge.innerHTML = renderRuntimeBadgeHtml('Downloading')
      if (dot) dot.className = 'dot live'

      const labelEl = el('progress-label-' + pkg.id)
      const pctEl = el('progress-pct-' + pkg.id)
      const track = el('progress-track-' + pkg.id)
      const fill = el('progress-fill-' + pkg.id)

      const sizeText = update.total
        ? `${formatBytes(update.bytes)} / ${formatBytes(update.total)}`
        : update.bytes > 0
          ? formatBytes(update.bytes)
          : ''
      if (labelEl) labelEl.textContent = sizeText ? `${trExact(update.message)} · ${sizeText}` : trExact(update.message)

      const hasTotal = update.total != null && update.total > 0
      const pct = hasTotal ? Math.min(100, Math.round((Math.min(update.bytes, update.total!) / update.total!) * 100)) : null
      if (pctEl) pctEl.textContent = pct != null ? `${pct}%` : '…'
      if (track && fill) {
        track.classList.toggle('indeterminate', !hasTotal)
        fill.style.width = pct != null ? `${pct}%` : '34%'
      }
    } else {
      slot.hidden = true
      badge.dataset.status = pkg.status
      badge.innerHTML = renderRuntimeBadgeHtml(pkg.status)
      if (dot) {
        dot.className = 'dot ' + (pkg.status === 'Verified' ? 'ok' : pkg.status === 'Installed' ? 'warn' : 'hollow')
      }
    }
  }
}

/* ============================================================================
 * CONSOLE VIEW
 * ============================================================================ */

function filteredLogs(): StoredLogLine[] {
  if (logFilter === 'all') return logLines
  return logLines.filter(line => line.category === logFilter)
}

function logFilterCounts(): { all: number; game: number; shaders: number } {
  let game = 0
  let shaders = 0
  for (const line of logLines) {
    if (line.category === 'shaders') shaders++
    else game++
  }
  return { all: logLines.length, game, shaders }
}

function formatPlainLog(line: StoredLogLine): string {
  return `[${line.timestamp}] [${line.source}] ${line.text}\n`
}

function createLogRowElement(line: StoredLogLine): HTMLDivElement {
  const row = document.createElement('div')
  row.className = 'log-row'
  row.dataset.source = line.source

  const time = document.createElement('span')
  time.className = 'log-time'
  time.textContent = line.timestamp

  const src = document.createElement('span')
  src.className = 'log-src'
  src.textContent = line.source === 'stdout' ? 'OUT' : line.source === 'stderr' ? 'ERR' : 'SYS'

  const msg = document.createElement('span')
  msg.className = 'log-msg'
  msg.textContent = line.text

  row.append(time, src, msg)
  return row
}

function updateConsoleFilterCounts(): void {
  const counts = logFilterCounts()
  const cAll = el('log-count-all')
  const cGame = el('log-count-game')
  const cShaders = el('log-count-shaders')
  if (cAll) cAll.textContent = String(counts.all)
  if (cGame) cGame.textContent = String(counts.game)
  if (cShaders) cShaders.textContent = String(counts.shaders)
  if (tab === 'Console') {
    const meta = el('topbar-meta')
    if (meta) meta.textContent = getTopbarSubtitle()
  }
}

function renderConsole(): string {
  const counts = logFilterCounts()
  return `
    <div class="console-shell">
      <div class="console-toolbar">
        <div class="pill-bar" role="group" aria-label="${esc(t('nav.Console'))}">
          <button type="button" class="filter-pill" data-log-filter="all" aria-pressed="${logFilter === 'all'}">
            <span>${esc(t('console.all'))}</span><span class="filter-pill-count" id="log-count-all">${counts.all}</span>
          </button>
          <button type="button" class="filter-pill" data-log-filter="game" aria-pressed="${logFilter === 'game'}">
            <span>${esc(t('console.game'))}</span><span class="filter-pill-count" id="log-count-game">${counts.game}</span>
          </button>
          <button type="button" class="filter-pill" data-log-filter="shaders" aria-pressed="${logFilter === 'shaders'}">
            <span>${esc(t('console.shaders'))}</span><span class="filter-pill-count" id="log-count-shaders">${counts.shaders}</span>
          </button>
        </div>
        <div class="console-actions">
          <button type="button" class="filter-pill" id="toggle-autoscroll" data-action="toggle-autoscroll" aria-pressed="${autoScroll}">
            <span>${esc(t('actions.autoScroll'))}</span>
          </button>
          <button type="button" class="btn sm" id="copy-logs-btn" data-action="copy-logs">${icons.copy}<span>${esc(t('actions.copy'))}</span></button>
          <button type="button" class="btn sm" id="copy-diagnostics-btn" data-action="copy-diagnostics">${icons.shieldCheck}<span>${esc(t('actions.copyDiagnostics'))}</span></button>
          <button type="button" class="btn sm" data-action="clear-logs">${esc(t('actions.clear'))}</button>
          <button type="button" class="btn sm" data-action="open-logs">${icons.folder}<span>${esc(t('actions.openLogs'))}</span></button>
        </div>
      </div>
      <div class="console-surface">
        <div class="console-output" id="log-console" role="log" aria-label="${esc(t('nav.Console'))}" tabindex="0"></div>
        <button type="button" class="btn sm primary jump-latest" id="jump-latest" data-action="jump-latest" hidden>${esc(t('actions.jumpLatest'))}</button>
      </div>
    </div>`
}

function appendConsoleLines(lines: StoredLogLine[], reset = false): void {
  const output = el('log-console')
  if (!output) return

  const matching = logFilter === 'all' ? lines : lines.filter(l => l.category === logFilter)

  if (reset) {
    output.replaceChildren()
    if (!matching.length) {
      const filterName = logFilter === 'all' ? '' : `${t('console.' + logFilter)} `
      output.innerHTML = `<div class="console-empty">${esc(t('console.empty', { filter: filterName }))}</div>`
      return
    }
  } else {
    if (!matching.length) return
    const empty = output.querySelector('.console-empty')
    if (empty) empty.remove()
  }

  const fragment = document.createDocumentFragment()
  for (const line of matching) fragment.append(createLogRowElement(line))
  output.append(fragment)

  while (output.childElementCount > MAX_LOG_LINES) {
    output.firstElementChild?.remove()
  }

  if (autoScroll) {
    output.scrollTop = output.scrollHeight
    const jump = el('jump-latest')
    if (jump) jump.hidden = true
  }
}

/* ============================================================================
 * Main View Renderer
 * ============================================================================ */

function renderPane(): void {
  const canvas = el('canvas')
  const pane = el('pane')
  if (!canvas || !pane) return

  const isHomeView = tab === 'Play' && ready
  canvas.classList.toggle('is-console', tab === 'Console')
  canvas.classList.toggle('is-home', isHomeView)
  canvas.closest<HTMLElement>('.workspace')?.classList.toggle('is-home-ready', isHomeView)
  pane.setAttribute('aria-labelledby', 'tab-' + tab)

  if (tab !== 'Mods' && modsController) {
    modsController.unmount()
    modsController = null
  }

  switch (tab) {
    case 'Play':
      pane.innerHTML = renderPlay()
      break
    case 'Setup':
      pane.innerHTML = renderSetup()
      break
    case 'Settings':
      pane.innerHTML = renderSettings()
      drawSettingsTabContent()
      break
    case 'Runtimes':
      pane.innerHTML = renderRuntimes()
      drawRuntimeProgress()
      break
    case 'Mods':
      modsController?.unmount()
      modsController = mountModsView({
        container: pane,
        getConfig: () => config,
        onNotice: (msg, isErr) => setNotice(msg, isErr),
        onOpenArabicSelector: () => {
          selectTab('Play')
          window.setTimeout(() => document.getElementById('home-arabic-card')?.scrollIntoView({ behavior: 'smooth', block: 'center' }), 40)
        },
      })
      break
    case 'Console':
      pane.innerHTML = renderConsole()
      appendConsoleLines(logLines, true)
      wireConsoleScroll()
      break
  }

  updateChrome()
  syncQuickModal()
  scheduleScrollStepperUpdate()
}

function wireConsoleScroll(): void {
  const output = el('log-console')
  if (!output) return
  output.addEventListener('scroll', () => {
    const atBottom = output.scrollHeight - output.scrollTop - output.clientHeight < 36
    const jump = el('jump-latest')
    if (!atBottom && autoScroll) {
      autoScroll = false
      const btn = el('toggle-autoscroll')
      if (btn) btn.setAttribute('aria-pressed', 'false')
      if (jump) jump.hidden = false
    } else if (atBottom && !autoScroll) {
      if (jump) jump.hidden = true
    }
  })
}

/* ============================================================================
 * Backend Data Sync & IPC Actions
 * ============================================================================ */

async function submitActivationCode(rawCode?: string): Promise<void> {
  if (activationSubmitting) return
  const inputEl = el<HTMLInputElement>('activation-code-input') ?? el<HTMLInputElement>('settings-activation-code-input')
  const candidate = (rawCode ?? inputEl?.value ?? activationCodeDraft).trim()
  activationCodeDraft = candidate
  if (!candidate) {
    activationResultMsg = t('play.activationEnterCodePrompt')
    activationResultError = true
    activationWhatsappPrefix = null
    if (tab === 'Play') renderPane()
    else if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
    el<HTMLInputElement>('activation-code-input')?.focus()
    el<HTMLInputElement>('settings-activation-code-input')?.focus()
    return
  }

  activationSubmitting = true
  activationResultMsg = ''
  activationResultError = false
  activationWhatsappPrefix = null
  if (tab === 'Play') renderPane()
  else if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()

  try {
    const res = await invoke<PortActivationResult>('activate_code', { code: candidate })
    if (res.activation && typeof res.activation.valid === 'boolean') {
      activationStatus = res.activation
    }
    const localized = getLang() === 'ar' ? res.messageAr : res.messageEn
    if (res.ok && activationStatus.valid) {
      activationCodeDraft = ''
      activationResultMsg = ''
      activationResultError = false
      activationWhatsappPrefix = null
      activationSubmitting = false
      setNotice(localized || t('status.ready'))
      if (tab === 'Play') renderPane()
      else if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
      else updateChrome()
      void refreshShaderPrepStatus(true)
      return
    }
    activationResultMsg = localized || t('play.activationGenericError')
    activationResultError = true
    activationWhatsappPrefix =
      res.status === 'bound_to_other_pc' || res.status === 'revoked' ? (res.codePrefix ?? null) : null
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error ?? '')
    activationResultMsg = msg || t('play.activationGenericError')
    activationResultError = true
    activationWhatsappPrefix = null
  } finally {
    activationSubmitting = false
    if (tab === 'Play') renderPane()
    else if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
  }
}

async function pasteActivationCodeFromClipboard(): Promise<void> {
  let clip = ''
  try {
    if (navigator.clipboard?.readText) {
      clip = (await navigator.clipboard.readText()).trim()
    }
  } catch {
    clip = ''
  }
  const input =
    el<HTMLInputElement>('activation-code-input') ??
    el<HTMLInputElement>('settings-activation-code-input')
  if (clip) {
    activationCodeDraft = clip
    activationResultMsg = ''
    activationResultError = false
    activationWhatsappPrefix = null
    const msgEl = el('hero-activation-msg') ?? el('settings-activation-msg')
    if (msgEl) msgEl.remove()
    if (input) {
      input.value = clip
      input.focus()
    }
    return
  }
  if (input) {
    input.focus()
    input.select()
  }
  setNotice(t('play.activationPasteHint'))
}

async function refreshActivationStatus(notify = false): Promise<void> {
  try {
    const next = await invoke<ActivationStatus>('activation_status')
    if (next && typeof next.valid === 'boolean') {
      const changed = activationStatus.valid !== next.valid || activationStatus.reason !== next.reason
      activationStatus = next
      if (notify) {
        if (next.valid) {
          setNotice(
            next.codePrefix
              ? t('play.activationBadgeActive', { prefix: next.codePrefix })
              : t('status.ready'),
          )
        } else {
          setNotice(
            next.reason === 'pc_mismatch' ? t('play.activationMismatchSub') : t('play.activationNeededSub'),
            true,
          )
        }
      }
      if (changed) {
        if (tab === 'Play') renderPane()
        else if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
        else updateChrome()
      } else if (tab === 'Settings' && settingsTab === 'game') {
        drawSettingsTabContent()
      }
    }
  } catch {
    // Preserve permissive default when previewing outside Tauri runtime.
  }
}

async function refreshReady(): Promise<void> {
  const allKeys: (keyof Paths)[] = ['gameDir', 'larpExe', 'dataDir', 'cacheDir', 'bindings', 'shaderReplace', 'modsDir']
  const requiredKeys: (keyof Paths)[] = ['gameDir', 'larpExe', 'dataDir', 'cacheDir']
  const snapshot = allKeys.map(k => config.paths[k])

  const results = await Promise.allSettled(
    allKeys.map((key, i) => invoke<void>('check_path', { key, path: snapshot[i] })),
  )

  if (allKeys.some((k, i) => config.paths[k] !== snapshot[i])) return

  const wasReady = ready
  allKeys.forEach((key, i) => {
    const field = pathFields.find(f => f.key === key)!
    const raw = snapshot[i]
    const res = results[i]
    if (res.status === 'fulfilled') {
      if (field.optional && !raw) {
        pathStatusCodes[key] = key === 'shaderReplace' ? 'auto' : 'optional'
        pathStates[key] = { state: 'optional', detail: '' }
      } else {
        pathStatusCodes[key] = field.optional ? 'active' : 'readyShort'
        pathStates[key] = { state: 'ok', detail: '' }
      }
    } else {
      const reason = String(res.reason ?? '')
      pathStatusCodes[key] = raw ? 'raw' : 'notSet'
      pathStates[key] = {
        state: raw ? 'error' : 'missing',
        detail: reason,
      }
    }
  })

  ready = requiredKeys.every(k => pathStates[k].state === 'ok')
  if (tab === 'Play' && (wasReady !== ready || !ready)) {
    renderPane()
  } else if (tab === 'Play') {
    updateFactsBar()
    updateChrome()
  } else if (tab === 'Settings' && (settingsTab === 'game' || settingsTab === 'advanced')) {
    drawSettingsTabContent()
    updateChrome()
  } else {
    updateChrome()
  }
  if (ready && (!shaderPrepChecked || wasReady !== ready)) {
    void refreshShaderPrepStatus(true)
  }
}

async function refreshSettings(report = false): Promise<void> {
  if (savingCount > 0 || Object.keys(pendingSettingWrites).length > 0 || !config.paths.dataDir) return
  const request = ++settingsRequest
  try {
    const snapshot = await invoke<Values>('load_settings', { dataDir: config.paths.dataDir })
    if (request !== settingsRequest) return
    const changed = !settingsLoaded || JSON.stringify(snapshot) !== JSON.stringify(values)
    settingsLoaded = true
    values = snapshot
    if (changed) {
      if (tab === 'Play') updateQuickGraphics()
      else if (tab === 'Settings') refreshSettingsViewPreservingFocus()
    }
    if (report) setNotice(t('settings.settingsReloaded'))
  } catch (error) {
    if (report && request === settingsRequest) setNotice(error, true)
  }
}

async function changePath(key: keyof Paths | 'mfgUnlocker', value: string): Promise<void> {
  const previous = key === 'mfgUnlocker' ? config.launch.mfgUnlocker : config.paths[key]
  if (value === previous) return
  const input = el<HTMLInputElement>('path-' + key)
  try {
    await invoke<void>('check_path', { key, path: value })
    if (key === 'dataDir') await flushSettingWrites()
    if (key === 'mfgUnlocker') config.launch.mfgUnlocker = value
    else config.paths[key] = value
    if (input) input.value = input.title = value
    setNotice()
    await saveConfig(key === 'mfgUnlocker' ? t('settings.customMfgLabel') : trExact(pathFields.find(f => f.key === key)?.label ?? ''))

    if (key === 'dataDir') {
      clearFitTrimUndo()
      settingsRequest++
      values = {}
      await refreshSettings()
      if (previous) {
        setNotice(t('settings.dataDirChanged', { dir: previous }))
      }
    }
    if (key === 'bindings' || key === 'gameDir') {
      bindingsState = undefined
      await refreshBindings()
    }
    if (key === 'larpExe') {
      packages = []
      runtimesChecked = false
      runtimeRequest++
      void refreshRuntimes(tab === 'Runtimes')
      void refreshArabicMod()
      if (tab === 'Mods') void modsController?.refresh()
    }
    if (key === 'modsDir') {
      void refreshArabicMod()
      if (tab === 'Mods') void modsController?.refresh()
    }
    if (key !== 'bindings') {
      shaderAutoAttempted = false
      shaderUserCanceled = false
      shaderPrepChecked = false
    }
    if (tab === 'Settings') drawSettingsTabContent()
    await refreshReady()
    if (key !== 'bindings' && ready) {
      await refreshShaderPrepStatus(true)
    }
  } catch (error) {
    if (input && (key === 'mfgUnlocker' ? config.launch.mfgUnlocker : config.paths[key]) === previous) {
      input.value = previous
      input.title = previous
    }
    setNotice(error, true)
  }
}

async function pickPath(key: keyof Paths | 'mfgUnlocker'): Promise<void> {
  const field = pathFields.find(f => f.key === key)
  const ext = key === 'mfgUnlocker' ? 'dll' : field?.ext
  const current = key === 'mfgUnlocker' ? config.launch.mfgUnlocker : config.paths[key]
  const targetLabel = key === 'mfgUnlocker' ? t('settings.customMfgLabel') : trExact(field?.label ?? '')
  const chosen = await open({
    title: t('settings.pickFolderTitle', { label: targetLabel }),
    directory: !ext,
    multiple: false,
    defaultPath: current || undefined,
    filters: ext ? [{ name: ext.toUpperCase(), extensions: [ext] }] : undefined,
  })
  if (typeof chosen === 'string') await changePath(key, chosen)
}

const PRESET_MANAGED_KEYS: readonly string[] = [
  'alpha_transmission',
  'async_compute_enabled',
  'bvh_quality',
  'crowd_density',
  'damage_models_enabled',
  'decal_quality',
  'decoration_resolution_shift',
  'deepsurface_quality',
  'directional_screen_space_shadow_quality',
  'directional_shadow_quality',
  'draw_scale',
  'exposure',
  'first_person',
  'frame_generation',
  'frame_generator',
  'frame_rate',
  'fur_display_quality',
  'gamma',
  'global_illumination_quality',
  'grass_lod',
  'hair_gpu_memory_budget',
  'hair_simulation_quality',
  'imposter_quality',
  'lens_flares_screen_res_div_exponent',
  'lighting_quality',
  'local_shadow_quality',
  'lod_scale',
  'manual_mip_bias',
  'map_msaa',
  'max_tex_upgrades_per_frame',
  'mirror_quality',
  'motion_blur',
  'motion_blur_limit',
  'motion_blur_scale',
  'particle_quality',
  'ped_max_texture_quality',
  'ped_prop_max_texture_quality',
  'pom_quality',
  'reflection_quality',
  'reflex',
  'rr_mode',
  'rr_preset',
  'rt_directional_shadows',
  'rt_dynamic_shadows',
  'rt_local_shadows',
  'rt_lod_light_shadows',
  'scaling_mode',
  'shadow_alpha_shadow_quality',
  'shadow_alpha_tinted_shadows',
  'shadow_grass_shadows',
  'shadow_long_shadows',
  'shadow_particle_shadows',
  'shadow_soft_shadows',
  'small_cull_threshold',
  'ssro_sample_count',
  'subsurface_scatter_quality',
  'sync_interval',
  'taa',
  'tessellation',
  'tex_lod_scale_buildings',
  'tex_lod_scale_global',
  'tex_lod_scale_hd',
  'tex_lod_scale_lod',
  'tex_lod_scale_mat_high',
  'tex_lod_scale_mat_low',
  'tex_lod_scale_mat_med',
  'tex_lod_scale_objects',
  'tex_lod_scale_orphan_hd',
  'tex_lod_scale_slod1',
  'tex_lod_scale_slod2',
  'tex_lod_scale_slod3',
  'tex_lod_scale_slod4',
  'texture_bias',
  'texture_detail',
  'texture_streaming_quality',
  'timecycle_quality',
  'traffic_density',
  'transfer_queues_enabled',
  'tree_quality',
  'tree_tessellation_enabled',
  'upscaler',
  'upscaler_mode',
  'upscaler_sharpening',
  'vehicle_hd_count',
  'vehicle_lod_bias',
  'vehicle_max_texture_quality',
  'volumetrics_lighting_quality',
  'volumetrics_quality',
  'volumetrics_raymarch_resolution_unclamped',
  'vram_limit',
  'vrs_enabled',
  'water_lighting_quality',
  'water_quality',
  'water_reflection_res_x',
  'water_reflection_res_y',
  'water_reflection_ssr',
  'water_simulation_quality',
  'water_surface_wave_sim_quality',
  'water_tessellation_quality',
  'weapon_max_texture_quality',
  'world_height_shadow_quality',
]

const PS5_PRO_GAME_SETTINGS: Values = {
  sync_interval: 'default',
  frame_rate: 'unlimited',
  upscaler: 'dlss-rr',
  upscaler_mode: 'quality',
  rr_mode: 'balanced',
  rr_preset: 'default',
  upscaler_sharpening: 'off',
  texture_bias: 'auto',
  exposure: 'default',
  frame_generation: '2x',
  frame_generator: 'dlss',
  reflex: 'boost',
  vram_limit: 'off',
  texture_detail: 'default',
  first_person: 'off',
  scaling_mode: '1/1',
  taa: 'default',
  motion_blur: 'on',
  motion_blur_limit: 'default',
  motion_blur_scale: 'default',
  gamma: 'default',
  lighting_quality: 'high',
  particle_quality: 'high',
  subsurface_scatter_quality: 'high',
  tessellation: 'high',
  volumetrics_quality: 'medium',
  water_quality: 'high',
  async_compute_enabled: 'off',
  alpha_transmission: 'default',
  damage_models_enabled: 'on',
  decal_quality: 'high',
  decoration_resolution_shift: '0',
  deepsurface_quality: 'high',
  fur_display_quality: 'high',
  grass_lod: 'default',
  hair_gpu_memory_budget: 'high',
  hair_simulation_quality: 'high',
  lod_scale: 'default',
  tex_lod_scale_global: 'default',
  tex_lod_scale_mat_high: 'default',
  tex_lod_scale_mat_med: 'default',
  tex_lod_scale_mat_low: 'default',
  tex_lod_scale_buildings: 'default',
  tex_lod_scale_objects: 'default',
  tex_lod_scale_hd: 'default',
  tex_lod_scale_orphan_hd: 'default',
  tex_lod_scale_lod: 'default',
  tex_lod_scale_slod1: 'default',
  tex_lod_scale_slod2: 'default',
  tex_lod_scale_slod3: 'default',
  tex_lod_scale_slod4: 'default',
  small_cull_threshold: 'default',
  max_tex_upgrades_per_frame: 'default',
  texture_streaming_quality: 'medium',
  lens_flares_screen_res_div_exponent: 'default',
  ped_max_texture_quality: 'high',
  ped_prop_max_texture_quality: 'high',
  pom_quality: 'high',
  shadow_alpha_shadow_quality: 'high',
  shadow_alpha_tinted_shadows: 'on',
  shadow_grass_shadows: 'high',
  shadow_long_shadows: 'on',
  shadow_particle_shadows: 'on',
  ssro_sample_count: 'default',
  transfer_queues_enabled: 'default',
  tree_quality: 'default',
  tree_tessellation_enabled: 'off',
  imposter_quality: 'default',
  vehicle_lod_bias: 'default',
  vehicle_max_texture_quality: 'ultra',
  vehicle_hd_count: '2',
  volumetrics_lighting_quality: 'medium',
  volumetrics_raymarch_resolution_unclamped: 'on',
  water_lighting_quality: 'high',
  water_reflection_res_x: 'default',
  water_reflection_res_y: 'default',
  water_reflection_ssr: 'default',
  water_simulation_quality: 'high',
  water_surface_wave_sim_quality: 'high',
  water_tessellation_quality: 'default',
  weapon_max_texture_quality: 'medium',
  world_height_shadow_quality: 'default',
  map_msaa: 'on',
  vrs_enabled: 'off',
  timecycle_quality: 'medium',
  manual_mip_bias: 'default',
  bvh_quality: 'ultra',
  rt_directional_shadows: 'low',
  rt_local_shadows: 'default',
  rt_lod_light_shadows: 'on',
  rt_dynamic_shadows: 'on',
  global_illumination_quality: 'high',
  reflection_quality: 'high',
  mirror_quality: 'high',
  directional_shadow_quality: 'high',
  local_shadow_quality: 'high',
  shadow_soft_shadows: 'high',
  directional_screen_space_shadow_quality: '2',
}

const CINEMATIC_GAME_SETTINGS: Values = {
  sync_interval: '2',
  frame_rate: 'unlimited',
  upscaler: 'dlss-rr',
  upscaler_mode: 'balanced',
  rr_mode: 'balanced',
  rr_preset: 'default',
  upscaler_sharpening: '0.2',
  texture_bias: 'auto',
  exposure: 'default',
  frame_generation: '2x',
  frame_generator: 'dlss',
  reflex: 'boost',
  texture_detail: 'default',
  vram_limit: 'off',
  first_person: 'off',
  scaling_mode: '1/1',
  taa: 'default',
  motion_blur: 'on',
  motion_blur_limit: 'default',
  motion_blur_scale: 'default',
  gamma: 'default',
  lighting_quality: 'default',
  particle_quality: 'ultra',
  subsurface_scatter_quality: 'ultra',
  tessellation: 'ultra',
  volumetrics_quality: 'ultra',
  water_quality: 'high',
  async_compute_enabled: 'off',
  alpha_transmission: 'ultra',
  damage_models_enabled: 'on',
  decal_quality: 'ultra',
  decoration_resolution_shift: 'default',
  deepsurface_quality: 'ultra',
  fur_display_quality: 'ultra',
  grass_lod: 'default',
  hair_gpu_memory_budget: 'ultra',
  hair_simulation_quality: 'ultra',
  lod_scale: 'default',
  tex_lod_scale_global: '4',
  tex_lod_scale_mat_high: '1',
  tex_lod_scale_mat_med: '2',
  tex_lod_scale_mat_low: '2',
  tex_lod_scale_buildings: '2',
  tex_lod_scale_objects: '2',
  tex_lod_scale_hd: '4',
  tex_lod_scale_orphan_hd: '4',
  tex_lod_scale_lod: '8',
  tex_lod_scale_slod1: '16',
  tex_lod_scale_slod2: '32',
  tex_lod_scale_slod3: '64',
  tex_lod_scale_slod4: '128',
  small_cull_threshold: '4',
  max_tex_upgrades_per_frame: '40',
  texture_streaming_quality: 'ultra',
  lens_flares_screen_res_div_exponent: 'default',
  ped_max_texture_quality: 'ultra',
  ped_prop_max_texture_quality: 'ultra',
  pom_quality: 'ultra',
  shadow_alpha_shadow_quality: 'ultra',
  shadow_alpha_tinted_shadows: 'default',
  shadow_grass_shadows: 'ultra',
  shadow_long_shadows: 'on',
  shadow_particle_shadows: 'on',
  ssro_sample_count: '8',
  transfer_queues_enabled: 'default',
  tree_quality: 'default',
  tree_tessellation_enabled: 'off',
  imposter_quality: 'default',
  vehicle_lod_bias: '-0.5',
  vehicle_max_texture_quality: 'ultra',
  vehicle_hd_count: '8',
  volumetrics_lighting_quality: 'ultra',
  volumetrics_raymarch_resolution_unclamped: 'on',
  water_lighting_quality: 'ultra',
  water_reflection_res_x: 'default',
  water_reflection_res_y: 'default',
  water_reflection_ssr: 'default',
  water_simulation_quality: 'ultra',
  water_surface_wave_sim_quality: 'ultra',
  water_tessellation_quality: 'ultra',
  weapon_max_texture_quality: 'ultra',
  world_height_shadow_quality: 'default',
  map_msaa: 'default',
  vrs_enabled: 'off',
  timecycle_quality: 'ultra',
  manual_mip_bias: '0',
  bvh_quality: 'ultra+',
  rt_directional_shadows: 'default',
  rt_local_shadows: 'default',
  rt_lod_light_shadows: 'default',
  rt_dynamic_shadows: 'default',
  global_illumination_quality: 'default',
  reflection_quality: 'default',
  mirror_quality: 'default',
  directional_shadow_quality: 'ultra',
  local_shadow_quality: 'ultra',
  shadow_soft_shadows: 'ultra',
  directional_screen_space_shadow_quality: 'default',
}

const hardwareProfileCache = new Map<TunePresetId, HardwareProfile>()

function fallbackHardwareProfile(normalizedMode: TunePresetId): HardwareProfile {
  const vramGb = (hardware?.vramBytes ?? 0) / 2 ** 30
  const cores = hardware?.logicalCores ?? 12
  const cpuLower = (hardware?.cpu ?? '').toLowerCase()
  const cpuTier: HardwareProfile['cpuTier'] =
    cores >= 20 || cpuLower.includes('x3d') ? 'high' : cores > 0 && cores <= 8 ? 'low' : 'mid'
  const has12Gb = vramGb >= 11.5
  const is6Gb = vramGb > 0 && vramGb < 7.5
  const gpuLower = (hardware?.gpu ?? '').toLowerCase()
  const is50 = /rtx\s*50|blackwell|rtx\s*pro\s*[2456]000/i.test(gpuLower)
  const is40 = !is50 && (/rtx\s*40|\bada\b|\bl40/i.test(gpuLower))
  const isRtx = is50 || is40 || gpuLower.includes('rtx')
  const isIntelArc = /intel(?:\s*\(r\))?\s*arc|arc\s*[ab]\d|battlemage|alchemist/i.test(gpuLower)
  const tier = is50 ? 'rtx50' : is40 ? 'rtx40' : isRtx ? 'rtx2030' : 'fallback'
  const baseUpscaler = isRtx ? 'dlss' : isIntelArc ? 'xess' : 'fsr'
  const baseFgGen = is50 || is40 ? 'dlss' : isRtx || isIntelArc ? 'xess' : 'fsr'

  if (normalizedMode === 'dukkan-enhanced-2') {
    return {
      tier,
      cpuTier,
      isRtx,
      // Dukkan Enhanced 2 strictly uses XeSS 2x FG on ALL GPUs including RTX 40 / RTX 50.
      supportsMfgSelector: false,
      console: 'series-s',
      resolution: '1920x1080',
      ultrawide: false,
      texture: '1 level down',
      upscaler: 'dlss',
      upscalerMode: 'performance',
      dlssPreset: 'default',
      dlssInt8: 'off',
      frameGeneration: '2x',
      frameGenerator: 'xess',
      useMfgUnlocker: false,
      reflex: 'on',
      drawScale: '60%',
      crowdDensity: '50%',
      trafficDensity: '50%',
      smallCullThreshold: '4',
      frameRate: '30',
      motionBlur: 'off',
      subrenderWorkers: 0,
      asyncCompute: false,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: '0.2',
      hdr: 'default',
      keptMipsMb: 1600,
      streamBudget: 3000,
      gameSettings: {
        // [picture] (13)
        frame_rate: '30',
        motion_blur: 'off',
        draw_scale: '60%',
        upscaler: 'dlss',
        upscaler_mode: 'performance',
        upscaler_sharpening: '0.2',
        frame_generation: '2x',
        frame_generator: 'xess',
        reflex: 'on',
        crowd_density: '50%',
        traffic_density: '50%',
        texture_detail: '1 level down',
        heat_haze: 'off',
        // [untested] (16)
        small_cull_threshold: '4',
        bvh_quality: 'low',
        ped_max_texture_quality: 'low',
        ped_prop_max_texture_quality: 'low',
        vehicle_max_texture_quality: 'medium',
        hair_gpu_memory_budget: 'low',
        decoration_resolution_shift: '2',
        max_tex_upgrades_per_frame: '2',
        vrs_enabled: 'on',
        shadow_grass_shadows: 'low',
        shadow_particle_shadows: 'off',
        shadow_long_shadows: 'off',
        volumetrics_lighting_quality: 'low',
        ssro_sample_count: '1',
        decal_quality: 'low',
        particle_quality: 'medium',
      },
    }
  }

  if (normalizedMode === 'dukkan-enhanced-visuals') {
    return {
      tier,
      cpuTier,
      isRtx,
      // Dukkan Enhanced Visuals strictly uses XeSS 2x FG on ALL GPUs including RTX 40 / RTX 50.
      supportsMfgSelector: false,
      console: 'series-s',
      resolution: '1920x1080',
      ultrawide: false,
      texture: 'default',
      upscaler: 'dlss',
      upscalerMode: 'balanced',
      dlssPreset: 'L',
      dlssInt8: 'off',
      frameGeneration: '2x',
      frameGenerator: 'xess',
      useMfgUnlocker: false,
      reflex: 'on',
      drawScale: '60%',
      crowdDensity: '50%',
      trafficDensity: '50%',
      smallCullThreshold: '4',
      frameRate: '30',
      motionBlur: 'off',
      subrenderWorkers: 0,
      asyncCompute: false,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: '0.2',
      hdr: 'default',
      keptMipsMb: 1600,
      streamBudget: 3000,
      gameSettings: {
        // [picture] (12)
        frame_rate: '30',
        motion_blur: 'off',
        draw_scale: '60%',
        upscaler: 'dlss',
        upscaler_mode: 'balanced',
        upscaler_sharpening: '0.2',
        frame_generation: '2x',
        frame_generator: 'xess',
        reflex: 'on',
        heat_haze: 'off',
        crowd_density: '50%',
        traffic_density: '50%',
        // [untested] (16)
        particle_quality: 'medium',
        bvh_quality: 'low',
        decal_quality: 'low',
        decoration_resolution_shift: '2',
        hair_gpu_memory_budget: 'low',
        small_cull_threshold: '4',
        max_tex_upgrades_per_frame: '2',
        ped_max_texture_quality: 'low',
        ped_prop_max_texture_quality: 'low',
        shadow_grass_shadows: 'low',
        shadow_long_shadows: 'off',
        shadow_particle_shadows: 'off',
        ssro_sample_count: '1',
        vehicle_max_texture_quality: 'medium',
        volumetrics_lighting_quality: 'low',
        vrs_enabled: 'on',
      },
    }
  }

  if (normalizedMode === 'series-x') {
    return {
      tier,
      cpuTier,
      isRtx,
      supportsMfgSelector: is50 || is40,
      console: 'series-x',
      resolution: '1920x1080',
      ultrawide: null,
      texture: 'default',
      upscaler: baseUpscaler,
      upscalerMode: 'quality',
      dlssPreset: isRtx ? 'K' : 'default',
      dlssInt8: 'off',
      frameGeneration: '2x',
      frameGenerator: baseFgGen,
      useMfgUnlocker: false,
      reflex: isRtx ? 'boost' : 'off',
      drawScale: 'default',
      crowdDensity: 'default',
      trafficDensity: 'default',
      smallCullThreshold: 'default',
      frameRate: 'unlimited',
      motionBlur: 'off',
      subrenderWorkers: 0,
      asyncCompute: true,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: 'off',
      hdr: 'off',
      keptMipsMb: null,
      streamBudget: null,
      gameSettings: {
        sync_interval: 'default',
        frame_rate: 'unlimited',
        upscaler: baseUpscaler,
        upscaler_mode: 'quality',
        upscaler_sharpening: 'off',
        texture_bias: 'auto',
        frame_generation: '2x',
        frame_generator: baseFgGen,
        reflex: isRtx ? 'boost' : 'off',
        vram_limit: 'off',
        texture_detail: 'default',
        bvh_quality: 'default',
      },
    }
  }

  if (normalizedMode === 'ps5-pro') {
    const up = isRtx ? 'dlss-rr' : baseUpscaler
    return {
      tier,
      cpuTier,
      isRtx,
      supportsMfgSelector: is50 || is40,
      console: 'series-x',
      resolution: '1920x1080',
      ultrawide: null,
      texture: 'default',
      upscaler: up,
      upscalerMode: 'quality',
      dlssPreset: isRtx ? 'K' : 'default',
      dlssInt8: 'off',
      frameGeneration: '2x',
      frameGenerator: baseFgGen,
      useMfgUnlocker: false,
      reflex: isRtx ? 'boost' : 'off',
      drawScale: 'default',
      crowdDensity: 'default',
      trafficDensity: 'default',
      smallCullThreshold: 'default',
      frameRate: 'unlimited',
      motionBlur: 'on',
      subrenderWorkers: 0,
      asyncCompute: true,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: 'off',
      hdr: 'off',
      keptMipsMb: null,
      streamBudget: null,
      gameSettings: {
        ...PS5_PRO_GAME_SETTINGS,
        upscaler: up,
        frame_generator: baseFgGen,
        reflex: isRtx ? 'boost' : 'off',
      },
    }
  }

  if (normalizedMode === 'cinematic') {
    const up = isRtx ? 'dlss-rr' : baseUpscaler
    return {
      tier,
      cpuTier,
      isRtx,
      supportsMfgSelector: is50 || is40,
      console: 'series-x',
      resolution: '1920x1080',
      ultrawide: null,
      texture: 'default',
      upscaler: up,
      upscalerMode: 'balanced',
      dlssPreset: isRtx ? 'M' : 'default',
      dlssInt8: 'off',
      frameGeneration: '2x',
      frameGenerator: baseFgGen,
      useMfgUnlocker: false,
      reflex: isRtx ? 'boost' : 'off',
      drawScale: 'default',
      crowdDensity: 'default',
      trafficDensity: 'default',
      smallCullThreshold: '4',
      frameRate: 'unlimited',
      motionBlur: 'on',
      subrenderWorkers: 0,
      asyncCompute: true,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: '0.2',
      hdr: 'off',
      keptMipsMb: null,
      streamBudget: null,
      gameSettings: {
        ...CINEMATIC_GAME_SETTINGS,
        upscaler: up,
        frame_generator: baseFgGen,
        reflex: isRtx ? 'boost' : 'off',
      },
    }
  }

  // dukkan-enhanced: CPU/VRAM-scaled anti-stutter tuning
  const consoleProfile = has12Gb && cpuTier !== 'low' ? 'series-x' : 'series-s'
  const upscalerMode = is6Gb ? 'performance' : has12Gb ? 'quality' : 'balanced'
  const drawScale = cpuTier === 'low' ? '70%' : is6Gb ? '80%' : '90%'
  const density = cpuTier === 'low' ? '65%' : is6Gb ? '75%' : cpuTier === 'high' ? '85%' : '75%'
  const texture = is6Gb ? '1 level down' : 'default'
  return {
    tier,
    cpuTier,
    isRtx,
    supportsMfgSelector: is50 || is40,
    console: consoleProfile,
    resolution: '1920x1080',
    ultrawide: false,
    texture,
    upscaler: baseUpscaler,
    upscalerMode,
    dlssPreset: 'default',
    dlssInt8: 'off',
    frameGeneration: tier === 'rtx50' ? (is6Gb ? '2x' : '3x') : '2x',
    frameGenerator: baseFgGen,
    useMfgUnlocker: false,
    reflex: isRtx ? 'on' : 'off',
    drawScale,
    crowdDensity: density,
    trafficDensity: density,
    smallCullThreshold: '2',
    frameRate: '30',
    motionBlur: 'off',
    subrenderWorkers: 0,
    asyncCompute: true,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    upscalerSharpening: '0.2',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
    gameSettings: {
      upscaler: baseUpscaler,
      upscaler_mode: upscalerMode,
      upscaler_sharpening: '0.2',
      frame_generation: tier === 'rtx50' ? (is6Gb ? '2x' : '3x') : '2x',
      frame_generator: baseFgGen,
      reflex: isRtx ? 'on' : 'off',
      texture_detail: texture,
      draw_scale: drawScale,
      crowd_density: density,
      traffic_density: density,
      small_cull_threshold: '2',
      frame_rate: '30',
      motion_blur: 'off',
    },
  }
}

async function resolveHardwareProfile(mode: string = 'dukkan-enhanced'): Promise<HardwareProfile> {
  const normalized = normalizeTuneMode(mode)
  const normalizedMode: TunePresetId = normalized === 'custom' ? 'dukkan-enhanced' : normalized
  const cached = hardwareProfileCache.get(normalizedMode)
  if (cached) return cached
  try {
    const profile = await invoke<HardwareProfile>('recommend_hardware_profile', {
      gpu: hardware?.gpu ?? null,
      vramBytes: hardware?.vramBytes ?? null,
      logicalCores: hardware?.logicalCores ?? null,
      cpu: hardware?.cpu ?? null,
      mode: normalizedMode,
    })
    hardwareProfileCache.set(normalizedMode, profile)
    if (
      normalizedMode === 'dukkan-enhanced' ||
      (!hardwareProfile && normalizedMode !== 'dukkan-enhanced-2' && normalizedMode !== 'dukkan-enhanced-visuals')
    ) {
      hardwareProfile = profile
    }
    return profile
  } catch {
    const profile = fallbackHardwareProfile(normalizedMode)
    hardwareProfileCache.set(normalizedMode, profile)
    if (
      normalizedMode === 'dukkan-enhanced' ||
      (!hardwareProfile && normalizedMode !== 'dukkan-enhanced-2' && normalizedMode !== 'dukkan-enhanced-visuals')
    ) {
      hardwareProfile = profile
    }
    return profile
  }
}

async function applyHardwareTune(
  mode: TunePresetId | 'smooth' | 'balanced' | 'quality' | 'auto' | 'dukkan-special',
  { silent = false, signature }: { silent?: boolean; signature?: string } = {},
): Promise<void> {
  const normalized = normalizeTuneMode(mode)
  const normalizedMode: TunePresetId = normalized === 'custom' ? 'dukkan-enhanced' : normalized
  const profile = await resolveHardwareProfile(normalizedMode)

  config.launch.console = profile.console
  config.launch.resolution = profile.resolution
  if (profile.ultrawide !== null) config.launch.ultrawide = profile.ultrawide
  else config.launch.ultrawide = boot.defaultLaunch.ultrawide
  config.launch.dlssPreset = profile.dlssPreset
  config.launch.dlssInt8 = profile.dlssInt8
  config.launch.useMfgUnlocker = profile.useMfgUnlocker
  config.launch.subrenderWorkers = profile.subrenderWorkers
  config.launch.asyncCompute = profile.asyncCompute
  config.launch.allowTearing = profile.allowTearing
  config.launch.vsync = profile.vsync
  config.launch.rainFix = profile.rainFix
  config.launch.mipBias = null
  config.launch.streamBudget = profile.streamBudget ?? null
  config.launch.cardBudget = null
  config.launch.keptMipsMb = profile.keptMipsMb ?? null
  config.launch.lazyPipelines = false
  config.launch.weatherFix = false
  if (normalizedMode === 'dukkan-enhanced') {
    config.launch.autoMinimize = true
  }
  config.autoTuneMode = normalizedMode
  if (signature) config.autoTunedSignature = signature
  dropNativeOnSeriesS()

  const applyVal = (k: string, v: string) => {
    if (v === 'default') delete values[k]
    else values[k] = v
    pendingSettingWrites[k] = v
  }

  // Strictly restore every preset-managed key back to 'default' first so switching down leaves zero stale ultra flags.
  for (const key of PRESET_MANAGED_KEYS) {
    if (definitions.get(key)?.launchOnly) continue
    applyVal(key, 'default')
  }
  for (const def of definitions.values()) {
    if (def.advanced && !def.launchOnly && def.key !== 'texture_quality') {
      applyVal(def.key, 'default')
    }
  }
  // Reset any stale non-preset [picture], [hdr], and [fx] overrides cleanly.
  for (const resetKey of [
    'hdr_tonemap',
    'hdr_peak_brightness',
    'hdr_black_level',
    'hdr_brightness',
    'hdr_paper_white',
    'ray_reconstruction',
    'rr_mode',
    'rr_preset',
    'vram_limit',
    'texture_bias',
    'nvapi_cvv',
    'frame_warp',
    'frame_warp_reach',
    'depth_of_field',
    'vignette',
    'aim_vignette',
    'dark_edges',
    'heat_haze',
    'scaling_mode',
    'taa',
    'motion_blur_limit',
    'motion_blur_scale',
    'gamma',
    'sync_interval',
    'rain_fix',
  ]) {
    applyVal(resetKey, 'default')
  }

  if (normalizedMode === 'dukkan-enhanced-2' || normalizedMode === 'dukkan-enhanced-visuals') {
    config.launch.rt = 'hardware'
    config.launch.memoryMode = 'auto'
    config.launch.cpuCoresPolicy = 'fast'
    config.launch.shaderReplaceMode = 'auto'
    config.launch.useMfgUnlocker = false
    config.launch.streamBudget = 3000
    config.launch.asyncCompute = false
    config.launch.cardBudget = null
    if (normalizedMode === 'dukkan-enhanced-visuals') {
      config.launch.skipIntro = true
      config.launch.dlssPreset = 'L'
    }
  }
  config.launch.frameGenerator =
    normalizedMode === 'dukkan-enhanced-2' || normalizedMode === 'dukkan-enhanced-visuals' ? 'xess' : 'auto'
  applyVal('hdr', profile.hdr)
  applyVal('upscaler', profile.upscaler)
  applyVal('upscaler_mode', profile.upscalerMode)
  applyVal('frame_generator', profile.frameGenerator)
  applyVal('frame_generation', profile.frameGeneration)
  applyVal('texture_detail', profile.texture)
  applyVal('reflex', profile.reflex)
  applyVal('draw_scale', profile.drawScale)
  applyVal('crowd_density', profile.crowdDensity)
  applyVal('traffic_density', profile.trafficDensity)
  applyVal('small_cull_threshold', profile.smallCullThreshold)
  applyVal('frame_rate', profile.frameRate)
  applyVal('motion_blur', profile.motionBlur)
  applyVal('upscaler_sharpening', profile.upscalerSharpening)
  if (profile.gameSettings) {
    for (const [k, v] of Object.entries(profile.gameSettings)) {
      if (k === 'texture_quality' || definitions.get(k)?.launchOnly) continue
      applyVal(k, v)
    }
  }

  await saveConfig()
  const summary = tuneSummaryLabel()
  await flushSettingWrites(silent ? undefined : t('play.tuneApplied', { summary }))
  if (tab === 'Play') {
    renderPane()
    if (quickModalOpen) syncQuickModal(true)
  } else if (tab === 'Settings') {
    drawSettingsTabContent()
  }
  void refreshSetup()
}

async function setFrameBoost(boost: '2x' | '3x' | '4x'): Promise<void> {
  const activeMode = normalizeTuneMode(config.autoTuneMode)
  if (activeMode === 'dukkan-enhanced-2' || activeMode === 'dukkan-enhanced-visuals') return
  const profile = await resolveHardwareProfile()
  if (!profile.supportsMfgSelector) return
  config.launch.useMfgUnlocker = (boost === '3x' || boost === '4x') && profile.tier === 'rtx40'
  config.autoTuneMode = 'custom'
  values.frame_generator = 'dlss'
  values.frame_generation = boost
  pendingSettingWrites.frame_generator = 'dlss'
  pendingSettingWrites.frame_generation = boost
  await saveConfig()
  await flushSettingWrites(`${t('play.frameGeneration')}: ${formatChoiceLabel(boost)}`)
  if (tab === 'Play') renderPane()
}

async function ensureAllRuntimesInstalled({ silent = false }: { silent?: boolean } = {}): Promise<boolean> {
  if (!config.paths.larpExe || runtimeBusy || isBusyProcess()) return false
  if (!runtimesChecked) {
    await refreshRuntimes(false)
  }
  const missing = corePackages().filter(p => p.status !== 'Verified')
  if (!missing.length) {
    autoRuntimeError = ''
    return true
  }

  runtimeBusy = true
  runtimeRequest++
  autoRuntimeError = ''
  runtimeProgress = { id: '', message: t('actions.initializing'), bytes: 0, total: null }
  if (tab === 'Play') renderPane()
  else updateChrome()

  try {
    packages = await invoke<Package[]>('install_runtimes', { larpExe: config.paths.larpExe, id: null })
    runtimesChecked = true
    autoRuntimeError = ''
    const allOk = corePackages().every(p => p.status === 'Verified')
    if (allOk && ready) {
      void refreshShaderPrepStatus(true)
    }
    return allOk
  } catch (error) {
    autoRuntimeError = String(error)
    await refreshRuntimes(false)
    if (!silent) {
      setNotice(error, true)
    }
    return false
  } finally {
    runtimeBusy = false
    runtimeProgress = undefined
    if (tab === 'Play') renderPane()
    else updateChrome()
  }
}

async function refreshShaderPrepStatus(triggerAutoStart = false): Promise<ShaderPrepStatus> {
  if (!ready || !config.paths.larpExe || !config.paths.gameDir || !config.paths.cacheDir) {
    shaderPrep = {
      verified: false,
      reason: 'missing_paths',
      cacheHasEntries: false,
      completedAtUnix: null,
    }
    shaderPrepChecked = true
    updateChrome()
    return shaderPrep
  }
  const request = ++shaderPrepRequest
  shaderPrepChecking = true
  try {
    const next = await invoke<ShaderPrepStatus>('shader_prep_status', { config })
    if (request !== shaderPrepRequest) return shaderPrep
    shaderPrep = next
    shaderPrepChecked = true
    if (tab === 'Play') updateHeroShaderDock()
    updateChrome()
    if (triggerAutoStart && !shaderPrep.verified) {
      void maybeAutoStartShaderPrep()
    }
    return next
  } catch {
    if (request === shaderPrepRequest) {
      shaderPrepChecked = true
      updateChrome()
    }
    return shaderPrep
  } finally {
    if (request === shaderPrepRequest) shaderPrepChecking = false
  }
}

async function maybeAutoStartShaderPrep(): Promise<void> {
  if (
    !ready ||
    !areRuntimesReady() ||
    !shaderPrepChecked ||
    shaderPrep.verified ||
    shaderPrep.spaceOk === false ||
    classicModalOpen ||
    (classicRollbackStatus?.available && !classicRollbackStatus.confirmedUpgrade) ||
    shaderAutoAttempted ||
    shaderUserCanceled ||
    isBusyProcess() ||
    runtimeBusy ||
    arabicBusy ||
    updateInstalling
  ) {
    return
  }
  shaderAutoAttempted = true
  await launchProcess('shaders')
}

async function launchProcess(kind: ProcessKind): Promise<void> {
  if (isBusyProcess() || runtimeBusy) return
  if (kind === 'play' && !ready) return
  if (kind === 'play') {
    const core = corePackages()
    const missingAny = !runtimesChecked || core.length === 0 || core.some(p => p.status !== 'Verified')
    if (missingAny) {
      setNotice(t('play.prepStartingNow'))
      const ok = await ensureAllRuntimesInstalled({ silent: true })
      if (!ok) {
        setNotice(t('play.prepNeedInternet'), true)
        return
      }
      setNotice()
    }
    if (!shaderPrepChecked && !shaderPrepChecking) {
      await refreshShaderPrepStatus(false)
    }
    if (!shaderPrep.verified) {
      shaderUserCanceled = false
      await launchProcess('shaders')
      return
    }
    if (config.arabicMode && config.arabicMode !== 'off') {
      try {
        const busy = await invoke<boolean>('arabic_mod_busy')
        if (busy) {
          setNotice(t('play.arabicPreflightBusy'))
        } else {
          setNotice(t('play.arabicPreflightChecking'))
          const status = await invoke<ArabicModStatus>('ensure_arabic_mod', { fastPreflight: true })
          arabicStatus = status
          setNotice()
        }
      } catch (error) {
        setNotice(t('play.arabicPreflightWarning', { error: String(error) }), true)
      }
    }
    fadeStopHypeAudio(350)
  }
  if (kind === 'shaders') {
    shaderUserCanceled = false
  }
  starting = true
  launchingKind = kind
  resetLiveMetrics(kind)
  updateChrome()
  setNotice()

  try {
    await flushSettingWrites()
    await Promise.all([configQueue, settingsQueue])
    await invoke<void>('start_process', { config, kind, changes: {} })
  } catch (error) {
    telemetry.startedAt = null
    const raw = String(error)
    if (raw.includes('ACTIVATION_PC_MISMATCH')) {
      void refreshActivationStatus()
      setNotice(t('play.activationMismatchSub'), true)
    } else if (raw.includes('ACTIVATION_REQUIRED')) {
      void refreshActivationStatus()
      setNotice(t('play.activationNeededSub'), true)
    } else if (raw.includes('SHADER_DISK_SPACE_LOW')) {
      const parts = raw.split('|')
      const drive = parts[1] || 'C:'
      const free = formatGbShort(Number(parts[2] ?? 0))
      const required = formatGbShort(Number(parts[3] ?? 0))
      const shortage = formatGbShort(Number(parts[4] ?? 0))
      void refreshShaderPrepStatus(false)
      setNotice(t('play.shaderGateLowSpaceDesc', { drive, free, required, shortage }), true)
    } else if (raw.includes('SHADER_PREP_REQUIRED')) {
      shaderPrep.verified = false
      shaderPrepChecked = true
      setNotice(t('play.heroLockedShadersSub'), true)
    } else {
      setNotice(error, true)
    }
  } finally {
    starting = false
    launchingKind = null
    updateChrome()
  }
}

async function stopProcess(): Promise<void> {
  if (stopping || !process?.active) return
  stopping = true
  updateChrome()
  try {
    await invoke<void>('stop_process')
  } catch (error) {
    stopping = false
    setNotice(error, true)
    updateChrome()
  }
}

function updateArabicProgressLive(): void {
  const bar = el('home-ar-progress')
  const fill = el('home-ar-progress-fill')
  const badge = el('home-ar-badge')
  const sub = el('home-ar-sub')
  if (!bar || !fill || !arabicProgress) {
    if (tab === 'Play' && arabicBusy) renderPane()
    return
  }
  const pct =
    arabicProgress.total && arabicProgress.total > 0
      ? Math.min(100, Math.round((arabicProgress.bytes / arabicProgress.total) * 100))
      : 22
  bar.setAttribute('aria-valuenow', String(pct))
  fill.style.width = `${pct}%`
  if (badge) badge.textContent = t('play.arabicInstalling', { pct })
  if (sub) {
    sub.textContent = t('play.arabicDownloadingHint', {
      detail:
        arabicProgress.total && arabicProgress.total > 0
          ? `${formatBytes(arabicProgress.bytes)} / ${formatBytes(arabicProgress.total)}`
          : arabicProgress.bytes > 0
            ? formatBytes(arabicProgress.bytes)
            : t('play.arabicInstallingSimple'),
    })
  }
}

async function refreshArabicMod(): Promise<void> {
  if (!config.paths.larpExe) {
    arabicStatus = undefined
    return
  }
  const req = ++arabicRequest
  try {
    const next = await invoke<ArabicModStatus>('arabic_mod_status', {
      larpExe: config.paths.larpExe,
      fallbackFont: config.arabicFont || 'ibm_plex',
    })
    if (req !== arabicRequest) return
    arabicStatus = next
    config.arabicMode = next.activeMode
    config.arabicFont = next.activeFont
    modsEnvOff = await isEnvModsOff(config)
    if (tab === 'Play') renderPane()
    else if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
  } catch {
    // Keep last known Arabic state on inspect errors.
  }
}

async function applyHomePrompts(style: PromptStyle): Promise<void> {
  if (!bindingsState) {
    await refreshBindings()
  }
  if (!bindingsState) {
    setNotice(t('keybinds.loadError'), true)
    return
  }
  bindingsState.prompts = style
  if (tab === 'Play') renderPane()
  else if (tab === 'Settings' && settingsTab === 'keybinds') drawSettingsTabContent()
  const chosenLabel =
    style === 'auto'
      ? t('play.promptAuto')
      : style === 'keys'
        ? t('play.promptKeys')
        : style === 'playstation'
          ? t('play.promptPlaystation')
          : t('play.promptXbox')
  await persistBindings(`${t('keybinds.prompts')}: ${chosenLabel}`)
}

async function applyArabicLocalization(mode: ArabicMode, font?: ArabicFont): Promise<void> {
  if (!config.paths.larpExe || arabicBusy) return
  if (process?.active) {
    setNotice(t('play.arabicWaitStop'), true)
    return
  }
  const targetFont = font ?? config.arabicFont ?? 'ibm_plex'
  arabicBusy = true
  arabicProgress =
    mode === 'off'
      ? undefined
      : { stage: 'checking', message: t('play.arabicInstallingSimple'), bytes: 0, total: null }
  setNotice()
  if (tab === 'Play') renderPane()
  else if (tab === 'Settings') drawSettingsTabContent()
  updateChrome()

  try {
    await configQueue
    const status = await invoke<ArabicModStatus>('set_arabic_mod', {
      larpExe: config.paths.larpExe,
      mode,
      font: targetFont,
      downloadIfMissing: true,
    })
    arabicStatus = status
    config.arabicMode = status.activeMode
    config.arabicFont = status.activeFont
    modsEnvOff = await isEnvModsOff(config)
    const modeLabel =
      status.activeMode === 'full'
        ? t('play.arabicFull')
        : status.activeMode === 'subtitles'
          ? t('play.arabicSubs')
          : t('play.arabicOff')
    flashSaved(t('play.arabicApplied', { mode: modeLabel }))
  } catch (error) {
    setNotice(error, true)
    await refreshArabicMod()
  } finally {
    arabicBusy = false
    arabicProgress = undefined
    if (tab === 'Play') renderPane()
    else if (tab === 'Settings') drawSettingsTabContent()
    updateChrome()
  }
}

async function refreshRuntimes(rerender = true): Promise<void> {
  const request = ++runtimeRequest
  runtimeLoading = true
  if (rerender && tab === 'Runtimes') renderPane()
  try {
    const next = await invoke<Package[]>('runtime_status', { larpExe: config.paths.larpExe })
    if (request === runtimeRequest) {
      packages = next
      runtimesChecked = true
    }
  } catch (error) {
    if (request === runtimeRequest && rerender) setNotice(error, true)
  } finally {
    if (request === runtimeRequest) {
      runtimeLoading = false
      if (tab === 'Runtimes') renderPane()
      else if (tab === 'Play') {
        renderPane()
      } else if (tab === 'Settings' && settingsTab === 'upscaling') {
        drawSettingsTabContent()
        updateChrome()
      } else {
        updateChrome()
      }
      if (ready && areRuntimesReady()) {
        void refreshShaderPrepStatus(true)
      }
    }
  }
}

async function installRuntimeIds(ids: string[]): Promise<void> {
  if (runtimeBusy || isBusyProcess() || !config.paths.larpExe || !ids.length) return
  runtimeBusy = true
  runtimeRequest++
  runtimeLoading = false
  setNotice()
  updateChrome()

  try {
    const larpExe = config.paths.larpExe
    for (const id of ids) {
      runtimeProgress = { id, message: t('runtimes.installingItem', { id }), bytes: 0, total: null }
      updateChrome()
      drawRuntimeProgress()
      packages = await invoke<Package[]>('install_runtimes', { larpExe, id })
    }
    runtimesChecked = true
    setNotice(t('runtimes.installedFgOk'))
    if (ready && areRuntimesReady()) {
      void refreshShaderPrepStatus(true)
    }
  } catch (error) {
    setNotice(error, true)
    await refreshRuntimes(false)
  } finally {
    runtimeBusy = false
    runtimeProgress = undefined
    if (tab === 'Runtimes') renderPane()
    else if (tab === 'Play') {
      updateQuickGraphics()
      updateFactsBar()
    } else if (tab === 'Settings') {
      drawSettingsTabContent()
      updateChrome()
    } else {
      updateChrome()
    }
  }
}

async function runRuntimeAction(act: string, id?: string): Promise<void> {
  if (runtimeBusy || isBusyProcess() || !config.paths.larpExe) return
  let files: string[] = []
  if (act === 'import') {
    const selection = await open({
      title: t('runtimes.importDialogTitle'),
      multiple: true,
      filters: [{ name: t('runtimes.runtimeFilesFilter'), extensions: ['dll', 'zip', 'nupkg', 'txt'] }],
    })
    files = Array.isArray(selection) ? selection : selection ? [selection] : []
    if (!files.length || runtimeBusy || isBusyProcess()) return
  }

  runtimeBusy = true
  runtimeRequest++
  runtimeLoading = false
  runtimeProgress = {
    id: id ?? (act === 'all' ? '' : act),
    message: t('actions.initializing'),
    bytes: 0,
    total: null,
  }
  updateChrome()
  drawRuntimeProgress()
  setNotice()

  try {
    const larpExe = config.paths.larpExe
    packages =
      act === 'import'
        ? await invoke<Package[]>('import_runtime', { larpExe, id, files })
        : await invoke<Package[]>('install_runtimes', { larpExe, id: act === 'all' ? null : act })
    runtimesChecked = true
    setNotice(act === 'import' ? t('runtimes.importedOk') : t('runtimes.installedOk'))
    if (ready && areRuntimesReady()) {
      void refreshShaderPrepStatus(true)
    }
  } catch (error) {
    setNotice(error, true)
    await refreshRuntimes(false)
  } finally {
    runtimeBusy = false
    runtimeProgress = undefined
    if (tab === 'Runtimes') renderPane()
    else if (tab === 'Play') {
      updateQuickGraphics()
      updateFactsBar()
    } else if (tab === 'Settings') {
      drawSettingsTabContent()
      updateChrome()
    } else {
      updateChrome()
    }
  }
}

async function openRuntimeFolderDialog(pkgId: string): Promise<void> {
  const root = larpRootDir()
  if (!root || !config.paths.larpExe) return
  const pkg = packages.find(p => p.id === pkgId)
  const targetDir = pkg && pkg.status !== 'Missing' && pkg.folder ? `${root}\\${pkg.folder}` : root
  try {
    await invoke<void>('open_runtime_folder', { larpExe: config.paths.larpExe, folder: targetDir })
  } catch {
    try {
      await invoke<void>('open_runtime_folder', { larpExe: config.paths.larpExe, folder: root })
    } catch (error) {
      setNotice(error, true)
    }
  }
}

/* ============================================================================
 * Settings Mutation & Presets
 * ============================================================================ */

function setLaunchOptionValue(key: keyof LaunchOptions, value: string | boolean | number | null): void {
  Object.assign(config.launch, { [key]: value })
  if (
    [
      'console',
      'resolution',
      'ultrawide',
      'dlssPreset',
      'dlssInt8',
      'useMfgUnlocker',
      'rainFix',
      'shaderReplaceMode',
      'cpuCoresPolicy',
      'nvapiCvv',
      'memoryMode',
      'frameGenerator',
      'overlayLegacy',
      'keptMipsMb',
      'streamBudget',
      'cardBudget',
      'mipBias',
      'rt',
      'subrenderWorkers',
      'asyncCompute',
      'allowTearing',
      'vsync',
      'weatherFix',
      'lazyPipelines',
    ].includes(key) &&
    config.autoTuneMode !== 'custom'
  ) {
    config.autoTuneMode = 'custom'
  }
  if (key === 'console' || key === 'resolution') dropNativeOnSeriesS()
  const field = launchFields.find(f => f.key === key)
  const label = key === 'resolution' ? trExact('Resolution') : trExact(field?.label ?? key)
  const valStr = typeof value === 'boolean' ? (value ? t('settings.on') : t('settings.off')) : value == null ? trExact('Default') : formatChoiceLabel(String(value))
  void saveConfig(`${label}: ${valStr}`).catch(() => undefined)
  refreshSettingsViewPreservingFocus()
}

function handleLaunchInput(target: HTMLInputElement | HTMLSelectElement, key: keyof LaunchOptions): void {
  if (!target.reportValidity()) return
  const field = launchFields.find(f => f.key === key)
  let value: string | boolean | number | null = target.value
  if (target instanceof HTMLInputElement) {
    if (target.type === 'checkbox') value = target.checked
    else if (target.type === 'number') value = target.value === '' ? null : target.valueAsNumber
  } else if (key === 'subrenderWorkers') {
    value = Number(target.value)
  }
  if (
    typeof value === 'number' &&
    (!Number.isFinite(value) || (field?.control === 'integer' && !Number.isSafeInteger(value)))
  ) {
    setNotice(t('settings.invalidNumber', { label: trExact(field?.label ?? key) }), true)
    return
  }
  setLaunchOptionValue(key, value)
}

async function applyBestPreset(): Promise<void> {
  await applyHardwareTune('dukkan-enhanced')
}

async function resetActiveSettingsTab(): Promise<void> {
  if (settingsTab === 'keybinds') {
    capturingBind = null
    savingCount++
    updateSyncPill()
    try {
      const payload = await invoke<BindingsPayload>('reset_bindings', {
        bindingsPath: config.paths.bindings,
        gameDir: config.paths.gameDir,
      })
      bindingsState = payload.bindings
      bindingsPath = payload.path
      bindingsExists = payload.exists
      bindingsError = undefined
      if (!config.paths.bindings && payload.path) {
        config.paths.bindings = payload.path
        await saveConfig()
        void refreshReady()
      }
      drawSettingsTabContent()
      flashSaved(t('settings.keybindsReset'))
    } catch (error) {
      setNotice(error, true)
    } finally {
      savingCount = Math.max(0, savingCount - 1)
      updateSyncPill()
    }
    return
  }

  const resetKeys = (keys: string[]) => {
    let launchChanged = false
    for (const key of keys) {
      if (key === 'resolution') {
        config.launch.resolution = boot.defaultLaunch.resolution
        launchChanged = true
        continue
      }
      const def = definitions.get(key)
      if (def && !def.launchOnly) {
        delete values[key]
        pendingSettingWrites[key] = 'default'
      } else if (key in boot.defaultLaunch) {
        Object.assign(config.launch, { [key]: boot.defaultLaunch[key as keyof LaunchOptions] })
        launchChanged = true
      }
    }
    return launchChanged
  }

  let launchChanged = false
  let tabLabel = ''
  if (settingsTab === 'graphics') {
    tabLabel = t('settings.graphics')
    launchChanged = resetKeys([...graphicsTabFields, ...postfxFields, ...worldFields])
    config.autoTuneMode = 'custom'
    launchChanged = true
  } else if (settingsTab === 'upscaling') {
    tabLabel = t('settings.upscaling')
    launchChanged = resetKeys(upscalingTabFields)
    config.autoTuneMode = 'custom'
    launchChanged = true
  } else if (settingsTab === 'advanced') {
    tabLabel = t('settings.advanced')
    const allAdv = [
      ...advancedEngineFields,
      ...advancedOverrideFields,
      ...[...definitions.values()].filter(d => d.advanced).map(d => d.key),
    ]
    launchChanged = resetKeys(allAdv)
    config.autoTuneMode = 'custom'
    launchChanged = true
  }

  drawSettingsTabContent()
  const resetMsg = t('settings.tabReset', { label: tabLabel })
  if (launchChanged) await saveConfig(resetMsg)
  await flushSettingWrites(resetMsg)
}

/* ============================================================================
 * PC Setup
 * ============================================================================ */

let setupChecks: SetupCheck[] = []
let setupLoading = false
let setupBusy: string | null = null
let setupResults: Record<string, string> = {}
let saveSources: SaveSource[] | null = null
let savesExtra: string | null = null

/** Mirrors `pcsetup::recommended_preset` (Rust): console profile and texture level by VRAM. */
function recommendedPreset(): { console: string; texture: string } | null {
  const gb = (hardware?.vramBytes ?? 0) / 2 ** 30
  if (gb <= 0) return null
  if (gb < 7.5) return { console: 'series-s', texture: '2 levels down' }
  if (gb < 11.5) return { console: 'series-s', texture: 'default' }
  return { console: 'series-x', texture: 'default' }
}

function textureDetailRank(value: string): number {
  const normalized = value.trim().toLowerCase()
  if (normalized === 'default' || normalized === 'full' || normalized === '0') return 0
  if (normalized.includes('1')) return 1
  if (normalized.includes('2')) return 2
  if (normalized.includes('3')) return 3
  if (normalized.includes('4')) return 4
  return 0
}

async function applyRecommendedTexture(targetTexture: string): Promise<void> {
  const currentTexture = settingValue('texture_detail')
  if (textureDetailRank(currentTexture) >= textureDetailRank(targetTexture)) return
  if (targetTexture === 'default') delete values.texture_detail
  else values.texture_detail = targetTexture
  pendingSettingWrites.texture_detail = targetTexture
  await flushSettingWrites(t('setup.presetApplied'))
}

async function refreshSetup(): Promise<void> {
  if (setupLoading) return
  setupLoading = true
  if (tab === 'Setup') renderPane()
  try {
    if (!config.paths.gameDir) {
      try {
        const found = await invoke<string | null>('auto_find_game_dir')
        if (found) await changePath('gameDir', found)
      } catch {
        // Ignore auto-find errors during background setup refresh
      }
    }
    const [checks, saves] = await Promise.all([
      invoke<SetupCheck[]>('pc_checks', {
        config,
        console: config.launch.console,
        texture: settingValue('texture_detail'),
      }),
      config.paths.dataDir
        ? invoke<SaveSource[]>('find_saves', { dataDir: config.paths.dataDir, extra: savesExtra })
        : Promise.resolve([] as SaveSource[]),
    ])
    setupChecks = checks
    saveSources = saves
  } catch (error) {
    setNotice(error, true)
  } finally {
    setupLoading = false
    if (tab === 'Setup') renderPane()
    else if (tab === 'Play') syncHomePcFixSlot()
    updateSetupBadge()
  }
}

function updateSetupBadge(): void {
  const badge = el('nav-badge-setup')
  if (!badge) return
  const problems = setupChecks.filter(c => c.status === 'bad' || c.status === 'warn').length
  badge.hidden = problems === 0
  badge.textContent = String(problems)
}

async function applySetupFix(id: string): Promise<boolean> {
  setupBusy = id
  if (tab === 'Setup') renderPane()
  else if (tab === 'Play') syncHomePcFixSlot()
  try {
    if (id === 'preset') {
      const preset = recommendedPreset()
      if (preset) {
        if (config.launch.console !== preset.console) {
          config.launch.console = preset.console
          await saveConfig(`${trExact('Console Profile')}: ${preset.console === 'series-s' ? 'Series S' : 'Series X'}`)
        }
        await applyRecommendedTexture(preset.texture)
        dropNativeOnSeriesS()
      }
      setupResults[id] = t('setup.presetApplied')
      await refreshSetup()
    } else if (id === 'gpu') {
      await invoke<void>('open_link', { name: 'dukkan-support' })
    } else if (id === 'driver') {
      await invoke<void>('open_link', { name: 'nvidia-driver' })
    } else {
      setupResults[id] = await invoke<string>('pc_fix', { config, id })
      if (id === 'shaders') {
        shaderPrepChecked = false
        void refreshShaderPrepStatus(false)
      }
    }
    return true
  } catch (error) {
    setupResults[id] = String(error)
    return false
  } finally {
    setupBusy = null
    if (tab === 'Setup') renderPane()
    else if (tab === 'Play') syncHomePcFixSlot()
  }
}

async function applyAllSetupFixes(scope: 'home' | 'all' = 'all'): Promise<void> {
  if (setupBusy) return
  // Links (AMD notice, driver page) are not fixes: leave them to their buttons.
  const fixable =
    scope === 'home'
      ? setupChecks.filter(c => friendlyHomeCheck(c)?.action === 'fix')
      : setupChecks.filter(c => c.fix && c.id !== 'gpu' && c.id !== 'driver')
  if (!fixable.length) return

  setupBusy = 'all'
  if (tab === 'Setup') renderPane()
  else if (tab === 'Play') syncHomePcFixSlot()

  let appliedCount = 0
  let rebootNeeded = false
  const failures: string[] = []

  try {
    const backendIds = fixable.filter(c => c.id !== 'preset').map(c => c.id)
    const wantsPreset = fixable.some(c => c.id === 'preset')

    if (backendIds.length > 0) {
      const report = await invoke<BatchFixReport>('pc_fix_batch', { config, ids: backendIds })
      for (const [id, msg] of Object.entries(report.messages)) {
        setupResults[id] = msg
      }
      appliedCount += report.applied.length
      if (report.rebootNeeded) rebootNeeded = true
      if (report.applied.includes('shaders')) {
        shaderPrepChecked = false
        void refreshShaderPrepStatus(false)
      }
      for (const fail of report.failed) {
        setupResults[fail.id] = fail.error
        failures.push(trExact(fail.error))
      }
    }

    if (wantsPreset) {
      const preset = recommendedPreset()
      if (preset) {
        if (config.launch.console !== preset.console) {
          config.launch.console = preset.console
          await saveConfig(`${trExact('Console Profile')}: ${preset.console === 'series-x' ? 'Series X' : 'Series S'}`)
        }
        await applyRecommendedTexture(preset.texture)
        dropNativeOnSeriesS()
      }
      setupResults.preset = t('setup.presetApplied')
      appliedCount += 1
    }
  } catch (error) {
    failures.push(trExact(String(error)))
  } finally {
    setupBusy = null
  }

  await refreshSetup()

  if (failures.length > 0) {
    const firstErr = failures[0]
    setNotice(
      appliedCount > 0
        ? t('setup.fixesPartial', { applied: appliedCount, failed: failures.length, error: firstErr })
        : t('setup.fixesAllFailed', { error: firstErr }),
      true,
    )
    return
  }
  setNotice(rebootNeeded ? t('setup.fixesAppliedReboot') : t('setup.fixesAppliedDone'))
}

function renderSetupRow(check: SetupCheck): string {
  const dot = check.status === 'ok' ? 'ok' : check.status === 'info' ? 'hollow' : 'warn'
  const label = check.status === 'ok' ? t('setup.ok') : check.status === 'bad' ? t('setup.bad') : check.status === 'warn' ? t('setup.warn') : t('setup.info')
  const busy = setupBusy === check.id
  const result = setupResults[check.id]
  const flags = [check.admin ? t('setup.adminFlag') : '', check.reboot ? t('setup.rebootFlag') : ''].filter(Boolean).join(' · ')
  return `
    <article class="runtime-row setup-row" data-status="${esc(check.status)}">
      <div class="runtime-info">
        <div class="runtime-title-line">
          <span class="dot ${dot}"></span>
          <h2 class="runtime-title">${esc(trExact(check.title))}</h2>
          <span class="runtime-tag setup-tag-${esc(check.status)}">${esc(label)}</span>
        </div>
        <p class="runtime-detail">${esc(trExact(check.detail))}</p>
        ${result ? `<p class="runtime-files-note">${esc(trExact(result))}</p>` : ''}
      </div>
      <div class="runtime-actions">
        ${
          check.fix
            ? `<button type="button" class="btn sm ${check.status === 'bad' ? 'primary' : ''}" data-action="setup-fix" data-fix="${esc(check.id)}"${busy || setupBusy ? ' disabled' : ''} title="${esc(flags)}">
                ${busy ? icons.refresh : icons.check}<span>${esc(busy ? t('actions.applying') : trExact(check.fix))}</span>
              </button>`
            : ''
        }
        ${flags && check.fix ? `<span class="setup-flags">${esc(flags)}</span>` : ''}
      </div>
    </article>`
}

function renderSaves(): string {
  if (!config.paths.dataDir) return ''
  const list = saveSources ?? []
  const rows = list.length
    ? list
        .map(src => {
          const when = src.newest ? new Date(src.newest * 1000).toLocaleString() : t('setup.unknownDate')
          const slotsLabel = src.slots === 1 ? t('setup.saveSlotsSingular') : t('setup.saveSlotsPlural', { count: src.slots })
          return `
            <article class="runtime-row">
              <div class="runtime-info">
                <div class="runtime-title-line">
                  <span class="dot ok"></span>
                  <h2 class="runtime-title">${esc(trExact(src.label))}</h2>
                  <span class="runtime-tag">${esc(slotsLabel)}</span>
                </div>
                <p class="runtime-detail">${esc(t('setup.newestMeta', { dir: src.dataDir, date: when }))}</p>
                ${setupResults['saves:' + src.dataDir] ? `<p class="runtime-files-note">${esc(trExact(setupResults['saves:' + src.dataDir]))}</p>` : ''}
              </div>
              <div class="runtime-actions">
                <button type="button" class="btn sm primary" data-action="saves-import" data-source="${esc(src.dataDir)}"${setupBusy ? ' disabled' : ''}>
                  ${icons.download}<span>${esc(t('setup.importSaves'))}</span>
                </button>
              </div>
            </article>`
        })
        .join('')
    : `<div class="empty-state">${esc(saveSources === null ? t('setup.savesSearching') : t('setup.noSavesAuto'))}</div>`
  return `
    <section class="runtimes-header-bar">
      <div class="runtimes-summary">
        <div class="runtimes-summary-top">
          <span class="card-title">${esc(t('setup.savesHeading'))}</span>
        </div>
        <div class="runtimes-dir"><span class="setup-header-sub">${esc(t('setup.savesSub'))}</span></div>
      </div>
      <div class="runtimes-top-actions">
        <button type="button" class="btn sm" data-action="saves-browse">${icons.folder}<span>${esc(t('setup.pickFolder'))}</span></button>
      </div>
    </section>
    <section class="card" aria-label="${esc(t('setup.savesHeading'))}">${rows}</section>`
}

function renderSetup(): string {
  const problems = setupChecks.filter(c => c.status === 'bad' || c.status === 'warn')
  const fixable = setupChecks.filter(c => c.fix && c.id !== 'gpu' && c.id !== 'driver')
  const needsAdmin = fixable.some(c => c.admin)
  const list = setupChecks.length
    ? setupChecks.map(renderSetupRow).join('')
    : `<div class="empty-state">${esc(setupLoading ? t('setup.emptyLoading') : t('setup.emptyIdle'))}</div>`
  return `
    <div class="runtimes-stack">
      <section class="runtimes-header-bar">
        <div class="runtimes-summary">
          <div class="runtimes-summary-top">
            <span class="card-title">${esc(t('setup.title'))}</span>
            <span class="readiness-pill">
              <span class="dot ${problems.length ? 'warn' : setupChecks.length ? 'ok' : 'hollow'}"></span>
              <span>${esc(setupLoading ? t('actions.checking') : problems.length ? t('setup.toLookAt', { count: problems.length }) : setupChecks.length ? t('setup.allGood') : t('setup.notChecked'))}</span>
            </span>
          </div>
          <div class="runtimes-dir"><span class="setup-header-sub">${esc((needsAdmin ? t('setup.adminPrefix') : '') + t('setup.noticeHint'))}</span></div>
        </div>
        <div class="runtimes-top-actions">
          <button type="button" class="btn sm" data-action="setup-recheck"${setupLoading ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('actions.recheck'))}</span></button>
          <button type="button" class="btn primary" data-action="setup-apply-all" data-scope="all"${!fixable.length || setupBusy || setupLoading ? ' disabled' : ''}>
            ${setupBusy === 'all' ? icons.refresh : icons.check}<span>${esc(setupBusy === 'all' ? t('actions.applying') : fixable.length ? t('actions.applyAll', { count: fixable.length }) : t('actions.nothingToFix'))}</span>
          </button>
        </div>
      </section>
      <section class="card" aria-label="${esc(t('status.pcChecksLabel'))}">${list}</section>
      <section class="card" aria-label="${esc(t('status.optionalAddonsLabel'))}">
        <article class="runtime-row">
          <div class="runtime-info">
            <div class="runtime-title-line">
              <h2 class="runtime-title">${esc(t('setup.addonsTitle'))}</h2>
              <span class="runtime-tag">${esc(t('setup.addonsTag'))}</span>
            </div>
            <p class="runtime-detail">${esc(t('setup.addonsDesc'))}</p>
          </div>
          <div class="runtime-actions">
            <button type="button" class="btn sm" data-action="spotify-radio" title="${esc(t('setup.openAddonTip'))}">${esc(t('setup.viewGithub'))}</button>
          </div>
        </article>
      </section>
      ${renderSaves()}
    </div>`
}

function selectTab(next: Tab, focus = false): void {
  if (tab !== next) {
    tab = next
    if (next !== 'Play') quickModalOpen = false
    if (notice && !notice.error) setNotice()
    renderPane()
    const canvas = el('canvas')
    if (canvas) canvas.scrollTop = 0
    if (tab === 'Settings' || tab === 'Play') void refreshSettings()
    if (tab === 'Runtimes' && !runtimeBusy) void refreshRuntimes()
    if (tab === 'Setup') void refreshSetup()
  } else if (next === 'Mods') {
    void modsController?.refresh()
  }
  if (focus) el('tab-' + next)?.focus()
}

/* ============================================================================
 * Named Actions
 * ============================================================================ */

async function runAction(name: string, triggerBtn?: HTMLButtonElement): Promise<void> {
  switch (name) {
    case 'dismiss-notice':
      setNotice()
      break
    case 'auto-find-game': {
      try {
        const found = await invoke<string | null>('auto_find_game_dir')
        if (found) {
          await changePath('gameDir', found)
          setNotice(t('setup.autoFindFound', { path: found }))
        } else {
          setNotice(t('setup.autoFindNotFound'))
        }
      } catch (error) {
        setNotice(error, true)
      }
      break
    }
    case 'notice-open-setup':
      selectTab('Setup')
      break
    case 'notice-open-graphics':
      settingsTab = 'graphics'
      selectTab('Settings')
      break
    case 'open-vram-fit':
      if (config.simpleMode) {
        config.simpleMode = false
        void saveConfig()
      }
      settingsTab = 'graphics'
      selectTab('Settings')
      if (tab === 'Settings') drawSettingsTabContent()
      updateChrome()
      break
    case 'trim-fit': {
      if (!settingsLoaded || hardwarePending || !hardware) break
      const plan = computeTrimPlan(hardware, config, getCombinedValues())
      if (!plan) break
      Object.assign(config.launch, plan.applyLaunch)
      Object.assign(pendingSettingWrites, plan.applySettings)
      config.autoTuneMode = 'custom'
      setLastFitTrim(plan.undo)
      if (tab === 'Play') updateQuickGraphics()
      else if (tab === 'Settings') drawSettingsTabContent()
      await saveConfig()
      await flushSettingWrites(t('vramFit.trimmedDone'))
      if (tab === 'Play') updateQuickGraphics()
      else if (tab === 'Settings') drawSettingsTabContent()
      break
    }
    case 'undo-fit': {
      const undo = getLastFitTrim()
      if (!undo) break
      Object.assign(config.launch, undo.undoLaunch)
      Object.assign(pendingSettingWrites, undo.undoSettings)
      clearFitTrimUndo()
      if (tab === 'Play') updateQuickGraphics()
      else if (tab === 'Settings') drawSettingsTabContent()
      await saveConfig()
      await flushSettingWrites()
      if (tab === 'Play') updateQuickGraphics()
      else if (tab === 'Settings') drawSettingsTabContent()
      break
    }
    case 'dismiss-fit':
      dismissFitWarning(hardware, config, getCombinedValues())
      if (tab === 'Play') updateQuickGraphics()
      else if (tab === 'Settings') drawSettingsTabContent()
      break
    case 'hero-play':
    case 'topbar-launch':
      if (process?.active && process.kind === 'play') await stopProcess()
      else await launchProcess('play')
      break
    case 'pause-shaders':
      if (process?.active && process.kind === 'shaders') await stopProcess()
      break
    case 'resume-shaders':
    case 'retry-shaders':
      shaderUserCanceled = false
      await launchProcess('shaders')
      break
    case 'scroll-up': {
      const canvas = el('canvas')
      canvas?.scrollBy({ top: -Math.round(canvas.clientHeight * 0.72), behavior: 'smooth' })
      break
    }
    case 'scroll-down': {
      const canvas = el('canvas')
      canvas?.scrollBy({ top: Math.round(canvas.clientHeight * 0.72), behavior: 'smooth' })
      break
    }
    case 'scroll-top': {
      const canvas = el('canvas')
      canvas?.scrollTo({ top: 0, behavior: 'smooth' })
      break
    }
    case 'reset-auto-tune':
      await applyHardwareTune('dukkan-enhanced')
      break
    case 'retry-auto-runtimes':
      autoRuntimeError = ''
      await ensureAllRuntimesInstalled()
      break
    case 'toggle-audio':
      await toggleAudioMuted()
      break
    case 'update-game-files': {
      try {
        const launched = await invoke<boolean>('launch_setup_updater', { gameDir: config.paths.gameDir })
        if (!launched) {
          await invoke<void>('open_link', { name: 'dukkan-support' })
        }
      } catch (err) {
        setNotice(err, true)
      }
      break
    }
    case 'dismiss-game-update':
      gameUpdateDismissed = true
      if (tab === 'Play') renderPane()
      break
    case 'toggle-simple-mode':
      config.simpleMode = !config.simpleMode
      if (config.simpleMode && !['Play', 'Mods', 'Settings'].includes(tab)) {
        tab = 'Play'
      }
      if (config.simpleMode && !['keybinds', 'game'].includes(settingsTab)) {
        settingsTab = 'keybinds'
      }
      await saveConfig()
      mountShell()
      renderPane()
      renderNotice()
      drawUpdateUi()
      break
    case 'home-setup-fix': {
      const id = triggerBtn?.dataset.fix ?? ''
      if (id) {
        const check = setupChecks.find(c => c.id === id)
        const ok = await applySetupFix(id)
        await refreshSetup()
        if (!ok) {
          const err = trExact(setupResults[id] || '')
          setNotice(t('setup.fixesAllFailed', { error: err }), true)
        } else if (id !== 'driver' && id !== 'gpu') {
          setNotice(
            check?.reboot
              ? t('setup.fixesAppliedReboot')
              : trExact(setupResults[id] || t('setup.fixesAppliedDone')),
          )
        }
      }
      break
    }
    case 'stop-process':
      await stopProcess()
      break
    case 'rail-status':
      if (process?.active || process?.failed) selectTab('Console')
      else selectTab('Play')
      break
    case 'win-min':
      await getCurrentWindow().minimize()
      break
    case 'win-close':
      await getCurrentWindow().close()
      break
    case 'clear-search': {
      search = ''
      const inp = el<HTMLInputElement>('setting-search')
      if (inp) {
        inp.value = ''
        inp.focus()
      }
      renderAdvancedResultsOnly()
      break
    }
    case 'apply-best-preset':
      await applyBestPreset()
      break
    case 'install-dlss-fg': {
      const stack = dlssFgStackState()
      const toInstall = stack.missingIds.length ? stack.missingIds : ['streamline', 'mfg']
      await installRuntimeIds(toInstall)
      if (isNvidiaGpu()) {
        await applyBestPreset()
      }
      break
    }
    case 'reload-settings':
      await refreshSettings(true)
      break
    case 'reload-bindings':
      capturingBind = null
      await refreshBindings(true)
      break
    case 'reset-tab':
      await resetActiveSettingsTab()
      break
    case 'refresh-runtimes':
      await refreshRuntimes()
      break
    case 'copy-runtime-dir': {
      const dir = larpRootDir()
      if (!dir) break
      await navigator.clipboard.writeText(dir)
      setNotice(t('status.copiedRuntimeDir'))
      break
    }
    case 'toggle-autoscroll': {
      autoScroll = !autoScroll
      if (triggerBtn) triggerBtn.setAttribute('aria-pressed', String(autoScroll))
      if (autoScroll) {
        const output = el('log-console')
        if (output) output.scrollTop = output.scrollHeight
        const jump = el('jump-latest')
        if (jump) jump.hidden = true
      }
      break
    }
    case 'jump-latest': {
      autoScroll = true
      const toggleBtn = el('toggle-autoscroll')
      if (toggleBtn) toggleBtn.setAttribute('aria-pressed', 'true')
      const output = el('log-console')
      if (output) output.scrollTop = output.scrollHeight
      const jump = el('jump-latest')
      if (jump) jump.hidden = true
      break
    }
    case 'copy-logs': {
      const visible = filteredLogs()
      if (!visible.length) break
      await navigator.clipboard.writeText(visible.map(formatPlainLog).join(''))
      if (triggerBtn) {
        const prev = triggerBtn.innerHTML
        triggerBtn.innerHTML = `${icons.check}<span>${esc(t('actions.copied'))}</span>`
        window.setTimeout(() => {
          triggerBtn.innerHTML = prev
        }, 1400)
      }
      break
    }
    case 'copy-diagnostics': {
      try {
        const report = await invoke<string>('build_diagnostics', { config })
        await navigator.clipboard.writeText(report)
        if (triggerBtn) {
          const prev = triggerBtn.innerHTML
          triggerBtn.innerHTML = `${icons.check}<span>${esc(t('actions.copied'))}</span>`
          window.setTimeout(() => {
            triggerBtn.innerHTML = prev
          }, 1400)
        }
      } catch (error) {
        setNotice(error, true)
      }
      break
    }
    case 'clear-logs':
      logLines = []
      updateConsoleFilterCounts()
      appendConsoleLines([], true)
      setNotice()
      break
    case 'open-logs':
      await invoke<void>('open_logs')
      break
    case 'setup-recheck':
      setupResults = {}
      await refreshSetup()
      break
    case 'setup-fix': {
      const id = triggerBtn?.dataset.fix ?? ''
      if (id) {
        await applySetupFix(id)
        await refreshSetup()
      }
      break
    }
    case 'setup-apply-all':
      await applyAllSetupFixes(triggerBtn?.dataset.scope === 'home' ? 'home' : 'all')
      break
    case 'saves-browse': {
      const chosen = await open({ title: t('setup.pickPreviousSavesTitle'), directory: true, multiple: false })
      if (typeof chosen === 'string') {
        savesExtra = chosen
        await refreshSetup()
        if (!(saveSources ?? []).length) setNotice(t('setup.noSavesInFolder'), true)
      }
      break
    }
    case 'saves-import': {
      const source = triggerBtn?.dataset.source ?? ''
      if (source && config.paths.dataDir) {
        setupBusy = 'saves'
        renderPane()
        try {
          setupResults['saves:' + source] = await invoke<string>('import_saves', { source, dataDir: config.paths.dataDir })
        } catch (error) {
          setupResults['saves:' + source] = String(error)
        } finally {
          setupBusy = null
          renderPane()
        }
      }
      break
    }
    case 'dukkan-home':
      await invoke<void>('open_link', { name: 'dukkan-home' })
      break
    case 'dukkan-support':
      await invoke<void>('open_link', { name: 'dukkan-support' })
      break
    case 'dukkan-whatsapp':
      await invoke<void>('open_link', { name: 'dukkan-whatsapp' })
      break
    case 'spotify-radio':
      await invoke<void>('open_link', { name: 'spotify-radio' })
      break
    case 'check-update':
      await checkForUpdates(true)
      break
    case 'recheck-activation':
      await refreshActivationStatus(true)
      break
    case 'paste-activation-code':
      await pasteActivationCodeFromClipboard()
      break
    case 'submit-activation-code':
      await submitActivationCode()
      break
    case 'dukkan-whatsapp-reset':
      await invoke<void>('open_whatsapp_reset', { codePrefix: activationWhatsappPrefix })
      break
    case 'backup-saves': {
      if (!config.paths.dataDir || savesZipBusy) break
      const today = new Date().toISOString().slice(0, 10)
      const destZip = await save({
        title: t('settings.backupSavesTitle'),
        defaultPath: `GTA6-Saves-Backup-${today}.zip`,
        filters: [{ name: t('settings.savesZipFilter'), extensions: ['zip'] }],
      })
      if (typeof destZip === 'string' && destZip) {
        savesZipBusy = true
        if (tab === 'Settings') drawSettingsTabContent()
        try {
          const msg = await invoke<string>('backup_saves', { dataDir: config.paths.dataDir, destZip })
          setNotice(msg)
        } catch (error) {
          setNotice(error, true)
        } finally {
          savesZipBusy = false
          if (tab === 'Settings') drawSettingsTabContent()
        }
      }
      break
    }
    case 'restore-saves': {
      if (!config.paths.dataDir || savesZipBusy) break
      const srcZip = await open({
        title: t('settings.restoreSavesTitle'),
        multiple: false,
        directory: false,
        filters: [{ name: t('settings.savesZipFilter'), extensions: ['zip'] }],
      })
      if (typeof srcZip === 'string' && srcZip) {
        savesZipBusy = true
        if (tab === 'Settings') drawSettingsTabContent()
        try {
          const msg = await invoke<string>('restore_saves', { srcZip, dataDir: config.paths.dataDir })
          setNotice(msg)
        } catch (error) {
          setNotice(error, true)
        } finally {
          savesZipBusy = false
          if (tab === 'Settings') drawSettingsTabContent()
        }
      }
      break
    }
    case 'check-exp-channel':
      await checkReleaseChannel('experimental')
      break
    case 'check-stable-channel':
      await checkReleaseChannel('stable')
      break
    case 'channel-modal-cancel':
      experimentalChannelModalOpen = false
      experimentalChannelError = ''
      syncQuickModal()
      break
    case 'channel-modal-confirm':
      await confirmSwitchReleaseChannel()
      break
    case 'recheck-shaders':
      shaderUserCanceled = false
      await refreshShaderPrepStatus(true)
      break
    case 'install-update':
      if (updateInfo?.updateAvailable) {
        if (isMajorV1Target(updateInfo.latestVersion)) {
          await refreshRebarStatus()
          releaseNotesModalOpen = true
          startV1BridgeCountdown(5)
        } else {
          releaseNotesModalOpen = true
        }
        syncQuickModal()
        void refreshUpdateSpaceCheck()
      }
      break
    case 'recheck-update-space':
      await refreshUpdateSpaceCheck()
      break
    case 'recheck-rebar':
      await refreshRebarStatus()
      break
    case 'auto-enable-rebar':
      await autoEnableRebar()
      break
    case 'open-dev-settings':
      await invoke<void>('open_windows_developer_settings').catch(err => setNotice(err, true))
      break
    case 'v1-bridge-stay':
      clearV1BridgeCountdown()
      releaseNotesModalOpen = false
      updateDismissed = true
      if (updateInfo?.latestVersion) {
        try {
          localStorage.setItem(V1_BRIDGE_STAY_KEY, updateInfo.latestVersion)
        } catch {}
      }
      syncQuickModal()
      drawUpdateUi()
      break
    case 'confirm-install-update': {
      if (updateInfo && isMajorV1Target(updateInfo.latestVersion)) {
        if (v1BridgeCountdownSec > 0) break
        await Promise.all([refreshRebarStatus(), refreshUpdateSpaceCheck()])
        const space = activeUpdateSpace()
        if (!isV1BridgeRebarReady() || (space && !space.ok)) {
          syncQuickModal(true)
          break
        }
        clearV1BridgeCountdown()
      } else {
        await refreshUpdateSpaceCheck()
        const space = activeUpdateSpace()
        if (space && !space.ok) {
          syncQuickModal()
          break
        }
      }
      let preflight: UpdateDiskPreflight | null = null
      try {
        preflight = await invoke<UpdateDiskPreflight>('check_update_disk_preflight')
      } catch {
        preflight = null
      }
      if (preflight && (preflight.status === 'needs_v06_cleanup' || preflight.status === 'insufficient')) {
        releaseNotesModalOpen = false
        updateDiskModal = preflight
        syncQuickModal()
        break
      }
      releaseNotesModalOpen = false
      syncQuickModal()
      await installUpdate(false)
      break
    }
    case 'confirm-delete-cache-update':
      updateDiskModal = null
      syncQuickModal()
      await installUpdate(true)
      break
    case 'close-update-disk-modal':
      updateDiskModal = null
      syncQuickModal()
      drawUpdateUi()
      break
    case 'close-release-notes':
      clearV1BridgeCountdown()
      releaseNotesModalOpen = false
      updateDismissed = true
      syncQuickModal()
      drawUpdateUi()
      break
    case 'dismiss-update':
      updateDismissed = true
      drawUpdateUi()
      break
    case 'classic-continue':
      await confirmNewPortUpgrade()
      break
    case 'classic-rollback':
      await rollbackToClassicPort()
      break
    case 'previous-update-rollback':
      await rollbackToPreviousUpdate()
      break
    case 'open-quick-modal':
      quickModalOpen = true
      syncQuickModal()
      break
    case 'close-quick-modal':
      quickModalOpen = false
      syncQuickModal()
      if (tab === 'Play') renderPane()
      break
    case 'quick-open-advanced':
      quickModalOpen = false
      syncQuickModal()
      if (config.simpleMode) {
        config.simpleMode = false
        void saveConfig()
        mountShell()
      }
      settingsTab = 'graphics'
      selectTab('Settings')
      break
    case 'open-mods-tab':
      if (config.simpleMode) {
        config.simpleMode = false
        void saveConfig()
        mountShell()
      }
      selectTab('Mods')
      break
  }
}

/* ============================================================================
 * Auto-Updater (GitHub Releases)
 * ============================================================================ */

const AUTO_UPDATE_KEY = 'dukkanPort.autoUpdate'

function autoUpdateEnabled(): boolean {
  try {
    return localStorage.getItem(AUTO_UPDATE_KEY) === '1'
  } catch {
    return false
  }
}

function isMinorOrMajorUpgrade(current: string, latest: string): boolean {
  const parse = (v: string): [number, number] | null => {
    const m = v.trim().replace(/^[vV]/, '').match(/^(\d+)\.(\d+)/)
    return m ? [Number(m[1]), Number(m[2])] : null
  }
  const c = parse(current)
  const l = parse(latest)
  if (!c || !l) return true
  return l[0] !== c[0] || l[1] !== c[1]
}

async function refreshClassicRollbackStatus(): Promise<void> {
  try {
    const status = await invoke<ClassicRollbackStatus>('classic_rollback_status')
    classicRollbackStatus = status
    if (status.available && !status.confirmedUpgrade) {
      classicModalOpen = true
    }
    syncQuickModal()
    if (tab === 'Settings') drawSettingsTabContent()
  } catch {
    // Classic rollback status is absent on fresh installs or non-Tauri previews
  }
}

async function confirmNewPortUpgrade(): Promise<void> {
  if (classicRollbackBusy) return
  try {
    await invoke('confirm_new_port_upgrade')
    if (classicRollbackStatus) classicRollbackStatus.confirmedUpgrade = true
    classicModalOpen = false
    classicModalError = ''
    syncQuickModal()
    if (ready && areRuntimesReady()) {
      void refreshShaderPrepStatus(true)
    }
  } catch (error) {
    classicModalError = t('updates.classicConfirmFailed', { error: String(error) })
    syncQuickModal()
  }
}

async function rollbackToClassicPort(): Promise<void> {
  if (classicRollbackBusy || previousRollbackBusy || updateInstalling) return
  if (isBusyProcess()) {
    setNotice(t('updates.stopFirst'), true)
    return
  }
  if (runtimeBusy) {
    setNotice(t('updates.waitRuntimes'), true)
    return
  }
  try {
    localStorage.removeItem(AUTO_UPDATE_KEY)
  } catch {}
  classicRollbackBusy = true
  classicModalError = ''
  const classicVersion = classicRollbackStatus?.classicVersion ?? ''
  setNotice(t('updates.classicRollbackBusy', { version: classicVersion }))
  updateTitlebarRollbackUi()
  syncQuickModal()
  if (tab === 'Settings') drawSettingsTabContent()
  try {
    await flushPendingStateBeforeRestart()
    await invoke('rollback_to_classic_port', { larpExe: config.paths.larpExe })
  } catch (error) {
    classicRollbackBusy = false
    classicModalError = String(error)
    setNotice(error, true)
    updateTitlebarRollbackUi()
    syncQuickModal()
    if (tab === 'Settings') drawSettingsTabContent()
  }
}

async function refreshPreviousUpdateStatus(): Promise<void> {
  try {
    previousUpdateStatus = await invoke<PreviousUpdateStatus>('previous_update_status')
  } catch {
    previousUpdateStatus = undefined
  }
  updateTitlebarRollbackUi()
}

async function rollbackToPreviousUpdate(): Promise<void> {
  if (previousRollbackBusy || classicRollbackBusy || updateInstalling) return
  if (isBusyProcess()) {
    setNotice(t('updates.stopFirst'), true)
    return
  }
  if (runtimeBusy) {
    setNotice(t('updates.waitRuntimes'), true)
    return
  }
  if (!previousUpdateStatus?.available) return
  try {
    localStorage.removeItem(AUTO_UPDATE_KEY)
  } catch {}
  previousRollbackBusy = true
  const prevVer = previousUpdateStatus.previousVersion
  setNotice(t('updates.titlebarRollbackBusy', { version: prevVer }))
  updateTitlebarRollbackUi()
  updateChrome()
  try {
    await flushPendingStateBeforeRestart()
    await invoke<UpdateInfo>('rollback_to_previous_update', { larpExe: config.paths.larpExe })
  } catch (error) {
    previousRollbackBusy = false
    updateTitlebarRollbackUi()
    updateChrome()
    setNotice(error, true)
  }
}

function drawUpdateUi(): void {
  const version = boot.appVersion
  const railBtn = el<HTMLButtonElement>('rail-update-btn')
  if (railBtn) {
    railBtn.disabled = !boot.updatesEnabled || updateChecking || updateInstalling
    railBtn.classList.toggle('has-update', Boolean(updateInfo?.updateAvailable))
    if (!boot.updatesEnabled) {
      railBtn.title = t('actions.localBuild')
      railBtn.innerHTML = `<span class="rail-update-ver">v${esc(version)}</span><span class="rail-update-label">${esc(t('actions.localBuild'))}</span>`
    } else if (updateInstalling) {
      railBtn.innerHTML = `<span class="rail-update-row"><span class="dot live"></span><span class="rail-update-label">${esc(t('actions.updating'))}</span></span>`
    } else if (updateChecking) {
      railBtn.innerHTML = `<span class="rail-update-ver">v${esc(version)}</span><span class="rail-update-label">${esc(t('actions.checking'))}</span>`
    } else if (updateInfo?.updateAvailable) {
      railBtn.innerHTML = `<span class="rail-update-row"><span class="dot live"></span><span class="rail-update-label">${esc(t('actions.updateAvailableLabel', { version: updateInfo.latestVersion }))}</span></span>`
      railBtn.title = t('updates.availableTitle', { version: updateInfo.latestVersion })
    } else {
      railBtn.innerHTML = `<span class="rail-update-ver">v${esc(version)}</span><span class="rail-update-label">${esc(t('actions.checkUpdates'))}</span>`
      railBtn.title = `${t('brand.wordmark')} v${version} — ${t('actions.checkUpdates')}`
    }
  }

  const banner = el('update-banner')
  if (!banner) return
  const suppressCompatOnlyNag =
    Boolean(updateInfo?.updateAvailable) &&
    isMajorV1Target(updateInfo?.latestVersion) &&
    rebarStatus?.status === 'compat_only'
  const show =
    updateInstalling ||
    (Boolean(updateInfo?.updateAvailable) && !updateDismissed && !suppressCompatOnlyNag)
  banner.hidden = !show
  if (!show) return

  if (updateInstalling) {
    const p = updateProgress
    const msg = p?.message ? trExact(p.message) : t('updates.preparing')
    const hasTotal = p?.total != null && p.total > 0
    const pct = hasTotal ? Math.min(100, Math.round((p!.bytes / p!.total!) * 100)) : null
    const detail =
      p?.stage === 'downloading' && hasTotal
        ? `${formatBytes(p.bytes)} / ${formatBytes(p.total!)} (${pct}%)`
        : p?.stage === 'downloading' && p.bytes > 0
          ? formatBytes(p.bytes)
          : ''
    banner.innerHTML = `
      <div class="update-banner-head">
        <div class="update-banner-copy">
          <strong>${esc(msg)}</strong>
          ${detail ? `<small>${esc(detail)}</small>` : ''}
        </div>
      </div>
      <div class="update-banner-track${pct == null ? ' indeterminate' : ''}">
        <div class="update-banner-fill" style="width:${pct ?? 35}%"></div>
      </div>`
    return
  }

  if (updateInfo?.updateAvailable) {
    const isV1 = isMajorV1Target(updateInfo.latestVersion)
    const sizeText = updateInfo.assetSize ? ` · ${formatBytes(updateInfo.assetSize)}` : ''
    const busy = isBusyProcess() || runtimeBusy
    const space = activeUpdateSpace()
    const badDrive = space && !space.ok ? space.drives.find(d => !d.ok) : undefined
    const rebarBlocked = isV1 && rebarStatus !== null && !isV1BridgeRebarReady()
    const titleText = isV1
      ? t('v1Bridge.bannerTitle', { version: updateInfo.latestVersion })
      : t('updates.availableTitle', { version: updateInfo.latestVersion })
    const metaText = isV1
      ? rebarBlocked
        ? t('v1Bridge.bannerMetaBlocked')
        : badDrive
          ? t('updates.spaceBannerNeed', {
              drive: badDrive.drive,
              shortage: formatGbShort(badDrive.shortageBytes),
            })
          : t('v1Bridge.bannerMetaReady')
      : badDrive
        ? t('updates.spaceBannerNeed', {
            drive: badDrive.drive,
            shortage: formatGbShort(badDrive.shortageBytes),
          })
        : t('updates.availableMeta', { current: updateInfo.currentVersion, size: sizeText, source: updateInfo.source ?? 'GitHub' })
    const btnLabel = isV1
      ? t('v1Bridge.bannerReviewBtn')
      : badDrive
        ? t('updates.reviewSpaceBtn')
        : t('actions.updateAndRestart')
    banner.innerHTML = `
      <div class="update-banner-head">
        <div class="update-banner-copy">
          <strong>${esc(titleText)}</strong>
          <small>${esc(metaText)}</small>
        </div>
        <div class="update-banner-actions">
          <button type="button" class="btn sm ghost" data-action="${isV1 ? 'v1-bridge-stay' : 'dismiss-update'}">${esc(isV1 ? t('v1Bridge.stayBtn', { current: updateInfo.currentVersion }) : t('actions.later'))}</button>
          <button type="button" class="btn sm primary" data-action="install-update"${busy ? ' disabled' : ''}>
            <span>${esc(btnLabel)}</span>
          </button>
        </div>
      </div>`
  }
}

async function refreshRebarStatus(): Promise<void> {
  if (rebarChecking) return
  rebarChecking = true
  if (releaseNotesModalOpen) syncQuickModal(true)
  try {
    rebarStatus = await invoke<NativeRebarStatus>('native_rebar_status')
  } catch {
    // Keep last known status in non-Tauri preview
  } finally {
    rebarChecking = false
    drawUpdateUi()
    if (releaseNotesModalOpen) syncQuickModal(true)
  }
}

async function autoEnableRebar(): Promise<void> {
  if (rebarAutoEnabling) return
  rebarAutoEnabling = true
  if (releaseNotesModalOpen) syncQuickModal(true)
  try {
    const next = await invoke<NativeRebarStatus>('auto_enable_rebar', {
      larpExe: config.paths.larpExe || null,
    })
    rebarStatus = next
    if (next.status === 'ready') {
      setNotice(t('v1Bridge.autoEnableDone'))
    } else {
      setNotice(t('v1Bridge.autoEnableStillOff', { current: boot.appVersion }), true)
    }
  } catch (error) {
    setNotice(error, true)
  } finally {
    rebarAutoEnabling = false
    drawUpdateUi()
    if (releaseNotesModalOpen) syncQuickModal(true)
  }
}

async function refreshUpdateSpaceCheck(): Promise<void> {
  if (!updateInfo?.updateAvailable || checkingUpdateSpace) return
  checkingUpdateSpace = true
  if (releaseNotesModalOpen) syncQuickModal(true)
  try {
    updateSpaceCheck = await invoke<SpacePreflight>('check_update_space', {
      assetSize: updateInfo.assetSize ?? null,
      v1Bridge: isMajorV1Target(updateInfo.latestVersion),
    })
    drawUpdateUi()
  } catch {
    // Keep last known space check if invocation is unavailable in browser preview
  } finally {
    checkingUpdateSpace = false
    if (releaseNotesModalOpen) syncQuickModal(true)
  }
}

async function checkForUpdates(manual: boolean): Promise<void> {
  if (!boot.updatesEnabled || updateChecking || updateInstalling) return
  if (manual && updateInfo?.updateAvailable) {
    if (isMajorV1Target(updateInfo.latestVersion)) {
      await refreshRebarStatus()
      updateDismissed = false
      releaseNotesModalOpen = true
      startV1BridgeCountdown(5)
      drawUpdateUi()
      syncQuickModal()
    } else {
      updateDismissed = false
      drawUpdateUi()
    }
    void refreshUpdateSpaceCheck()
    return
  }
  updateChecking = true
  drawUpdateUi()
  try {
    const info = await invoke<UpdateInfo>('check_update')
    updateInfo = info
    updateSpaceCheck = info.spaceCheck ?? null
    void refreshPreviousUpdateStatus()
    if (info.updateAvailable) {
      const isV1 = isMajorV1Target(info.latestVersion)
      if (isV1) {
        await refreshRebarStatus()
        let stayedVersion = ''
        try {
          if (boot.fromV1Rollback) {
            localStorage.setItem(V1_BRIDGE_STAY_KEY, info.latestVersion)
          }
          stayedVersion = localStorage.getItem(V1_BRIDGE_STAY_KEY) || ''
        } catch {}
        if (!manual && (stayedVersion === info.latestVersion || boot.fromV1Rollback)) {
          updateDismissed = true
        } else {
          updateDismissed = false
          if (manual || (!isBusyProcess() && tab === 'Play')) {
            releaseNotesModalOpen = true
            startV1BridgeCountdown(5)
            syncQuickModal()
          }
        }
      } else {
        updateDismissed = false
        const spaceOk = info.spaceCheck ? info.spaceCheck.ok : true
        if (!spaceOk) {
          releaseNotesModalOpen = true
          syncQuickModal()
        } else if (!manual && autoUpdateEnabled() && !isBusyProcess() && !runtimeBusy &&
            !setupBusy && !savingCount && !Object.keys(pendingSettingWrites).length &&
            tab === 'Play') {
          if (isMinorOrMajorUpgrade(info.currentVersion, info.latestVersion)) {
            releaseNotesModalOpen = true
            syncQuickModal()
          } else {
            await installUpdate()
          }
        }
      }
    } else if (manual) {
      setNotice(t('updates.upToDate', { version: info.currentVersion }))
    }
  } catch (error) {
    if (manual) setNotice(error, true)
  } finally {
    updateChecking = false
    drawUpdateUi()
  }
}

async function installUpdate(allowDeleteOldCache = false): Promise<void> {
  if (updateInstalling || previousRollbackBusy || classicRollbackBusy) return
  if (isBusyProcess()) {
    setNotice(t('updates.stopFirst'), true)
    return
  }
  if (runtimeBusy) {
    setNotice(t('updates.waitRuntimes'), true)
    return
  }
  updateInstalling = true
  updateDismissed = false
  updateProgress = { stage: 'checking', message: t('updates.starting'), bytes: 0, total: null }
  updateChrome()
  try {
    await flushPendingStateBeforeRestart()
    await invoke<UpdateInfo>('install_update', { larpExe: config.paths.larpExe, allowDeleteOldCache })
  } catch (error) {
    updateInstalling = false
    updateProgress = undefined
    setNotice(error, true)
    updateChrome()
  }
}

/* ============================================================================
 * Event Delegation & Keyboard Navigation
 * ============================================================================ */

function wireEvents(): void {
  app.addEventListener('click', async event => {
    const target = event.target as HTMLElement

    if (target.id === 'update-disk-backdrop') {
      updateDiskModal = null
      syncQuickModal()
      drawUpdateUi()
      return
    }

    if (target.id === 'release-notes-backdrop') {
      clearV1BridgeCountdown()
      releaseNotesModalOpen = false
      updateDismissed = true
      syncQuickModal()
      drawUpdateUi()
      return
    }

    if (target.id === 'quick-modal-backdrop') {
      quickModalOpen = false
      syncQuickModal()
      if (tab === 'Play') renderPane()
      return
    }

    if (target.id === 'channel-modal-backdrop') {
      experimentalChannelModalOpen = false
      experimentalChannelError = ''
      syncQuickModal()
      return
    }

    if (target.id === 'settings-version-footer') {
      if (!experimentalUnlocked) {
        experimentalUnlockClicks += 1
        if (experimentalUnlockTimer !== null) window.clearTimeout(experimentalUnlockTimer)
        if (experimentalUnlockClicks >= 7) {
          experimentalUnlockClicks = 0
          experimentalUnlockTimer = null
          experimentalUnlocked = true
          if (tab === 'Settings') drawSettingsTabContent()
        } else {
          experimentalUnlockTimer = window.setTimeout(() => {
            experimentalUnlockClicks = 0
            experimentalUnlockTimer = null
          }, 3000)
        }
      }
      return
    }

    const button = target.closest<HTMLButtonElement>('button')
    if (!button) return

    try {
      if (button.dataset.setLang) {
        const next = setLang(button.dataset.setLang)
        try {
          await invoke<string>('set_language', { language: next })
        } catch {
          // Keep in-memory language even outside Tauri context
        }
        mountShell()
        applyThemeToDocument(config.theme)
        renderPane()
        renderNotice()
        return
      } else if (button.dataset.scrollTarget) {
        const targetId = button.dataset.scrollTarget
        if (targetId === 'adv-untested') {
          untestedOpen = true
          const disc = el<HTMLDetailsElement>('advanced-disclosure')
          if (disc) disc.open = true
        }
        document.getElementById(targetId)?.scrollIntoView({ behavior: 'smooth', block: 'start' })
        scheduleScrollStepperUpdate()
        return
      } else if (button.dataset.homePrompts) {
        await applyHomePrompts(button.dataset.homePrompts as PromptStyle)
        return
      } else if (button.dataset.homeArabic) {
        await applyArabicLocalization(button.dataset.homeArabic as ArabicMode)
        return
      } else if (button.dataset.arabicFont) {
        const nextFont = button.dataset.arabicFont as ArabicFont
        config.arabicFont = nextFont
        if (arabicStatus?.installed && (arabicStatus.activeMode === 'subtitles' || arabicStatus.activeMode === 'full')) {
          await applyArabicLocalization(arabicStatus.activeMode, nextFont)
        } else {
          await saveConfig(t('settings.arabicFontLabel'))
          if (tab === 'Settings') drawSettingsTabContent()
        }
        return
      } else if (button.dataset.kbCancel) {
        capturingBind = null
        drawSettingsTabContent()
        return
      } else if (button.dataset.kbBindEsc) {
        commitCapturedKey('Esc')
        return
      } else if (button.dataset.kbCapture) {
        const action = button.dataset.kbCapture
        const index = button.dataset.kbIndex !== undefined ? Number.parseInt(button.dataset.kbIndex, 10) : null
        capturingBind = { action, index: Number.isNaN(index as number) ? null : index }
        drawSettingsTabContent()
        return
      } else if (button.dataset.kbRemove && button.dataset.kbIndex !== undefined && bindingsState) {
        const action = button.dataset.kbRemove
        const idx = Number.parseInt(button.dataset.kbIndex, 10)
        const list = [...(bindingsState.keys[action] ?? [])]
        if (idx >= 0 && idx < list.length) {
          list.splice(idx, 1)
          bindingsState.keys[action] = list
          drawSettingsTabContent()
          void persistBindings(t('status.autoSaved'))
        }
        return
      } else if (button.dataset.kbSprint && bindingsState) {
        bindingsState.sprintMode = button.dataset.kbSprint as SprintMode
        drawSettingsTabContent()
        void persistBindings(t('keybinds.sprintMode'))
        return
      } else if (button.dataset.kbPrompts && bindingsState) {
        bindingsState.prompts = button.dataset.kbPrompts as PromptStyle
        drawSettingsTabContent()
        void persistBindings(t('keybinds.prompts'))
        return
      } else if (button.dataset.kbAutocenter && bindingsState) {
        bindingsState.vehicleAutoCenter = button.dataset.kbAutocenter as AutoCenterMode
        drawSettingsTabContent()
        void persistBindings(t('keybinds.autoCenter'))
        return
      } else if (button.dataset.tunePreset) {
        if (button.dataset.tunePreset === 'custom') {
          if (config.autoTuneMode !== 'custom') {
            config.autoTuneMode = 'custom'
            void saveConfig()
          }
          quickModalOpen = true
          syncQuickModal()
          if (tab === 'Play') renderPane()
        } else {
          await applyHardwareTune(button.dataset.tunePreset as TunePresetId)
        }
      } else if (button.dataset.frameBoost) {
        await setFrameBoost(button.dataset.frameBoost as '2x' | '3x' | '4x')
      } else if (button.dataset.jumpSettings) {
        capturingBind = null
        settingsTab = button.dataset.jumpSettings as SettingsTab
        selectTab('Settings')
      } else if (button.dataset.tab) {
        capturingBind = null
        selectTab(button.dataset.tab as Tab)
      } else if (button.dataset.settingsTab) {
        capturingBind = null
        settingsTab = button.dataset.settingsTab as SettingsTab
        drawSettingsTabContent()
        const canvas = el('canvas')
        if (canvas) canvas.scrollTop = 0
      } else if (button.dataset.action) {
        await runAction(button.dataset.action, button)
      } else if (button.dataset.pick) {
        await pickPath(button.dataset.pick as keyof Paths | 'mfgUnlocker')
      } else if (button.dataset.clearPath) {
        await changePath(button.dataset.clearPath as keyof Paths | 'mfgUnlocker', '')
      } else if (button.dataset.process) {
        await launchProcess(button.dataset.process as ProcessKind)
      } else if (button.dataset.runtime) {
        await runRuntimeAction(button.dataset.runtime, button.dataset.package)
      } else if (button.dataset.openRuntimeFolder !== undefined) {
        await openRuntimeFolderDialog(button.dataset.openRuntimeFolder)
      } else if (button.dataset.segKind && button.dataset.segKey && button.dataset.segValue !== undefined) {
        const kind = button.dataset.segKind
        const key = button.dataset.segKey
        const val = button.dataset.segValue
        if (kind === 'setting') {
          saveTitleSetting(key, val)
          refreshSettingsViewPreservingFocus()
        } else {
          setLaunchOptionValue(key as keyof LaunchOptions, val)
        }
      } else if (button.dataset.revertKind && button.dataset.revertKey) {
        const kind = button.dataset.revertKind
        const key = button.dataset.revertKey
        if (kind === 'setting') {
          saveTitleSetting(key, 'default')
          refreshSettingsViewPreservingFocus()
        } else if (key === 'mfgUnlocker') {
          await changePath('mfgUnlocker', '')
        } else {
          const defVal = boot.defaultLaunch[key as keyof LaunchOptions]
          setLaunchOptionValue(key as keyof LaunchOptions, defVal)
        }
      } else if (button.dataset.logFilter) {
        logFilter = button.dataset.logFilter as LogFilter
        for (const b of document.querySelectorAll<HTMLButtonElement>('[data-log-filter]')) {
          b.setAttribute('aria-pressed', String(b.dataset.logFilter === logFilter))
        }
        appendConsoleLines(logLines, true)
      }
    } catch (error) {
      setNotice(error, true)
    }
  })

  app.addEventListener('change', event => {
    const target = event.target as HTMLInputElement | HTMLSelectElement
    if (target instanceof HTMLInputElement && target.id === 'auto-update') {
      try {
        localStorage.setItem(AUTO_UPDATE_KEY, target.checked ? '1' : '0')
      } catch {
        target.checked = autoUpdateEnabled()
        setNotice(t('settings.autoUpdateSaveError'), true)
      }
    } else if (target.dataset.path) {
      void changePath(target.dataset.path as keyof Paths | 'mfgUnlocker', target.value.trim())
    } else if (target.dataset.setting) {
      saveTitleSetting(target.dataset.setting, target.value)
      refreshSettingsViewPreservingFocus()
    } else if (target.dataset.option) {
      handleLaunchInput(target, target.dataset.option as keyof LaunchOptions)
    } else if (target.dataset.kbBool && bindingsState) {
      const key = target.dataset.kbBool as
        | 'nativeAim'
        | 'invertY'
        | 'menuMouse'
        | 'keyboardDriving'
        | 'nativeActions'
        | 'autoPadLayout'
        | 'wheelWeaponSwitch'
      bindingsState[key] = (target as HTMLInputElement).checked
      void persistBindings(t('status.autoSaved'))
    } else if (target.dataset.kbNum && bindingsState) {
      const key = target.dataset.kbNum as 'aimSensitivity' | 'sensitivity'
      const parsed = Number.parseFloat(target.value)
      if (Number.isFinite(parsed) && parsed > 0) {
        bindingsState[key] =
          key === 'aimSensitivity'
            ? Math.min(0.05, Math.max(0.00005, parsed))
            : Math.min(5, Math.max(0.005, parsed))
        drawSettingsTabContent()
        void persistBindings(t('status.savedPrefix', { label: t(key === 'aimSensitivity' ? 'keybinds.aimSens' : 'keybinds.stickSens') }))
      } else {
        target.value = String(bindingsState[key])
      }
    }
  })

  app.addEventListener('input', event => {
    const target = event.target as HTMLInputElement

    if (target.id === 'activation-code-input' || target.id === 'settings-activation-code-input') {
      activationCodeDraft = target.value
      if (activationResultMsg) {
        activationResultMsg = ''
        activationResultError = false
        activationWhatsappPrefix = null
        const msgEl = el('hero-activation-msg') ?? el('settings-activation-msg')
        if (msgEl) msgEl.remove()
      }
    } else if (target.id === 'setting-search') {
      if (!search.trim()) untestedOpen = !!el<HTMLDetailsElement>('advanced-disclosure')?.open
      search = target.value
      renderAdvancedResultsOnly()
    } else if (target.dataset.slider) {
      const key = target.dataset.slider
      const idx = Number.parseInt(target.value, 10)
      if (key === 'upscaler_sharpening') {
        const steps = ['off', '0.1', '0.2', '0.3', '0.4', '0.5', '0.6', '0.7', '0.8', '0.9', '1']
        saveTitleSetting(key, steps[idx] ?? 'default', undefined, 180)
        syncSliderInPlace(key)
      } else if (key === 'first_person_fov' || hdrSliderFields.includes(key)) {
        saveTitleSetting(key, fovSetting(definitions.get(key)?.choices ?? [], idx), undefined, 180)
        syncSliderInPlace(key)
      } else if (key === 'gamma') {
        saveTitleSetting(key, String(idx), undefined, 180)
        syncSliderInPlace(key)
      }
    } else if (target.dataset.kbRange && bindingsState) {
      const key = target.dataset.kbRange as 'aimSensitivity' | 'sensitivity'
      const parsed = Number.parseFloat(target.value)
      if (Number.isFinite(parsed) && parsed > 0) {
        bindingsState[key] = parsed
        const min = Number.parseFloat(target.min)
        const max = Number.parseFloat(target.max)
        const pct = Math.max(0, Math.min(100, ((parsed - min) / (max - min)) * 100))
        target.style.setProperty('--fill', `${pct}%`)
        const numInput = document.querySelector<HTMLInputElement>(`input[data-kb-num="${key}"]`)
        if (numInput) numInput.value = String(parsed)
        scheduleBindingsSave(t('status.autoSaved'))
      }
    }
  })

  app.addEventListener(
    'toggle',
    event => {
      const target = event.target as HTMLElement
      if (target.id === 'advanced-disclosure') {
        untestedOpen = (target as HTMLDetailsElement).open
      } else if (target.id === 'kb-look-disclosure') {
        lookKeysOpen = (target as HTMLDetailsElement).open
      }
    },
    true,
  )

  document.addEventListener(
    'keydown',
    event => {
      if (capturingBind) {
        event.preventDefault()
        event.stopPropagation()
        if (event.key === 'Escape') {
          capturingBind = null
          drawSettingsTabContent()
          return
        }
        const token = domKeyToToken(event)
        if (token) commitCapturedKey(token)
        return
      }

      if (event.key === 'Escape' && classicModalOpen) {
        event.preventDefault()
        event.stopPropagation()
        if (!classicRollbackBusy) {
          classicModalOpen = false
          syncQuickModal()
        }
        return
      }

      if (event.key === 'Escape' && updateDiskModal) {
        event.preventDefault()
        event.stopPropagation()
        updateDiskModal = null
        syncQuickModal()
        drawUpdateUi()
        return
      }

      if (event.key === 'Escape' && releaseNotesModalOpen) {
        event.preventDefault()
        event.stopPropagation()
        clearV1BridgeCountdown()
        releaseNotesModalOpen = false
        updateDismissed = true
        syncQuickModal()
        drawUpdateUi()
        return
      }

      if (event.key === 'Escape' && quickModalOpen) {
        event.preventDefault()
        event.stopPropagation()
        quickModalOpen = false
        syncQuickModal()
        if (tab === 'Play') renderPane()
        return
      }

      if (
        event.key === 'Enter' &&
        event.target instanceof HTMLInputElement &&
        (event.target.id === 'activation-code-input' || event.target.id === 'settings-activation-code-input')
      ) {
        event.preventDefault()
        void submitActivationCode(event.target.value)
        return
      }

    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
      event.preventDefault()
      if (config.simpleMode) {
        if (tab !== 'Settings') selectTab('Settings')
        return
      }
      settingsTab = 'advanced'
      if (tab !== 'Settings') selectTab('Settings')
      else drawSettingsTabContent()
      el<HTMLInputElement>('setting-search')?.focus()
      return
    }

    if (event.target instanceof HTMLElement && event.target.closest('.underline-tabs[role="tablist"]')) {
      const tabs = visibleSettingsTabs().map(item => item.id)
      const currentIdx = Math.max(0, tabs.indexOf(settingsTab))
      const isRtl = document.documentElement.dir === 'rtl'
      let nextIdx: number | null = null
      if (event.key === 'ArrowRight') nextIdx = (currentIdx + (isRtl ? tabs.length - 1 : 1)) % tabs.length
      else if (event.key === 'ArrowLeft') nextIdx = (currentIdx + (isRtl ? 1 : tabs.length - 1)) % tabs.length
      else if (event.key === 'Home') nextIdx = 0
      else if (event.key === 'End') nextIdx = tabs.length - 1
      if (nextIdx !== null) {
        event.preventDefault()
        capturingBind = null
        settingsTab = tabs[nextIdx]
        drawSettingsTabContent()
        document.querySelector<HTMLButtonElement>(`[data-settings-tab="${settingsTab}"]`)?.focus()
        return
      }
    }

    if (!(event.target instanceof HTMLElement) || !event.target.closest('.rail-nav[role="tablist"]')) return
    const tabIds = visibleNavTabs().map(t => t.id)
    const index = Math.max(0, tabIds.indexOf(tab))
    switch (event.key) {
      case 'ArrowUp':
      case 'ArrowLeft':
        selectTab(tabIds[(index + tabIds.length - 1) % tabIds.length], true)
        break
      case 'ArrowDown':
      case 'ArrowRight':
        selectTab(tabIds[(index + 1) % tabIds.length], true)
        break
      case 'Home':
        selectTab(tabIds[0], true)
        break
      case 'End':
        selectTab(tabIds[tabIds.length - 1], true)
        break
      default:
        return
    }
    event.preventDefault()
  }, true)

  document.addEventListener(
    'mousedown',
    event => {
      if (!capturingBind) return
      const target = event.target as HTMLElement | null
      if (target?.closest('[data-kb-cancel], [data-kb-bind-esc]')) return
      event.preventDefault()
      event.stopPropagation()
      const token = mouseButtonToToken(event.button)
      if (token) commitCapturedKey(token)
    },
    true,
  )

  document.addEventListener(
    'contextmenu',
    event => {
      if (capturingBind) {
        event.preventDefault()
      }
    },
    true,
  )

  document.addEventListener(
    'wheel',
    event => {
      if (!capturingBind || event.deltaY === 0) return
      event.preventDefault()
      event.stopPropagation()
      commitCapturedKey(event.deltaY < 0 ? 'WheelUp' : 'WheelDown')
    },
    { capture: true, passive: false },
  )

  window.addEventListener('focus', () => {
    void refreshSettings()
  })

  app.addEventListener('dblclick', event => {
    if ((event.target as HTMLElement | null)?.closest('.titlebar, [data-tauri-drag-region]')) {
      event.preventDefault()
    }
  })

  el('canvas')?.addEventListener('scroll', scheduleScrollStepperUpdate, { passive: true })
  window.addEventListener('resize', scheduleScrollStepperUpdate, { passive: true })

  window.setInterval(() => {
    if (!document.hidden && process?.active && process.kind === 'play') {
      void refreshSettings()
    }
  }, 2500)

  window.setInterval(() => {
    if (document.hidden || !process?.active || !telemetry.startedAt) return
    updateTopbarLiveChip()
    updateHeroLiveReadout()
    updateHeroShaderDock()
    const statusText = el('rail-status-text')
    if (statusText && process.kind === 'play') {
      statusText.textContent = t('status.running', { elapsed: formatDuration(Date.now() - telemetry.startedAt) })
    }
  }, 1000)

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) return
    updateConsoleFilterCounts()
    if (tab === 'Console') renderPane()
    if (process?.active && telemetry.startedAt) {
      updateTopbarLiveChip()
      updateHeroLiveReadout()
      updateHeroShaderDock()
      const statusText = el('rail-status-text')
      if (statusText && process.kind === 'play') {
        statusText.textContent = t('status.running', { elapsed: formatDuration(Date.now() - telemetry.startedAt) })
      }
    }
  })
}

/* ============================================================================
 * Shell Bootstrap (Fixed 1140×790 Standard Size · Non-Resizable)
 * ============================================================================ */

function visibleNavTabs() {
  return config.simpleMode ? TABS.filter(item => item.id === 'Play' || item.id === 'Mods' || item.id === 'Settings') : TABS
}

function mountShell(): void {
  const nextLang = getLang() === 'ar' ? 'en' : 'ar'
  const nextLangLabel = getLang() === 'ar' ? t('brand.langEnglish') : t('brand.langArabic')
  const navTabs = visibleNavTabs()
  app.innerHTML = `
    <div class="app-frame" id="app-frame">
      <div class="titlebar" data-tauri-drag-region>
        <button type="button" class="titlebar-brand" data-action="dukkan-home" title="${esc(t('brand.websiteLink'))}">
          <img src="${dukkanMarkUrl}" alt="" aria-hidden="true">
          <span>${esc(t('brand.websitePill'))}</span>
        </button>
        <div class="titlebar-right">
          <button type="button" class="titlebar-rollback" id="titlebar-rollback-btn" data-action="previous-update-rollback" hidden></button>
          <button type="button" class="titlebar-audio${audioMuted ? ' is-muted' : ''}" id="titlebar-audio-btn" data-action="toggle-audio" title="${esc(audioMuted ? t('audio.unmute') : t('audio.mute'))}" aria-label="${esc(audioMuted ? t('audio.unmute') : t('audio.mute'))}" aria-pressed="${audioMuted}">
            ${audioMuted ? icons.volumeOff : icons.volumeOn}
          </button>
          <div class="win-controls" aria-label="${esc(t('window.controlsLabel'))}">
            <button type="button" class="win-btn" data-action="win-min" title="${esc(t('window.minimize'))}" aria-label="${esc(t('window.minimize'))}">${icons.winMin}</button>
            <button type="button" class="win-btn close" data-action="win-close" title="${esc(t('window.close'))}" aria-label="${esc(t('window.close'))}">${icons.winClose}</button>
          </div>
        </div>
      </div>

      <div class="shell">
        <aside class="rail" aria-label="${esc(t('nav.label'))}">
          <div class="wordmark" data-tauri-drag-region aria-label="${esc(t('brand.wordmark'))}">
            <div class="dukkan-wordmark-badge" aria-hidden="true">
              <img class="dukkan-wordmark-logo" src="${dukkanMarkUrl}" alt="">
            </div>
            <div class="wordmark-copy" data-tauri-drag-region>
              <span class="wordmark-name" data-tauri-drag-region>${esc(t('brand.wordmark'))}</span>
              <button type="button" class="wordmark-site" data-action="dukkan-home">${esc(t('brand.websiteLink'))}</button>
            </div>
          </div>
          <nav class="rail-nav" role="tablist" aria-orientation="vertical" aria-label="${esc(t('nav.primaryViews'))}">
            ${navTabs
              .map(
                item => `
              <button type="button" class="nav-item" id="tab-${item.id}" role="tab"
                data-tab="${item.id}" aria-controls="pane" aria-selected="${item.id === tab}">
                ${item.icon}
                <span class="nav-label">${esc(config.simpleMode && item.id === 'Settings' ? t('nav.SimpleSettings') : t('nav.' + item.id))}</span>
                <span class="nav-meta">
                  ${item.id === 'Runtimes' ? '<span class="nav-pill" id="nav-badge-runtimes" hidden>0</span>' : ''}
                  ${item.id === 'Setup' ? '<span class="nav-pill" id="nav-badge-setup" hidden>0</span>' : ''}
                  ${item.id === 'Console' ? '<span class="dot live" id="nav-dot-console" hidden></span>' : ''}
                </span>
              </button>`,
              )
              .join('')}
          </nav>
          <div class="rail-footer">
            <div class="rail-mode-row">
              <span class="rail-mode-label">${esc(t('nav.advancedMode'))}</span>
              <button type="button" class="switch" role="switch" aria-checked="${!config.simpleMode}" aria-label="${esc(t('nav.advancedMode'))}" data-action="toggle-simple-mode">
                <span class="switch-track"></span>
              </button>
            </div>
            <div class="dukkan-brand-bar">
              <div class="dukkan-badge-row">
                <span class="dukkan-badge-title">${esc(t('brand.badge'))}</span>
                <button type="button" class="dukkan-lang-toggle" data-set-lang="${nextLang}" title="${esc(t('brand.langSwitchTooltip'))}"><span class="lang-full">${esc(nextLangLabel)}</span><span class="lang-short" aria-hidden="true">${nextLang === 'en' ? 'EN' : 'ع'}</span></button>
              </div>
              <div class="dukkan-links-row">
                <button type="button" class="dukkan-ext-link" data-action="dukkan-home">${esc(t('brand.websiteLink'))}</button>
                <button type="button" class="dukkan-ext-link" data-action="dukkan-support">${esc(t('brand.supportLink'))}</button>
                <button type="button" class="dukkan-ext-link dukkan-wa-link" data-action="dukkan-whatsapp">${esc(t('brand.whatsappLink'))}</button>
              </div>
            </div>
            <button type="button" class="rail-update-btn" id="rail-update-btn" data-action="check-update" title="${esc(t('actions.checkUpdates'))}">
              <span class="rail-update-ver"></span>
              <span class="rail-update-label">${esc(t('actions.checkUpdates'))}</span>
            </button>
          </div>
        </aside>

        <div class="workspace">
          <header class="page-head">
            <div>
              <h1 class="page-title" id="topbar-title">${esc(t('nav.Play'))}</h1>
              <p class="page-meta" id="topbar-meta"></p>
            </div>
            <button type="button" class="btn primary btn-launch" id="topbar-launch" data-action="topbar-launch" disabled>
              ${icons.play}<span>${esc(t('actions.play'))}</span>
            </button>
          </header>
          <main class="canvas" id="canvas">
            <div class="canvas-inner">
              <div class="update-banner" id="update-banner" role="region" aria-label="${esc(t('updates.bannerLabel'))}" hidden></div>
              <div class="notice" id="notice" role="status" hidden></div>
              <div id="pane" role="tabpanel"></div>
            </div>
          </main>
          <footer class="actionbar">
            <button type="button" class="foot-status" data-action="rail-status" title="${esc(t('actions.showDetails'))}">
              <span class="dot" id="rail-status-dot"></span>
              <span class="rail-status-text" id="rail-status-text" aria-live="polite">${esc(t('actions.initializing'))}</span>
              <span class="live-chip" id="topbar-live-chip" hidden>
                <span class="dot live"></span>
                <span class="live-chip-label" id="topbar-live-label"></span>
              </span>
            </button>
            <div class="canvas-scroll-nav" id="canvas-scroll-nav" hidden>
              <button type="button" class="btn sm ghost" id="scroll-nav-up" data-action="scroll-up" title="${esc(t('actions.scrollUp'))}">▲ ${esc(t('actions.scrollUp'))}</button>
              <button type="button" class="btn sm ghost" id="scroll-nav-down" data-action="scroll-down" title="${esc(t('actions.scrollDown'))}">▼ ${esc(t('actions.scrollDown'))}</button>
              <button type="button" class="btn sm" id="scroll-nav-top" data-action="scroll-top" title="${esc(t('actions.scrollTop'))}">⤒ ${esc(t('actions.scrollTop'))}</button>
            </div>
            <button type="button" class="btn text" data-process="shaders" title="${esc(t('actions.prepareShadersTip'))}">
              ${icons.shaders}<span>${esc(t('actions.prepareShaders'))}</span>
            </button>
          </footer>
        </div>
      </div>
    </div>
    <div id="modal-root" hidden></div>`
  syncQuickModal(true)
  updateTitlebarRollbackUi()
}


const STUDIO_DESIGN_W = 1360
const STUDIO_DESIGN_H = 880
let appliedViewportZoom = 1
let viewportZoomInFlight = false
let viewportZoomPending = false

async function syncViewportScale(): Promise<void> {
  if (viewportZoomInFlight) {
    viewportZoomPending = true
    return
  }
  const vw = window.innerWidth
  const vh = window.innerHeight
  if (!vw || !vh) return
  const baseW = vw * appliedViewportZoom
  const baseH = vh * appliedViewportZoom
  const rawScale = Math.min(1, baseW / STUDIO_DESIGN_W, baseH / STUDIO_DESIGN_H)
  const target =
    baseW >= STUDIO_DESIGN_W - 2 && baseH >= STUDIO_DESIGN_H - 2
      ? 1
      : Math.max(0.6, Math.min(1, Math.floor(rawScale * 1000) / 1000))
  if (Math.abs(target - appliedViewportZoom) < 0.005) return

  const prev = appliedViewportZoom
  appliedViewportZoom = target
  viewportZoomInFlight = true
  try {
    await getCurrentWebview().setZoom(target)
  } catch {
    appliedViewportZoom = prev
  } finally {
    viewportZoomInFlight = false
    if (viewportZoomPending) {
      viewportZoomPending = false
      window.requestAnimationFrame(() => void syncViewportScale())
    }
  }
}

async function main(): Promise<void> {
  void syncViewportScale()
  window.addEventListener('resize', () => void syncViewportScale())
  window.setTimeout(() => void syncViewportScale(), 120)

  boot = await invoke<Bootstrap>('bootstrap')
  setLang(boot.language ?? navigator.language)
  config = boot.config
  definitions = new Map(boot.definitions.map(def => [def.key, def]))
  mountShell()

  await Promise.all([
    listen<ProcessStatus>('process-status', ({ payload }) => {
      const prevActive = !!process?.active
      const prevKind = process?.kind
      const prevCode = process?.code
      const prevFailed = !!process?.failed
      process = payload
      document.body.classList.toggle('game-playing', !!(process.active && process.kind === 'play'))
      if (process.active && !prevActive) resetLiveMetrics(process.kind)
      if (!process.active) {
        stopping = false
        telemetry.startedAt = null
        if (process.kind === 'shaders') {
          if (process.code === 'canceled') {
            shaderUserCanceled = true
          } else if (process.code === 'shaders_finished' && process.shaderVerified) {
            shaderUserCanceled = false
            shaderPrep = { ...shaderPrep, verified: true, reason: 'verified', cacheHasEntries: true }
            shaderPrepChecked = true
          }
          void refreshShaderPrepStatus(false)
        }
        const localizedMsg = localizeProcessMessage(process)
        if (process.failed && process.message) {
          if (process.code === 'failed') {
            const refined = refineFailureNotice(process.message)
            setNotice(refined.text, true, refined.actions)
          } else {
            setNotice(localizedMsg, true)
          }
        } else {
          setNotice(localizedMsg, process.failed)
        }
        if (process.kind === 'play') void refreshSettings()
        if (process.kind === 'profile') void refreshSetup()
      }
      const structuralChange =
        prevActive !== payload.active ||
        prevKind !== payload.kind ||
        prevCode !== payload.code ||
        prevFailed !== payload.failed
      if (structuralChange) {
        updateChrome()
      } else {
        updateTopbarLiveChip()
        updateHeroShaderDock()
      }
    }),
    listen<LogLine[]>('process-log', ({ payload }) => {
      const ts = formatTimestamp()
      const currentKind = process?.kind
      const stamped: StoredLogLine[] = payload.map(line => {
        ingestLogMetrics(line)
        const looksShader =
          currentKind === 'shaders' ||
          /^(?:PROGRESS |programs\s+\d+|containers\s+\d+|DXIL\s+|replaced\s+\d+)/i.test(line.text.trim())
        return {
          ...line,
          category: looksShader ? 'shaders' : 'game',
          timestamp: ts,
        }
      })
      logLines.push(...stamped)
      if (logLines.length > MAX_LOG_LINES) {
        logLines.splice(0, logLines.length - MAX_LOG_LINES)
      }
      if (!document.hidden) {
        updateConsoleFilterCounts()
        if (tab === 'Console') appendConsoleLines(stamped)
      }
    }),
    listen<RuntimeProgress>('runtime-progress', ({ payload }) => {
      runtimeProgress = payload
      updateTopbarLiveChip()
      if (tab === 'Play') updateAutoPrepBannerLive()
      if (tab === 'Runtimes') drawRuntimeProgress()
    }),
    listen<ArabicProgress>('arabic-progress', ({ payload }) => {
      arabicProgress = payload
      if (tab === 'Play' && arabicBusy) updateArabicProgressLive()
    }),
    listen<UpdateProgress>('update-progress', ({ payload }) => {
      updateProgress = payload
      drawUpdateUi()
    }),
  ])

  applyThemeToDocument(config.theme)
  audioMuted = Boolean(boot.audioMuted)
  wireEvents()
  renderPane()
  updateAudioButtonUi()
  startHypeAudioOnce()

  if (boot.notice) {
    setNotice(boot.notice + '\n' + boot.configPath, true)
  } else if (boot.savesRecovered && boot.savesRecovered > 0) {
    setNotice(t('settings.savesAutoRecoveredNotice', { count: boot.savesRecovered }))
  }

  const readyPromise = refreshReady()
  void refreshActivationStatus()
  void refreshClassicRollbackStatus()
  void refreshPreviousUpdateStatus()
  const settingsReady = refreshSettings().then(() => {
    settingsLoaded = true
  })
  void readyPromise
  await settingsReady
  void refreshBindings()
  if (config.paths.larpExe) {
    void refreshArabicMod()
    void refreshRuntimes(false).then(async () => {
      await readyPromise
      if (!autoRuntimeAttempted && corePackages().some(p => p.status !== 'Verified')) {
        autoRuntimeAttempted = true
        await ensureAllRuntimesInstalled({ silent: true })
      }
      if (ready && areRuntimesReady()) {
        void refreshShaderPrepStatus(true)
      }
    })
  }
  drawUpdateUi()
  void invoke<boolean>('is_experimental_unlocked')
    .then(unlocked => {
      if (unlocked && !experimentalUnlocked) {
        experimentalUnlocked = true
        if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
      }
    })
    .catch(() => {})
  window.setTimeout(() => {
    if (boot.updatesEnabled) void checkForUpdates(false)
    if (config.paths.gameDir) {
      void invoke<GameUpdateStatus>('check_game_update', { gameDir: config.paths.gameDir })
        .then(status => {
          gameUpdateInfo = status
          if (status.updateAvailable && tab === 'Play') renderPane()
        })
        .catch(() => {})
    }
  }, 1200)

  try {
    localStorage.setItem('dukkanPort.setupSeen', '1')
  } catch {}
  void refreshSetup().then(() => {
    if (tab === 'Play') renderPane()
  })

  void invoke<Hardware>('hardware_info')
    .then(async result => {
      hardware = result
      hardwarePending = false
      await settingsReady
      await resolveHardwareProfile()
      const sig = `v6|${result.gpu ?? ''}|${result.vramBytes ?? 0}|${result.logicalCores ?? 0}|${result.cpu ?? ''}`
      if (settingsLoaded) {
        const overrides = hasSettingsOverrides(
          values,
          config.launch as unknown as Record<string, unknown>,
          boot.defaultLaunch as unknown as Record<string, unknown>,
        )
        const decision = shouldAutoTuneOnStartup({
          hasSavedConfig: Boolean(boot.hasSavedConfig),
          autoTuneMode: config.autoTuneMode,
          savedSignature: config.autoTunedSignature,
          currentSignature: sig,
          hasSettingsOverrides: overrides,
        })
        if (decision === 'apply') {
          const normalized = normalizeTuneMode(config.autoTuneMode)
          const targetMode: TunePresetId = normalized === 'custom' ? 'dukkan-enhanced-2' : normalized
          await applyHardwareTune(targetMode, { silent: true, signature: sig })
        } else {
          let configDirty = false
          if (decision === 'refresh-sig') {
            config.autoTunedSignature = sig
            configDirty = true
          }
          const normalized = normalizeTuneMode(config.autoTuneMode)
          if (normalized !== 'custom') {
            const expectedProfile = await resolveHardwareProfile(normalized)
            const matches = doesConfigMatchPreset(
              normalized,
              expectedProfile,
              values,
              config.launch as unknown as Record<string, unknown>,
              boot.defaultLaunch as unknown as Record<string, unknown>,
            )
            if (!matches) {
              config.autoTuneMode = 'custom'
              configDirty = true
            }
          }
          if (configDirty) {
            void saveConfig()
          }
        }
      }
      if (tab === 'Play') {
        renderPane()
      } else if (tab === 'Settings' && ['graphics', 'upscaling', 'advanced'].includes(settingsTab)) {
        drawSettingsTabContent()
      }
      const meta = el('topbar-meta')
      if (meta && tab === 'Play') meta.textContent = getTopbarSubtitle()
    })
    .catch(error => {
      hardwarePending = false
      setNotice(error, true)
    })
}

/* ============================================================================
 * Experimental Channel Gate
 * ============================================================================ */

function renderExperimentalChannelCard(): string {
  const isExperimental = config.updateChannel === 'experimental' || /-exp\./i.test(boot.appVersion)
  const label = isExperimental ? t('channel.trackExperimental') : t('channel.trackDefault')
  const action = isExperimental ? 'check-stable-channel' : 'check-exp-channel'
  const btnText = isExperimental ? t('channel.switchToDefault') : t('channel.installAlt')
  return `
    <div class="setting-row" id="experimental-channel-card">
      <div class="setting-info">
        <div class="setting-label-row">
          <span class="setting-label">${esc(t('channel.title'))}</span>
          <span class="tune-gpu-pill">${esc(label)}</span>
        </div>
        ${experimentalChannelError ? `<p class="settings-activation-msg is-error" role="alert">${esc(experimentalChannelError)}</p>` : ''}
      </div>
      <div class="setting-control-cell">
        <button type="button" class="btn sm" data-action="${action}"${experimentalChannelBusy ? ' disabled' : ''}><span>${esc(btnText)}</span></button>
      </div>
    </div>`
}

function renderExperimentalChannelModal(): string {
  const info = experimentalChannelInfo
  if (!info) return ''
  const toAlt = info.channel === 'experimental'
  const title = toAlt ? t('channel.confirmAltTitle') : t('channel.confirmDefaultTitle')
  const body = toAlt
    ? t('channel.confirmAltBody', { version: info.targetVersion })
    : t('channel.confirmDefaultBody', { version: info.targetVersion })
  return `
    <div class="quick-modal-backdrop" id="channel-modal-backdrop">
      <section class="port-modal-dialog" role="dialog" aria-modal="true" aria-label="${esc(title)}">
        <header class="quick-modal-head">
          <h2 class="quick-modal-title" style="margin:0;">${esc(title)}</h2>
          <button type="button" class="btn sm icon-only ghost" data-action="channel-modal-cancel" aria-label="${esc(t('channel.cancelBtn'))}">${icons.close}</button>
        </header>
        <div class="flat-rows" style="display:flex;flex-direction:column;gap:8px;">
          <p class="setting-desc">${esc(body)}</p>
          ${info.requiresShaderPrep ? `<p class="setting-desc">${esc(t('play.heroLockedShadersSub'))}</p>` : ''}
          ${experimentalChannelError ? `<p class="settings-activation-msg is-error" role="alert">${esc(experimentalChannelError)}</p>` : ''}
        </div>
        <div class="port-modal-actions">
          <button type="button" class="btn" data-action="channel-modal-cancel"${experimentalChannelBusy ? ' disabled' : ''}><span>${esc(t('channel.cancelBtn'))}</span></button>
          <button type="button" class="btn primary" id="channel-modal-confirm-btn" data-action="channel-modal-confirm"${experimentalChannelBusy ? ' disabled' : ''}><span>${esc(t('channel.confirmBtn'))}</span></button>
        </div>
      </section>
    </div>`
}

async function checkReleaseChannel(channel: 'experimental' | 'stable'): Promise<void> {
  if (experimentalChannelBusy || !experimentalUnlocked) return
  experimentalChannelBusy = true
  experimentalChannelError = ''
  if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
  try {
    const info = await invoke<ChannelReleaseInfo>('check_channel_release', { channel })
    experimentalChannelInfo = info
    experimentalChannelModalOpen = true
  } catch (error) {
    experimentalChannelError = String(error)
    setNotice(error, true)
  } finally {
    experimentalChannelBusy = false
    if (experimentalChannelModalOpen) syncQuickModal()
    if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
  }
}

async function confirmSwitchReleaseChannel(): Promise<void> {
  const info = experimentalChannelInfo
  if (!info || experimentalChannelBusy || !experimentalUnlocked || previousRollbackBusy || classicRollbackBusy || updateInstalling) return
  experimentalChannelBusy = true
  experimentalChannelError = ''
  syncQuickModal()
  try {
    await flushPendingStateBeforeRestart()
    await invoke<void>('switch_release_channel', {
      larpExe: config.paths.larpExe,
      channel: info.channel,
      expectedTag: info.targetTag,
    })
    experimentalChannelModalOpen = false
    syncQuickModal()
  } catch (error) {
    experimentalChannelError = String(error)
    syncQuickModal()
  } finally {
    experimentalChannelBusy = false
  }
}

void main().catch(error => setNotice(error, true))
