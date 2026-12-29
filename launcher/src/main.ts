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
  hdrTabFields,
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
  walkScaleControl,
  type LaunchFieldMeta,
  type SegmentedOption,
} from './controls'
import {
  ALLOW_STAGE2_PLAY_NOW,
  cancelNativePrep,
  cleanNativeFiles,
  fetchNativeState,
  renderNativePrepDock,
  resolveNativeStage,
  updateNativePrepLive,
} from './nativePrep'
import {
  createSaveProfile,
  deleteSaveProfile,
  listSaveProfiles,
  renderSavePickerStrip,
  renderSaveProfileDialog,
  renameSaveProfile,
  switchSaveProfile,
  type SaveDialogMode,
} from './savePicker'
import { applyThemeToDocument } from './palette'
import dukkanMarkUrl from './assets/dukkan-mark.png'
import gtaQuickPlayUrl from './assets/gta6-quick-play.webp'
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
  ClassicPrepDone,
  ClassicPrepProgress,
  Config,
  Definition,
  DualEngineStatus,
  GameUpdateStatus,
  Hardware,
  HardwareProfile,
  LaunchMode,
  LaunchOptions,
  LiveTelemetry,
  LogFilter,
  LogLine,
  MfgStatus,
  NativeProgress,
  NativeRebarStatus,
  NativeState,
  Package,
  PathCheckState,
  Paths,
  PlayGateReason,
  PortActivationResult,
  PreviousUpdateStatus,
  ProcessKind,
  ProcessStatus,
  PromptStyle,
  RebootStatus,
  RuntimeProgress,
  SaveProfileInfo,
  SaveSource,
  SetupCheck,
  SettingsTab,
  ShaderDiskPreflight,
  SingleUacOutcome,
  SpacePreflight,
  SprintMode,
  StoredLogLine,
  Tab,
  TuneCardId,
  TuneMode,
  TunePresetId,
  UpdateInfo,
  UpdateProgress,
  Values,
  VramTierStyle,
} from './types'
import './theme.css'
import './style.css'
import './shell.css'
import './dukkan.css'
import './picker/picker.css'
import { getLang, setLang, t, trExact } from './i18n'
import { isEnvModsOff, mountModsView, type ModsViewController } from './mods'
import { initPicker } from './picker/picker'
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
let values: Values = {}
let definitions = new Map<string, Definition>()
let process: ProcessStatus | undefined
let starting = false
let launchingKind: ProcessKind | null = null
let stopping = false
let runtimeBusy = false
let runtimeLoading = false
let runtimeProgress: RuntimeProgress | undefined
let runtimeInstallPromise: Promise<boolean> | null = null
let scrollStepperFrame = 0
let lastRenderedGateReason: PlayGateReason | null = null
let updateInfo: UpdateInfo | undefined
let updateChecking = false
let updateCheckError = false
let updateInstalling = false
let updateProgress: UpdateProgress | undefined
let updateDismissed = false
let previousUpdateStatus: PreviousUpdateStatus | undefined
let previousRollbackBusy = false
let v084ModalOpen = false
let rebarModalOpen = false
let rebarAutoEnabling = false
let rebarStatus: NativeRebarStatus | null = null
let rebootStatus: RebootStatus | null = null
let rebootModalOpen = false
let pendingPlayAfterReboot: (() => Promise<void>) | null = null
let singleUacBusy = false
let restorePagefileBusy = false
const CASE3_TIP_DISMISS_KEY = 'dukkanPort.dismissedCase3Tip'
let releaseNotesModalOpen = false
let updateSpaceCheck: SpacePreflight | null = null
let checkingUpdateSpace = false
let gameUpdateInfo: GameUpdateStatus | undefined
let gameUpdateDismissed = false
let quickPlayMode = false
let nativeState: NativeState | undefined
let nativeProgress: NativeProgress | null = null
let nativeCanceling = false
let nativeStateRefreshing = false
let nativeAsked = false
let nativeCleanResult = ''
let mfgStatus: MfgStatus | undefined
let mfgRequest = 0
let dualEngineStatus: DualEngineStatus | null = null
let dualEngineRequest = 0
let classicPrepBusy = false
let classicPrepProgress: ClassicPrepProgress | null = null
let classicPrepCanceling = false
let classicPrepAutoLaunch = false
let freeingCacheTarget: string | null = null
let saveProfiles: SaveProfileInfo[] = []
let saveProfilesLoading = false
let saveProfilesBusy = false
let saveDialogMode: SaveDialogMode | null = null
let saveProfilesRequest = 0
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
let controlsSubTab: 'keyboard' | 'controller' = 'keyboard'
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
let lastQuickVramCard: TuneCardId | null = null

let experimentalUnlocked = false
let experimentalUnlockClicks = 0
let experimentalUnlockTimer: number | null = null
let experimentalChannelInfo: ChannelReleaseInfo | null = null
let experimentalChannelModalOpen = false
let experimentalChannelBusy = false
let experimentalChannelError = ''

let telemetry: LiveTelemetry = { startedAt: null, fps: null, frameMs: null }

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

function canUseMultiFrameGen(): boolean {
  const gen = settingValue('frame_generator')
  return Boolean(config.launch.useMfgUnlocker && isNvidiaGpu() && (gen === 'default' || gen === 'dlss'))
}

function frameGenerationOptions(): SegmentedOption[] {
  const allowMfg = canUseMultiFrameGen()
  return segmentedTitleControls.frame_generation.map(opt => {
    if ((opt.value === '3x' || opt.value === '4x') && !allowMfg) {
      return { ...opt, disabled: true, title: t('settings.mfgDlssOnlyHint') }
    }
    return opt
  })
}

function larpRootDir(): string {
  return config.paths.larpExe.replace(/[\\/][^\\/]+$/, '')
}

function isBusyProcess(): boolean {
  return starting || classicPrepBusy || !!process?.active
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

  if (key === 'upscaler_mode' || key === 'upscaler_sharpening') {
    if (up === 'off') return { disabled: true, offHint: t('settings.upscalerEnabledHint') }
  }
  if (key === 'upscaler_sharpener') {
    if (up === 'off' || up === 'fsr' || up === 'xess' || up === 'dittosr') {
      return { disabled: true, offHint: t('settings.dlssSharpenerHint') }
    }
    if (settingValue('upscaler_sharpening') === 'off') {
      return { disabled: true, offHint: t('settings.sharpeningFirstHint') }
    }
  }
  if (key === 'dlssPreset' || key === 'ray_reconstruction' || key === 'rr_preset' || key === 'dlssInt8') {
    if (up === 'off' || up === 'fsr' || up === 'xess' || up === 'dittosr') {
      return { disabled: true, offHint: t('settings.dlssOnlyHint') }
    }
  }
  if (
    (key === 'nr_color_tone' || key === 'neural_rendering_scale' || key === 'nr_passes') &&
    settingValue('neural_rendering') !== 'on'
  ) {
    return { disabled: true, offHint: t('settings.nrEnabledHint') }
  }
  if (key === 'beer_rr') {
    if (!isNvidiaGpu()) return { disabled: true, offHint: t('settings.dlssOnlyHint') }
    if (settingValue('ray_reconstruction') !== 'on') {
      return { disabled: true, offHint: t('settings.dlssOnlyHint') }
    }
  }
  if (key === 'frame_generator') {
    if (fgOff) return { disabled: true, offHint: t('settings.fgFirstHint') }
  }
  if (key === 'useMfgUnlocker') {
    if (fgOff) return { disabled: true, offHint: t('settings.mfgFgFirstHint') }
  }
  if (hdrSliderFields.includes(key) && settingValue('hdr') !== 'on') {
    return { disabled: true, offHint: t('settings.hdrEnabledHint') }
  }
  if (key === 'dsTriggerStrength' && !config.launch.dsTriggers) {
    return { disabled: true, offHint: t('settings.triggersEnabledHint') }
  }
  if (key === 'dsHapticsGainDb' && !config.launch.dsHaptics) {
    return { disabled: true, offHint: t('settings.hapticsEnabledHint') }
  }
  if ((key === 'dsSpeakerGainDb' || key === 'dsPoliceRadio') && !config.launch.dsSpeaker) {
    return { disabled: true, offHint: t('settings.speakerEnabledHint') }
  }
  if (dualEngineStatus?.activeEngine === 'classic') {
    if (
      (key === 'beer_rr' && !dualEngineStatus.capabilities.beerRr) ||
      (key === 'rr_preset' && !dualEngineStatus.capabilities.rrPreset) ||
      (key === 'nvapiCvv' && !dualEngineStatus.capabilities.nvapiCvv) ||
      (key === 'steady_indirect_light' && !dualEngineStatus.capabilities.steadyIndirectLight) ||
      (key === 'rt_far_objects' && !dualEngineStatus.capabilities.farRtReflections) ||
      key === 'dsPoliceRadio' ||
      key === 'dsPs5Feel' ||
      key === 'xboxLed'
    ) {
      return { disabled: true, offHint: t('dualEngine.badgeNative') }
    }
  }
  return { disabled: false }
}

type EngineModeOption = 'auto' | 'classic' | 'native'

function configuredEngineMode(): EngineModeOption {
  const raw = config.launch.engine
  return raw === 'classic' || raw === 'native' ? raw : 'auto'
}

function setConfiguredEngineMode(mode: EngineModeOption): void {
  config.launch.engine = mode
}

function activePresetEngine(): 'native' | 'classic' {
  if (dualEngineStatus?.activeEngine === 'classic' || dualEngineStatus?.activeEngine === 'native') {
    return dualEngineStatus.activeEngine
  }
  return configuredEngineMode() === 'classic' ? 'classic' : 'native'
}

function formatCacheBytes(bytes: number): string {
  if (bytes <= 0) return '0 MB'
  const gb = bytes / 1073741824
  if (gb >= 1) return `${gb.toFixed(2)} GB`
  const mb = Math.round(bytes / 1048576)
  return mb > 0 ? `${mb} MB` : '< 1 MB'
}

function renderDualEngineBadgeHtml(): string {
  if (!dualEngineStatus) return ''
  const isNative = dualEngineStatus.activeEngine === 'native'
  const label = isNative ? t('dualEngine.badgeNative') : t('dualEngine.badgeClassic')
  return `<span class="dual-engine-badge${isNative ? ' is-native' : ' is-classic'}" id="hero-engine-badge">${esc(label)}</span>`
}

function isCase3TipDismissed(): boolean {
  try {
    return localStorage.getItem(CASE3_TIP_DISMISS_KEY) === '1'
  } catch {
    return false
  }
}

function renderDualEngineBannersHtml(): string {
  let html = ''
  if (rebootStatus?.required) {
    html += `
      <div class="dual-engine-banner is-warning" id="home-reboot-banner" role="alert">
        <div class="dual-engine-banner-copy">
          <strong>${esc(t('reboot.bannerTitle'))}</strong>
          <span>${esc(t('reboot.bannerBody'))}</span>
        </div>
        <button type="button" class="btn sm primary" data-action="restart-pc-now">${esc(t('reboot.restartNow'))}</button>
      </div>`
  }
  if (!dualEngineStatus) return html
  if (
    dualEngineStatus.probe?.showOptionalRebarTip &&
    !dualEngineStatus.probe?.isLaptop &&
    !isCase3TipDismissed()
  ) {
    html += `
      <div class="dual-engine-banner is-info" id="case3-rebar-tip" role="region" aria-label="${esc(t('dualEngine.case3TipTitle'))}">
        <div class="dual-engine-banner-copy">
          <strong>${esc(t('dualEngine.case3TipTitle'))}</strong>
          <span>${esc(t('dualEngine.case3TipBody'))}</span>
        </div>
        <button type="button" class="btn sm ghost" data-action="dismiss-case3-tip">${esc(t('dualEngine.case3Dismiss'))}</button>
      </div>`
  }
  if (dualEngineStatus.probe?.showWin11Note) {
    html += `
      <div class="dual-engine-banner is-info" id="case4-win11-note" role="status">
        <span class="dual-engine-banner-copy">${esc(t('dualEngine.case4Win11Note'))}</span>
      </div>`
  }
  if (dualEngineStatus.transientProbeFailure) {
    html += `
      <div class="dual-engine-banner is-warning" id="dual-engine-transient-banner" role="status">
        <span class="dual-engine-banner-copy">${esc(t('dualEngine.transientFallbackNotice'))}</span>
      </div>`
  }
  if (dualEngineStatus.canUpgradeToNative) {
    html += `
      <div class="dual-engine-banner is-upgrade" id="dual-engine-upgrade-banner" role="region" aria-label="${esc(t('dualEngine.upgradeBannerTitle'))}">
        <div class="dual-engine-banner-copy">
          <strong>${esc(t('dualEngine.upgradeBannerTitle'))}</strong>
          <span>${esc(t('dualEngine.upgradeBannerBody'))}</span>
        </div>
        <button type="button" class="btn sm primary" data-action="prepare-direct-native">${esc(t('dualEngine.upgradeBannerAction'))}</button>
      </div>`
  }
  html += renderDriver621FgWarningHtml()
  return html
}

function renderDriver621FgWarningHtml(): string {
  if (!dualEngineStatus?.driver621FgWarning) return ''
  const fg = settingValue('frame_generation')
  const fgEnabled = (fg !== 'default' && fg !== 'off') || Boolean(config.launch.useMfgUnlocker)
  if (!fgEnabled) return ''
  return `
    <div class="dual-engine-banner is-warning" id="driver-621-fg-warning" role="alert">
      <div class="dual-engine-banner-copy">
        <strong>${esc(t('dualEngine.driver621FgTitle'))}</strong>
        <span>${esc(t('dualEngine.driver621FgBody'))}</span>
      </div>
    </div>`
}

function renderDualEngineAdvancedSection(): string {
  const mode = configuredEngineMode()
  const nativeUnlocked = Boolean(
    dualEngineStatus?.probe?.status === 'ready' && !dualEngineStatus?.transientProbeFailure,
  )
  const activeEngine = dualEngineStatus?.activeEngine ?? 'classic'
  const caches: { target: 'native' | 'classic' | 'legacy'; label: string; bytes: number; active: boolean }[] = [
    {
      target: 'native',
      label: t('dualEngine.cacheNativeLabel'),
      bytes: dualEngineStatus?.nativeCacheBytes ?? 0,
      active: activeEngine === 'native',
    },
    {
      target: 'classic',
      label: t('dualEngine.cacheClassicLabel'),
      bytes: dualEngineStatus?.classicCacheBytes ?? 0,
      active: activeEngine === 'classic',
    },
    {
      target: 'legacy',
      label: t('dualEngine.cacheLegacyLabel'),
      bytes: dualEngineStatus?.legacyCacheBytes ?? 0,
      active: false,
    },
  ]

  return `
    <div class="adv-section" id="adv-dual-engine">
      <div class="flat-rows">
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <label class="setting-label" for="option-engine-mode">${esc(t('dualEngine.engineModeLabel'))}</label>
            </div>
            ${!nativeUnlocked ? `<p class="setting-desc">${esc(t('dualEngine.engineModeNativeLocked'))}</p>` : ''}
          </div>
          <div class="setting-control-cell wide">
            <div class="select-wrap">
              <select id="option-engine-mode" class="select-native" data-engine-mode="1">
                <option value="auto"${mode === 'auto' ? ' selected' : ''}>${esc(t('dualEngine.engineModeAuto'))}</option>
                <option value="classic"${mode === 'classic' ? ' selected' : ''}>${esc(t('dualEngine.engineModeClassic'))}</option>
                <option value="native"${mode === 'native' ? ' selected' : ''}${nativeUnlocked ? '' : ' disabled'}>${esc(t('dualEngine.engineModeNative'))}</option>
              </select>
              <span class="select-chevron">${icons.chevron}</span>
            </div>
          </div>
        </div>
      </div>
      <div class="dual-engine-cache-card" id="adv-unused-caches">
        <div class="dual-engine-cache-head">
          <strong>${esc(t('dualEngine.unusedCachesTitle'))}</strong>
          <span>${esc(t('dualEngine.unusedCachesHint'))}</span>
        </div>
        <div class="dual-engine-cache-list">
          ${caches
            .map(c => {
              const canFree = c.bytes > 0 && !c.active && freeingCacheTarget !== c.target
              return `
                <div class="dual-engine-cache-row">
                  <div class="dual-engine-cache-meta">
                    <span class="dual-engine-cache-name">${esc(c.label)}</span>
                    ${c.active ? `<span class="dual-engine-active-tag">${esc(t('dualEngine.cacheActiveTag'))}</span>` : ''}
                  </div>
                  <div class="dual-engine-cache-actions">
                    <span class="dual-engine-cache-size" dir="ltr">${esc(formatCacheBytes(c.bytes))}</span>
                    ${
                      c.bytes > 0 && !c.active
                        ? `<button type="button" class="btn sm" data-action="free-unused-cache" data-cache-target="${c.target}"${canFree ? '' : ' disabled'}>${esc(t('dualEngine.freeCacheBtn'))}</button>`
                        : ''
                    }
                  </div>
                </div>`
            })
            .join('')}
        </div>
      </div>
    </div>`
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
  const editOverrideSlot =
    quickModalOpen && !NON_TUNE_SETTING_KEYS.has(key) && key !== 'vrs_enabled'
      ? tierOverrideKey(activeQuickVramCard(), vramTierStyleFor(activeQuickVramCard()))
      : null
  if (editOverrideSlot) {
    recordQuickTierOverride(editOverrideSlot, key, nextValue)
    const activeCard = activeQuickVramCard()
    if (config.autoTuneMode !== activeCard) {
      config.autoTuneMode = activeCard
      config.v10TuneMode = activeCard
    }
    configDirty = true
  } else if (!NON_TUNE_SETTING_KEYS.has(key) && config.autoTuneMode !== 'custom') {
    config.autoTuneMode = 'custom'
    config.v10TuneMode = 'custom'
    configDirty = true
  }

  // Beer RR runs on DLSS Ray Reconstruction: enforce ray_reconstruction != "on" => beer_rr = "off".
  if (key === 'beer_rr' && nextValue === 'on') {
    const up = settingValue('upscaler')
    if (up !== 'default' && up !== 'dlss') {
      values.upscaler = pendingSettingWrites.upscaler = 'dlss'
      if (editOverrideSlot) recordQuickTierOverride(editOverrideSlot, 'upscaler', 'dlss')
    }
    values.ray_reconstruction = pendingSettingWrites.ray_reconstruction = 'on'
    if (editOverrideSlot) recordQuickTierOverride(editOverrideSlot, 'ray_reconstruction', 'on')
  } else if (
    settingValue('beer_rr') === 'on' &&
    ((key === 'ray_reconstruction' && nextValue !== 'on') ||
      (key === 'upscaler' && nextValue !== 'default' && nextValue !== 'dlss'))
  ) {
    values.beer_rr = pendingSettingWrites.beer_rr = 'off'
    if (editOverrideSlot) recordQuickTierOverride(editOverrideSlot, 'beer_rr', 'off')
  }

  // Gate 3x/4x strictly behind Built-in MFG-Unlocker ON AND DLSS/Auto on NVIDIA; clamp to 2x otherwise.
  if (key === 'frame_generator' || key === 'frame_generation') {
    const effectiveGen = key === 'frame_generator' ? nextValue : settingValue('frame_generator')
    const effectiveFg = key === 'frame_generation' ? nextValue : settingValue('frame_generation')
    const mfgAllowed =
      Boolean(config.launch.useMfgUnlocker) &&
      isNvidiaGpu() &&
      (effectiveGen === 'default' || effectiveGen === 'dlss')
    if ((effectiveFg === '3x' || effectiveFg === '4x') && !mfgAllowed) {
      nextValue = key === 'frame_generation' ? '2x' : nextValue
      values.frame_generation = pendingSettingWrites.frame_generation = '2x'
      if (editOverrideSlot) recordQuickTierOverride(editOverrideSlot, 'frame_generation', '2x')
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

function resetLiveMetrics(_kind: ProcessKind): void {
  telemetry = { startedAt: Date.now(), fps: null, frameMs: null }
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
}

/* ============================================================================
 * Chrome, Navigation & Live Indicator Updates
 * ============================================================================ */

function getPageTitleHtml(): string {
  if (tab === 'Setup') return t('titles.setup')
  if (tab !== 'Play') return esc(t('nav.' + tab))
  if (process?.active && process.kind === 'play') return t('titles.playing')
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
    if (nativeProgress) {
      const stage = resolveNativeStage(nativeState, nativeProgress)
      const isStage2 = stage === 'stage2'
      return {
        canLaunchPlay: false,
        canStopActive: !nativeCanceling && !stopping && !nativeProgress.begins,
        activeKind: 'play',
        reason: isStage2 ? 'shaders_compiling' : 'shaders_compiling',
        statusText: nativeCanceling || stopping
          ? t('actions.canceling')
          : isStage2
            ? t('nativePrep.stage2Status', { pct: nativeProgress.indeterminate ? '…' : `${Math.round(nativeProgress.percent)}%` })
            : t('nativePrep.stage1Status', { pct: nativeProgress.indeterminate ? '…' : `${Math.round(nativeProgress.percent)}%` }),
        buttonLabel: nativeCanceling || stopping ? t('actions.canceling') : t('nativePrep.preparingBtn'),
        heroTitle: isStage2 ? t('nativePrep.stage2Title') : t('nativePrep.stage1Title'),
        heroSub: t('nativePrep.unlocksAfterBuild'),
        dotClass: nativeCanceling || stopping ? 'warn' : 'live',
      }
    }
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
  if (classicPrepBusy) {
    const pct = classicPrepProgress?.percent != null ? `${Math.round(classicPrepProgress.percent)}%` : ''
    return {
      canLaunchPlay: false,
      canStopActive: !classicPrepCanceling && !stopping,
      activeKind: 'shaders',
      reason: 'shaders_compiling',
      statusText: classicPrepCanceling
        ? t('actions.canceling')
        : pct
          ? `${t('dualEngine.classicPrepStart')} ${pct}`
          : t('dualEngine.classicPrepStart'),
      buttonLabel: classicPrepCanceling ? t('actions.canceling') : t('nativePrep.preparingBtn'),
      heroTitle: t('dualEngine.classicPrepStart'),
      heroSub: classicPrepProgress?.message || t('dualEngine.classicPrepDesc'),
      dotClass: 'live',
    }
  }
  const classicActive = dualEngineStatus?.activeEngine === 'classic'
  if (classicActive && !dualEngineStatus?.classicReady) {
    if (dualEngineStatus && !dualEngineStatus.classicDiskHeadroomOk) {
      return {
        canLaunchPlay: false,
        canStopActive: false,
        activeKind: null,
        reason: 'shaders_low_space',
        statusText: t('dualEngine.classicLowDiskTitle'),
        buttonLabel: t('actions.play'),
        heroTitle: t('dualEngine.classicLowDiskTitle'),
        heroSub: t('dualEngine.classicLowDiskBody'),
        dotClass: 'danger',
      }
    }
    return {
      canLaunchPlay: !updateInstalling,
      canStopActive: false,
      activeKind: null,
      reason: 'ready',
      statusText: process?.failed ? t('status.lastRunFailed') : t('nativePrep.readyToBuildStatus'),
      buttonLabel: t('actions.play'),
      heroTitle: t('play.heroTitle'),
      heroSub: t('dualEngine.classicPrepIdleDesc'),
      dotClass: process?.failed ? 'danger' : 'warn',
    }
  }
  if (classicActive && dualEngineStatus?.classicReady) {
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
  if (nativeState?.lacksRoom) {
    return {
      canLaunchPlay: false,
      canStopActive: false,
      activeKind: null,
      reason: 'shaders_low_space',
      statusText: t('nativePrep.lowSpaceTitle'),
      buttonLabel: t('actions.play'),
      heroTitle: t('nativePrep.lowSpaceTitle'),
      heroSub: t('nativePrep.unlocksAfterBuild'),
      dotClass: 'danger',
    }
  }
  const stage = resolveNativeStage(nativeState, nativeProgress)
  const needsOneTimeBuild = stage === 'idle' || stage === 'stage1' || stage === 'stage2'
  return {
    canLaunchPlay: !updateInstalling,
    canStopActive: false,
    activeKind: null,
    reason: 'ready',
    statusText: process?.failed
      ? t('status.lastRunFailed')
      : needsOneTimeBuild
        ? t('nativePrep.readyToBuildStatus')
        : t('status.ready'),
    buttonLabel: t('actions.play'),
    heroTitle: t('play.heroTitle'),
    heroSub: needsOneTimeBuild ? t('nativePrep.idleDesc') : t('play.heroSub'),
    dotClass: process?.failed ? 'danger' : needsOneTimeBuild ? 'warn' : 'ok',
  }
}

function updateTitlebarRollbackUi(): void {
  const btn = el<HTMLButtonElement>('titlebar-rollback-btn')
  if (!btn) return
  const isOffline = Boolean(
    previousUpdateStatus?.available && previousUpdateStatus.switchMode === 'offline_rollback',
  )
  const version = (isOffline ? previousUpdateStatus?.previousVersion : '') || '0.8.4'
  const label = isOffline
    ? previousRollbackBusy
      ? t('updates.titlebarRollbackBusy', { version })
      : t('updates.titlebarRollbackBtn', { version })
    : previousRollbackBusy
      ? t('updates.v084Switching')
      : t('updates.titlebarSwitchV084Btn')
  const tip = isOffline
    ? t('updates.titlebarRollbackTip', { version })
    : t('updates.titlebarSwitchV084Tip')
  const stateKey = `${isOffline ? 'offline' : 'online'}|${previousRollbackBusy ? '1' : '0'}|${version}|${label}`
  if (btn.dataset.stateKey !== stateKey) {
    btn.dataset.stateKey = stateKey
    btn.innerHTML = `${icons.revert}<span>${esc(label)}</span>`
  }
  btn.hidden = false
  btn.dataset.action = 'open-v084-modal'
  btn.title = tip
  btn.setAttribute('aria-label', tip)
  btn.classList.toggle('is-rollback-offline', isOffline)
  btn.classList.toggle('is-switch-online', !isOffline)
  btn.classList.toggle('is-busy', previousRollbackBusy)
  btn.disabled =
    previousRollbackBusy || isBusyProcess() || runtimeBusy || updateInstalling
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
        if (nativeProgress) {
          const pctPart = nativeProgress.indeterminate ? '…' : `${Math.round(nativeProgress.percent)}%`
          label.textContent = `${trExact(nativeProgress.title || t('nativePrep.stage1Title'))} · ${pctPart}`
        } else {
          const elapsed = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
          const fpsPart = telemetry.fps != null ? ` · ${telemetry.fps.toFixed(0)} FPS` : ''
          label.textContent = `${t('status.running', { elapsed })}${fpsPart}`
        }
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

function updateSavePickerLockState(): void {
  const locked = saveProfilesBusy || saveProfilesLoading || isBusyProcess() || Boolean(nativeProgress)
  const card = el('save-picker-card')
  const select = el<HTMLSelectElement>('save-profile-select')
  if (select) {
    select.disabled = locked || saveProfiles.length === 0
  }
  const active = saveProfiles.find(p => p.active) ?? saveProfiles[0]
  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-save-action]')) {
    const act = btn.dataset.saveAction
    if (act === 'open-create') {
      btn.disabled = locked
    } else if (act === 'open-rename') {
      btn.disabled = locked || !active
    } else if (act === 'open-delete') {
      btn.disabled = locked || !active || saveProfiles.length <= 1
    } else {
      btn.disabled = locked
    }
  }
  if (card) {
    card.classList.toggle('is-locked', locked)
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
    if (stopping || nativeCanceling) {
      statusDot.classList.add('warn')
      statusText.textContent = nativeCanceling ? t('actions.canceling') : t('actions.stopping')
    } else if (process?.active) {
      statusDot.classList.add('live')
      if (process.kind === 'play') {
        if (nativeProgress) {
          const pctPart = nativeProgress.indeterminate ? '…' : `${Math.round(nativeProgress.percent)}%`
          statusText.textContent =
            nativeProgress.phase === 'waiting'
              ? t('nativePrep.stage2Status', { pct: pctPart })
              : t('nativePrep.stage1Status', { pct: pctPart })
        } else {
          const elapsed = telemetry.startedAt ? formatDuration(Date.now() - telemetry.startedAt) : '00:00'
          statusText.textContent = t('status.running', { elapsed })
        }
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
    const isPlaying = !!process?.active && process.kind === 'play' && !nativeProgress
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
  updateSavePickerLockState()
  updateSyncPill()
  updateSetupBadge()
  updateTitlebarRollbackUi()
  drawUpdateUi()

  for (const btn of document.querySelectorAll<HTMLButtonElement>('[data-process]')) {
    const kind = btn.dataset.process
    btn.disabled =
      isBusyProcess() ||
      runtimeBusy ||
      updateInstalling ||
      !config.paths.larpExe ||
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
    const format = (choice: string) => {
      if (key === 'hdr_peak_brightness' || key === 'hdr_paper_white') {
        return t('settings.nitsValue', { value: choice })
      }
      if (key === 'hdr_peak_nits') {
        return /^\d+$/.test(choice) ? t('settings.nitsValue', { value: choice }) : trExact(choice)
      }
      return trExact(choice)
    }
    const defaultLabel = def?.defaultDetail ? `${t('settings.auto')} (${format(def.defaultDetail)})` : t('settings.auto')
    return fovSlider(def?.choices ?? [], val, defaultLabel, format)
  }
  if (key === 'color_temperature' || key === 'nr_color_tone') {
    const def = definitions.get(key)
    const format = (choice: string) => trExact(choice)
    const defaultLabel = def?.defaultDetail ? `${t('settings.auto')} (${format(def.defaultDetail)})` : t('settings.auto')
    return fovSlider(def?.choices ?? [], val, defaultLabel, format)
  }
  if (key === 'upscaler_sharpening') {
    const steps = ['off', '0.1', '0.2', '0.3', '0.4', '0.5', '0.6', '0.7', '0.8', '0.9', '1']
    if (val === 'default') return { text: `${t('settings.auto')} (0.3)`, isDefault: true, index: 3, min: 0, max: 10, pct: 30 }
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

const BASIC_RESOLUTIONS: readonly string[] = ['1280x720', '1920x1080', '2560x1440', '3840x2160']

const RESOLUTION_BADGES: Record<string, string> = {
  '1280x720': '720p',
  '1920x1080': '1080p',
  '2560x1440': '2K',
  '3840x2160': '4K',
}

function formatResolutionLabel(res: string): string {
  const base = formatChoiceLabel(res)
  const badge = RESOLUTION_BADGES[res]
  return badge ? `${base} (${badge})` : base
}

function resolutionArea(res: string): number {
  const match = /^(\d+)x(\d+)$/.exec(res)
  return match ? Number(match[1]) * Number(match[2]) : Number.MAX_SAFE_INTEGER
}

function renderResolutionSelectHtml(id: string, disabled = false): string {
  const current = config.launch.resolution
  const list = [...BASIC_RESOLUTIONS]
  const monW = hardware?.displayWidth ?? hardware?.monitorMaxWidth ?? 0
  const monH = hardware?.displayHeight ?? hardware?.monitorMaxHeight ?? 0
  if (monW > 0 && monH > 0) {
    const native = `${monW}x${monH}`
    if (!list.includes(native)) {
      list.push(native)
    }
  }
  list.sort((a, b) => resolutionArea(a) - resolutionArea(b))
  if (current && current !== 'default' && !list.includes(current)) {
    list.push(current)
  }
  const opts: [string, string][] = [
    ['default', t('settings.autoDesktop')],
    ...list.map(c => [c, formatResolutionLabel(c)] as [string, string]),
  ]
  return `
    <div class="select-wrap">
      <select id="${id}" class="select-native" dir="ltr" data-option="resolution"${disabled ? ' disabled' : ''}>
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
  const isPlaying = !!process?.active && process.kind === 'play' && !nativeProgress
  for (const id of ['hero-launch', 'quick-play-launch']) {
    const btn = el<HTMLButtonElement>(id)
    if (!btn) continue
    const icon = isPlaying ? icons.stop : icons.play
    const stateKey = `${isPlaying ? '1' : '0'}|${gate.buttonLabel}`
    if (btn.dataset.stateKey !== stateKey) {
      btn.dataset.stateKey = stateKey
      btn.innerHTML = `${icon}<span>${esc(gate.buttonLabel)}</span>`
    }
    btn.classList.toggle('is-running', isPlaying)
    btn.disabled = isPlaying ? !gate.canStopActive : !gate.canLaunchPlay
  }

  for (const id of ['hero-status-pill', 'quick-play-status']) {
    const pill = el(id)
    if (pill) {
      pill.innerHTML = `<span class="dot ${gate.dotClass}"></span><span>${esc(gate.statusText)}</span>`
    }
  }

  const title = el('hero-title')
  const sub = el('hero-sub') ?? el('quick-play-sub')
  if (title) title.textContent = gate.heroTitle
  if (sub) sub.textContent = gate.heroSub

  updateHeroLiveReadout()
}

function updateHeroLiveReadout(): void {
  const box = el('hero-telemetry')
  if (!box) return
  const show = !!process?.active && process.kind === 'play' && !nativeProgress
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

function renderHeroShaderArea(gate = getPlayGateState(), compact = false): string {
  if (!ready) return ''
  if (gate.reason === 'rebar_blocked') return ''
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

  const classicActive = dualEngineStatus?.activeEngine === 'classic'
  if (classicPrepBusy || (classicActive && !nativeProgress)) {
    return renderClassicPrepDock(compact)
  }

  // Enforce ALLOW_STAGE2_PLAY_NOW = false via nativePrep.ts
  if (ALLOW_STAGE2_PLAY_NOW) return ''
  if (process?.active && process.kind === 'play' && !nativeProgress && nativeStateRefreshing) {
    return `
      <div class="hero-shader-ready-note" id="hero-shader-ready-note">
        <span class="hero-shader-ready-dot"></span>
        <span>${esc(t('nativePrep.readyLine'))}</span>
      </div>`
  }
  return renderNativePrepDock({
    state: nativeState,
    progress: nativeProgress,
    active: Boolean(process?.active && process.kind === 'play' && nativeProgress),
    canceling: nativeCanceling || stopping,
    compact,
  })
}

function renderClassicPrepDock(compact = false): string {
  if (classicPrepBusy) {
    const pct =
      classicPrepProgress?.percent != null
        ? Math.min(100, Math.max(0, Math.round(classicPrepProgress.percent)))
        : null
    const counts =
      classicPrepProgress?.done != null && classicPrepProgress?.total
        ? `${classicPrepProgress.done} / ${classicPrepProgress.total}`
        : ''
    const statusLine =
      [counts, classicPrepProgress?.line || classicPrepProgress?.message].filter(Boolean).join(' · ') ||
      t('dualEngine.classicPrepDesc')
    return `
      <div class="hero-shader-dock native-prep-dock${compact ? ' is-compact' : ''}" id="classic-prep-dock" role="region" aria-label="${esc(t('dualEngine.classicPrepStart'))}" aria-live="polite">
        <div class="hero-shader-head">
          <div class="hero-shader-title-wrap">
            <div class="native-prep-title-row">
              <span class="native-prep-stage-pill">${esc(t('dualEngine.badgeClassic'))}</span>
              <div class="hero-shader-title" id="classic-prep-title">${esc(t('dualEngine.classicPrepStart'))}</div>
            </div>
            <div class="hero-shader-status" id="classic-prep-status">${esc(statusLine)}</div>
          </div>
          <div class="hero-shader-actions">
            <span class="shader-pct" id="classic-prep-pct">${pct != null ? `${pct}%` : '…'}</span>
            <button type="button" class="btn sm" id="classic-prep-cancel" data-action="classic-prep-cancel"${classicPrepCanceling ? ' disabled' : ''}>
              ${icons.stop}<span>${esc(classicPrepCanceling ? t('actions.canceling') : t('actions.cancel'))}</span>
            </button>
          </div>
        </div>
        <progress
          class="native-prep-progress"
          id="classic-prep-progress"
          aria-label="${esc(t('dualEngine.classicPrepStart'))}"
          ${pct != null ? `max="100" value="${pct}"` : ''}
        ></progress>
      </div>`
  }
  if (dualEngineStatus && !dualEngineStatus.classicDiskHeadroomOk) {
    return `
      <div class="hero-shader-dock is-bad" id="classic-prep-dock" role="region" aria-label="${esc(t('dualEngine.classicLowDiskTitle'))}">
        <div class="hero-shader-head">
          <div class="hero-shader-title-wrap">
            <div class="hero-shader-title">${esc(t('dualEngine.classicLowDiskTitle'))}</div>
            <div class="hero-shader-status">${esc(t('dualEngine.classicLowDiskBody'))}</div>
          </div>
          <div class="hero-shader-actions">
            <button type="button" class="btn sm primary" data-action="recheck-dual-engine">
              ${icons.refresh}<span>${esc(t('actions.recheck'))}</span>
            </button>
          </div>
        </div>
      </div>`
  }
  if (dualEngineStatus?.classicReady) {
    return `
      <div class="hero-shader-ready-note" id="hero-shader-ready-note">
        <span class="hero-shader-ready-dot"></span>
        <span>${esc(t('dualEngine.classicPrepDone'))}</span>
      </div>`
  }
  return `
    <div class="hero-shader-dock" id="classic-prep-dock" role="region" aria-label="${esc(t('dualEngine.classicPrepIdleTitle'))}">
      <div class="hero-shader-head">
        <div class="hero-shader-title-wrap">
          <div class="hero-shader-title">${esc(t('dualEngine.classicPrepIdleTitle'))}</div>
          <div class="hero-shader-status">${esc(t('dualEngine.classicPrepIdleDesc'))}</div>
        </div>
      </div>
    </div>`
}

function updateClassicPrepLive(): boolean {
  const dock = el('classic-prep-dock')
  if (!dock || !classicPrepBusy) return false
  const pct =
    classicPrepProgress?.percent != null
      ? Math.min(100, Math.max(0, Math.round(classicPrepProgress.percent)))
      : null
  const counts =
    classicPrepProgress?.done != null && classicPrepProgress?.total
      ? `${classicPrepProgress.done} / ${classicPrepProgress.total}`
      : ''
  const statusLine =
    [counts, classicPrepProgress?.line || classicPrepProgress?.message].filter(Boolean).join(' · ') ||
    t('dualEngine.classicPrepDesc')
  const statusEl = el('classic-prep-status')
  const pctEl = el('classic-prep-pct')
  const bar = el<HTMLProgressElement>('classic-prep-progress')
  const cancelBtn = el<HTMLButtonElement>('classic-prep-cancel')
  if (statusEl) statusEl.textContent = statusLine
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
    cancelBtn.disabled = classicPrepCanceling
    const labelSpan = cancelBtn.querySelector('span')
    const nextLabel = classicPrepCanceling ? t('actions.canceling') : t('actions.cancel')
    if (labelSpan) labelSpan.textContent = nextLabel
    else cancelBtn.textContent = nextLabel
  }
  return true
}

function updateHeroShaderDock(): void {
  const host = el('hero-shader-area') ?? el('quick-play-prep-area')
  if (!host) return
  const compact = host.id === 'quick-play-prep-area'
  const gate = getPlayGateState()
  const activePlay = Boolean(process?.active && process.kind === 'play' && nativeProgress)
  const spaceSig = `${nativeState?.lacksRoom ? '0' : '1'}:${nativeState?.freeBytes ?? ''}:${nativeState?.stage ?? ''}:${nativeState?.made ? '1' : '0'}`
  const progSig = nativeProgress ? `${nativeProgress.phase}:${nativeProgress.begins ? '1' : '0'}` : 'none'
  const classicSig = `${dualEngineStatus?.activeEngine ?? ''}:${dualEngineStatus?.classicReady ? '1' : '0'}:${dualEngineStatus?.classicDiskHeadroomOk ? '1' : '0'}:${classicPrepBusy ? '1' : '0'}:${classicPrepCanceling ? '1' : '0'}`
  const stateSig = `${gate.reason}|${ready ? '1' : '0'}|${areRuntimesReady() ? '1' : '0'}|${activePlay ? '1' : '0'}|${nativeCanceling ? '1' : '0'}|${nativeStateRefreshing ? '1' : '0'}|${progSig}|${spaceSig}|${classicSig}`

  if (classicPrepBusy && host.dataset.stateSig === stateSig && updateClassicPrepLive()) {
    return
  }

  if (
    activePlay &&
    nativeProgress &&
    host.dataset.stateSig === stateSig &&
    updateNativePrepLive({
      state: nativeState,
      progress: nativeProgress,
      active: activePlay,
      canceling: nativeCanceling || stopping,
      compact,
    })
  ) {
    return
  }

  if (host.dataset.stateSig !== stateSig) {
    host.dataset.stateSig = stateSig
    host.innerHTML = renderHeroShaderArea(gate, compact)
  }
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
  updateFactsBar()
  updateChrome()
  scheduleScrollStepperUpdate()
}

function getCombinedValues(): Values {
  return { ...values, ...pendingSettingWrites }
}

function renderRowFitBadges(key: string): string {
  return fitBadges(key, config.launch)
    .map(badge => `<span class="fit-badge">${esc(trExact(badge))}</span>`)
    .join('')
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
    <span class="fact-item">
      <span class="dot ok"></span>
      <span>${esc(t('brand.engineBadge'))}</span>
    </span>`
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
  const qpBarText = el('quick-play-runtime-text')
  if (qpBarText) {
    qpBarText.textContent = t('play.prepProgress', { pct, verified: verifiedCount, total: totalCount })
  }
}

function isRebarDevModeNeeded(st: NativeRebarStatus | null | undefined): boolean {
  return Boolean(st && (st.status === 'dev_mode_needed' || st.status === 'dev_mode_off'))
}

function isRebarBlocked(): boolean {
  return false
}

function rebarShortStatusLabel(st: NativeRebarStatus): string {
  if (st.status === 'ready') return t('rebar.ready')
  if (isRebarDevModeNeeded(st)) return t('rebar.devModeNeeded')
  return t('rebar.compatOnly')
}

function renderRebarStatusPill(st: NativeRebarStatus | null): string {
  if (!st) return ''
  let cls = 'is-compat'
  const label = rebarShortStatusLabel(st)
  if (st.status === 'ready') {
    cls = 'is-ready'
  } else if (isRebarDevModeNeeded(st)) {
    cls = 'is-warn'
  }
  return `<span class="rebar-status-pill ${cls}" title="${esc(label)}">${esc(label)}</span>`
}

function renderRebarEligibilityBox(st: NativeRebarStatus): string {
  const isDevOff = isRebarDevModeNeeded(st)
  const why = isDevOff ? t('rebar.gateDevWhy') : t('rebar.gateCompatWhy')
  return `
    <div class="rebar-eligibility-box" role="status">
      <h3 class="rebar-eligibility-title">${esc(isDevOff ? t('rebar.heroTitleDevMode') : t('rebar.heroTitleCompat'))}</h3>
      <p class="rebar-eligibility-why">${esc(why)}</p>
    </div>`
}

function renderRebootGuardModal(): string {
  return `
    <div class="quick-modal-backdrop" id="reboot-guard-modal">
      <section class="port-modal-dialog" role="dialog" aria-modal="true" aria-labelledby="reboot-modal-title">
        <header class="quick-modal-head">
          <div class="quick-modal-head-copy">
            <h2 class="quick-modal-title" id="reboot-modal-title">${esc(t('reboot.modalTitle'))}</h2>
          </div>
          <button type="button" class="btn sm icon-only ghost" id="reboot-modal-close" data-action="close-reboot-modal" aria-label="${esc(t('reboot.cancel'))}">
            ${icons.close}
          </button>
        </header>
        <p class="setting-desc">${esc(t('reboot.modalBody'))}</p>
        <div class="port-modal-actions">
          <button type="button" class="btn" data-action="close-reboot-modal">${esc(t('reboot.cancel'))}</button>
          <button type="button" class="btn sm ghost reboot-play-anyway-btn" data-action="play-anyway-reboot">${esc(t('reboot.playAnyway'))}</button>
          <button type="button" class="btn primary" id="reboot-modal-restart-btn" data-action="restart-pc-now">${esc(t('reboot.restartNow'))}</button>
        </div>
      </section>
    </div>`
}

function renderRebarEligibilityModal(): string {
  if (!rebarStatus || rebarStatus.status === 'ready') return ''
  const isDevOff = isRebarDevModeNeeded(rebarStatus)
  return `
    <div class="quick-modal-backdrop" id="rebar-eligibility-modal">
      <section class="port-modal-dialog" role="dialog" aria-modal="true" aria-labelledby="rebar-modal-title">
        <header class="quick-modal-head">
          <div class="quick-modal-head-copy">
            <h2 class="quick-modal-title" id="rebar-modal-title">${esc(t('rebar.gateTitle'))}</h2>
          </div>
          <button type="button" class="btn sm icon-only ghost" id="rebar-modal-close" data-action="close-rebar-modal" aria-label="${esc(t('rebar.closeBtn'))}">
            ${icons.close}
          </button>
        </header>
        ${renderRebarEligibilityBox(rebarStatus)}
        <div class="port-modal-actions">
          <button type="button" class="btn" data-action="close-rebar-modal"${rebarAutoEnabling ? ' disabled' : ''}>${esc(t('rebar.closeBtn'))}</button>
          ${
            isDevOff
              ? `<button type="button" class="btn" data-action="recheck-rebar"${rebarAutoEnabling ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('actions.recheck'))}</span></button>
                 <button type="button" class="btn primary" data-action="auto-enable-rebar"${rebarAutoEnabling ? ' disabled' : ''}>${esc(rebarAutoEnabling ? t('rebar.autoEnableBusy') : t('rebar.autoEnableBtn'))}</button>
                 <button type="button" class="btn" data-action="open-v084-modal"${rebarAutoEnabling ? ' disabled' : ''}>${esc(t('rebar.switchCompatBtn'))}</button>`
              : `<button type="button" class="btn primary" data-action="open-v084-modal">${esc(t('rebar.switchCompatBtn'))}</button>`
          }
        </div>
      </section>
    </div>`
}

function renderHomeV084Section(): string {
  if (rebarStatus && isRebarDevModeNeeded(rebarStatus)) {
    return `
      <section id="home-v084-banner" aria-live="polite">
        <div class="home-fix-row">
          <div class="tune-title-wrap">
            ${renderRebarStatusPill(rebarStatus)}
            <span>${esc(t('rebar.devBannerText'))}</span>
          </div>
          <div class="update-banner-actions">
            <button type="button" class="btn sm primary" data-action="auto-enable-rebar"${rebarAutoEnabling ? ' disabled' : ''}>${esc(rebarAutoEnabling ? t('rebar.autoEnableBusy') : t('rebar.autoEnableBtn'))}</button>
            <button type="button" class="btn sm ghost" data-action="recheck-rebar"${rebarAutoEnabling ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('actions.recheck'))}</span></button>
          </div>
        </div>
      </section>`
  }
  return ''
}

function renderQuickPlayRuntimeBar(): string {
  if (!config.paths.larpExe) return ''
  const core = corePackages()
  const totalCount = core.length || 9
  const verifiedCount = core.filter(p => p.status === 'Verified').length
  if (runtimeBusy) {
    const pct = autoPrepPct()
    return `
      <div id="quick-play-runtime-bar" aria-live="polite">
        <span id="quick-play-runtime-text">${esc(t('play.prepProgress', { pct, verified: verifiedCount, total: totalCount }))}</span>
      </div>`
  }
  if (runtimesChecked && core.length > 0 && verifiedCount < totalCount) {
    return `
      <div id="quick-play-runtime-bar" aria-live="polite">
        <span id="quick-play-runtime-text">${esc(t('runtimes.quickPlayBar'))}</span>
        <button type="button" class="btn sm primary" data-action="retry-auto-runtimes">${esc(t('actions.retry'))}</button>
      </div>`
  }
  return ''
}

function renderQuickPlayV084Bar(): string {
  if (!rebarStatus || !isRebarDevModeNeeded(rebarStatus)) return ''
  return `
    <div id="quick-play-v084-bar" aria-live="polite">
      ${renderRebarStatusPill(rebarStatus)}
      <div class="update-banner-actions">
        <button type="button" class="btn sm primary" data-action="auto-enable-rebar"${rebarAutoEnabling ? ' disabled' : ''}>${esc(rebarAutoEnabling ? t('rebar.autoEnableBusy') : t('rebar.autoEnableBtn'))}</button>
        <button type="button" class="btn sm ghost" data-action="recheck-rebar"${rebarAutoEnabling ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('actions.recheck'))}</span></button>
      </div>
    </div>`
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
    case '6gb':
    case '6gb-vram':
    case '6gb_vram':
    case 'dukkan-enhanced-visuals':
    case 'dukkan_enhanced_visuals':
    case 'dukkan-enhanced-3':
    case 'dukkan_enhanced_3':
    case 'enhanced-3':
    case 'enhanced3':
    case 'dukkan enhanced visuals':
    case 'dukkan enhanced 3':
    case 'low-pc':
    case 'low_pc':
    case 'low-end':
    case 'low':
      return '6gb-vram'
    case '8gb':
    case '8gb-vram':
    case '8gb_vram':
    case 'dukkan-enhanced-2':
    case 'dukkan_enhanced_2':
    case 'dukkan-enhanced-performance':
    case 'dukkan_enhanced_performance':
    case 'dukkan enhanced 2':
    case 'dukkan enhanced performance':
    case 'enhanced-2':
    case 'enhanced2':
      return '8gb-vram'
    case '10gb':
    case '10gb-vram':
    case '10gb_vram':
    case '1080p balanced':
    case '1080p-balanced':
    case 'balanced':
    case 'series-s':
    case 'xss':
    case 'xbox-s':
      return '10gb-vram'
    case '12gb':
    case '12gb-vram':
    case '12gb_vram':
    case 'quality':
    case 'cinematic':
    case 'high-end':
    case 'high_end':
      return '12gb-vram'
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
    case 'auto':
    case 'optimized': {
      const gb = (hardware?.vramBytes ?? 0) / 2 ** 30
      if (gb > 0 && gb < 7.5) return '6gb-vram'
      if (gb > 0 && gb < 9.5) return '8gb-vram'
      if (gb > 0 && gb < 11.5) return '10gb-vram'
      return '12gb-vram'
    }
    case 'series-x':
    case 'xsx':
    case 'xbox-x':
      return 'series-x'
    case 'ps5-pro':
    case 'ps5_pro':
    case 'ps5pro':
      return 'ps5-pro'
    case 'custom':
      return 'custom'
    default:
      return '8gb-vram'
  }
}

function defaultTuneCardForHardware(): TuneCardId {
  const gb = (hardware?.vramBytes ?? 0) / 2 ** 30
  if (gb <= 0 || gb < 7.6) return '6gb-vram'
  if (gb < 9.6) return '8gb-vram'
  if (gb < 11.6) return '10gb-vram'
  return '12gb-vram'
}

function isActiveConfigCpuTuned(mode: TuneMode, styleOverride?: VramTierStyle): boolean {
  if (mode === 'custom') return false
  const style: VramTierStyle = styleOverride ?? 'balanced'
  const cardCeiling =
    mode === '6gb-vram'
      ? style === 'performance'
        ? { draw: 40, crowd: 25, traffic: 25 }
        : style === 'quality'
          ? { draw: 60, crowd: 50, traffic: 50 }
          : style === 'ultra'
            ? { draw: 70, crowd: 50, traffic: 50 }
            : { draw: 50, crowd: 40, traffic: 40 }
      : mode === '8gb-vram'
        ? style === 'performance'
          ? { draw: 50, crowd: 40, traffic: 40 }
          : style === 'quality' || style === 'ultra'
            ? { draw: 80, crowd: 65, traffic: 65 }
            : { draw: 70, crowd: 50, traffic: 50 }
        : mode === '10gb-vram'
          ? style === 'performance'
            ? { draw: 70, crowd: 50, traffic: 50 }
            : style === 'quality'
              ? { draw: 90, crowd: 65, traffic: 65 }
              : style === 'ultra'
                ? { draw: 100, crowd: 75, traffic: 75 }
                : { draw: 80, crowd: 65, traffic: 65 }
          : mode === '12gb-vram'
            ? style === 'performance'
              ? { draw: 80, crowd: 65, traffic: 65 }
              : style === 'quality' || style === 'ultra'
                ? { draw: 100, crowd: 100, traffic: 100 }
                : { draw: 100, crowd: 85, traffic: 85 }
            : { draw: 100, crowd: 100, traffic: 100 }
  const cores = hardware?.logicalCores ?? 0
  const cpuLower = (hardware?.cpu ?? '').toLowerCase()
  const cpuTier =
    hardwareProfile?.cpuTier ??
    (cores >= 20 || cpuLower.includes('x3d') ? 'high' : cores > 0 && cores <= 8 ? 'low' : 'mid')
  const cpuCap =
    cpuTier === 'low'
      ? { draw: 50, crowd: 40, traffic: 40 }
      : cpuTier === 'mid'
        ? { draw: 80, crowd: 65, traffic: 65 }
        : { draw: 100, crowd: 100, traffic: 100 }
  if (
    cpuCap.draw >= cardCeiling.draw &&
    cpuCap.crowd >= cardCeiling.crowd &&
    cpuCap.traffic >= cardCeiling.traffic
  ) {
    return false
  }
  const drawPct = parseDensityPct(settingValue('draw_scale'))
  const crowdPct = parseDensityPct(settingValue('crowd_density'))
  const trafficPct = parseDensityPct(settingValue('traffic_density'))
  return (
    (cpuCap.draw < cardCeiling.draw && drawPct <= cpuCap.draw) ||
    (cpuCap.crowd < cardCeiling.crowd && crowdPct <= cpuCap.crowd) ||
    (cpuCap.traffic < cardCeiling.traffic && trafficPct <= cpuCap.traffic)
  )
}

function parseDensityPct(raw: string): number {
  const n = Number.parseInt(raw, 10)
  return Number.isFinite(n) ? n : 100
}

const VRAM_TUNE_CARDS: Record<string, true> = {
  '6gb-vram': true,
  '8gb-vram': true,
  '10gb-vram': true,
  '12gb-vram': true,
}

function vramTierStyleFor(mode: string): VramTierStyle {
  const mapVal = config.vramTierStyles?.[mode as TuneCardId]
  if (mapVal === 'performance' || mapVal === 'balanced' || mapVal === 'quality' || mapVal === 'ultra') return mapVal
  if (mode === normalizeTuneMode(config.autoTuneMode)) {
    const legacy = config.vramTierStyle
    if (legacy === 'performance' || legacy === 'balanced' || legacy === 'quality' || legacy === 'ultra') return legacy
  }
  return 'balanced'
}

function shouldShow8gbUltraVramWarning(card: string, tier: string): boolean {
  if (card !== '8gb-vram' || tier !== 'ultra') return false
  const vramGb = (hardware?.vramBytes ?? 0) / 2 ** 30
  return vramGb > 0 && vramGb < 10.5
}

function render8gbUltraWarnBanner(compact: boolean): string {
  const msg = compact ? t('play.ultra8gbWarnShort') : t('quickModal.ultra8gbWarn')
  return `<div class="vram-ultra-warn${compact ? ' is-compact' : ''}" role="alert" id="${compact ? 'home-ultra8gb-warn' : 'quick-modal-ultra8gb-warn'}">
    <span class="vram-ultra-warn-icon">${icons.info}</span>
    <span class="vram-ultra-warn-text">${esc(msg)}</span>
    <button type="button" class="btn sm ghost vram-ultra-warn-btn" data-action="set-vram-variant" data-mode="8gb-vram" data-variant="quality">${esc(t('play.ultra8gbFallbackBtn'))}</button>
  </div>`
}

function setVramTierStyle(mode: TuneCardId, variant: VramTierStyle): void {
  const next: Partial<Record<TuneCardId, VramTierStyle>> = { ...(config.vramTierStyles ?? {}) }
  for (const k of ['6gb-vram', '8gb-vram', '10gb-vram', '12gb-vram'] as TuneCardId[]) {
    if (!next[k]) next[k] = vramTierStyleFor(k)
  }
  next[mode] = variant
  config.vramTierStyles = next
  config.vramTierStyle = null
}

function activeQuickVramCard(): TuneCardId {
  if (lastQuickVramCard && VRAM_TUNE_CARDS[lastQuickVramCard]) return lastQuickVramCard
  const norm = normalizeTuneMode(config.autoTuneMode)
  if (VRAM_TUNE_CARDS[norm]) return norm as TuneCardId
  return defaultTuneCardForHardware()
}

function vramCardShortLabel(card: TuneCardId): string {
  switch (card) {
    case '6gb-vram':
      return t('play.tune6gb')
    case '8gb-vram':
      return t('play.tune8gb')
    case '10gb-vram':
      return t('play.tune10gb')
    case '12gb-vram':
      return t('play.tune12gb')
    default:
      return t('play.tune8gb')
  }
}

function vramTierLabel(style: VramTierStyle): string {
  if (style === 'performance') return t('vramModePerf')
  if (style === 'quality') return t('vramModeQuality')
  if (style === 'ultra') return t('vramModeUltra')
  return t('vramModeBalanced')
}

function tierOverrideKey(card: TuneCardId, tier: VramTierStyle): string {
  return `${card}:${tier}`
}

function hasQuickTierOverrides(card: TuneCardId, tier: VramTierStyle): boolean {
  const slot = config.vramTierOverrides?.[tierOverrideKey(card, tier)]
  return Boolean(slot && Object.keys(slot).length > 0)
}

function recordQuickTierOverride(slotKey: string, key: string, value: string): void {
  const map: Record<string, Values> = { ...(config.vramTierOverrides ?? {}) }
  const slot: Values = { ...(map[slotKey] ?? {}) }
  slot[key] = value
  map[slotKey] = slot
  config.vramTierOverrides = map
}

function clearQuickTierOverrides(card: TuneCardId, tier: VramTierStyle): void {
  if (!config.vramTierOverrides) return
  const slotKey = tierOverrideKey(card, tier)
  if (!(slotKey in config.vramTierOverrides)) return
  const next: Record<string, Values> = { ...config.vramTierOverrides }
  delete next[slotKey]
  config.vramTierOverrides = next
}

function renderQuickCardSwitch(activeCard: TuneCardId): string {
  const cards: TuneCardId[] = ['6gb-vram', '8gb-vram', '10gb-vram', '12gb-vram']
  const label = t('quickModal.cardSelectorLabel')
  return `<div class="vram-mode-switch quick-modal-card-switch" role="group" aria-label="${esc(label)}">${cards
    .map(c => {
      const isActive = c === activeCard
      const short = c.replace('-vram', '').toUpperCase()
      return `<button type="button" class="vram-mode-btn${isActive ? ' is-active' : ''}" aria-pressed="${isActive}" data-action="quick-select-card" data-card="${c}" dir="ltr">${esc(short)}</button>`
    })
    .join('')}</div>`
}

function renderVramModeSwitch(id: TuneCardId): string {
  const activeVariant = vramTierStyleFor(id)
  const groupLabel = `${t('quickModal.tierLabel')} — ${vramCardShortLabel(id)}`
  return `<div class="vram-mode-switch" role="group" aria-label="${esc(groupLabel)}"><button type="button" class="vram-mode-btn${activeVariant === 'performance' ? ' is-active' : ''}" aria-pressed="${activeVariant === 'performance'}" data-action="set-vram-variant" data-mode="${id}" data-variant="performance">${esc(t('vramModePerf'))}</button><button type="button" class="vram-mode-btn${activeVariant === 'balanced' ? ' is-active' : ''}" aria-pressed="${activeVariant === 'balanced'}" data-action="set-vram-variant" data-mode="${id}" data-variant="balanced">${esc(t('vramModeBalanced'))}</button><button type="button" class="vram-mode-btn${activeVariant === 'quality' ? ' is-active' : ''}" aria-pressed="${activeVariant === 'quality'}" data-action="set-vram-variant" data-mode="${id}" data-variant="quality">${esc(t('vramModeQuality'))}</button><button type="button" class="vram-mode-btn${activeVariant === 'ultra' ? ' is-active' : ''}" aria-pressed="${activeVariant === 'ultra'}" data-action="set-vram-variant" data-mode="${id}" data-variant="ultra">${esc(t('vramModeUltra'))}</button></div>`
}

function renderSmartTuneCard(): string {
  const mode = normalizeTuneMode(config.autoTuneMode)
  const cpuTuned = isActiveConfigCpuTuned(mode, VRAM_TUNE_CARDS[mode] ? vramTierStyleFor(mode) : undefined)
  const vramGb = (hardware?.vramBytes ?? 0) / 2 ** 30
  const seriesXLowVram = vramGb > 0 && vramGb < 11
  const show8gbUltraWarn = shouldShow8gbUltraVramWarning(mode, vramTierStyleFor(mode))

  return `
    <section class="tune-card${show8gbUltraWarn ? ' has-vram-warn' : ''}" id="smart-tune-card" aria-label="${esc(t('play.smartTuneTitle'))}" title="${esc(t('play.tuneAutoSave'))}">
      <div class="tune-head">
        <div class="tune-title-wrap">
          <h2 class="section-title" style="margin:0;">${esc(t('play.smartTuneTitle'))}</h2>
          <span class="tune-gpu-pill" id="tune-summary-pill" dir="auto">${tuneSummaryLabelHtml()}</span>
          ${
            cpuTuned
              ? `<span class="tune-cpu-chip" id="tune-cpu-chip" title="${esc(t('play.cpuTunedTip'))}">${esc(t('play.cpuTunedBadge'))}</span>`
              : ''
          }
        </div>
        <div class="tune-subrow-actions">
          <button type="button" class="btn sm ghost" data-action="reset-auto-tune">
            ${icons.revert}<span>${esc(t('play.tuneReset'))}</span>
          </button>
        </div>
      </div>
      ${show8gbUltraWarn ? render8gbUltraWarnBanner(true) : ''}
      <div class="tune-presets" role="group" aria-label="${esc(t('play.smartTuneTitle'))}">
        <div class="tune-preset-btn" role="button" tabindex="0" data-tune-preset="6gb-vram" aria-pressed="${mode === '6gb-vram'}">
          <div class="tune-preset-top">
            <strong>${esc(t('play.tune6gb'))}</strong>
            <span class="tune-preset-badge is-neutral">${esc(t('play.tune6gbBadge'))}</span>
          </div>
          <span>${esc(t('play.tune6gbDesc'))}</span>
          ${renderVramModeSwitch('6gb-vram')}
        </div>
        <div class="tune-preset-btn" role="button" tabindex="0" data-tune-preset="8gb-vram" aria-pressed="${mode === '8gb-vram'}">
          <div class="tune-preset-top">
            <strong>${esc(t('play.tune8gb'))}</strong>
            <span class="tune-preset-badge is-recommended">${esc(t('play.tune8gbBadge'))}</span>
          </div>
          <span>${esc(t('play.tune8gbDesc'))}</span>
          ${renderVramModeSwitch('8gb-vram')}
        </div>
        <div class="tune-preset-btn" role="button" tabindex="0" data-tune-preset="10gb-vram" aria-pressed="${mode === '10gb-vram'}">
          <div class="tune-preset-top">
            <strong>${esc(t('play.tune10gb'))}</strong>
            <span class="tune-preset-badge is-neutral">${esc(t('play.tune10gbBadge'))}</span>
          </div>
          <span>${esc(t('play.tune10gbDesc'))}</span>
          ${renderVramModeSwitch('10gb-vram')}
        </div>
        <div class="tune-preset-btn" role="button" tabindex="0" data-tune-preset="12gb-vram" aria-pressed="${mode === '12gb-vram'}">
          <div class="tune-preset-top">
            <strong>${esc(t('play.tune12gb'))}</strong>
            <span class="tune-preset-badge is-visuals">${esc(t('play.tune12gbBadge'))}</span>
          </div>
          <span>${esc(t('play.tune12gbDesc'))}</span>
          ${renderVramModeSwitch('12gb-vram')}
        </div>
        <button type="button" class="tune-preset-btn" data-tune-preset="series-x" aria-pressed="${mode === 'series-x'}">
          <div class="tune-preset-top">
            <strong>${esc(t('play.tuneSeriesX'))}</strong>
            ${seriesXLowVram ? `<span class="tune-preset-badge is-warn">${esc(t('play.tuneSeriesXWarnBadge'))}</span>` : ''}
          </div>
          <span>${esc(t('play.tuneSeriesXDesc'))}</span>
          <span class="tune-preset-spec">${esc(t('play.tuneSeriesXSpec'))}</span>
        </button>
        <button type="button" class="tune-preset-btn" data-tune-preset="ps5-pro" aria-pressed="${mode === 'ps5-pro'}">
          <div class="tune-preset-top">
            <strong>${esc(t('play.tunePs5Pro'))}</strong>
            <span class="tune-preset-badge is-visuals">${esc(t('play.tunePs5ProBadge'))}</span>
          </div>
          <span>${esc(t('play.tunePs5ProDesc'))}</span>
          <span class="tune-preset-spec">${esc(t('play.tunePs5ProSpec'))}</span>
        </button>
        <button type="button" class="tune-preset-btn is-custom" data-tune-preset="custom" aria-pressed="${mode === 'custom'}">
          <span class="tune-custom-title">${icons.settings}<strong>${esc(t('play.tuneCustom'))}</strong></span>
          <span>${esc(t('play.tuneCustomDesc'))}</span>
        </button>
      </div>
    </section>`
}

function renderChoiceSelectHtml(id: string, key: string, fallbackChoices: string[] = [], disabled = false): string {
  const def = definitions.get(key)
  const choices = def?.choices?.length ? def.choices : fallbackChoices
  const current = settingValue(key)
  const opts: [string, string][] = [
    ['default', t('settings.auto')],
    ...choices.map(c => [c, formatChoiceLabel(c)] as [string, string]),
  ]
  return `
    <div class="select-wrap">
      <select id="${id}" class="select-native" data-setting="${esc(key)}"${disabled ? ' disabled' : ''}>
        ${opts.map(([v, l]) => `<option value="${esc(v)}"${current === v ? ' selected' : ''}>${esc(l)}</option>`).join('')}
      </select>
      <span class="select-chevron">${icons.chevron}</span>
    </div>`
}

function renderQuickToggleTile(key: string, fallbackLabel: string): string {
  const dim = getFieldDimState(key).disabled
  const opts = segmentedTitleControls[key] ?? [
    { value: 'default', label: t('settings.auto') },
    { value: 'off', label: t('settings.off') },
    { value: 'on', label: t('settings.on') },
  ]
  const label = trExact(definitions.get(key)?.label ?? fallbackLabel)
  return `
    <div class="quick-modal-tile${dim ? ' is-dimmed' : ''}">
      <span class="quick-tile-label">${esc(label)}</span>
      ${renderSegmentedHtml('setting', key, settingValue(key), opts, dim)}
    </div>`
}

function renderQuickSettingsModal(): string {
  const upscalerModeDim = getFieldDimState('upscaler_mode').disabled
  const fgDim = getFieldDimState('frame_generation').disabled
  const fgGenDim = getFieldDimState('frame_generator').disabled
  const sharpDim = getFieldDimState('upscaler_sharpening').disabled
  const sharpenerDim = getFieldDimState('upscaler_sharpener').disabled
  const dlssPresetDim = getFieldDimState('dlssPreset').disabled
  const dlssInt8Dim = getFieldDimState('dlssInt8').disabled
  const sharpSl = formatSliderReadout('upscaler_sharpening', settingValue('upscaler_sharpening'))
  const dlssInt8Choices = launchFields.find(f => f.key === 'dlssInt8')?.choices ?? [
    ['off', 'Off (Stock FP16)'],
  ]
  const activeCard = activeQuickVramCard()
  const activeTier = vramTierStyleFor(activeCard)
  const cardLabel = vramCardShortLabel(activeCard)
  const tierLabel = vramTierLabel(activeTier)
  const qualityChoices = ['low', 'medium', 'high', 'ultra']
  const isCustomMode = normalizeTuneMode(config.autoTuneMode) === 'custom'
  const isTierEdited = hasQuickTierOverrides(activeCard, activeTier)
  const statusBadgeHtml = isTierEdited
    ? `<span class="quick-modal-edited-badge" id="quick-modal-status-badge">${esc(t('quickModal.presetEditedBadge'))}</span>`
    : isCustomMode
      ? `<span class="quick-modal-custom-badge" id="quick-modal-status-badge">${esc(t('play.tuneCustom'))}</span>`
      : `<span class="quick-modal-default-badge" id="quick-modal-status-badge">${esc(t('quickModal.presetDefaultBadge'))}</span>`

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
        <div class="quick-modal-body">
          <div class="quick-modal-tier-bar" id="quick-modal-tier-bar">
            <div class="quick-modal-tier-meta">
              <span class="quick-modal-tier-label">${esc(t('quickModal.tierLabel'))}</span>
              ${renderQuickCardSwitch(activeCard)}
              <span class="quick-modal-tier-card" id="quick-modal-tier-card" hidden>${esc(cardLabel)}</span>
              ${statusBadgeHtml}
            </div>
            ${renderVramModeSwitch(activeCard)}
          </div>
          ${shouldShow8gbUltraVramWarning(activeCard, activeTier) ? render8gbUltraWarnBanner(false) : ''}

          <div class="quick-modal-section">
            <div class="quick-modal-section-title">${esc(t('quickModal.sectionDisplay'))}</div>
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
              ${renderQuickToggleTile('frame_rate', 'Frame-rate cap')}
              ${renderQuickToggleTile('reflex', 'NVIDIA Reflex')}
            </div>
          </div>

          <div class="quick-modal-section">
            <div class="quick-modal-section-title">${esc(t('quickModal.sectionUpscaling'))}</div>
            <div class="quick-modal-grid">
              <div class="quick-modal-tile">
                <span class="quick-tile-label">${esc(trExact('Upscaler'))}</span>
                ${renderSegmentedHtml('setting', 'upscaler', settingValue('upscaler'), segmentedTitleControls.upscaler)}
              </div>
              <div class="quick-modal-tile${upscalerModeDim ? ' is-dimmed' : ''}">
                <label class="quick-tile-label" for="quick-upscaler-mode">${esc(trExact('Upscaler mode'))}</label>
                ${renderUpscalerModeSelectHtml('quick-upscaler-mode', upscalerModeDim)}
              </div>
              <div class="quick-modal-tile${dlssPresetDim ? ' is-dimmed' : ''}">
                <label class="quick-tile-label" for="quick-dlss-preset">${esc(trExact('DLSS Render Preset'))}</label>
                <div class="select-wrap">
                  <select id="quick-dlss-preset" class="select-native" data-option="dlssPreset"${dlssPresetDim ? ' disabled' : ''}>
                    ${([
                      ['default', trExact('Default (M · RTX 20/30: K)')],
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
              <div class="quick-modal-tile${dlssInt8Dim ? ' is-dimmed' : ''}">
                <label class="quick-tile-label" for="quick-dlss-int8">${esc(trExact('DLSS INT8 Acceleration (RTX 20/30)'))}</label>
                <div class="select-wrap">
                  <select id="quick-dlss-int8" class="select-native" data-option="dlssInt8"${dlssInt8Dim ? ' disabled' : ''}>
                    ${dlssInt8Choices
                      .map(([v, l]) => `<option value="${esc(v)}"${config.launch.dlssInt8 === v ? ' selected' : ''}>${esc(trExact(l))}</option>`)
                      .join('')}
                  </select>
                  <span class="select-chevron">${icons.chevron}</span>
                </div>
              </div>
              <div class="quick-modal-tile quick-modal-tile-fg quick-modal-tile-span2">
                <span class="quick-tile-label">${esc(trExact('Frame generation'))}</span>
                <div class="quick-modal-fg-pair">
                  ${renderSegmentedHtml('setting', 'frame_generation', settingValue('frame_generation'), frameGenerationOptions(), fgDim)}
                  ${renderSegmentedHtml('setting', 'frame_generator', settingValue('frame_generator'), segmentedTitleControls.frame_generator, fgGenDim)}
                </div>
              </div>
              <div class="quick-modal-tile quick-modal-tile-span2 quick-modal-pair">
                <div class="${sharpenerDim ? 'is-dimmed' : ''}">
                  <span class="quick-tile-label">${esc(trExact(definitions.get('upscaler_sharpener')?.label ?? 'DLSS sharpener'))}</span>
                  ${renderSegmentedHtml('setting', 'upscaler_sharpener', settingValue('upscaler_sharpener'), segmentedTitleControls.upscaler_sharpener, sharpenerDim)}
                </div>
                <div class="quick-modal-slider-row${sharpDim ? ' is-dimmed' : ''}">
                  <label class="quick-tile-label" for="quick-sharpening">${esc(trExact('Upscaler sharpening'))}</label>
                  <div class="slider-control">
                    <input type="range" id="quick-sharpening" class="slider-input ${sharpSl.isDefault ? 'is-default' : ''}"
                      data-slider="upscaler_sharpening" min="${sharpSl.min}" max="${sharpSl.max}" step="1" value="${sharpSl.index}"
                      style="--fill:${sharpSl.pct}%" aria-label="${esc(trExact('Upscaler sharpening'))}"${sharpDim ? ' disabled' : ''}>
                    <span class="slider-readout ${sharpSl.isDefault ? 'is-default' : ''}" id="slider-readout-upscaler_sharpening">${esc(sharpSl.text)}</span>
                  </div>
                </div>
              </div>
            </div>
          </div>

          <div class="quick-modal-section">
            <div class="quick-modal-section-title">${esc(t('quickModal.sectionLighting'))}</div>
            <div class="quick-modal-grid">
              ${renderQuickToggleTile('ray_reconstruction', 'Ray Reconstruction')}
              ${renderQuickToggleTile('beer_rr', 'Max Ray Tracing')}
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-bvh-quality">${esc(trExact(definitions.get('bvh_quality')?.label ?? 'Ray-tracing structure quality'))}</label>
                ${renderChoiceSelectHtml('quick-bvh-quality', 'bvh_quality', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-vol-lighting">${esc(trExact(definitions.get('volumetrics_lighting_quality')?.label ?? 'Volumetric lighting quality'))}</label>
                ${renderChoiceSelectHtml('quick-vol-lighting', 'volumetrics_lighting_quality', qualityChoices)}
              </div>
            </div>
            <div class="quick-modal-subhead">${esc(t('quickModal.groupSunShadows'))}</div>
            <div class="quick-modal-grid">
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-dir-shadow">${esc(trExact(definitions.get('directional_shadow_quality')?.label ?? 'Sun shadow quality'))}</label>
                ${renderChoiceSelectHtml('quick-dir-shadow', 'directional_shadow_quality', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-soft-shadow">${esc(trExact(definitions.get('shadow_soft_shadows')?.label ?? 'Soft shadows'))}</label>
                ${renderChoiceSelectHtml('quick-soft-shadow', 'shadow_soft_shadows', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-rt-dir-shadow">${esc(trExact(definitions.get('rt_directional_shadows')?.label ?? 'Ray-traced sun shadows'))}</label>
                ${renderChoiceSelectHtml('quick-rt-dir-shadow', 'rt_directional_shadows', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-sss-shadow">${esc(trExact(definitions.get('directional_screen_space_shadow_quality')?.label ?? 'Sun screen-space shadows'))}</label>
                ${renderChoiceSelectHtml('quick-sss-shadow', 'directional_screen_space_shadow_quality', ['0', '1', '2', '3'])}
              </div>
            </div>
            <div class="quick-modal-subhead">${esc(t('quickModal.groupShadowsEffects'))}</div>
            <div class="quick-modal-grid is-3col">
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-particle-quality">${esc(trExact(definitions.get('particle_quality')?.label ?? 'Particle quality'))}</label>
                ${renderChoiceSelectHtml('quick-particle-quality', 'particle_quality', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-grass-shadows">${esc(trExact(definitions.get('shadow_grass_shadows')?.label ?? 'Grass shadows'))}</label>
                ${renderChoiceSelectHtml('quick-grass-shadows', 'shadow_grass_shadows', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-ssro-samples">${esc(trExact(definitions.get('ssro_sample_count')?.label ?? 'Screen-space samples'))}</label>
                ${renderChoiceSelectHtml('quick-ssro-samples', 'ssro_sample_count', ['1', '2', '4', '8'])}
              </div>
            </div>
            <div class="quick-modal-grid">
              ${renderQuickToggleTile('shadow_long_shadows', 'Long shadows')}
              ${renderQuickToggleTile('shadow_particle_shadows', 'Particle shadows')}
            </div>
          </div>

          <div class="quick-modal-section">
            <div class="quick-modal-section-title">${esc(t('quickModal.sectionTextures'))}</div>
            <div class="quick-modal-grid is-3col">
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-draw-scale">${esc(trExact('Draw distance scale'))}</label>
                ${renderChoiceSelectHtml('quick-draw-scale', 'draw_scale', ['20%', '30%', '40%', '50%', '60%', '70%', '80%', '90%', '100%', '125%', '150%'])}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-crowd-density">${esc(trExact('Crowd density'))}</label>
                ${renderChoiceSelectHtml('quick-crowd-density', 'crowd_density', ['0%', '25%', '40%', '50%', '65%', '75%', '100%'])}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-traffic-density">${esc(trExact('Traffic density'))}</label>
                ${renderChoiceSelectHtml('quick-traffic-density', 'traffic_density', ['0%', '25%', '40%', '50%', '65%', '75%', '100%'])}
              </div>
            </div>
            <div class="quick-modal-tile">
              <span class="quick-tile-label">${esc(trExact('Texture detail'))}</span>
              ${renderSegmentedHtml('setting', 'texture_detail', settingValue('texture_detail'), segmentedTitleControls.texture_detail)}
            </div>
            <div class="quick-modal-grid is-3col">
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-tex-streaming">${esc(trExact(definitions.get('texture_streaming_quality')?.label ?? 'Texture streaming quality'))}</label>
                ${renderChoiceSelectHtml('quick-tex-streaming', 'texture_streaming_quality', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-ped-tex">${esc(trExact(definitions.get('ped_max_texture_quality')?.label ?? 'People texture limit'))}</label>
                ${renderChoiceSelectHtml('quick-ped-tex', 'ped_max_texture_quality', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-veh-tex">${esc(trExact(definitions.get('vehicle_max_texture_quality')?.label ?? 'Vehicle texture limit'))}</label>
                ${renderChoiceSelectHtml('quick-veh-tex', 'vehicle_max_texture_quality', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-hair-budget">${esc(trExact(definitions.get('hair_gpu_memory_budget')?.label ?? 'Hair memory budget'))}</label>
                ${renderChoiceSelectHtml('quick-hair-budget', 'hair_gpu_memory_budget', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-dec-shift">${esc(trExact(definitions.get('decoration_resolution_shift')?.label ?? 'Decoration texture shift'))}</label>
                ${renderChoiceSelectHtml('quick-dec-shift', 'decoration_resolution_shift', ['0', '1', '2', '3'])}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-tex-upgrades">${esc(trExact(definitions.get('max_tex_upgrades_per_frame')?.label ?? 'Texture upgrades a frame'))}</label>
                ${renderChoiceSelectHtml('quick-tex-upgrades', 'max_tex_upgrades_per_frame', ['1', '2', '5', '10', '20', '40'])}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-small-cull">${esc(trExact(definitions.get('small_cull_threshold')?.label ?? 'Small object cull size'))}</label>
                ${renderChoiceSelectHtml('quick-small-cull', 'small_cull_threshold', ['0', '0.5', '1', '2', '4'])}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-ped-prop-tex">${esc(trExact(definitions.get('ped_prop_max_texture_quality')?.label ?? 'People props texture limit'))}</label>
                ${renderChoiceSelectHtml('quick-ped-prop-tex', 'ped_prop_max_texture_quality', qualityChoices)}
              </div>
              <div class="quick-modal-tile">
                <label class="quick-tile-label" for="quick-decal-quality">${esc(trExact(definitions.get('decal_quality')?.label ?? 'Decal quality'))}</label>
                ${renderChoiceSelectHtml('quick-decal-quality', 'decal_quality', qualityChoices)}
              </div>
            </div>
          </div>

          <div class="quick-modal-section">
            <div class="quick-modal-section-title">${esc(t('quickModal.sectionSystem'))}</div>
            <div class="quick-modal-grid">
              <div class="quick-modal-tile">
                <span class="quick-tile-label">${esc(trExact(definitions.get('async_compute_enabled')?.label ?? 'Asynchronous compute'))}</span>
                ${renderSegmentedHtml('setting', 'async_compute_enabled', settingValue('async_compute_enabled'), [
                  { value: 'default', label: t('settings.auto') },
                  { value: 'off', label: t('settings.off') },
                  { value: 'on', label: t('settings.on') },
                ])}
                <span class="quick-tile-hint">${esc(t('quickModal.asyncHint'))}</span>
              </div>
              <div class="quick-modal-tile is-dimmed is-engine-held">
                <span class="quick-tile-label">${esc(trExact(definitions.get('vrs_enabled')?.label ?? 'Variable-rate shading'))}</span>
                ${renderSegmentedHtml('setting', 'vrs_enabled', 'off', [
                  { value: 'off', label: t('settings.off') },
                  { value: 'on', label: t('settings.on') },
                ], true)}
                <span class="quick-tile-hint">${esc(t('quickModal.vrsHeldHint'))}</span>
              </div>
            </div>
          </div>

          <div class="quick-modal-section">
            <div class="quick-modal-section-title">${esc(t('quickModal.groupPostfx'))}</div>
            <div class="quick-modal-grid is-3col">
              ${postfxFields.map(key => renderQuickToggleTile(key, key)).join('')}
            </div>
          </div>
        </div>
        <footer class="quick-modal-foot">
          <button type="button" class="btn sm ghost" id="quick-modal-reset-btn" data-action="reset-quick-tier">
            ${icons.revert}<span>${esc(t('quickModal.resetToCardTier', { card: cardLabel, tier: tierLabel }))}</span>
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

function formatGbShort(bytes: number): string {
  const gb = Math.max(0, bytes) / 1073741824
  return `${gb.toFixed(1)} GB`
}

function activeUpdateSpace(): SpacePreflight | null {
  return updateSpaceCheck ?? updateInfo?.spaceCheck ?? null
}

function renderReleaseNotesModal(): string {
  if (!updateInfo) return ''
  const sizeText = updateInfo.assetSize ? ` · ${formatBytes(updateInfo.assetSize)}` : ''
  const space = activeUpdateSpace()
  const spaceBlocked = Boolean(space && !space.ok)
  const rebarBlocked = isRebarBlocked()
  const isDevOff = isRebarDevModeNeeded(rebarStatus)
  const busy = isBusyProcess() || runtimeBusy || updateInstalling || checkingUpdateSpace || spaceBlocked || rebarBlocked
  const notesText = updateInfo.notes?.trim() || t('updates.releaseNotesEmpty')
  const rebarBoxHtml = rebarBlocked && rebarStatus ? renderRebarEligibilityBox(rebarStatus) : ''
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
        ${rebarBoxHtml}
        ${spaceBoxHtml}
        <div class="port-release-notes-box">${esc(notesText)}</div>
        <div class="port-modal-actions">
          <button type="button" class="btn" data-action="close-release-notes">${esc(t('updates.releaseNotesLater'))}</button>
          ${
            rebarBlocked
              ? isDevOff
                ? `<button type="button" class="btn primary" data-action="auto-enable-rebar"${rebarAutoEnabling ? ' disabled' : ''}>${esc(rebarAutoEnabling ? t('rebar.autoEnableBusy') : t('rebar.autoEnableBtn'))}</button>
                   <button type="button" class="btn" data-action="recheck-rebar"${rebarAutoEnabling ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('actions.recheck'))}</span></button>
                   <button type="button" class="btn" data-action="open-v084-modal"${rebarAutoEnabling ? ' disabled' : ''}>${esc(t('rebar.switchCompatBtn'))}</button>`
                : `<button type="button" class="btn primary" data-action="open-v084-modal">${esc(t('rebar.switchCompatBtn'))}</button>`
              : `<button type="button" class="btn" data-action="recheck-update-space"${checkingUpdateSpace || updateInstalling ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('updates.checkSpaceAgain'))}</span></button>`
          }
          <button type="button" class="btn primary" id="release-notes-proceed-btn" data-action="confirm-install-update"${busy ? ' disabled' : ''}>
            ${esc(t('updates.releaseNotesProceed'))}
          </button>
        </div>
      </section>
    </div>`
}

function renderV084SwitchModal(): string {
  const isOffline = Boolean(
    previousUpdateStatus?.available && previousUpdateStatus.switchMode === 'offline_rollback',
  )
  const body = isOffline
    ? t('updates.v084ModalBodyOffline')
    : t('updates.v084ModalBodyOnline')
  const busy = previousRollbackBusy || isBusyProcess() || runtimeBusy || updateInstalling
  const p = updateProgress
  const hasTotal = p?.total != null && p.total > 0
  const pct = hasTotal ? Math.min(100, Math.round((p!.bytes / p!.total!) * 100)) : 35
  const progressMsg = p?.message ? trExact(p.message) : t('updates.v084Switching')
  const progressHtml = previousRollbackBusy
    ? `<div class="v084-progress-meta">
         <small>${esc(progressMsg)}${hasTotal ? ` (${pct}%)` : ''}</small>
       </div>
       <div class="v084-progress-slot" role="progressbar" aria-valuemin="0" aria-valuemax="100"${hasTotal ? ` aria-valuenow="${pct}"` : ''}>
         <div style="width:${pct}%"></div>
       </div>`
    : ''
  return `
    <div id="v084-switch-modal" role="dialog" aria-modal="true" aria-labelledby="v084-modal-title">
      <div class="v084-modal-card">
        <header class="quick-modal-head">
          <div class="quick-modal-head-copy">
            <h2 class="quick-modal-title" id="v084-modal-title">${esc(t('updates.v084ModalTitle'))}</h2>
          </div>
          <button type="button" class="btn sm icon-only ghost" id="v084-modal-close" data-action="close-v084-modal" aria-label="${esc(t('updates.v084ModalCancel'))}"${previousRollbackBusy ? ' disabled' : ''}>
            ${icons.close}
          </button>
        </header>
        <p class="setting-desc">${esc(body)}</p>
        <div class="v084-save-callout" role="note">${esc(t('updates.savesProtectedPill'))}</div>
        ${progressHtml}
        <div class="port-modal-actions">
          <button type="button" class="btn" data-action="close-v084-modal"${previousRollbackBusy ? ' disabled' : ''}>${esc(t('updates.v084ModalCancel'))}</button>
          <button type="button" class="btn primary" id="v084-modal-confirm-btn" data-action="confirm-v084-switch"${busy ? ' disabled' : ''}>
            ${esc(previousRollbackBusy ? t('updates.v084Switching') : t('updates.v084ModalConfirm'))}
          </button>
        </div>
      </div>
    </div>`
}

function syncQuickModal(preserveFocus = false): void {
  const root = el('modal-root')
  if (!root) return

  if (v084ModalOpen) {
    root.hidden = false
    root.innerHTML = renderV084SwitchModal()
    if (!preserveFocus) el('v084-modal-confirm-btn')?.focus({ preventScroll: true })
    return
  }

  if (rebootModalOpen) {
    root.hidden = false
    root.innerHTML = renderRebootGuardModal()
    if (!preserveFocus) el('reboot-modal-restart-btn')?.focus({ preventScroll: true })
    return
  }

  if (rebarModalOpen && rebarStatus) {
    root.hidden = false
    root.innerHTML = renderRebarEligibilityModal()
    if (!preserveFocus) el('rebar-modal-close')?.focus({ preventScroll: true })
    return
  }

  if (saveDialogMode) {
    root.hidden = false
    root.innerHTML = renderSaveProfileDialog(saveDialogMode, saveProfilesBusy)
    const dialog = root.querySelector<HTMLDialogElement>('#save-profile-dialog')
    if (dialog && !dialog.open) {
      dialog.showModal()
      dialog.addEventListener(
        'close',
        () => {
          const returnValue = dialog.returnValue
          dialog.returnValue = ''
          const activeMode = saveDialogMode
          if (!activeMode) return
          if (returnValue === 'confirm') {
            void handleSaveDialogConfirm(activeMode)
          } else {
            saveDialogMode = null
            syncQuickModal()
          }
        },
        { once: true },
      )
    }
    return
  }

  if (releaseNotesModalOpen && updateInfo?.updateAvailable) {
    root.hidden = false
    root.innerHTML = renderReleaseNotesModal()
    if (!preserveFocus) el('release-notes-proceed-btn')?.focus({ preventScroll: true })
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
  const bodyScrollTop = root.querySelector<HTMLElement>('.quick-modal-body')?.scrollTop ?? 0
  const activeEl = preserveFocus ? document.activeElement : null
  const activeId = activeEl instanceof HTMLElement ? activeEl.id : ''
  const activeSegKind = activeEl instanceof HTMLElement ? activeEl.dataset.segKind : undefined
  const activeSegKey = activeEl instanceof HTMLElement ? activeEl.dataset.segKey : undefined
  const activeSegValue = activeEl instanceof HTMLElement ? activeEl.dataset.segValue : undefined

  root.hidden = false
  root.innerHTML = renderQuickSettingsModal()

  const nextBody = root.querySelector<HTMLElement>('.quick-modal-body')
  if (nextBody) {
    nextBody.scrollTop = bodyScrollTop
    requestAnimationFrame(() => {
      if (nextBody.isConnected) nextBody.scrollTop = bodyScrollTop
    })
  }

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
  const isPlaying = !!process?.active && process.kind === 'play' && !nativeProgress
  const btnDisabled = isPlaying ? !gate.canStopActive : !gate.canLaunchPlay
  lastRenderedGateReason = gate.reason
  const spaceSig = `${nativeState?.lacksRoom ? '0' : '1'}:${nativeState?.freeBytes ?? ''}:${nativeState?.stage ?? ''}:${nativeState?.made ? '1' : '0'}`
  const progSig = nativeProgress ? `${nativeProgress.phase}:${nativeProgress.begins ? '1' : '0'}` : 'none'
  const classicSig = `${dualEngineStatus?.activeEngine ?? ''}:${dualEngineStatus?.classicReady ? '1' : '0'}:${dualEngineStatus?.classicDiskHeadroomOk ? '1' : '0'}:${classicPrepBusy ? '1' : '0'}:${classicPrepCanceling ? '1' : '0'}`
  const stateSig = `${gate.reason}|${ready ? '1' : '0'}|${areRuntimesReady() ? '1' : '0'}|${isPlaying ? '1' : '0'}|${nativeCanceling ? '1' : '0'}|${nativeStateRefreshing ? '1' : '0'}|${progSig}|${spaceSig}|${classicSig}`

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
            ${renderDualEngineBadgeHtml()}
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

function renderHomeEditionsStrip(): string {
  return `
    <section class="home-editions-strip" id="home-editions-strip" aria-label="${esc(t('play.editionsTitle'))}">
      <div class="home-edition-card">
        <div class="home-edition-copy">
          <label class="home-edition-label" for="home-ultimate-edition">${esc(trExact('Ultimate Edition'))}</label>
          <span class="home-edition-desc">${esc(t('play.ultimateDesc'))}</span>
        </div>
        <label class="switch">
          <input id="home-ultimate-edition" type="checkbox" data-option="ultimateEdition"${config.launch.ultimateEdition ? ' checked' : ''}>
          <span class="switch-track"></span>
        </label>
      </div>
      <div class="home-edition-card">
        <div class="home-edition-copy">
          <label class="home-edition-label" for="home-vice-city-pack">${esc(trExact('Vice City Pack'))}</label>
          <span class="home-edition-desc">${esc(t('play.viceCityDesc'))}</span>
        </div>
        <label class="switch">
          <input id="home-vice-city-pack" type="checkbox" data-option="viceCityPack"${config.launch.viceCityPack ? ' checked' : ''}>
          <span class="switch-track"></span>
        </label>
      </div>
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

  const profileLocked = isBusyProcess() || Boolean(nativeProgress)

  return `
    <div class="play-stack">
      ${renderAutoPrepBanner()}
      ${renderGameUpdateBanner()}
      ${renderDualEngineBannersHtml()}
      ${renderHeroPlayCard()}
      ${renderHomeV084Section()}
      ${renderSavePickerStrip({
        profiles: saveProfiles,
        loading: saveProfilesLoading,
        busy: saveProfilesBusy,
        locked: profileLocked,
      })}
      <div class="home-fix-slot" id="home-fix-slot">${renderHomePcFixAlert()}</div>
      ${renderHomeQuickStrip()}
      ${renderHomeEditionsStrip()}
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

  if (
    !isRes &&
    (def.key === 'upscaler_sharpening' ||
      def.key === 'gamma' ||
      def.key === 'first_person_fov' ||
      def.key === 'color_temperature' ||
      def.key === 'nr_color_tone' ||
      hdrSliderFields.includes(def.key))
  ) {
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
  } else if (isRes) {
    cellClass += ' wide'
    controlHtml = renderResolutionSelectHtml(id, dim.disabled)
  } else if (def.key === 'upscaler_mode') {
    cellClass += ' wide'
    controlHtml = renderUpscalerModeSelectHtml(id, dim.disabled)
  } else {
    cellClass += ' wide'
    const defaultLabel = def.defaultDetail
      ? `${t('settings.auto')} (${formatChoiceLabel(def.defaultDetail)})`
      : t('settings.auto')
    const opts: [string, string][] = [
      ['default', defaultLabel],
      ...choicesFor(def.key, def.choices).map(choice => [choice, formatChoiceLabel(choice)] as [string, string]),
    ]
    controlHtml = `
      <div class="select-wrap">
        <select id="${id}" class="select-native" data-setting="${esc(def.key)}"${dim.disabled ? ' disabled' : ''}>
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
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('brand.engineBadge'))}</span>
            </div>
            <p class="setting-desc">${esc(t('updates.engineV1Desc'))}</p>
          </div>
          <div class="setting-control-cell">
            <span class="tune-gpu-pill">${esc(t('brand.engineBadge'))}</span>
          </div>
        </div>
        ${
          previousUpdateStatus?.available
            ? `<div class="setting-row">
                <div class="setting-info">
                  <div class="setting-label-row">
                    <span class="setting-label">${esc(t('updates.previousVersionTitle', { version: previousUpdateStatus.previousVersion }))}</span>
                  </div>
                  <p class="setting-desc">${esc(t('updates.previousVersionDesc', { version: previousUpdateStatus.previousVersion }))}</p>
                </div>
                <div class="setting-control-cell">
                  <button type="button" class="btn sm" data-action="previous-update-rollback"${previousRollbackBusy || isBusyProcess() || runtimeBusy ? ' disabled' : ''}>
                    ${esc(previousRollbackBusy ? t('updates.titlebarRollbackBusy', { version: previousUpdateStatus.previousVersion }) : t('updates.previousVersionBtn', { version: previousUpdateStatus.previousVersion }))}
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

function renderControlsSubTabs(): string {
  const isKb = controlsSubTab === 'keyboard'
  return `
    <div class="controls-subtabs" role="tablist" aria-label="${esc(t('keybinds.tabsAria'))}">
      <button type="button" id="controls-tab-keyboard" class="controls-subtab" role="tab"
        data-controls-subtab="keyboard" aria-selected="${isKb}" tabindex="${isKb ? '0' : '-1'}">
        <span class="controls-subtab-icon" aria-hidden="true">${icons.keyboard}</span>
        <span>${esc(t('keybinds.tabKeyboardMouse'))}</span>
      </button>
      <button type="button" id="controls-tab-controller" class="controls-subtab" role="tab"
        data-controls-subtab="controller" aria-selected="${!isKb}" tabindex="${!isKb ? '0' : '-1'}">
        <span class="controls-subtab-icon" aria-hidden="true">${icons.gamepad}</span>
        <span>${esc(t('keybinds.tabController'))}</span>
      </button>
    </div>`
}

function renderJfNativeControlsCard(): string {
  const active = Boolean(config.launch.keyboardMouse)
  const badgeClass = active ? 'jf-status-pill is-active' : 'jf-status-pill is-paused'
  const badgeText = active ? t('keybinds.jfStatusActive') : t('keybinds.jfStatusPaused')
  return `
    <section class="jf-native-hero${active ? '' : ' is-paused'}" id="jf-native-controls-card" aria-label="${esc(t('keybinds.jfCardTitle'))}">
      <div class="jf-native-head">
        <div class="jf-native-title-wrap">
          <strong class="jf-native-title">${esc(t('keybinds.jfCardTitle'))}</strong>
          <span class="${badgeClass}" id="jf-native-status-pill">
            <span class="dot ${active ? 'ok' : 'warn'}"></span>
            <span>${esc(badgeText)}</span>
          </span>
        </div>
        <div class="kb-toolbar-actions">
          <button type="button" class="btn sm primary" data-action="open-native-controls-dir">
            ${icons.folder}<span>${esc(t('keybinds.jfOpenFolderBtn'))}</span>
          </button>
          <button type="button" class="btn sm" data-action="restore-classic-keybinds" title="${esc(t('keybinds.restoreClassicTip'))}">
            ${icons.revert}<span>${esc(t('keybinds.restoreClassicBtn'))}</span>
          </button>
        </div>
      </div>
      <p class="jf-native-desc">${esc(t('keybinds.jfCardDesc'))} ${esc(t('keybinds.jfAlwaysOnHint'))}</p>
      <div class="jf-native-coexist" aria-label="${esc(t('keybinds.controllerSectionShortcuts'))}">
        <span class="jf-hotkey-chip"><kbd>F5</kbd> ${esc(t('keybinds.shortcutJfLabel'))}</span>
        <span class="jf-hotkey-chip"><kbd>F4</kbd> MangoMenu</span>
        <span class="jf-hotkey-chip"><kbd>Insert</kbd> Vise Menu</span>
        <span class="jf-hotkey-chip"><kbd>F9</kbd> HUD</span>
        <span class="jf-hotkey-chip"><kbd>F10</kbd> DukkanGames</span>
      </div>
    </section>`
}

function renderControllerTabPanel(): string {
  const currentPrompt: PromptStyle = bindingsState?.prompts ?? 'auto'
  return `
    <div class="controls-tabpanel" role="tabpanel" id="controls-panel-controller" aria-labelledby="controls-tab-controller">
      ${renderSectionJumpBar([
        { target: 'ctrl-sec-general', label: t('keybinds.jumpCtrlGeneral') },
        { target: 'ctrl-sec-dualsense', label: t('keybinds.jumpCtrlDualSense') },
        { target: 'ctrl-sec-audio', label: t('keybinds.jumpCtrlAudio') },
        { target: 'ctrl-sec-other', label: t('keybinds.jumpCtrlOther') },
      ])}

      <div class="adv-section" id="ctrl-sec-general">
        <h3 class="adv-section-title">${esc(t('keybinds.controllerSectionGeneral'))}</h3>
        <div class="flat-rows">
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label-row"><span class="setting-label">${esc(t('keybinds.prompts'))}</span></div>
              <p class="setting-desc">${esc(t('keybinds.promptsDesc'))}</p>
            </div>
            <div class="setting-control-cell">
              <div class="segmented" role="group" aria-label="${esc(t('keybinds.prompts'))}">${promptStyleOptions
                .map(
                  opt =>
                    `<button type="button" class="seg-btn" data-kb-prompts="${esc(opt.value)}" aria-pressed="${currentPrompt === opt.value}">${esc(trExact(opt.label))}</button>`,
                )
                .join('')}</div>
            </div>
          </div>
          ${renderFieldByKey('dsInput')}
        </div>
      </div>

      <div class="adv-section" id="ctrl-sec-dualsense">
        <h3 class="adv-section-title">${esc(t('keybinds.controllerSectionDualSense'))}</h3>
        <div class="flat-rows">
          ${(['dsTriggers', 'dsTriggerStrength', 'dsLightbar', 'dsPs5Feel'] as const).map(renderFieldByKey).join('')}
        </div>
      </div>

      <div class="adv-section" id="ctrl-sec-audio">
        <h3 class="adv-section-title">${esc(t('keybinds.controllerSectionAudio'))}</h3>
        <div class="flat-rows">
          ${(['dsHaptics', 'dsHapticsGainDb', 'dsSpeaker', 'dsSpeakerGainDb', 'dsPoliceRadio', 'dsHapticsLog'] as const).map(renderFieldByKey).join('')}
        </div>
      </div>

      <div class="adv-section" id="ctrl-sec-other">
        <h3 class="adv-section-title">${esc(t('keybinds.controllerSectionOther'))}</h3>
        <div class="flat-rows">
          ${renderFieldByKey('xboxLed')}
        </div>
      </div>

      <div class="adv-section" id="ctrl-sec-shortcuts">
        <h3 class="adv-section-title">${esc(t('keybinds.controllerSectionShortcuts'))}</h3>
        <p class="ctrl-shortcuts-sub">${esc(t('keybinds.controllerShortcutsDesc'))}</p>
        <div class="ctrl-shortcuts-grid">
          <div class="ctrl-shortcut-card">
            <strong>${esc(t('keybinds.shortcutMangoLabel'))}</strong>
            <span>${esc(t('keybinds.shortcutMangoCombo'))}</span>
          </div>
          <div class="ctrl-shortcut-card">
            <strong>${esc(t('keybinds.shortcutViseLabel'))}</strong>
            <span>${esc(t('keybinds.shortcutViseCombo'))}</span>
          </div>
          <div class="ctrl-shortcut-card">
            <strong>${esc(t('keybinds.shortcutJfLabel'))}</strong>
            <span>${esc(t('keybinds.shortcutJfCombo'))}</span>
          </div>
          <div class="ctrl-shortcut-card">
            <strong>${esc(t('keybinds.shortcutOverlayLabel'))}</strong>
            <span>${esc(t('keybinds.shortcutOverlayCombo'))}</span>
          </div>
        </div>
      </div>
    </div>`
}

function renderKeybindsTab(): string {
  // Always keep JF PC Native Controls enabled when Keyboard & Mouse is active
  if (config.launch.keyboardMouse && config.launch.pcControlsMode !== 'jf_native') {
    config.launch.pcControlsMode = 'jf_native'
    void saveConfig()
  }

  const tabsHtml = renderControlsSubTabs()
  if (controlsSubTab === 'controller') {
    return `${tabsHtml}${renderControllerTabPanel()}`
  }

  const kbEnabled = Boolean(config.launch.keyboardMouse)
  const kbTopHtml = `
    ${renderJfNativeControlsCard()}
    <div class="adv-section" id="kb-sec-input">
      <h3 class="adv-section-title">${esc(t('keybinds.kbInputSection'))}</h3>
      <div class="flat-rows">${renderFieldByKey('keyboardMouse')}</div>
    </div>
    ${
      kbEnabled
        ? ''
        : `<div class="callout" role="note" id="kb-disabled-callout">
             <div class="callout-body">
               <span class="callout-icon">${icons.info}</span>
               <span class="callout-text">${esc(t('keybinds.kbDisabledNote'))}</span>
             </div>
           </div>`
    }`

  if (bindingsLoading && !bindingsState) {
    return `${tabsHtml}<div class="controls-tabpanel" role="tabpanel" id="controls-panel-keyboard" aria-labelledby="controls-tab-keyboard">${kbTopHtml}<div class="empty-state">${esc(t('keybinds.loading'))}</div></div>`
  }
  if (!bindingsState) {
    return `${tabsHtml}<div class="controls-tabpanel" role="tabpanel" id="controls-panel-keyboard" aria-labelledby="controls-tab-keyboard">${kbTopHtml}<div class="empty-state">${esc(bindingsError || t('keybinds.loadError'))}
      <div style="margin-top:10px"><button type="button" class="btn sm" data-action="reload-bindings">${icons.refresh}<span>${esc(t('actions.retry'))}</span></button></div>
    </div></div>`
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
    ${tabsHtml}
    <div class="controls-tabpanel" role="tabpanel" id="controls-panel-keyboard" aria-labelledby="controls-tab-keyboard">
      ${kbTopHtml}
      ${renderSectionJumpBar([
        { target: 'kb-sec-mouse', label: t('keybinds.sectionMouseAim') },
        { target: 'kb-sec-actions', label: t('settings.jumpActions') },
      ])}
      <div class="kb-toolbar">
        <div class="kb-toolbar-meta">
          <span class="kb-toolbar-path" title="${esc(bindingsPath)}">${esc(bindingsPath || 'bindings.ini')}${bindingsExists ? '' : ` ${t('keybinds.willCreate')}`}</span>
          <span class="kb-toolbar-hint">${esc(t('keybinds.toolbarHint'))}</span>
        </div>
        <div class="kb-toolbar-actions">
          <button type="button" class="btn sm ghost" data-action="reload-bindings" title="${esc(t('actions.reload'))}">
            ${icons.refresh}<span>${esc(t('actions.reload'))}</span>
          </button>
        </div>
      </div>

      <div class="callout" role="note">
        <div class="callout-body">
          <span class="callout-icon">${icons.info}</span>
          <span class="callout-text"><strong>${esc(t('keybinds.calloutTitle'))}</strong> ${esc(t('keybinds.calloutBody'))}</span>
        </div>
      </div>

      <div class="adv-section${kbEnabled ? '' : ' is-dimmed'}" id="kb-sec-mouse">
        <h3 class="adv-section-title">${esc(t('keybinds.sectionMouseAim'))}</h3>
        <div class="flat-rows">
          <div class="setting-row">
            <div class="setting-info">
              <div class="setting-label-row"><label class="setting-label" for="kb-walk-scale">${esc(trExact(walkScaleControl.label))}</label></div>
              <p class="setting-desc">${esc(trExact(walkScaleControl.description))}</p>
            </div>
            <div class="setting-control-cell">
              <div class="kb-sens-control">
                <input id="kb-walk-scale" type="range" class="slider-input" data-kb-range="walkScale" min="0.05" max="1" step="0.05"
                  value="${Math.min(1, Math.max(0.05, b.walkScale ?? 0.4))}" style="--fill:${Math.max(0, Math.min(100, (((b.walkScale ?? 0.4) - 0.05) / 0.95) * 100))}%">
                <input type="number" class="input num" data-kb-num="walkScale" min="0.05" max="1" step="0.05"
                  aria-label="${esc(trExact(walkScaleControl.label))}" value="${Number((b.walkScale ?? 0.4).toFixed(2))}">
              </div>
            </div>
          </div>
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

      <div class="adv-section${kbEnabled ? '' : ' is-dimmed'}" id="kb-sec-actions">
        ${groupsHtml}
      </div>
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
    host.innerHTML = `
      ${renderSectionJumpBar([
        { target: 'gfx-display', label: t('settings.jumpDisplay') },
        { target: 'gfx-postfx', label: t('settings.jumpPostfx') },
        { target: 'gfx-world', label: t('settings.jumpWorld') },
      ])}
      ${renderDriver621FgWarningHtml()}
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

  if (settingsTab === 'hdr') {
    host.innerHTML = `
      <div class="hdr-tab-callout">${esc(t('settings.hdrSubtitle'))}</div>
      <div class="flat-rows">${hdrTabFields.map(renderFieldByKey).join('')}</div>`
    scheduleScrollStepperUpdate()
    return
  }

  if (settingsTab === 'upscaling') {
    host.innerHTML = `
      ${renderDriver621FgWarningHtml()}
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
                <span class="setting-label">${esc(t('shortcuts.sectionTitle'))}</span>
              </div>
              <p class="setting-desc">${esc(t('shortcuts.sectionDesc'))}</p>
            </div>
            <div class="setting-control-cell">
              <button type="button" class="btn sm" data-action="create-desktop-shortcuts">${icons.spark}<span>${esc(t('shortcuts.createBtn'))}</span></button>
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
    ${renderDualEngineAdvancedSection()}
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
    for (const btn of document.querySelectorAll<HTMLElement>('[data-tune-preset]')) {
      btn.setAttribute('aria-pressed', String(btn.dataset.tunePreset === activeTune))
    }
    if (quickModalOpen) syncQuickModal(true)
    return
  }
  if (tab !== 'Settings') return
  const canvas = document.getElementById('canvas')
  const canvasScrollTop = canvas?.scrollTop ?? 0
  const activeEl = document.activeElement
  const activeKey =
    activeEl instanceof HTMLElement
      ? activeEl.id || activeEl.dataset.segKey || activeEl.dataset.option || activeEl.dataset.setting
      : undefined
  const activeSegVal = activeEl instanceof HTMLElement ? activeEl.dataset.segValue : undefined
  drawSettingsTabContent()
  if (canvas) {
    canvas.scrollTop = canvasScrollTop
    requestAnimationFrame(() => {
      if (canvas.isConnected) canvas.scrollTop = canvasScrollTop
    })
  }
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

  if (quickPlayMode) {
    pane.innerHTML = renderQuickPlayView()
    updateChrome()
    return
  }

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
    if (quickPlayMode || tab === 'Play') renderPane()
    else if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
    el<HTMLInputElement>('activation-code-input')?.focus()
    el<HTMLInputElement>('settings-activation-code-input')?.focus()
    return
  }

  activationSubmitting = true
  activationResultMsg = ''
  activationResultError = false
  activationWhatsappPrefix = null
  if (quickPlayMode || tab === 'Play') renderPane()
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
      if (quickPlayMode || tab === 'Play') renderPane()
      else if (tab === 'Settings' && settingsTab === 'game') drawSettingsTabContent()
      else updateChrome()
      void refreshNativeState()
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
    if (quickPlayMode || tab === 'Play') renderPane()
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
        if (quickPlayMode || tab === 'Play') renderPane()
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
  if ((quickPlayMode || tab === 'Play') && (wasReady !== ready || !ready)) {
    renderPane()
  } else if (quickPlayMode || tab === 'Play') {
    if (!quickPlayMode) updateFactsBar()
    updateChrome()
  } else if (tab === 'Settings' && (settingsTab === 'game' || settingsTab === 'advanced')) {
    drawSettingsTabContent()
    updateChrome()
  } else {
    updateChrome()
  }
  if (ready && wasReady !== ready) {
    void refreshNativeState()
    void refreshSaveProfiles()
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
      settingsRequest++
      values = {}
      await refreshSettings()
      void refreshSaveProfiles()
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
      void refreshRuntimes(tab === 'Runtimes').then(async () => {
        if (!autoRuntimeAttempted && corePackages().some(p => p.status !== 'Verified')) {
          autoRuntimeAttempted = true
          await ensureAllRuntimesInstalled({ silent: true })
        }
      })
      void refreshArabicMod()
      void refreshMfgStatus()
      if (tab === 'Mods') void modsController?.refresh()
    }
    if (key === 'modsDir') {
      void refreshArabicMod()
      if (tab === 'Mods') void modsController?.refresh()
    }
    if (tab === 'Settings') drawSettingsTabContent()
    await refreshReady()
    if (key !== 'bindings' && ready) {
      await refreshNativeState()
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
  'beer_rr',
  'bvh_quality',
  'color_temperature',
  'crowd_density',
  'damage_models_enabled',
  'decal_quality',
  'decoration_resolution_shift',
  'deepsurface_quality',
  'depth_of_field',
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
  'hdr_brightness_multiplier',
  'hdr_peak_nits',
  'heat_haze',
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
  'neural_rendering',
  'neural_rendering_scale',
  'nr_color_tone',
  'nr_passes',
  'particle_quality',
  'ped_max_texture_quality',
  'ped_prop_max_texture_quality',
  'pom_quality',
  'ray_reconstruction',
  'reflection_quality',
  'reflex',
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

const hardwareProfileCache = new Map<string, HardwareProfile>()

function applyClassicFallbackOverrides(
  profile: HardwareProfile,
  normalizedMode: TuneCardId,
  effectiveVariant: VramTierStyle,
  isRtx: boolean,
  is40Or50: boolean,
  isAmd: boolean,
  isIntel: boolean,
  vramGb: number,
  capTexUp: (raw: string) => string,
): HardwareProfile {
  const gs: Values = { ...profile.gameSettings }
  gs.beer_rr = 'off'
  const fgGen = isRtx && is40Or50 ? 'dlss' : isRtx || isIntel ? 'xess' : isAmd ? 'fsr' : 'default'
  const fgMult =
    profile.frameGeneration === 'off' || fgGen === 'default' ? 'off' : '2x'
  gs.frame_generation = fgMult
  gs.frame_generator = fgMult === 'off' ? 'default' : fgGen

  let next = {
    ...profile,
    useMfgUnlocker: false,
    dlssInt8: 'off',
    frameGeneration: fgMult,
    frameGenerator: fgMult === 'off' ? 'default' : fgGen,
    gameSettings: gs,
  }

  if (normalizedMode === '6gb-vram') {
    gs.max_tex_upgrades_per_frame = '1'
    gs.texture_streaming_quality = 'low'
    gs.decoration_resolution_shift = effectiveVariant === 'performance' ? '3' : '2'
    gs.ssro_sample_count = '1'
    gs.bvh_quality = 'low'
    gs.volumetrics_lighting_quality = 'low'
  } else if (normalizedMode === '8gb-vram') {
    next = { ...next, console: 'series-s' }
    gs.max_tex_upgrades_per_frame = capTexUp('2')
    gs.texture_streaming_quality =
      effectiveVariant === 'performance' ? 'low' : 'medium'
    gs.ray_reconstruction = 'off'
    gs.beer_rr = 'off'
  } else if (normalizedMode === '10gb-vram') {
    next = { ...next, console: 'series-s' }
    gs.max_tex_upgrades_per_frame = capTexUp(
      effectiveVariant === 'performance' || effectiveVariant === 'balanced' ? '2' : '5',
    )
    gs.texture_streaming_quality = 'medium'
    gs.ray_reconstruction = 'off'
    gs.beer_rr = 'off'
  } else if (normalizedMode === '12gb-vram') {
    next = { ...next, console: 'series-x' }
    gs.max_tex_upgrades_per_frame = capTexUp('5')
    gs.texture_streaming_quality = vramGb >= 14 ? 'high' : 'medium'
  }
  return next
}

function fallbackHardwareProfile(
  normalizedMode: TuneCardId,
  variant?: VramTierStyle,
  engine: 'native' | 'classic' = activePresetEngine(),
): HardwareProfile {
  const nativeProfile = fallbackNativeHardwareProfile(normalizedMode, variant)
  if (engine !== 'classic') return nativeProfile
  const vramGb = (hardware?.vramBytes ?? 0) / 2 ** 30
  const cores = hardware?.logicalCores ?? 12
  const cpuLower = (hardware?.cpu ?? '').toLowerCase()
  const isX3d = cpuLower.includes('x3d')
  const cpuTier: HardwareProfile['cpuTier'] =
    cores >= 20 || isX3d ? 'high' : cores > 0 && cores <= 8 ? 'low' : 'mid'
  const capTexUp = (raw: string) =>
    cpuTier === 'low' && ['5', '10', '20', '40'].includes(raw) ? '2' : raw
  const gpuLower = (hardware?.gpu ?? '').toLowerCase()
  const is50 = /rtx\s*50|blackwell|rtx\s*pro\s*(?:6000|5000|4500|4000|2000)/i.test(gpuLower)
  const is40 = !is50 && /rtx\s*40|\bada\b|\bl40s?\b/i.test(gpuLower)
  const isRtx = is50 || is40 || gpuLower.includes('rtx')
  const isAmd = !isRtx && /amd|radeon/i.test(gpuLower)
  const isIntel = !isRtx && !isAmd && /intel|arc/i.test(gpuLower)
  const effectiveVariant: VramTierStyle =
    variant === 'performance' || variant === 'balanced' || variant === 'quality' || variant === 'ultra'
      ? variant
      : 'balanced'
  return applyClassicFallbackOverrides(
    nativeProfile,
    normalizedMode,
    effectiveVariant,
    isRtx,
    is40 || is50,
    isAmd,
    isIntel,
    vramGb,
    capTexUp,
  )
}

function fallbackNativeHardwareProfile(
  normalizedMode: TuneCardId,
  variant?: VramTierStyle,
): HardwareProfile {
  const vramGb = (hardware?.vramBytes ?? 0) / 2 ** 30
  const cores = hardware?.logicalCores ?? 12
  const cpuLower = (hardware?.cpu ?? '').toLowerCase()
  const isX3d = cpuLower.includes('x3d')
  const cpuTier: HardwareProfile['cpuTier'] =
    cores >= 20 || isX3d ? 'high' : cores > 0 && cores <= 8 ? 'low' : 'mid'
  const cpuCapDraw = cpuTier === 'low' ? 50 : cpuTier === 'mid' ? 80 : 100
  const cpuCapDensity = cpuTier === 'low' ? 40 : cpuTier === 'mid' ? 65 : 100
  const capPct = (ceiling: number, cap: number) => {
    const eff = Math.min(ceiling, cap)
    return eff >= 100 ? 'default' : `${eff}%`
  }
  const capTexUp = (raw: string) =>
    cpuTier === 'low' && ['5', '10', '20', '40'].includes(raw) ? '2' : raw
  const gpuLower = (hardware?.gpu ?? '').toLowerCase()
  const is50 = /rtx\s*50|blackwell|rtx\s*pro\s*(?:6000|5000|4500|4000|2000)/i.test(gpuLower)
  const is40 = !is50 && /rtx\s*40|\bada\b|\bl40s?\b/i.test(gpuLower)
  const isRtx = is50 || is40 || gpuLower.includes('rtx')
  const isAmd = !isRtx && /amd|radeon/i.test(gpuLower)
  const isIntel = !isRtx && !isAmd && /intel|arc/i.test(gpuLower)
  const tier = is50 ? 'rtx50' : is40 ? 'rtx40' : isRtx ? 'rtx2030' : 'fallback'
  const baseUpscaler = isRtx ? 'dlss' : isAmd ? 'fsr' : isIntel ? 'xess' : 'default'
  const baseReflex = isRtx ? 'on' : 'off'
  const baseDlssPreset = isRtx ? (is50 || is40 ? 'L' : 'K') : 'default'
  const dlssForTier = (isPerfTier: boolean, is12gb: boolean) =>
    !isRtx ? 'default' : isPerfTier || is12gb ? baseDlssPreset : 'L'
  const effectiveVariant: VramTierStyle =
    variant === 'performance' || variant === 'balanced' || variant === 'quality' || variant === 'ultra'
      ? variant
      : 'balanced'
  const resolveVramFg = (mult: string, useDlssFg: boolean): { frameGen: string; frameGenKind: string; dlssInt8: string } => {
    if (isRtx) {
      if (useDlssFg && (is40 || is50)) return { frameGen: mult, frameGenKind: 'dlss', dlssInt8: 'off' }
      return {
        frameGen: '2x',
        frameGenKind: 'xess',
        dlssInt8: !is40 && !is50 ? 'l-int8' : 'off',
      }
    }
    if (isIntel) return { frameGen: '2x', frameGenKind: 'xess', dlssInt8: 'off' }
    if (isAmd) return { frameGen: '2x', frameGenKind: 'fsr', dlssInt8: 'off' }
    return { frameGen: 'off', frameGenKind: 'default', dlssInt8: 'off' }
  }

  const maxW = hardware?.monitorMaxWidth ?? 0
  const maxH = hardware?.monitorMaxHeight ?? 0
  const monitorRes = maxW >= 2560 && maxH >= 1440 ? '2560x1440' : '1920x1080'

  if (normalizedMode === '6gb-vram') {
    const isPerf = effectiveVariant === 'performance'
    const isQual = effectiveVariant === 'quality'
    const isUltra = effectiveVariant === 'ultra'
    const frameRate = isPerf ? '40' : '30'
    const texture = isPerf || (!isQual && !isUltra) ? '2 levels down' : '1 level down'
    const upscalerMode = isPerf ? 'performance' : isUltra ? 'quality' : 'balanced'
    const dCap = isPerf ? 40 : isUltra ? 60 : 50
    const denCap = isPerf ? 25 : isUltra ? 50 : 40
    const smallCull = isUltra ? '2' : '4'
    const maxTexUp = capTexUp(isPerf ? '1' : '2')
    const decShift = isPerf ? '3' : '2'
    const pedT = isQual || isUltra ? 'medium' : 'low'
    const pedPropT = isUltra ? 'medium' : 'low'
    const vehT = isPerf ? 'low' : isUltra ? 'high' : 'medium'
    const partQ = isPerf ? 'low' : 'medium'
    const bvhQ = isUltra ? 'medium' : 'low'
    const decalQ = isPerf ? 'low' : 'medium'
    const grassSh = isUltra ? 'medium' : 'low'
    const sunShadows = isQual || isUltra
    const ssro = isUltra ? '2' : '1'
    const texStream = 'low'
    const dlssPreset = dlssForTier(isPerf, false)
    const drawScale = capPct(dCap, cpuCapDraw)
    const density = capPct(denCap, cpuCapDensity)
    const fgMult = isPerf && (is40 || is50) ? '3x' : isQual ? '2x' : is50 ? '3x' : '2x'
    const { frameGen, frameGenKind, dlssInt8 } = resolveVramFg(fgMult, is40 || is50)
    const baseGs: Values = {
      display_mode: 'borderless',
      hdr: 'off',
      frame_rate: frameRate,
      motion_blur: 'off',
      depth_of_field: 'off',
      heat_haze: 'off',
      vrs_enabled: 'off',
      ray_reconstruction: 'off',
      beer_rr: 'off',
      async_compute_enabled: 'off',
      draw_scale: drawScale,
      crowd_density: density,
      traffic_density: density,
      texture_detail: texture,
      reflex: baseReflex,
      upscaler_sharpener: 'rcas',
      upscaler_sharpening: '0.3',
      small_cull_threshold: smallCull,
      max_tex_upgrades_per_frame: maxTexUp,
      bvh_quality: bvhQ,
      decal_quality: decalQ,
      particle_quality: partQ,
      decoration_resolution_shift: decShift,
      hair_gpu_memory_budget: 'low',
      ped_max_texture_quality: pedT,
      ped_prop_max_texture_quality: pedPropT,
      vehicle_max_texture_quality: vehT,
      volumetrics_lighting_quality: 'low',
      shadow_grass_shadows: grassSh,
      shadow_long_shadows: sunShadows ? 'on' : 'off',
      shadow_particle_shadows: 'off',
      ssro_sample_count: ssro,
      texture_streaming_quality: texStream,
    }
    if (sunShadows) {
      baseGs.directional_shadow_quality = 'high'
      baseGs.shadow_soft_shadows = 'low'
      baseGs.directional_screen_space_shadow_quality = '3'
      baseGs.rt_directional_shadows = 'low'
    }
    if (baseUpscaler !== 'default') {
      baseGs.upscaler = baseUpscaler
      baseGs.upscaler_mode = upscalerMode
    }
    if (frameGenKind !== 'default') {
      baseGs.frame_generation = frameGen
      baseGs.frame_generator = frameGenKind
    } else {
      baseGs.frame_generation = 'off'
    }
    if (isRtx) baseGs.dlss_preset = dlssPreset.toLowerCase()
    return {
      tier,
      cpuTier,
      cpuTuned: cpuCapDraw < dCap || cpuCapDensity < denCap,
      isRtx,
      supportsMfgSelector: true,
      console: 'series-s',
      resolution: '1920x1080',
      ultrawide: false,
      texture,
      upscaler: baseUpscaler,
      upscalerMode: baseUpscaler !== 'default' ? upscalerMode : 'default',
      dlssPreset,
      dlssInt8,
      frameGeneration: frameGen,
      frameGenerator: frameGenKind,
      useMfgUnlocker: true,
      reflex: baseReflex,
      drawScale,
      crowdDensity: density,
      trafficDensity: density,
      smallCullThreshold: smallCull,
      frameRate,
      motionBlur: 'off',
      subrenderWorkers: 0,
      asyncCompute: false,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: '0.3',
      hdr: 'off',
      keptMipsMb: null,
      streamBudget: null,
      gameSettings: baseGs,
    }
  }

  if (normalizedMode === '8gb-vram') {
    const isPerf = effectiveVariant === 'performance'
    const isQual = effectiveVariant === 'quality'
    const isUltra = effectiveVariant === 'ultra'
    const consoleMode = isUltra ? 'series-x' : 'series-s'
    const frameRate = isQual || isUltra ? '30' : '40'
    const texture = isPerf ? '1 level down' : 'default'
    const upscalerMode = isUltra ? 'quality' : effectiveVariant
    const dCap = isPerf ? 50 : isQual ? 80 : isUltra ? 90 : 70
    const denCap = isPerf ? 40 : isQual || isUltra ? 65 : 50
    const smallCull = isPerf ? '4' : isUltra ? 'default' : '2'
    const maxTexUp = capTexUp(isQual || isUltra ? '5' : '2')
    const decShift = isPerf ? '2' : isQual || isUltra ? '0' : '1'
    const hairBudget = isPerf ? 'low' : isQual || isUltra ? 'high' : 'medium'
    const pedT = isPerf ? 'low' : 'high'
    const pedPropT = isPerf ? 'low' : isQual || isUltra ? 'high' : 'medium'
    const vehT = isPerf ? 'medium' : 'high'
    const partQ = isPerf ? 'low' : isQual || isUltra ? 'high' : 'medium'
    const bvhQ = isPerf ? 'low' : isQual || isUltra ? 'high' : 'medium'
    const decalQ = isPerf ? 'low' : 'high'
    const volLQ = isPerf ? 'low' : isQual || isUltra ? 'high' : 'medium'
    const grassSh = isPerf ? 'low' : isQual || isUltra ? 'high' : 'medium'
    const longSh = isPerf ? 'off' : 'on'
    const partSh = isUltra ? 'on' : 'off'
    const ssro = isPerf ? '1' : isQual || isUltra ? '4' : '2'
    const texStream = isPerf ? 'low' : 'medium'
    const dlssPreset = dlssForTier(isPerf, false)
    const fgMult = isPerf ? (is50 ? '4x' : is40 ? '3x' : '2x') : isQual ? (is50 ? '3x' : '2x') : is40 || is50 ? '3x' : '2x'
    const drawScale = capPct(dCap, cpuCapDraw)
    const density = capPct(denCap, cpuCapDensity)
    const { frameGen, frameGenKind, dlssInt8 } = resolveVramFg(fgMult, is40 || is50)
    const baseGs: Values = {
      display_mode: 'borderless',
      hdr: 'off',
      frame_rate: frameRate,
      motion_blur: 'off',
      depth_of_field: 'off',
      heat_haze: 'off',
      vrs_enabled: 'off',
      ray_reconstruction: 'off',
      beer_rr: 'off',
      async_compute_enabled: 'off',
      draw_scale: drawScale,
      crowd_density: density,
      traffic_density: density,
      texture_detail: texture,
      reflex: baseReflex,
      upscaler_sharpener: 'rcas',
      upscaler_sharpening: '0.3',
      particle_quality: partQ,
      bvh_quality: bvhQ,
      decal_quality: decalQ,
      decoration_resolution_shift: decShift,
      hair_gpu_memory_budget: hairBudget,
      small_cull_threshold: smallCull,
      max_tex_upgrades_per_frame: maxTexUp,
      ped_max_texture_quality: pedT,
      ped_prop_max_texture_quality: pedPropT,
      vehicle_max_texture_quality: vehT,
      shadow_grass_shadows: grassSh,
      shadow_long_shadows: longSh,
      shadow_particle_shadows: partSh,
      ssro_sample_count: ssro,
      volumetrics_lighting_quality: volLQ,
      texture_streaming_quality: texStream,
    }
    if (!isPerf) {
      baseGs.directional_shadow_quality = 'high'
      baseGs.shadow_soft_shadows = 'low'
      baseGs.directional_screen_space_shadow_quality = '3'
      baseGs.rt_directional_shadows = 'low'
    }
    if (baseUpscaler !== 'default') {
      baseGs.upscaler = baseUpscaler
      baseGs.upscaler_mode = upscalerMode
    }
    if (frameGenKind !== 'default') {
      baseGs.frame_generation = frameGen
      baseGs.frame_generator = frameGenKind
    } else {
      baseGs.frame_generation = 'off'
    }
    if (isRtx) baseGs.dlss_preset = dlssPreset.toLowerCase()
    return {
      tier,
      cpuTier,
      cpuTuned: cpuCapDraw < dCap || cpuCapDensity < denCap,
      isRtx,
      supportsMfgSelector: true,
      console: consoleMode,
      resolution: '1920x1080',
      ultrawide: false,
      texture,
      upscaler: baseUpscaler,
      upscalerMode: baseUpscaler !== 'default' ? upscalerMode : 'default',
      dlssPreset,
      dlssInt8,
      frameGeneration: frameGen,
      frameGenerator: frameGenKind,
      useMfgUnlocker: true,
      reflex: baseReflex,
      drawScale,
      crowdDensity: density,
      trafficDensity: density,
      smallCullThreshold: smallCull,
      frameRate,
      motionBlur: 'off',
      subrenderWorkers: 0,
      asyncCompute: false,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: '0.3',
      hdr: 'off',
      keptMipsMb: null,
      streamBudget: null,
      gameSettings: baseGs,
    }
  }

  if (normalizedMode === '10gb-vram') {
    const isPerf = effectiveVariant === 'performance'
    const isQual = effectiveVariant === 'quality'
    const isUltra = effectiveVariant === 'ultra'
    const consoleMode = isQual || isUltra ? 'series-x' : 'series-s'
    const resolution = isPerf ? '1920x1080' : monitorRes
    const frameRate = isQual || isUltra ? '30' : '40'
    const upscalerMode = isUltra ? 'quality' : effectiveVariant
    const dCap = isPerf ? 70 : isQual ? 90 : isUltra ? 100 : 80
    const denCap = isPerf ? 50 : isUltra ? 75 : 65
    const smallCull = isPerf ? '2' : 'default'
    const maxTexUpgrades = capTexUp(isPerf ? '2' : '5')
    const decShift = isQual || isUltra ? '0' : '1'
    const hairBudget = isPerf ? 'medium' : 'high'
    const pedT = isUltra ? 'ultra' : 'high'
    const pedPropT = isPerf ? 'medium' : 'high'
    const vehT = isUltra ? 'ultra' : 'high'
    const partQ = isPerf ? 'medium' : 'high'
    const bvhQ = isPerf ? 'medium' : isQual ? 'high' : isUltra ? 'ultra' : 'high'
    const decalQ = 'high'
    const volLQ = isQual || isUltra ? 'high' : 'medium'
    const grassSh = isQual || isUltra ? 'high' : 'medium'
    const longSh = 'on'
    const partSh = isUltra ? 'on' : 'off'
    const ssro = isQual || isUltra ? '4' : '2'
    const texStream = 'medium'
    const dlssPreset = dlssForTier(isPerf, false)
    const fgMult = isPerf && (is40 || is50) ? '4x' : is40 || is50 ? '3x' : '2x'
    const drawScale = capPct(dCap, cpuCapDraw)
    const density = capPct(denCap, cpuCapDensity)
    const { frameGen, frameGenKind, dlssInt8 } = resolveVramFg(fgMult, is40 || is50)
    const baseGs: Values = {
      display_mode: 'borderless',
      hdr: 'off',
      frame_rate: frameRate,
      motion_blur: 'off',
      depth_of_field: 'off',
      heat_haze: 'off',
      vrs_enabled: 'off',
      ray_reconstruction: 'off',
      beer_rr: 'off',
      async_compute_enabled: 'off',
      draw_scale: drawScale,
      crowd_density: density,
      traffic_density: density,
      texture_detail: 'default',
      reflex: baseReflex,
      upscaler_sharpener: 'rcas',
      upscaler_sharpening: '0.3',
      particle_quality: partQ,
      bvh_quality: bvhQ,
      decal_quality: decalQ,
      volumetrics_lighting_quality: volLQ,
      hair_gpu_memory_budget: hairBudget,
      decoration_resolution_shift: decShift,
      ped_max_texture_quality: pedT,
      ped_prop_max_texture_quality: pedPropT,
      vehicle_max_texture_quality: vehT,
      shadow_grass_shadows: grassSh,
      shadow_long_shadows: longSh,
      shadow_particle_shadows: partSh,
      ssro_sample_count: ssro,
      max_tex_upgrades_per_frame: maxTexUpgrades,
      small_cull_threshold: smallCull,
      texture_streaming_quality: texStream,
      directional_shadow_quality: 'high',
      shadow_soft_shadows: 'low',
      directional_screen_space_shadow_quality: '3',
      rt_directional_shadows: 'low',
    }
    if (baseUpscaler !== 'default') {
      baseGs.upscaler = baseUpscaler
      baseGs.upscaler_mode = upscalerMode
    }
    if (frameGenKind !== 'default') {
      baseGs.frame_generation = frameGen
      baseGs.frame_generator = frameGenKind
    } else {
      baseGs.frame_generation = 'off'
    }
    if (isRtx) baseGs.dlss_preset = dlssPreset.toLowerCase()
    return {
      tier,
      cpuTier,
      cpuTuned: cpuCapDraw < dCap || cpuCapDensity < denCap,
      isRtx,
      supportsMfgSelector: true,
      console: consoleMode,
      resolution,
      ultrawide: false,
      texture: 'default',
      upscaler: baseUpscaler,
      upscalerMode: baseUpscaler !== 'default' ? upscalerMode : 'default',
      dlssPreset,
      dlssInt8,
      frameGeneration: frameGen,
      frameGenerator: frameGenKind,
      useMfgUnlocker: true,
      reflex: baseReflex,
      drawScale,
      crowdDensity: density,
      trafficDensity: density,
      smallCullThreshold: smallCull,
      frameRate,
      motionBlur: 'off',
      subrenderWorkers: 0,
      asyncCompute: false,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: '0.3',
      hdr: 'off',
      keptMipsMb: null,
      streamBudget: null,
      gameSettings: baseGs,
    }
  }

  if (normalizedMode === '12gb-vram') {
    const isPerf = effectiveVariant === 'performance'
    const isQual = effectiveVariant === 'quality'
    const isUltra = effectiveVariant === 'ultra'
    const upscalerMode = isUltra ? 'quality' : effectiveVariant
    const dCap = isPerf ? 80 : 100
    const denCap = isPerf ? 65 : isQual || isUltra ? 100 : 85
    const smallCull = isPerf ? '1' : 'default'
    const maxTexUpgrades = capTexUp((isQual || isUltra) && vramGb >= 14 ? '10' : '5')
    const decShift = isPerf ? '1' : '0'
    const hairBudget = 'high'
    const pedT = isQual || isUltra ? 'ultra' : 'high'
    const pedPropT = isUltra ? 'ultra' : 'high'
    const vehT = isQual || isUltra ? 'ultra' : 'high'
    const partQ = 'high'
    const bvhQ = isPerf ? 'medium' : isUltra ? 'ultra' : 'high'
    const decalQ = 'high'
    const volLQ = isPerf ? 'medium' : 'high'
    const grassSh = isPerf ? 'medium' : 'high'
    const longSh = 'on'
    const partSh = isQual || isUltra ? 'on' : 'off'
    const ssro = isPerf ? '2' : '4'
    const useRr = isUltra && isRtx
    const fgMult = isPerf && (is40 || is50) ? '4x' : is40 || is50 ? '3x' : '2x'
    const drawScale = capPct(dCap, cpuCapDraw)
    const density = capPct(denCap, cpuCapDensity)
    const { frameGen, frameGenKind, dlssInt8 } = resolveVramFg(fgMult, is40 || is50)
    const texStreaming = isPerf ? 'medium' : vramGb >= 14 ? 'high' : 'medium'
    const baseGs: Values = {
      display_mode: 'borderless',
      hdr: 'off',
      frame_rate: '60',
      motion_blur: 'off',
      depth_of_field: 'off',
      heat_haze: 'off',
      vrs_enabled: 'off',
      ray_reconstruction: useRr ? 'on' : 'off',
      beer_rr: useRr ? 'on' : 'off',
      async_compute_enabled: 'off',
      draw_scale: drawScale,
      crowd_density: density,
      traffic_density: density,
      reflex: baseReflex,
      upscaler_sharpener: 'rcas',
      upscaler_sharpening: '0.3',
      small_cull_threshold: smallCull,
      max_tex_upgrades_per_frame: maxTexUpgrades,
      decoration_resolution_shift: decShift,
      hair_gpu_memory_budget: hairBudget,
      bvh_quality: bvhQ,
      decal_quality: decalQ,
      particle_quality: partQ,
      volumetrics_lighting_quality: volLQ,
      ped_max_texture_quality: pedT,
      ped_prop_max_texture_quality: pedPropT,
      vehicle_max_texture_quality: vehT,
      shadow_grass_shadows: grassSh,
      shadow_long_shadows: longSh,
      shadow_particle_shadows: partSh,
      ssro_sample_count: ssro,
      texture_streaming_quality: texStreaming,
      directional_shadow_quality: isQual || isUltra ? 'ultra' : 'high',
      shadow_soft_shadows: 'low',
      directional_screen_space_shadow_quality: '3',
      rt_directional_shadows: 'low',
    }
    if (baseUpscaler !== 'default') {
      baseGs.upscaler = baseUpscaler
      baseGs.upscaler_mode = upscalerMode
    }
    if (frameGenKind !== 'default') {
      baseGs.frame_generation = frameGen
      baseGs.frame_generator = frameGenKind
    } else {
      baseGs.frame_generation = 'off'
    }
    if (isRtx) baseGs.dlss_preset = baseDlssPreset.toLowerCase()
    return {
      tier,
      cpuTier,
      cpuTuned: cpuCapDraw < dCap || cpuCapDensity < denCap,
      isRtx,
      supportsMfgSelector: true,
      console: 'series-x',
      resolution: monitorRes,
      ultrawide: false,
      texture: 'default',
      upscaler: baseUpscaler,
      upscalerMode: baseUpscaler !== 'default' ? upscalerMode : 'default',
      dlssPreset: baseDlssPreset,
      dlssInt8,
      frameGeneration: frameGen,
      frameGenerator: frameGenKind,
      useMfgUnlocker: true,
      reflex: baseReflex,
      drawScale,
      crowdDensity: density,
      trafficDensity: density,
      smallCullThreshold: smallCull,
      frameRate: '60',
      motionBlur: 'off',
      subrenderWorkers: 0,
      asyncCompute: false,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: '0.3',
      hdr: 'off',
      keptMipsMb: null,
      streamBudget: null,
      gameSettings: baseGs,
    }
  }

  if (normalizedMode === 'series-x') {
    const drawScale = capPct(100, cpuCapDraw)
    const density = capPct(100, cpuCapDensity)
    const baseGs: Values = {
      display_mode: 'borderless',
      hdr: 'off',
      frame_rate: '60',
      motion_blur: 'off',
      depth_of_field: 'off',
      heat_haze: 'off',
      vrs_enabled: 'off',
      ray_reconstruction: 'off',
      beer_rr: 'off',
      async_compute_enabled: 'off',
      draw_scale: drawScale,
      crowd_density: density,
      traffic_density: density,
      vehicle_max_texture_quality: 'ultra',
      ped_max_texture_quality: 'ultra',
      ped_prop_max_texture_quality: 'ultra',
      decal_quality: 'high',
      reflex: baseReflex,
      upscaler_sharpener: 'rcas',
      upscaler_sharpening: '0.3',
      frame_generation: 'off',
    }
    if (vramGb > 0 && vramGb < 11) {
      baseGs.texture_streaming_quality = 'medium'
    }
    if (baseUpscaler !== 'default') {
      baseGs.upscaler = baseUpscaler
      baseGs.upscaler_mode = 'quality'
    }
    if (isRtx) {
      baseGs.dlss_preset = 'default'
    }
    return {
      tier,
      cpuTier,
      cpuTuned: cpuCapDraw < 100 || cpuCapDensity < 100,
      isRtx,
      supportsMfgSelector: true,
      console: 'series-x',
      resolution: monitorRes,
      ultrawide: false,
      texture: 'default',
      upscaler: baseUpscaler,
      upscalerMode: baseUpscaler !== 'default' ? 'quality' : 'default',
      dlssPreset: 'default',
      dlssInt8: 'off',
      frameGeneration: 'off',
      frameGenerator: 'default',
      useMfgUnlocker: true,
      reflex: baseReflex,
      drawScale,
      crowdDensity: density,
      trafficDensity: density,
      smallCullThreshold: 'default',
      frameRate: '60',
      motionBlur: 'off',
      subrenderWorkers: 0,
      asyncCompute: false,
      allowTearing: true,
      vsync: false,
      rainFix: true,
      upscalerSharpening: '0.3',
      hdr: 'off',
      keptMipsMb: null,
      streamBudget: null,
      gameSettings: baseGs,
    }
  }

  // ps5-pro
  const drawScale = capPct(100, cpuCapDraw)
  const density = capPct(100, cpuCapDensity)
  const canRr = isRtx && vramGb >= 11
  const texStreaming = vramGb >= 14 ? 'high' : 'medium'
  const baseGs: Values = {
    display_mode: 'borderless',
    hdr: 'off',
    frame_rate: '60',
    first_person: 'off',
    motion_blur: 'off',
    depth_of_field: 'off',
    heat_haze: 'off',
    vrs_enabled: 'off',
    async_compute_enabled: 'off',
    ray_reconstruction: canRr ? 'on' : 'off',
    beer_rr: canRr ? 'on' : 'off',
    draw_scale: drawScale,
    crowd_density: density,
    traffic_density: density,
    bvh_quality: 'ultra',
    rt_directional_shadows: 'low',
    rt_lod_light_shadows: 'on',
    rt_dynamic_shadows: 'on',
    global_illumination_quality: 'high',
    reflection_quality: 'high',
    mirror_quality: 'high',
    directional_shadow_quality: 'high',
    local_shadow_quality: 'high',
    shadow_soft_shadows: 'high',
    directional_screen_space_shadow_quality: '0',
    desired_fps: '60',
    lighting_quality: 'high',
    particle_quality: 'high',
    subsurface_scatter_quality: 'high',
    tessellation: 'high',
    volumetrics_quality: 'medium',
    water_quality: 'high',
    damage_models_enabled: 'on',
    decal_quality: 'high',
    decoration_resolution_shift: '0',
    deepsurface_quality: 'high',
    fur_display_quality: 'high',
    hair_gpu_memory_budget: 'high',
    hair_simulation_quality: 'high',
    texture_streaming_quality: texStreaming,
    ped_max_texture_quality: 'ultra',
    ped_prop_max_texture_quality: 'ultra',
    pom_quality: 'high',
    shadow_alpha_shadow_quality: 'high',
    shadow_alpha_tinted_shadows: 'on',
    shadow_grass_shadows: 'high',
    shadow_long_shadows: 'on',
    shadow_particle_shadows: 'on',
    tree_tessellation_enabled: 'off',
    vehicle_max_texture_quality: 'ultra',
    vehicle_hd_count: '2',
    volumetrics_lighting_quality: 'medium',
    volumetrics_raymarch_resolution_unclamped: 'off',
    water_lighting_quality: 'high',
    water_simulation_quality: 'high',
    water_surface_wave_sim_quality: 'high',
    weapon_max_texture_quality: 'high',
    map_msaa: 'on',
    timecycle_quality: 'medium',
    reflex: baseReflex,
    upscaler_sharpener: 'rcas',
    upscaler_sharpening: '0.3',
    frame_generation: 'off',
  }
  if (baseUpscaler !== 'default') {
    baseGs.upscaler = baseUpscaler
    baseGs.upscaler_mode = 'quality'
  }
  if (isRtx) {
    baseGs.dlss_preset = 'default'
  }
  return {
    tier,
    cpuTier,
    cpuTuned: cpuCapDraw < 100 || cpuCapDensity < 100,
    isRtx,
    supportsMfgSelector: true,
    console: 'series-x',
    resolution: monitorRes,
    ultrawide: false,
    texture: 'default',
    upscaler: baseUpscaler,
    upscalerMode: baseUpscaler !== 'default' ? 'quality' : 'default',
    dlssPreset: 'default',
    dlssInt8: 'off',
    frameGeneration: 'off',
    frameGenerator: 'default',
    useMfgUnlocker: true,
    reflex: baseReflex,
    drawScale,
    crowdDensity: density,
    trafficDensity: density,
    smallCullThreshold: 'default',
    frameRate: '60',
    motionBlur: 'off',
    subrenderWorkers: 0,
    asyncCompute: false,
    allowTearing: true,
    vsync: false,
    rainFix: true,
    upscalerSharpening: '0.3',
    hdr: 'off',
    keptMipsMb: null,
    streamBudget: null,
    gameSettings: baseGs,
  }
}

async function resolveHardwareProfile(
  mode: string = defaultTuneCardForHardware(),
  variantOverride?: VramTierStyle,
  engineOverride?: 'native' | 'classic',
): Promise<HardwareProfile> {
  const normalized = normalizeTuneMode(mode)
  const normalizedMode: TuneCardId = normalized === 'custom' ? defaultTuneCardForHardware() : normalized
  const isVramCard = Boolean(VRAM_TUNE_CARDS[normalizedMode])
  const variant = isVramCard ? (variantOverride ?? vramTierStyleFor(normalizedMode)) : undefined
  const engine = engineOverride ?? activePresetEngine()
  const cacheKey = variant ? `${engine}:${normalizedMode}:${variant}` : `${engine}:${normalizedMode}`
  const cached = hardwareProfileCache.get(cacheKey)
  if (cached) return cached
  try {
    const profile = await invoke<HardwareProfile>('recommend_hardware_profile', {
      gpu: hardware?.gpu ?? null,
      vramBytes: hardware?.vramBytes ?? null,
      logicalCores: hardware?.logicalCores ?? null,
      cpu: hardware?.cpu ?? null,
      mode: normalizedMode,
      variant,
      engine,
    })
    hardwareProfileCache.set(cacheKey, profile)
    if (!hardwareProfile || normalizeTuneMode(config.autoTuneMode) === normalizedMode) {
      hardwareProfile = profile
    }
    return profile
  } catch {
    const profile = fallbackHardwareProfile(normalizedMode, variant, engine)
    hardwareProfileCache.set(cacheKey, profile)
    if (!hardwareProfile || normalizeTuneMode(config.autoTuneMode) === normalizedMode) {
      hardwareProfile = profile
    }
    return profile
  }
}

async function applyHardwareTune(
  mode: TunePresetId | string,
  {
    silent = false,
    signature,
    variant,
    ignoreOverrides = false,
  }: { silent?: boolean; signature?: string; variant?: VramTierStyle; ignoreOverrides?: boolean } = {},
): Promise<void> {
  const normalized = normalizeTuneMode(mode)
  const normalizedMode: TuneCardId = normalized === 'custom' ? defaultTuneCardForHardware() : normalized
  const effectiveVariant: VramTierStyle | undefined = VRAM_TUNE_CARDS[normalizedMode]
    ? (variant ?? vramTierStyleFor(normalizedMode))
    : undefined
  if (VRAM_TUNE_CARDS[normalizedMode]) {
    lastQuickVramCard = normalizedMode
  }
  const profile = await resolveHardwareProfile(normalizedMode, effectiveVariant)
  hardwareProfile = profile

  config.launch.console = profile.console
  config.launch.resolution = profile.resolution
  config.launch.ultrawide = profile.ultrawide !== null ? profile.ultrawide : boot.defaultLaunch.ultrawide
  config.launch.dlssPreset = profile.dlssPreset
  config.launch.dlssInt8 = profile.dlssInt8
  config.launch.useMfgUnlocker = profile.useMfgUnlocker
  config.launch.subrenderWorkers = profile.subrenderWorkers
  config.launch.asyncCompute = false
  config.launch.allowTearing = true
  config.launch.vsync = false
  config.launch.skipIntro = true
  config.launch.rainFix = true
  config.launch.mipBias = null
  config.launch.streamBudget = profile.streamBudget ?? null
  config.launch.cardBudget = null
  config.launch.keptMipsMb = profile.keptMipsMb ?? null
  config.launch.lazyPipelines = false
  config.launch.weatherFix = false
  config.launch.frameGenerator = (
    profile.frameGenerator && profile.frameGenerator !== 'default' ? profile.frameGenerator : 'auto'
  ) as LaunchOptions['frameGenerator']
  config.autoTuneMode = normalizedMode
  config.v10TuneMode = normalizedMode
  if (signature) config.autoTunedSignature = signature
  dropNativeOnSeriesS()

  const applyVal = (k: string, v: string) => {
    if (v === 'default') delete values[k]
    else values[k] = v
    pendingSettingWrites[k] = v
  }

  for (const key of PRESET_MANAGED_KEYS) {
    if (definitions.get(key)?.launchOnly) continue
    applyVal(key, 'default')
  }
  for (const def of definitions.values()) {
    if (def.advanced && !def.launchOnly && def.key !== 'texture_quality') {
      applyVal(def.key, 'default')
    }
  }
  for (const resetKey of [
    'hdr_peak_brightness',
    'hdr_black_level',
    'hdr_brightness',
    'hdr_paper_white',
    'hdr_brightness_multiplier',
    'hdr_peak_nits',
    'color_temperature',
    'ray_reconstruction',
    'beer_rr',
    'rr_preset',
    'dlss_preset',
    'neural_rendering',
    'neural_rendering_scale',
    'nr_passes',
    'nr_color_tone',
    'upscaler_sharpener',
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
    'display_mode',
  ]) {
    applyVal(resetKey, 'default')
  }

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
  applyVal('upscaler_sharpener', 'rcas')
  applyVal('upscaler_sharpening', profile.upscalerSharpening)
  if (profile.gameSettings) {
    for (const [k, v] of Object.entries(profile.gameSettings)) {
      if (k === 'texture_quality' || definitions.get(k)?.launchOnly) continue
      applyVal(k, v)
    }
  }
  if ((values.ray_reconstruction ?? pendingSettingWrites.ray_reconstruction) !== 'on') {
    applyVal('beer_rr', 'off')
  }

  // Layer any user-saved Custom Quick Settings overrides for this exact (card, tier) slot.
  if (!ignoreOverrides && VRAM_TUNE_CARDS[normalizedMode] && effectiveVariant) {
    const slot = config.vramTierOverrides?.[tierOverrideKey(normalizedMode, effectiveVariant)]
    if (slot) {
      for (const [k, v] of Object.entries(slot)) {
        if (k.startsWith('launch:')) {
          const lKey = k.slice('launch:'.length)
          if (lKey === 'console' || lKey === 'resolution' || lKey === 'dlssPreset' || lKey === 'dlssInt8') {
            Object.assign(config.launch, { [lKey]: v })
          }
        } else if (k !== 'texture_quality' && !definitions.get(k)?.launchOnly) {
          applyVal(k, v)
        }
      }
      if ((values.ray_reconstruction ?? pendingSettingWrites.ray_reconstruction) !== 'on') {
        applyVal('beer_rr', 'off')
      }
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

async function ensureAllRuntimesInstalled({ silent = false }: { silent?: boolean } = {}): Promise<boolean> {
  if (runtimeInstallPromise) return runtimeInstallPromise
  if (!config.paths.larpExe || runtimeBusy || isBusyProcess()) return false
  runtimeInstallPromise = (async () => {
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
    if (quickPlayMode || tab === 'Play') renderPane()
    else updateChrome()

    try {
      packages = await invoke<Package[]>('install_runtimes', { larpExe: config.paths.larpExe, id: null })
      runtimesChecked = true
      autoRuntimeError = ''
      const allOk = corePackages().every(p => p.status === 'Verified')
      if (allOk && ready) {
        void refreshNativeState()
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
      if (quickPlayMode || tab === 'Play') renderPane()
      else updateChrome()
    }
  })()
  try {
    return await runtimeInstallPromise
  } finally {
    runtimeInstallPromise = null
  }
}

async function refreshDualEngineStatus(): Promise<DualEngineStatus | null> {
  const req = ++dualEngineRequest
  const prevEngine = dualEngineStatus?.activeEngine ?? null
  try {
    const next = await invoke<DualEngineStatus>('get_dual_engine_status')
    if (req !== dualEngineRequest) return dualEngineStatus
    dualEngineStatus = next
  } catch {
    if (req !== dualEngineRequest) return dualEngineStatus
    dualEngineStatus = null
  }
  const nextEngine = dualEngineStatus?.activeEngine ?? null
  if (
    prevEngine !== null &&
    nextEngine !== null &&
    prevEngine !== nextEngine &&
    hardware &&
    settingsLoaded
  ) {
    hardwareProfileCache.clear()
    const normalized = normalizeTuneMode(config.v10TuneMode ?? config.autoTuneMode)
    if (VRAM_TUNE_CARDS[normalized]) {
      const sig = `v7|${nextEngine}|${hardware.gpu ?? ''}|${hardware.vramBytes ?? 0}|${hardware.logicalCores ?? 0}|${hardware.cpu ?? ''}`
      await applyHardwareTune(normalized, { silent: true, signature: sig })
    }
  }
  if (quickPlayMode || (tab === 'Play' && ready)) {
    renderPane()
  } else if (tab === 'Settings' && (settingsTab === 'advanced' || settingsTab === 'graphics' || settingsTab === 'upscaling')) {
    drawSettingsTabContent()
  }
  return dualEngineStatus
}

async function refreshRebootStatus(): Promise<RebootStatus | null> {
  const prevRequired = Boolean(rebootStatus?.required)
  try {
    rebootStatus = await invoke<RebootStatus>('get_reboot_status')
  } catch {
    rebootStatus = null
  }
  const nextRequired = Boolean(rebootStatus?.required)
  if (prevRequired !== nextRequired && (quickPlayMode || tab === 'Play' || tab === 'Setup')) {
    renderPane()
  }
  return rebootStatus
}

async function preflightBeforeShaderPrep(targetEngine: 'native' | 'classic'): Promise<boolean> {
  const core = corePackages()
  const missingAny = !runtimesChecked || core.length === 0 || core.some(p => p.status !== 'Verified')
  if (missingAny) {
    setNotice(t('play.prepStartingNow'))
    const ok = await ensureAllRuntimesInstalled({ silent: true })
    if (!ok) {
      setNotice(t('play.prepNeedInternet'), true)
      return false
    }
    setNotice()
  }
  const disk = await invoke<ShaderDiskPreflight>('check_shader_disk_space', { targetEngine }).catch(() => null)
  if (disk && !disk.ok) {
    setNotice(
      t('dualEngine.diskLowBody', {
        drive: disk.drive,
        gb: (disk.shortageBytes / 1e9).toFixed(1),
      }),
      true,
    )
    return false
  }
  return true
}

async function prepareClassicShaders(autoLaunchAfter = false): Promise<void> {
  if (classicPrepBusy) return
  if (!(await preflightBeforeShaderPrep('classic'))) return
  classicPrepBusy = true
  classicPrepCanceling = false
  classicPrepAutoLaunch = autoLaunchAfter
  classicPrepProgress = { percent: 0, message: t('dualEngine.classicPrepStart') }
  setNotice(t('dualEngine.classicPrepStart'))
  updateHeroShaderDock()
  updateHeroButtons()
  updateChrome()
  try {
    await invoke<void>('prepare_classic_shaders')
  } catch (error) {
    classicPrepBusy = false
    classicPrepCanceling = false
    classicPrepAutoLaunch = false
    classicPrepProgress = null
    setNotice(error, true)
    updateHeroShaderDock()
    updateHeroButtons()
    updateChrome()
  }
}

async function refreshNativeState(): Promise<void> {
  nativeStateRefreshing = true
  try {
    nativeState = await fetchNativeState(config)
  } finally {
    nativeStateRefreshing = false
  }
  if (tab === 'Play' || quickPlayMode) {
    updateHeroShaderDock()
    updateHeroButtons()
  }
  updateChrome()
}

async function refreshSaveProfiles(): Promise<void> {
  if (!config.paths.dataDir) {
    saveProfiles = []
    return
  }
  const req = ++saveProfilesRequest
  saveProfilesLoading = true
  try {
    const list = await listSaveProfiles(config.paths.dataDir)
    if (req !== saveProfilesRequest) return
    saveProfiles = list
    const active = list.find(p => p.active)
    if (active && config.activeProfile !== active.id) {
      config.activeProfile = active.id
    }
  } catch {
    // Keep existing profiles if command unavailable
  } finally {
    if (req === saveProfilesRequest) {
      saveProfilesLoading = false
      if (quickPlayMode || (tab === 'Play' && ready)) renderPane()
    }
  }
}

async function handleSaveDialogConfirm(mode: SaveDialogMode): Promise<void> {
  if (!config.paths.dataDir || saveProfilesBusy) {
    saveDialogMode = null
    syncQuickModal()
    return
  }
  const nameInput = document.getElementById('save-name-input') as HTMLInputElement | null
  const carryInput = document.getElementById('save-carry-settings') as HTMLInputElement | null
  const trimmedName = (nameInput?.value ?? '').trim()

  saveProfilesBusy = true
  try {
    if (mode.kind === 'create') {
      if (!trimmedName) {
        setNotice(t('saves.nameRequired'), true)
        return
      }
      const created = await createSaveProfile(
        config.paths.dataDir,
        trimmedName,
        Boolean(carryInput?.checked ?? true),
      )
      config.activeProfile = created.id
      await saveConfig(t('saves.createdNotice', { name: created.name }))
      await refreshSaveProfiles()
      await refreshSettings()
    } else if (mode.kind === 'rename') {
      if (!trimmedName) {
        setNotice(t('saves.nameRequired'), true)
        return
      }
      await renameSaveProfile(config.paths.dataDir, mode.profile.id, trimmedName)
      await refreshSaveProfiles()
      flashSaved(t('saves.renamedNotice', { name: trimmedName }))
    } else if (mode.kind === 'delete') {
      await deleteSaveProfile(config.paths.dataDir, mode.profile.id)
      await refreshSaveProfiles()
      await refreshSettings()
      flashSaved(t('saves.deletedNotice', { name: mode.profile.name }))
    }
  } catch (error) {
    setNotice(error, true)
  } finally {
    saveProfilesBusy = false
    saveDialogMode = null
    syncQuickModal()
    if (quickPlayMode) mountQuickPlayShell()
    else if (tab === 'Play') renderPane()
  }
}

async function refreshMfgStatus(): Promise<void> {
  if (!config.paths.larpExe) {
    mfgStatus = undefined
    return
  }
  const req = ++mfgRequest
  const next = await invoke<MfgStatus>('mfg_status', { config }).catch(() => undefined)
  if (!next || req !== mfgRequest) return
  mfgStatus = next
}

async function launchProcess(
  kind: ProcessKind,
  forceEngine?: 'native' | 'classic',
  bypassRebootGuard = false,
): Promise<void> {
  if (isBusyProcess() || runtimeBusy) return
  if (kind === 'play' && (classicPrepBusy || Boolean(nativeProgress))) return
  if (kind === 'play' && !ready) return
  if (kind === 'play' || kind === 'shaders') {
    await refreshDualEngineStatus()
  }
  if (kind === 'shaders' && dualEngineStatus?.activeEngine === 'classic' && !dualEngineStatus.classicReady) {
    await prepareClassicShaders()
    return
  }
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
    const classicActive = (forceEngine ?? dualEngineStatus?.activeEngine) === 'classic'
    if (classicActive && !dualEngineStatus?.classicReady) {
      if (dualEngineStatus && !dualEngineStatus.classicDiskHeadroomOk) {
        setNotice(t('dualEngine.classicLowDiskBody'), true)
        return
      }
      setNotice(t('dualEngine.classicShadersNotReady'))
      await prepareClassicShaders(true)
      return
    }
    const nativeActive = (forceEngine ?? dualEngineStatus?.activeEngine) === 'native'
    if (nativeActive && resolveNativeStage(nativeState, nativeProgress) !== 'ready') {
      if (!(await preflightBeforeShaderPrep('native'))) return
    }
    if (rebootStatus?.required && !bypassRebootGuard) {
      pendingPlayAfterReboot = () => launchProcess(kind, forceEngine, true)
      rebootModalOpen = true
      syncQuickModal()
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
  starting = true
  launchingKind = kind
  nativeCanceling = false
  resetLiveMetrics(kind)
  updateChrome()
  setNotice()

  try {
    await flushSettingWrites()
    await Promise.all([configQueue, settingsQueue])
    await invoke<void>('start_process', { config, kind, changes: {}, forceEngine: forceEngine ?? null })
  } catch (error) {
    telemetry.startedAt = null
    const raw = String(error)
    if (raw.includes('ACTIVATION_PC_MISMATCH')) {
      void refreshActivationStatus()
      setNotice(t('play.activationMismatchSub'), true)
    } else if (raw.includes('ACTIVATION_REQUIRED')) {
      void refreshActivationStatus()
      setNotice(t('play.activationNeededSub'), true)
    } else if (raw.includes('REBAR_REQUIRED')) {
      await refreshRebarStatus()
      rebarModalOpen = Boolean(rebarStatus && rebarStatus.status !== 'ready')
      syncQuickModal()
      setNotice(t('rebar.gateTitle'), true)
    } else if (raw.includes('SHADER_DISK_SPACE_LOW') || raw.includes('NATIVE_DISK_SPACE_LOW')) {
      void refreshNativeState()
      setNotice(t('nativePrep.lowSpaceTitle'), true)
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
    if ((quickPlayMode || tab === 'Play') && arabicBusy) renderPane()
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
    if (quickPlayMode || tab === 'Play') renderPane()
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
  if (quickPlayMode || tab === 'Play') renderPane()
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
    if (quickPlayMode || tab === 'Play') renderPane()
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
      else if (quickPlayMode || tab === 'Play') {
        renderPane()
      } else if (tab === 'Settings' && settingsTab === 'upscaling') {
        drawSettingsTabContent()
        updateChrome()
      } else {
        updateChrome()
      }
      if (ready && areRuntimesReady()) {
        void refreshNativeState()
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
      void refreshNativeState()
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
      void refreshNativeState()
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
    quickModalOpen &&
    (key === 'console' || key === 'resolution' || key === 'dlssPreset' || key === 'dlssInt8')
  ) {
    const activeCard = activeQuickVramCard()
    const slotKey = tierOverrideKey(activeCard, vramTierStyleFor(activeCard))
    recordQuickTierOverride(slotKey, `launch:${key}`, String(value ?? 'default'))
    if (key === 'dlssPreset') {
      const iniPreset = value === 'default' || !value ? 'default' : String(value).toLowerCase()
      values.dlss_preset = pendingSettingWrites.dlss_preset = iniPreset
      recordQuickTierOverride(slotKey, 'dlss_preset', iniPreset)
      void flushSettingWrites()
    }
    if (config.autoTuneMode !== activeCard) {
      config.autoTuneMode = activeCard
      config.v10TuneMode = activeCard
    }
  } else if (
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
    config.v10TuneMode = 'custom'
  }
  if (key === 'useMfgUnlocker' && !value) {
    const curFg = settingValue('frame_generation')
    if (curFg === '3x' || curFg === '4x') {
      values.frame_generation = pendingSettingWrites.frame_generation = '2x'
      void flushSettingWrites(`${t('play.frameGeneration')}: ${formatChoiceLabel('2x')}`)
    }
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
  await applyHardwareTune(defaultTuneCardForHardware())
}

async function resetBindingsToDefaults(): Promise<void> {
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
}

async function resetActiveSettingsTab(): Promise<void> {
  if (settingsTab === 'keybinds') {
    if (controlsSubTab === 'controller') {
      for (const key of dualsenseFields) {
        if (key in boot.defaultLaunch) {
          Object.assign(config.launch, { [key]: boot.defaultLaunch[key as keyof LaunchOptions] })
        }
      }
      drawSettingsTabContent()
      await saveConfig(t('keybinds.controllerResetDone'))
      return
    }
    config.launch.keyboardMouse = true
    config.launch.pcControlsMode = 'jf_native'
    await saveConfig()
    await resetBindingsToDefaults()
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
    config.v10TuneMode = 'custom'
    launchChanged = true
  } else if (settingsTab === 'hdr') {
    tabLabel = t('settings.hdr')
    launchChanged = resetKeys(hdrTabFields)
    config.autoTuneMode = 'custom'
    config.v10TuneMode = 'custom'
    launchChanged = true
  } else if (settingsTab === 'upscaling') {
    tabLabel = t('settings.upscaling')
    launchChanged = resetKeys(upscalingTabFields)
    config.autoTuneMode = 'custom'
    config.v10TuneMode = 'custom'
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
    config.v10TuneMode = 'custom'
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
        void refreshNativeState()
      }
      void refreshRebootStatus()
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
        void refreshNativeState()
      }
      void refreshRebootStatus()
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
            ${renderRebarStatusPill(rebarStatus)}
          </div>
          <div class="runtimes-dir"><span class="setup-header-sub">${esc((needsAdmin ? t('setup.adminPrefix') : '') + t('setup.noticeHint'))}</span></div>
        </div>
        <div class="runtimes-top-actions">
          <button type="button" class="btn sm" data-action="setup-recheck"${setupLoading ? ' disabled' : ''}>${icons.refresh}<span>${esc(t('actions.recheck'))}</span></button>
          <button type="button" class="btn sm" data-action="single-uac-setup"${singleUacBusy || setupBusy || setupLoading ? ' disabled' : ''}>${icons.check}<span>${esc(t('setup.singleUacBtn'))}</span></button>
          <button type="button" class="btn sm ghost" data-action="restore-default-pagefile"${restorePagefileBusy || setupBusy || setupLoading ? ' disabled' : ''}><span>${esc(t('setup.restorePagefileBtn'))}</span></button>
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
    case 'hero-play':
    case 'topbar-launch':
      if (process?.active && process.kind === 'play') await stopProcess()
      else await launchProcess('play')
      break
    case 'native-prep-cancel':
      nativeCanceling = true
      updateChrome()
      updateHeroButtons()
      updateHeroShaderDock()
      await cancelNativePrep()
      break
    case 'recheck-native-state':
      await refreshNativeState()
      break
    case 'classic-prep-cancel':
      if (classicPrepCanceling) break
      classicPrepCanceling = true
      updateHeroShaderDock()
      updateHeroButtons()
      updateChrome()
      try {
        await invoke<void>('stop_process')
      } catch (error) {
        classicPrepCanceling = false
        setNotice(error, true)
        updateHeroShaderDock()
        updateHeroButtons()
        updateChrome()
      }
      break
    case 'recheck-dual-engine':
      await refreshDualEngineStatus()
      break
    case 'prepare-direct-native': {
      const status = (await refreshDualEngineStatus()) ?? dualEngineStatus
      if (status && !status.nativeDiskHeadroomOk) {
        setNotice(t('dualEngine.upgradeBannerLowDisk'), true)
        break
      }
      if (!(await preflightBeforeShaderPrep('native'))) break
      await launchProcess('play', 'native')
      break
    }
    case 'restart-pc-now':
      try {
        await invoke<void>('restart_pc_now')
      } catch (error) {
        setNotice(error, true)
      }
      break
    case 'play-anyway-reboot': {
      const cont = pendingPlayAfterReboot
      pendingPlayAfterReboot = null
      rebootModalOpen = false
      syncQuickModal()
      if (cont) await cont()
      break
    }
    case 'close-reboot-modal':
      pendingPlayAfterReboot = null
      rebootModalOpen = false
      syncQuickModal()
      break
    case 'dismiss-case3-tip':
      try {
        localStorage.setItem(CASE3_TIP_DISMISS_KEY, '1')
      } catch {}
      if (quickPlayMode || tab === 'Play') renderPane()
      break
    case 'single-uac-setup':
      if (singleUacBusy) break
      singleUacBusy = true
      if (tab === 'Setup') renderPane()
      try {
        const out = await invoke<SingleUacOutcome>('apply_single_uac_setup', {
          config,
          includeDevMode: dualEngineStatus?.probe?.routingCase === 5,
        })
        rebootStatus = out.reboot
        if (out.declined) {
          setNotice(t('setup.singleUacDeclined'))
        } else if (out.applied) {
          setNotice(t('setup.singleUacDone'))
          void refreshDualEngineStatus()
          await refreshSetup()
        }
      } catch (error) {
        setNotice(error, true)
      } finally {
        singleUacBusy = false
        if (tab === 'Setup') renderPane()
      }
      break
    case 'restore-default-pagefile':
      if (restorePagefileBusy) break
      restorePagefileBusy = true
      if (tab === 'Setup') renderPane()
      try {
        rebootStatus = await invoke<RebootStatus>('restore_default_pagefile')
        setNotice(t('setup.restorePagefileDone'))
        await refreshSetup()
      } catch (error) {
        setNotice(error, true)
      } finally {
        restorePagefileBusy = false
        if (tab === 'Setup') renderPane()
      }
      break
    case 'free-unused-cache': {
      const target = triggerBtn?.dataset.cacheTarget as 'native' | 'classic' | 'legacy' | undefined
      if (!target || !dualEngineStatus) break
      const bytes =
        target === 'native'
          ? dualEngineStatus.nativeCacheBytes
          : target === 'classic'
            ? dualEngineStatus.classicCacheBytes
            : dualEngineStatus.legacyCacheBytes
      if (bytes <= 0 || dualEngineStatus.activeEngine === target) break
      const sizeLabel = formatCacheBytes(bytes)
      if (!window.confirm(t('dualEngine.freeCacheConfirm', { size: sizeLabel }))) break
      freeingCacheTarget = target
      if (tab === 'Settings' && settingsTab === 'advanced') drawSettingsTabContent()
      try {
        const freed = await invoke<number>('free_unused_engine_cache', { target })
        setNotice(t('dualEngine.freeCacheDone', { size: formatCacheBytes(freed) }))
      } catch (error) {
        setNotice(error, true)
      } finally {
        freeingCacheTarget = null
        await refreshDualEngineStatus()
      }
      break
    }
    case 'expand-full-view':
      await expandToFullWindow()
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
    case 'restore-classic-keybinds':
      await resetBindingsToDefaults()
      break
    case 'set-pc-controls-mode': {
      const mode = triggerBtn?.dataset.mode
      if (mode === 'jf_native' || mode === 'classic') {
        config.launch.pcControlsMode = mode
        void saveConfig()
        if (mode === 'classic' && !bindingsState && !bindingsLoading) {
          void refreshBindings()
        }
        if (tab === 'Settings' && settingsTab === 'keybinds') {
          drawSettingsTabContent()
        } else {
          renderPane()
        }
      }
      break
    }
    case 'open-native-controls-dir':
      try {
        await invoke<void>('open_native_controls_dir')
      } catch (error) {
        setNotice(error, true)
      }
      break
    case 'set-vram-variant': {
      const mode = triggerBtn?.dataset.mode
      const variant = triggerBtn?.dataset.variant
      if (
        mode &&
        VRAM_TUNE_CARDS[mode] &&
        (variant === 'performance' || variant === 'balanced' || variant === 'quality' || variant === 'ultra')
      ) {
        setVramTierStyle(mode as TuneCardId, variant)
        lastQuickVramCard = mode as TuneCardId
        await applyHardwareTune(mode as TunePresetId, { variant })
      }
      break
    }
    case 'quick-select-card': {
      const card = triggerBtn?.dataset.card
      if (card && VRAM_TUNE_CARDS[card]) {
        lastQuickVramCard = card as TuneCardId
        const variant = vramTierStyleFor(card)
        await applyHardwareTune(card as TunePresetId, { variant })
      }
      break
    }
    case 'reset-quick-tier': {
      const card = activeQuickVramCard()
      const tier = vramTierStyleFor(card)
      clearQuickTierOverrides(card, tier)
      await applyHardwareTune(card, { variant: tier, ignoreOverrides: true })
      break
    }
    case 'create-desktop-shortcuts':
      try {
        const created = await invoke<string[]>('create_desktop_shortcuts')
        setNotice(t('shortcuts.createdNotice', { count: String(created.length) }), false)
      } catch (error) {
        setNotice(t('shortcuts.failedNotice', { error: String(error) }), true)
      }
      break
    case 'reset-auto-tune':
      await applyHardwareTune(defaultTuneCardForHardware())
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
    case 'install-update':
      if (updateInfo?.updateAvailable) {
        releaseNotesModalOpen = true
        syncQuickModal()
        void refreshUpdateSpaceCheck()
      }
      break
    case 'recheck-update-space':
      await refreshUpdateSpaceCheck()
      break
    case 'confirm-install-update': {
      await refreshRebarStatus()
      if (isRebarBlocked()) {
        syncQuickModal()
        break
      }
      await refreshUpdateSpaceCheck()
      const space = activeUpdateSpace()
      if (space && !space.ok) {
        syncQuickModal()
        break
      }
      releaseNotesModalOpen = false
      syncQuickModal()
      await installUpdate()
      break
    }
    case 'close-release-notes':
      releaseNotesModalOpen = false
      updateDismissed = true
      syncQuickModal()
      drawUpdateUi()
      break
    case 'dismiss-update':
      updateDismissed = true
      drawUpdateUi()
      break
    case 'previous-update-rollback':
      if (previousUpdateStatus?.available && previousUpdateStatus.switchMode !== 'offline_rollback') {
        await rollbackToPreviousUpdate(true)
        break
      }
      rebarModalOpen = false
      v084ModalOpen = true
      syncQuickModal()
      break
    case 'open-v084-modal':
      rebarModalOpen = false
      v084ModalOpen = true
      syncQuickModal()
      break
    case 'open-rebar-modal':
      if (rebarStatus && rebarStatus.status !== 'ready') {
        rebarModalOpen = true
        syncQuickModal()
      }
      break
    case 'close-rebar-modal':
      rebarModalOpen = false
      syncQuickModal()
      break
    case 'close-v084-modal':
      if (!previousRollbackBusy) {
        v084ModalOpen = false
        syncQuickModal()
      }
      break
    case 'confirm-v084-switch':
      await rollbackToPreviousUpdate()
      break
    case 'titlebar-update':
      if (updateInfo?.updateAvailable) {
        releaseNotesModalOpen = true
        syncQuickModal()
        void refreshUpdateSpaceCheck()
      } else {
        await checkForUpdates(true)
      }
      break
    case 'open-dev-settings':
      try {
        await invoke<void>('open_windows_developer_settings')
      } catch (error) {
        setNotice(error, true)
      }
      break
    case 'recheck-rebar':
      await refreshRebarStatus()
      break
    case 'auto-enable-rebar':
      await runAutoEnableRebar()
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

async function refreshRebarStatus(): Promise<void> {
  try {
    rebarStatus = await invoke<NativeRebarStatus>('native_rebar_status')
  } catch {
    rebarStatus = null
  }
  if (!isRebarBlocked()) rebarModalOpen = false
  if (quickPlayMode || tab === 'Play' || tab === 'Setup') renderPane()
  updateChrome()
  if (rebarModalOpen || releaseNotesModalOpen) syncQuickModal(true)
}

async function runAutoEnableRebar(): Promise<void> {
  if (rebarAutoEnabling) return
  rebarAutoEnabling = true
  if (quickPlayMode || tab === 'Play') renderPane()
  if (rebarModalOpen || releaseNotesModalOpen) syncQuickModal(true)
  try {
    rebarStatus = await invoke<NativeRebarStatus>('auto_enable_rebar', {
      larpExe: config.paths.larpExe || null,
    })
    if (rebarStatus.status === 'ready') {
      rebarModalOpen = false
      setNotice(t('rebar.autoEnableDone'), false)
    } else {
      setNotice(t('rebar.autoEnableStillOff'), true)
    }
  } catch (error) {
    setNotice(error, true)
  } finally {
    rebarAutoEnabling = false
    if (quickPlayMode || tab === 'Play' || tab === 'Setup') renderPane()
    updateChrome()
    if (rebarModalOpen || releaseNotesModalOpen) syncQuickModal(true)
  }
}

async function refreshPreviousUpdateStatus(): Promise<void> {
  try {
    previousUpdateStatus = await invoke<PreviousUpdateStatus>('previous_update_status')
  } catch {
    previousUpdateStatus = undefined
  }
  updateTitlebarRollbackUi()
  if (v084ModalOpen) syncQuickModal(true)
}

async function rollbackToPreviousUpdate(restorePreviousSnapshot = false): Promise<void> {
  if (previousRollbackBusy || updateInstalling) return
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
  previousRollbackBusy = true
  const statusMsg =
    restorePreviousSnapshot && previousUpdateStatus?.previousVersion
      ? t('updates.titlebarRollbackBusy', { version: previousUpdateStatus.previousVersion })
      : t('updates.v084Switching')
  updateProgress = { stage: 'checking', message: statusMsg, bytes: 0, total: null }
  setNotice(statusMsg)
  updateTitlebarRollbackUi()
  if (v084ModalOpen) syncQuickModal(true)
  updateChrome()
  try {
    await flushPendingStateBeforeRestart()
    if (restorePreviousSnapshot) {
      await invoke<UpdateInfo>('rollback_to_previous_update', { larpExe: config.paths.larpExe })
    } else {
      await invoke<UpdateInfo>('switch_to_legacy_v084', { larpExe: config.paths.larpExe })
    }
  } catch (error) {
    previousRollbackBusy = false
    updateProgress = undefined
    updateTitlebarRollbackUi()
    if (v084ModalOpen) syncQuickModal(true)
    updateChrome()
    setNotice(error, true)
  }
}

function drawUpdateUi(): void {
  const version = boot.appVersion
  const hasUpdate = Boolean(updateInfo?.updateAvailable)
  const titlebarUpdateBtn = el<HTMLButtonElement>('titlebar-update-btn')
  if (titlebarUpdateBtn) {
    titlebarUpdateBtn.disabled = !boot.updatesEnabled || updateChecking || updateInstalling
    titlebarUpdateBtn.classList.toggle('has-update', hasUpdate && !updateInstalling)
    titlebarUpdateBtn.classList.toggle('is-checking', updateChecking && !updateInstalling)
    titlebarUpdateBtn.classList.toggle('is-installing', updateInstalling)
    titlebarUpdateBtn.classList.toggle('is-error', updateCheckError && !updateChecking && !updateInstalling && !hasUpdate)
    if (!boot.updatesEnabled) {
      titlebarUpdateBtn.title = t('actions.localBuild')
      titlebarUpdateBtn.innerHTML = `<span class="dot hollow"></span><span>v${esc(version)}</span>`
    } else if (updateInstalling) {
      const p = updateProgress
      const hasTotal = p?.total != null && p.total > 0
      const pct = hasTotal ? Math.min(100, Math.round((p!.bytes / p!.total!) * 100)) : null
      titlebarUpdateBtn.title = t('actions.updating')
      titlebarUpdateBtn.innerHTML = `<span class="dot live"></span><span>${esc(pct != null ? `${t('actions.updating')} ${pct}%` : t('actions.updating'))}</span>`
    } else if (updateChecking) {
      titlebarUpdateBtn.title = t('actions.checking')
      titlebarUpdateBtn.innerHTML = `<span class="dot hollow"></span><span>${esc(t('actions.checking'))}</span>`
    } else if (hasUpdate && updateInfo) {
      const lbl = t('actions.updateAvailableLabel', { version: updateInfo.latestVersion })
      titlebarUpdateBtn.title = t('updates.availableTitle', { version: updateInfo.latestVersion })
      titlebarUpdateBtn.innerHTML = `<span class="dot live"></span><span>${esc(lbl)}</span>`
    } else if (updateCheckError) {
      titlebarUpdateBtn.title = t('actions.checkUpdates')
      titlebarUpdateBtn.innerHTML = `<span class="dot warn"></span><span>v${esc(version)}</span>`
    } else {
      titlebarUpdateBtn.title = `${t('brand.wordmark')} v${version} — ${t('actions.checkUpdates')}`
      titlebarUpdateBtn.innerHTML = `<span class="dot ok"></span><span>v${esc(version)}</span>`
    }
  }

  const railBtn = el<HTMLButtonElement>('rail-update-btn')
  if (railBtn) {
    railBtn.disabled = !boot.updatesEnabled || updateChecking || updateInstalling
    railBtn.classList.toggle('has-update', hasUpdate)
    if (!boot.updatesEnabled) {
      railBtn.title = t('actions.localBuild')
      railBtn.innerHTML = `<span class="rail-update-ver">v${esc(version)}</span><span class="rail-update-label">${esc(t('actions.localBuild'))}</span>`
    } else if (updateInstalling) {
      railBtn.innerHTML = `<span class="rail-update-row"><span class="dot live"></span><span class="rail-update-label">${esc(t('actions.updating'))}</span></span>`
    } else if (updateChecking) {
      railBtn.innerHTML = `<span class="rail-update-ver">v${esc(version)}</span><span class="rail-update-label">${esc(t('actions.checking'))}</span>`
    } else if (hasUpdate && updateInfo) {
      railBtn.innerHTML = `<span class="rail-update-row"><span class="dot live"></span><span class="rail-update-label">${esc(t('actions.updateAvailableLabel', { version: updateInfo.latestVersion }))}</span></span>`
      railBtn.title = t('updates.availableTitle', { version: updateInfo.latestVersion })
    } else {
      railBtn.innerHTML = `<span class="rail-update-ver">v${esc(version)}</span><span class="rail-update-label">${esc(t('actions.checkUpdates'))}</span>`
      railBtn.title = `${t('brand.wordmark')} v${version} — ${t('actions.checkUpdates')}`
    }
  }

  const banner = el('update-banner')
  if (!banner) return
  const show = updateInstalling || (Boolean(updateInfo?.updateAvailable) && !updateDismissed)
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
    const sizeText = updateInfo.assetSize ? ` · ${formatBytes(updateInfo.assetSize)}` : ''
    const busy = isBusyProcess() || runtimeBusy
    const space = activeUpdateSpace()
    const badDrive = space && !space.ok ? space.drives.find(d => !d.ok) : undefined
    const metaText = badDrive
      ? t('updates.spaceBannerNeed', {
          drive: badDrive.drive,
          shortage: formatGbShort(badDrive.shortageBytes),
        })
      : t('updates.availableMeta', { current: updateInfo.currentVersion, size: sizeText, source: updateInfo.source ?? 'GitHub' })
    const btnLabel = badDrive ? t('updates.reviewSpaceBtn') : t('actions.updateAndRestart')
    banner.innerHTML = `
      <div class="update-banner-head">
        <div class="update-banner-copy">
          <strong>${esc(t('updates.availableTitle', { version: updateInfo.latestVersion }))}</strong>
          <small>${esc(metaText)}</small>
        </div>
        <div class="update-banner-actions">
          <button type="button" class="btn sm ghost" data-action="dismiss-update">${esc(t('actions.later'))}</button>
          <button type="button" class="btn sm primary" data-action="install-update"${busy ? ' disabled' : ''}>
            <span>${esc(btnLabel)}</span>
          </button>
        </div>
      </div>`
  }
}

async function refreshUpdateSpaceCheck(): Promise<void> {
  if (!updateInfo?.updateAvailable || checkingUpdateSpace) return
  checkingUpdateSpace = true
  if (releaseNotesModalOpen) syncQuickModal(true)
  try {
    updateSpaceCheck = await invoke<SpacePreflight>('check_update_space', {
      assetSize: updateInfo.assetSize ?? null,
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
  if (manual && updateInfo?.updateAvailable && updateDismissed) {
    updateDismissed = false
    drawUpdateUi()
    void refreshUpdateSpaceCheck()
    return
  }
  updateChecking = true
  updateCheckError = false
  drawUpdateUi()
  try {
    const info = await invoke<UpdateInfo>('check_update')
    updateInfo = info
    updateCheckError = false
    updateSpaceCheck = info.spaceCheck ?? null
    void refreshPreviousUpdateStatus()
    if (info.updateAvailable) {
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
    } else if (manual) {
      setNotice(t('updates.upToDate', { version: info.currentVersion }))
    }
  } catch (error) {
    updateCheckError = true
    if (manual) setNotice(error, true)
  } finally {
    updateChecking = false
    drawUpdateUi()
  }
}

async function installUpdate(): Promise<void> {
  if (updateInstalling || previousRollbackBusy) return
  if (isBusyProcess()) {
    setNotice(t('updates.stopFirst'), true)
    return
  }
  if (runtimeBusy) {
    setNotice(t('updates.waitRuntimes'), true)
    return
  }
  if (isRebarBlocked()) {
    rebarModalOpen = true
    syncQuickModal()
    setNotice(t('rebar.gateTitle'), true)
    return
  }
  updateInstalling = true
  updateDismissed = false
  updateProgress = { stage: 'checking', message: t('updates.starting'), bytes: 0, total: null }
  updateChrome()
  try {
    await flushPendingStateBeforeRestart()
    await invoke<UpdateInfo>('install_update', { larpExe: config.paths.larpExe })
  } catch (error) {
    updateInstalling = false
    updateProgress = undefined
    const raw = String(error ?? '')
    if (raw.includes('REBAR_REQUIRED')) {
      await refreshRebarStatus()
      rebarModalOpen = Boolean(rebarStatus && rebarStatus.status !== 'ready')
      syncQuickModal()
      setNotice(t('rebar.gateTitle'), true)
    } else {
      setNotice(error, true)
    }
    updateChrome()
  }
}

/* ============================================================================
 * Event Delegation & Keyboard Navigation
 * ============================================================================ */

function wireEvents(): void {
  app.addEventListener('click', async event => {
    const target = event.target as HTMLElement

    if (target.id === 'release-notes-backdrop') {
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

    if (target.id === 'v084-switch-modal' && !previousRollbackBusy) {
      v084ModalOpen = false
      syncQuickModal()
      return
    }

    if (target.id === 'reboot-guard-modal') {
      pendingPlayAfterReboot = null
      rebootModalOpen = false
      syncQuickModal()
      return
    }

    if (target.id === 'rebar-eligibility-modal') {
      rebarModalOpen = false
      syncQuickModal()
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

    const tuneCardEl = target.closest<HTMLElement>('[data-tune-preset]')
    const button = target.closest<HTMLButtonElement>('button')
    if (button?.dataset.action === 'set-vram-variant') {
      event.stopPropagation()
    } else if (!button && tuneCardEl) {
      const cardMode = tuneCardEl.dataset.tunePreset
      if (cardMode && cardMode !== 'custom') {
        try {
          await applyHardwareTune(cardMode as TunePresetId)
        } catch (error) {
          setNotice(error, true)
        }
      }
      return
    }
    if (!button) return

    try {
      if (button.dataset.setLang) {
        const next = setLang(button.dataset.setLang)
        try {
          await invoke<string>('set_language', { language: next })
        } catch {
          // Keep in-memory language even outside Tauri context
        }
        if (quickPlayMode) mountQuickPlayShell()
        else mountShell()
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
      } else if (button.dataset.controlsSubtab) {
        const nextSub = button.dataset.controlsSubtab === 'controller' ? 'controller' : 'keyboard'
        if (nextSub !== controlsSubTab) {
          capturingBind = null
          controlsSubTab = nextSub
          drawSettingsTabContent()
          const canvas = el('canvas')
          if (canvas) canvas.scrollTop = 0
        }
        return
      } else if (button.dataset.kbPrompts) {
        await applyHomePrompts(button.dataset.kbPrompts as PromptStyle)
        return
      } else if (button.dataset.kbAutocenter && bindingsState) {
        bindingsState.vehicleAutoCenter = button.dataset.kbAutocenter as AutoCenterMode
        drawSettingsTabContent()
        void persistBindings(t('keybinds.autoCenter'))
        return
      } else if (button.dataset.tunePreset) {
        if (button.dataset.tunePreset === 'custom') {
          const prevMode = normalizeTuneMode(config.autoTuneMode)
          if (VRAM_TUNE_CARDS[prevMode]) {
            lastQuickVramCard = prevMode as TuneCardId
          } else if (!lastQuickVramCard) {
            lastQuickVramCard = defaultTuneCardForHardware()
          }
          if (config.autoTuneMode !== 'custom' || config.v10TuneMode !== 'custom') {
            config.autoTuneMode = 'custom'
            config.v10TuneMode = 'custom'
            void saveConfig()
          }
          quickModalOpen = true
          syncQuickModal()
          if (tab === 'Play') renderPane()
        } else {
          await applyHardwareTune(button.dataset.tunePreset as TunePresetId)
        }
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
      } else if (button.dataset.saveAction) {
        if (saveProfilesBusy || isBusyProcess() || nativeProgress) return
        const act = button.dataset.saveAction
        const active = saveProfiles.find(p => p.active) ?? saveProfiles[0]
        if (act === 'open-create') {
          saveDialogMode = { kind: 'create' }
          syncQuickModal()
        } else if (act === 'open-rename' && active) {
          saveDialogMode = { kind: 'rename', profile: active }
          syncQuickModal()
        } else if (act === 'open-delete' && active && saveProfiles.length > 1) {
          saveDialogMode = { kind: 'delete', profile: active }
          syncQuickModal()
        }
        return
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
          setLaunchOptionValue(key as keyof LaunchOptions, defVal ?? null)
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
    } else if (target.dataset.engineMode && target instanceof HTMLSelectElement) {
      const next = target.value as EngineModeOption
      const mode: EngineModeOption = next === 'classic' || next === 'native' ? next : 'auto'
      setConfiguredEngineMode(mode)
      void saveConfig(`${t('dualEngine.engineModeLabel')}: ${mode}`).finally(() => {
        void refreshDualEngineStatus()
      })
    } else if (target.dataset.option) {
      handleLaunchInput(target, target.dataset.option as keyof LaunchOptions)
    } else if (target.dataset.saveSelect && target instanceof HTMLSelectElement) {
      const nextId = target.value
      if (nextId && config.paths.dataDir && !saveProfilesBusy && !isBusyProcess() && !nativeProgress) {
        saveProfilesBusy = true
        if (tab === 'Play' || quickPlayMode) renderPane()
        void switchSaveProfile(config.paths.dataDir, nextId)
          .then(async () => {
            await refreshSaveProfiles()
            await refreshSettings()
            setNotice(t('saves.switchedNotice'))
          })
          .catch(error => {
            setNotice(error, true)
          })
          .finally(() => {
            saveProfilesBusy = false
            if (tab === 'Play' || quickPlayMode) renderPane()
          })
      }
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
      const key = target.dataset.kbNum as 'aimSensitivity' | 'sensitivity' | 'walkScale'
      const parsed = Number.parseFloat(target.value)
      if (Number.isFinite(parsed) && parsed > 0) {
        bindingsState[key] =
          key === 'aimSensitivity'
            ? Math.min(0.05, Math.max(0.00005, parsed))
            : key === 'walkScale'
              ? Math.min(1, Math.max(0.05, parsed))
              : Math.min(5, Math.max(0.005, parsed))
        drawSettingsTabContent()
        const label =
          key === 'aimSensitivity'
            ? t('keybinds.aimSens')
            : key === 'walkScale'
              ? trExact(walkScaleControl.label)
              : t('keybinds.stickSens')
        void persistBindings(t('status.savedPrefix', { label }))
      } else {
        target.value = String(bindingsState[key])
      }
    }
  })

  app.addEventListener('keydown', event => {
    if (event.key !== 'Enter' && event.key !== ' ') return
    const target = event.target as HTMLElement | null
    if (!target || target.closest('.vram-mode-btn')) return
    const card = target.closest<HTMLElement>(
      '[data-action="smart-tune"][role="button"], [data-tune-preset][role="button"]',
    )
    if (!card) return
    event.preventDefault()
    card.click()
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
      } else if (
        key === 'first_person_fov' ||
        key === 'color_temperature' ||
        key === 'nr_color_tone' ||
        hdrSliderFields.includes(key)
      ) {
        saveTitleSetting(key, fovSetting(definitions.get(key)?.choices ?? [], idx), undefined, 180)
        syncSliderInPlace(key)
      } else if (key === 'gamma') {
        saveTitleSetting(key, String(idx), undefined, 180)
        syncSliderInPlace(key)
      }
    } else if (target.dataset.kbRange && bindingsState) {
      const key = target.dataset.kbRange as 'aimSensitivity' | 'sensitivity' | 'walkScale'
      const parsed = Number.parseFloat(target.value)
      if (Number.isFinite(parsed) && parsed > 0) {
        bindingsState[key] =
          key === 'walkScale' ? Math.min(1, Math.max(0.05, parsed)) : parsed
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

      if (event.key === 'Escape' && rebootModalOpen) {
        event.preventDefault()
        event.stopPropagation()
        pendingPlayAfterReboot = null
        rebootModalOpen = false
        syncQuickModal()
        return
      }

      if (event.key === 'Escape' && releaseNotesModalOpen) {
        event.preventDefault()
        event.stopPropagation()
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

    if (event.target instanceof HTMLElement && event.target.closest('.controls-subtabs[role="tablist"]')) {
      const subTabs: Array<'keyboard' | 'controller'> = ['keyboard', 'controller']
      const currentIdx = Math.max(0, subTabs.indexOf(controlsSubTab))
      const isRtl = document.documentElement.dir === 'rtl'
      let nextIdx: number | null = null
      if (event.key === 'ArrowRight') nextIdx = (currentIdx + (isRtl ? subTabs.length - 1 : 1)) % subTabs.length
      else if (event.key === 'ArrowLeft') nextIdx = (currentIdx + (isRtl ? 1 : subTabs.length - 1)) % subTabs.length
      else if (event.key === 'Home') nextIdx = 0
      else if (event.key === 'End') nextIdx = subTabs.length - 1
      if (nextIdx !== null) {
        event.preventDefault()
        capturingBind = null
        controlsSubTab = subTabs[nextIdx]
        drawSettingsTabContent()
        document.querySelector<HTMLButtonElement>(`[data-controls-subtab="${controlsSubTab}"]`)?.focus()
        return
      }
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
  return config.simpleMode
    ? TABS.filter(item => item.id === 'Play' || item.id === 'Mods' || item.id === 'Settings')
    : TABS
}

function mountShell(): void {
  const nextLang = getLang() === 'ar' ? 'en' : 'ar'
  const nextLangLabel = getLang() === 'ar' ? t('brand.langEnglish') : t('brand.langArabic')
  const navTabs = visibleNavTabs()
  app.innerHTML = `
    <div class="app-frame" id="app-frame">
      <div class="titlebar">
        <button type="button" class="titlebar-brand" data-action="dukkan-home" title="${esc(t('brand.websiteLink'))}">
          <img src="${dukkanMarkUrl}" alt="" aria-hidden="true">
          <span>${esc(t('brand.websitePill'))}</span>
        </button>
        <div class="titlebar-drag" data-tauri-drag-region></div>
        <div class="titlebar-right">
          <button type="button" class="titlebar-rollback is-switch-online" id="titlebar-rollback-btn" data-action="open-v084-modal"></button>
          <button type="button" id="titlebar-update-btn" class="titlebar-update-btn" data-action="titlebar-update"></button>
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
            <div class="rail-version-card">
              <button type="button" class="rail-update-btn" id="rail-update-btn" data-action="check-update" title="${esc(t('actions.checkUpdates'))}">
                <span class="rail-update-ver"></span>
                <span class="rail-update-label">${esc(t('actions.checkUpdates'))}</span>
              </button>
            </div>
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
          </footer>
        </div>
      </div>
    </div>
    <div id="modal-root" hidden></div>`
  syncQuickModal(true)
  updateTitlebarRollbackUi()
}

function renderQuickPlayView(): string {
  const gate = getPlayGateState()
  const isPlaying = !!process?.active && process.kind === 'play' && !nativeProgress
  const btnDisabled = isPlaying ? !gate.canStopActive : !gate.canLaunchPlay
  const profileLocked = isBusyProcess() || Boolean(nativeProgress)
  return `
    <div class="quick-play-card">
      <div class="quick-play-art-wrap">
        <img class="quick-play-art" src="${gtaQuickPlayUrl}" alt="Grand Theft Auto 6">
        <div class="quick-play-art-scrim"></div>
        <div class="quick-play-art-badge">
          <img src="${dukkanMarkUrl}" alt="" aria-hidden="true">
          <span>${esc(t('brand.engineBadge'))}</span>
        </div>
      </div>
      <div class="quick-play-body">
        <div class="quick-play-head">
          <div>
            <div class="quick-play-title-row">
              <h1 class="quick-play-title">Grand Theft Auto 6</h1>
              ${renderDualEngineBadgeHtml()}
            </div>
            <p class="quick-play-sub" id="quick-play-sub">${esc(gate.heroSub)}</p>
          </div>
          <span class="dukkan-hero-status" id="quick-play-status">
            <span class="dot ${gate.dotClass}"></span>
            <span>${esc(gate.statusText)}</span>
          </span>
        </div>
        ${
          ready
            ? renderSavePickerStrip({
                profiles: saveProfiles,
                loading: saveProfilesLoading,
                busy: saveProfilesBusy,
                locked: profileLocked,
                compact: true,
              })
            : `<p class="setting-desc">${esc(t('quickPlay.setupNeeded'))}</p>`
        }
        ${renderQuickPlayRuntimeBar()}
        ${renderQuickPlayV084Bar()}
        ${renderDualEngineBannersHtml()}
        <div id="quick-play-prep-area">${ready ? renderHeroShaderArea(gate, true) : ''}</div>
        <div class="quick-play-actions">
          <button type="button" class="btn primary btn-launch btn-hero-play${isPlaying ? ' is-running' : ''}" id="quick-play-launch" data-action="hero-play" data-state-key="${esc(`${isPlaying ? '1' : '0'}|${gate.buttonLabel}`)}"${btnDisabled ? ' disabled' : ''}>
            ${isPlaying ? icons.stop : icons.play}<span>${esc(gate.buttonLabel)}</span>
          </button>
          <button type="button" class="btn sm ghost quick-play-expand-btn" data-action="expand-full-view">
            ${icons.settings}<span>${esc(t('quickPlay.fullView'))}</span>
          </button>
        </div>
      </div>
    </div>`
}

function mountQuickPlayShell(): void {
  const nextLang = getLang() === 'ar' ? 'en' : 'ar'
  const nextLangLabel = getLang() === 'ar' ? t('brand.langEnglish') : t('brand.langArabic')
  app.innerHTML = `
    <div class="app-frame is-quick-play" id="app-frame">
      <div class="titlebar">
        <button type="button" class="titlebar-brand" data-action="dukkan-home" title="${esc(t('brand.websiteLink'))}">
          <img src="${dukkanMarkUrl}" alt="" aria-hidden="true">
          <span>${esc(t('brand.websitePill'))}</span>
        </button>
        <div class="titlebar-drag" data-tauri-drag-region></div>
        <div class="titlebar-right">
          <button type="button" class="titlebar-rollback is-switch-online" id="titlebar-rollback-btn" data-action="open-v084-modal"></button>
          <button type="button" class="dukkan-lang-toggle" data-set-lang="${nextLang}" title="${esc(t('brand.langSwitchTooltip'))}"><span class="lang-full">${esc(nextLangLabel)}</span><span class="lang-short" aria-hidden="true">${nextLang === 'en' ? 'EN' : 'ع'}</span></button>
          <button type="button" class="titlebar-audio${audioMuted ? ' is-muted' : ''}" id="titlebar-audio-btn" data-action="toggle-audio" title="${esc(audioMuted ? t('audio.unmute') : t('audio.mute'))}" aria-label="${esc(audioMuted ? t('audio.unmute') : t('audio.mute'))}" aria-pressed="${audioMuted}">
            ${audioMuted ? icons.volumeOff : icons.volumeOn}
          </button>
          <div class="win-controls" aria-label="${esc(t('window.controlsLabel'))}">
            <button type="button" class="win-btn" data-action="win-min" title="${esc(t('window.minimize'))}" aria-label="${esc(t('window.minimize'))}">${icons.winMin}</button>
            <button type="button" class="win-btn close" data-action="win-close" title="${esc(t('window.close'))}" aria-label="${esc(t('window.close'))}">${icons.winClose}</button>
          </div>
        </div>
      </div>
      <main class="quick-play-shell" id="canvas">
        <div class="notice" id="notice" role="status" hidden></div>
        <div id="pane">${renderQuickPlayView()}</div>
      </main>
    </div>
    <div id="modal-root" hidden></div>`
  syncQuickModal(true)
  updateTitlebarRollbackUi()
}

async function expandToFullWindow(): Promise<void> {
  try {
    await invoke<void>('set_full_window_mode')
  } catch {
    // Allow preview fallback outside Tauri window resize
  }
  if (!quickPlayMode) return
  quickPlayMode = false
  mountShell()
  applyThemeToDocument(config.theme)
  renderPane()
  renderNotice()
  drawUpdateUi()
  updateTitlebarRollbackUi()
  void syncViewportScale()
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
  document.addEventListener('keydown', event => {
    if (event.key === 'Tab') document.documentElement.dataset.tabbing = ''
  }, true)
  document.addEventListener('pointerdown', () => delete document.documentElement.dataset.tabbing, true)
  initPicker()

  const launchMode = await invoke<LaunchMode>('get_launch_mode').catch((): LaunchMode => ({ quickPlay: false }))
  quickPlayMode = Boolean(launchMode.quickPlay)

  if (!quickPlayMode) {
    void syncViewportScale()
  }
  window.addEventListener('resize', () => {
    if (!quickPlayMode) void syncViewportScale()
  })
  window.setTimeout(() => {
    if (!quickPlayMode) void syncViewportScale()
  }, 120)

  boot = await invoke<Bootstrap>('bootstrap')
  setLang(boot.language ?? navigator.language)
  config = boot.config
  definitions = new Map(boot.definitions.map(def => [def.key, def]))
  if (quickPlayMode) mountQuickPlayShell()
  else mountShell()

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
        nativeCanceling = false
        nativeProgress = null
        telemetry.startedAt = null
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
        if (process.kind === 'play') {
          void refreshSettings()
          void refreshNativeState()
          void refreshSaveProfiles()
        }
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
        updateSavePickerLockState()
      }
    }),
    listen<NativeProgress | null>('native-progress', ({ payload }) => {
      const prev = nativeProgress
      nativeProgress = payload
      if (!payload) {
        nativeCanceling = false
        if (prev !== null && process?.active) {
          nativeStateRefreshing = true
          void refreshNativeState()
        }
      }
      const isLiveTick =
        prev !== null &&
        payload !== null &&
        prev.phase === payload.phase &&
        prev.begins === payload.begins
      if (!isLiveTick) {
        updateChrome()
      } else {
        updateHeroButtons()
        updateHeroShaderDock()
        updateSavePickerLockState()
      }
    }),
    listen<LaunchMode>('launch-mode-changed', ({ payload }) => {
      const nextQuickPlay = Boolean(payload?.quickPlay)
      if (nextQuickPlay === quickPlayMode) return
      quickPlayMode = nextQuickPlay
      if (quickPlayMode) {
        tab = 'Play'
        mountQuickPlayShell()
        appliedViewportZoom = 1
        void getCurrentWebview().setZoom(1).catch(() => {})
      } else {
        mountShell()
        renderPane()
        void syncViewportScale()
      }
      applyThemeToDocument(config.theme)
      renderNotice()
      drawUpdateUi()
      updateTitlebarRollbackUi()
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
      if (quickPlayMode || tab === 'Play') updateAutoPrepBannerLive()
      if (tab === 'Runtimes') drawRuntimeProgress()
    }),
    listen<ArabicProgress>('arabic-progress', ({ payload }) => {
      arabicProgress = payload
      if ((quickPlayMode || tab === 'Play') && arabicBusy) updateArabicProgressLive()
    }),
    listen<UpdateProgress>('update-progress', ({ payload }) => {
      updateProgress = payload
      drawUpdateUi()
      if (v084ModalOpen && previousRollbackBusy) syncQuickModal(true)
    }),
    listen<ClassicPrepProgress>('classic-prep-progress', ({ payload }) => {
      classicPrepBusy = true
      const raw = payload ?? {}
      const computedPct =
        raw.percent ??
        (raw.done != null && raw.total ? (raw.done / raw.total) * 100 : null)
      classicPrepProgress = { ...raw, percent: computedPct }
      updateHeroShaderDock()
      updateHeroButtons()
      updateChrome()
    }),
    listen<ClassicPrepDone>('classic-prep-done', async ({ payload }) => {
      classicPrepBusy = false
      classicPrepCanceling = false
      classicPrepProgress = null
      const shouldLaunch = classicPrepAutoLaunch
      classicPrepAutoLaunch = false
      await refreshDualEngineStatus()
      if (payload?.cancelled) {
        setNotice(t('dualEngine.classicPrepCanceled'))
      } else if (payload?.ok) {
        setNotice(t('dualEngine.classicPrepDone'))
        if (shouldLaunch && !isBusyProcess()) {
          void launchProcess('play')
        }
      } else {
        setNotice(payload?.error || t('dualEngine.classicPrepFailed'), true)
      }
      updateHeroShaderDock()
      updateHeroButtons()
      updateChrome()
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
  void refreshPreviousUpdateStatus()
  void refreshRebarStatus()
  void refreshRebootStatus()
  const dualEngineReady = refreshDualEngineStatus()
  const settingsReady = refreshSettings().then(() => {
    settingsLoaded = true
  })
  void readyPromise
  await settingsReady
  void refreshBindings()
  void refreshMfgStatus()
  void refreshSaveProfiles()
  void (async () => {
    await readyPromise
    if (!config.paths.larpExe) return
    void refreshArabicMod()
    await refreshRuntimes(false)
    if (!autoRuntimeAttempted && corePackages().some(p => p.status !== 'Verified')) {
      autoRuntimeAttempted = true
      await ensureAllRuntimesInstalled({ silent: true })
    }
    if (ready && areRuntimesReady()) {
      void refreshNativeState()
    }
  })()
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
      await Promise.all([settingsReady, dualEngineReady])
      await resolveHardwareProfile()
      const sig = `v7|${activePresetEngine()}|${result.gpu ?? ''}|${result.vramBytes ?? 0}|${result.logicalCores ?? 0}|${result.cpu ?? ''}`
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
          const targetMode: TunePresetId =
            !boot.hasSavedConfig && !config.v10TuneMode
              ? defaultTuneCardForHardware()
              : (() => {
                  const normalized = normalizeTuneMode(config.v10TuneMode ?? config.autoTuneMode)
                  return normalized === 'custom' ? defaultTuneCardForHardware() : normalized
                })()
          await applyHardwareTune(targetMode, { silent: true, signature: sig })
        } else {
          let configDirty = false
          if (decision === 'refresh-sig') {
            config.autoTunedSignature = sig
            configDirty = true
          }
          const normalized = normalizeTuneMode(config.v10TuneMode ?? config.autoTuneMode)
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
              config.v10TuneMode = 'custom'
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
  if (!info || experimentalChannelBusy || !experimentalUnlocked || previousRollbackBusy || updateInstalling) return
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
