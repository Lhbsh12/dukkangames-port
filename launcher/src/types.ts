export type Values = Record<string, string>
export type Tab = 'Play' | 'Setup' | 'Settings' | 'Runtimes' | 'Mods' | 'Console'
export type ProcessKind = 'play' | 'shaders' | 'profile'
export type SettingsTab = 'graphics' | 'hdr' | 'upscaling' | 'keybinds' | 'game' | 'advanced'
export type TunePresetId = '6gb-vram' | '8gb-vram' | '10gb-vram' | '12gb-vram' | 'series-x' | 'ps5-pro' | 'custom'
export type TuneCardId = Exclude<TunePresetId, 'custom'>
export type TuneMode = TunePresetId
export type VramTierStyle = 'performance' | 'balanced' | 'quality' | 'ultra'
export type GpuTier = 'rtx50' | 'rtx40' | 'rtx2030' | 'fallback'
export type CpuTier = 'low' | 'mid' | 'high'
export type SprintMode = 'click' | 'hold' | 'tap' | 'holda'
export type PromptStyle = 'auto' | 'keys' | 'xbox' | 'playstation'
export type AutoCenterMode = 'auto' | 'off' | 'on'
export type LogFilter = 'all' | 'game' | 'shaders'
export type ArabicMode = 'off' | 'subtitles' | 'full'
export type ArabicFont = 'ibm_plex' | 'thmanyah_sans' | 'thmanyah_serif' | 'tahoma'

export interface ArabicModStatus {
  installed: boolean
  activeMode: ArabicMode
  activeFont: ArabicFont
  missingCount: number
  modsDir?: string | null
  repaired?: boolean
}

export interface ArabicProgress {
  stage: string
  message: string
  bytes: number
  total: number | null
}

export interface Paths {
  gameDir: string
  larpExe: string
  dataDir: string
  cacheDir: string
  bindings: string
  shaderReplace: string
  modsDir: string
}

export interface LaunchOptions {
  console: string
  resolution: string
  skipIntro: boolean
  streamBudget: number | null
  cardBudget: number | null
  ultimateEdition: boolean
  viceCityPack: boolean
  dlssPreset: string
  dlssInt8: string
  rt: string
  mipBias: number | null
  subrenderWorkers: number
  lazyPipelines: boolean
  perfOverlay: boolean
  ultrawide: boolean
  allowTearing: boolean
  vsync: boolean
  asyncCompute: boolean
  weatherFix: boolean
  dsTriggers: boolean
  dsTriggerStrength: string
  dsLightbar: string
  dsHaptics: boolean
  dsSpeaker: boolean
  dsSpeakerReviewed: boolean
  keyboardMouse: boolean
  dsSpeakerGainDb: number | null
  dsHapticsGainDb: number | null
  dsPoliceRadio: boolean
  dsPs5Feel: 'auto' | 'on' | 'off' | string
  dsHapticsLog: boolean
  xboxLed: string
  dstorageCacheGb: number | null
  useMfgUnlocker: boolean
  mfgUnlocker: string
  keptMipsMb: number | null
  prepareMode: 'full' | 'balanced' | 'fast'
  hidePipelineBanner: boolean
  autoMinimize: boolean
  gameLanguage: string
  rainFix: boolean
  gpuCrashDiagnostics: boolean
  dsInput: 'auto' | 'native' | 'sdl'
  shaderReplaceMode: 'auto' | 'native' | 'pack'
  cpuCoresPolicy: 'fast' | 'tiers' | 'title' | 'spread' | 'free'
  nvapiCvv: boolean
  memoryMode: 'auto' | 'low_ram'
  frameGenerator: 'auto' | 'dlss' | 'fsr' | 'mvfg' | 'ditto' | 'xess' | 'skodar'
  dualsenseSpeaker?: boolean
  overlayLegacy: boolean
  pcControlsMode?: 'jf_native' | 'classic'
  engine?: 'auto' | 'classic' | 'native'
}

export interface Theme {
  preset: string
  colors: Values
}

export interface Config {
  paths: Paths
  launch: LaunchOptions
  theme: Theme
  simpleMode: boolean
  autoTuneMode: TuneMode
  v10TuneMode?: TunePresetId | string | null
  vramTierStyle?: VramTierStyle | null
  vramTierStyles?: Partial<Record<TuneCardId, VramTierStyle>>
  vramTierOverrides?: Record<string, Values>
  autoTunedSignature: string
  arabicMode: ArabicMode
  arabicFont: ArabicFont
  updateChannel?: 'stable' | 'experimental' | string
  activeProfile?: string | null
  lastActiveEngine?: string | null
  desktopShortcutsInitialized?: boolean
}

export interface HardwareProfile {
  tier: GpuTier
  cpuTier: CpuTier
  cpuTuned?: boolean
  isRtx: boolean
  supportsMfgSelector: boolean
  console: string
  resolution: string
  ultrawide: boolean | null
  texture: string
  upscaler: string
  upscalerMode: string
  dlssPreset: string
  dlssInt8: string
  frameGeneration: string
  frameGenerator: string
  useMfgUnlocker: boolean
  reflex: string
  drawScale: string
  crowdDensity: string
  trafficDensity: string
  smallCullThreshold: string
  frameRate: string
  motionBlur: string
  subrenderWorkers: number
  asyncCompute: boolean
  allowTearing: boolean
  vsync: boolean
  rainFix: boolean
  upscalerSharpening: string
  hdr: string
  keptMipsMb?: number | null
  streamBudget?: number | null
  gameSettings?: Values
}


export interface Definition {
  key: string
  label: string
  description: string
  choices: string[]
  defaultDetail: string | null
  advanced: boolean
  launchOnly: boolean
}

export interface Bootstrap {
  appVersion: string
  updatesEnabled: boolean
  language?: 'en' | 'ar'
  audioMuted?: boolean
  hasSavedConfig?: boolean
  config: Config
  configPath: string
  defaultLaunch: LaunchOptions
  definitions: Definition[]
  notice: string | null
  savesRecovered?: number
}

export interface GameUpdateStatus {
  updateAvailable: boolean
  installedVersion: string | null
  latestVersion: string
  setupExeFound: boolean
}

export interface DriveSpaceRequirement {
  drive: string
  requiredBytes: number
  freeBytes: number
  shortageBytes: number
  ok: boolean
}

export interface SpacePreflight {
  ok: boolean
  drives: DriveSpaceRequirement[]
}

export interface UpdateInfo {
  currentVersion: string
  latestVersion: string
  updateAvailable: boolean
  releaseName: string
  releaseUrl: string
  notes: string
  assetUrl: string | null
  assetSize: number | null
  checksumsUrl: string | null
  checksumsSigUrl: string | null
  source?: string
  spaceCheck?: SpacePreflight | null
}

export interface UpdateProgress {
  stage: string
  message: string
  bytes: number
  total: number | null
}

export interface ClassicRollbackStatus {
  available: boolean
  classicVersion: string
  classicTag: string
  confirmedUpgrade: boolean
  hasClassicCache: boolean
  capturedAtUnix: number | null
}

export interface PreviousUpdateStatus {
  available: boolean
  previousVersion: string
  targetVersion: string
  capturedAtUnix: number | null
  legacyTargetVersion: string
  switchMode: 'offline_rollback' | 'online_download'
}

export interface NativeRebarStatus {
  status: 'ready' | 'dev_mode_needed' | 'dev_mode_off' | 'compat_only' | 'rebar_off' | 'unsupported_gpu' | 'non_nvidia'
  windowsBuild: number
  needsDevMode: boolean
  devModeEnabled: boolean
  gpuName?: string | null
  gpuTier: string
  reason: string
  adapterLuid?: string | null
  driverVersion?: string | null
  transientFailure?: boolean
  uefiBoot?: boolean
  firmwareYear?: number | null
  isLaptop?: boolean
  rebarCapableGpu?: boolean
  rebarPlatformModern?: boolean
  routingCase?: number
  showOptionalRebarTip?: boolean
  showWin11Note?: boolean
  needsAutoDrsSetup?: boolean
}

export interface RebootStatus {
  required: boolean
  reasons: string[]
  clearedAfterReboot: boolean
}

export interface ShaderDiskPreflight {
  ok: boolean
  engine: string
  drive: string
  freeBytes: number
  requiredBytes: number
  shortageBytes: number
}

export interface SingleUacOutcome {
  applied: boolean
  declined: boolean
  actions: string[]
  reboot: RebootStatus
  probe: NativeRebarStatus | null
  detail: string
}

export interface EngineCapabilities {
  engine: string
  arabic: boolean
  vise: boolean
  mango: boolean
  jfNativeControls: boolean
  mfgUnlocker: boolean
  hdr: boolean
  rayReconstruction: boolean
  beerRr: boolean
  rrPreset: boolean
  nvapiCvv: boolean
  steadyIndirectLight: boolean
  farRtReflections: boolean
  requiresDlssPath: boolean
}

export interface ClassicShaderPrepReceipt {
  schema: number
  status: string
  engineBuildId: string
  gpu: string
  driverVersion: string
  console: string
  pipelines: number
  createdUtc: string
}

export interface ClassicPrepProgress {
  phase?: string
  line?: string
  message?: string
  done?: number | null
  total?: number | null
  percent?: number | null
}

export interface ClassicPrepDone {
  ok: boolean
  pipelines: number
  error?: string | null
  cancelled?: boolean
}

export interface DualEngineStatus {
  requestedEngine: string
  activeEngine: string
  fallbackReason: string | null
  transientProbeFailure: boolean
  probe: NativeRebarStatus
  nativeReady: boolean
  classicReady: boolean
  classicReceipt: ClassicShaderPrepReceipt | null
  canUpgradeToNative: boolean
  classicExePresent: boolean
  nativeCacheBytes: number
  classicCacheBytes: number
  legacyCacheBytes: number
  nativeDiskHeadroomOk: boolean
  classicDiskHeadroomOk: boolean
  driver621FgWarning: boolean
  driverVersion: string | null
  capabilities: EngineCapabilities
}

export type GpuArch = 'turing' | 'ampere' | 'ada' | 'blackwell' | 'rdna2' | 'rdna3' | 'rdna4' | 'arc' | 'unknown'

export interface Hardware {
  gpu: string | null
  arch: GpuArch
  vendorId?: number | null
  vramBytes: number | null
  logicalCores: number
  cpu?: string | null
  os: string
  driver?: string | null
  displayWidth?: number | null
  displayHeight?: number | null
  monitorMaxWidth?: number | null
  monitorMaxHeight?: number | null
}

export interface ProcessStatus {
  kind: ProcessKind
  active: boolean
  code?: string | null
  message: string
  done: number | null
  total: number | null
  failed: boolean
  shaderVerified?: boolean | null
}

export type ShaderPrepReason =
  | 'verified'
  | 'missing_paths'
  | 'never_prepared'
  | 'cache_empty'
  | 'gpu_changed'
  | 'driver_changed'
  | 'engine_updated'
  | 'shader_replace_changed'
  | 'game_changed'
  | 'cache_dir_changed'

export interface ShaderPrepStatus {
  verified: boolean
  reason: ShaderPrepReason
  cacheHasEntries: boolean
  completedAtUnix: number | null
  spaceOk?: boolean
  spaceDrive?: string | null
  spaceFreeBytes?: number | null
  spaceRequiredBytes?: number | null
  spaceShortageBytes?: number | null
}

export type PlayGateReason =
  | 'missing_paths'
  | 'activation_required'
  | 'activation_pc_mismatch'
  | 'rebar_blocked'
  | 'runtimes_installing'
  | 'runtimes_missing'
  | 'arabic_installing'
  | 'playing'
  | 'profile_running'
  | 'shaders_compiling'
  | 'shaders_checking'
  | 'shaders_low_space'
  | 'shaders_canceled'
  | 'shaders_failed'
  | 'shaders_needed'
  | 'ready'

export interface LogLine {
  source: string
  text: string
}

export interface StoredLogLine extends LogLine {
  category: 'game' | 'shaders'
  timestamp: string
}

export interface Package {
  id: string
  title: string
  detail: string
  folder: string
  optional: boolean
  status: 'Verified' | 'Installed' | 'Missing'
  missing: string[]
  mismatched: string[]
}

export interface RuntimeProgress {
  id: string
  message: string
  bytes: number
  total: number | null
}

export interface PathCheckState {
  state: 'ok' | 'missing' | 'optional' | 'error'
  detail: string
}

export interface ShaderStats {
  translated: number | null
  total: number | null
  cached: number | null
  pipelines: number | null
  pipelinesTotal: number | null
}

export interface LiveTelemetry {
  startedAt: number | null
  fps: number | null
  frameMs: number | null
}

export interface Bindings {
  enabled?: boolean
  autoPadLayout?: boolean
  sensitivity: number
  nativeAim: boolean
  aimSensitivity: number
  invertY: boolean
  menuMouse: boolean
  prompts: PromptStyle
  keyboardDriving: boolean
  vehicleAutoCenter: AutoCenterMode
  nativeActions: boolean
  wheelWeaponSwitch: boolean
  sprintMode: SprintMode
  walkScale?: number
  keys: Record<string, string[]>
  others?: [string, string][]
  extraLines?: string[]
  extraKeys?: Record<string, string[]>
  warnings?: string[]
}

export type NativeStage = 'idle' | 'stage1' | 'stage2' | 'ready'

export interface NativeState {
  folder: string
  missing: string[]
  running: boolean
  made: boolean
  ready?: boolean
  madeBytes: number
  pipelineBytes: number
  freeBytes: number | null
  cacheFreeBytes?: number | null
  cacheNeededBytes?: number
  stage?: NativeStage
  allowStage2PlayNow?: boolean
  lacksRoom?: boolean
  neededBytes?: number
}

export interface NativeProgress {
  phase: 'prepare' | 'waiting'
  title: string
  about: string
  stepLine: string
  countLine: string
  doingLine: string
  percent: number
  indeterminate: boolean
  canPlayNow: boolean
  playLabel: string
  playAbout: string
  begins: boolean
  hastens: boolean
}

export interface SaveProfileInfo {
  id: string
  name: string
  active: boolean
  lastMission: string
  storyPercent: number | null
  isAutosave: boolean
  updatedUnix: number
  slots: number
}

export interface MfgStatus {
  found: boolean
  path: string | null
  streamline: boolean
}

export interface LaunchMode {
  quickPlay: boolean
}

export interface BindingsPayload {
  path: string
  exists: boolean
  bindings: Bindings
}

export interface SetupCheck {
  id: string
  title: string
  status: 'ok' | 'warn' | 'bad' | 'info'
  detail: string
  fix?: string | null
  admin: boolean
  reboot: boolean
}

export interface BatchFixFailure {
  id: string
  error: string
}

export interface BatchFixReport {
  applied: string[]
  messages: Record<string, string>
  failed: BatchFixFailure[]
  rebootNeeded: boolean
}

export interface SaveSource {
  dataDir: string
  label: string
  slots: number
  newest: number
}

export interface ActivationStatus {
  valid: boolean
  reason: string
  codePrefix: string | null
  activatedAt: string | null
  receiptPath: string
}

export interface PortActivationResult {
  ok: boolean
  status: string
  activatedAt: string | null
  retry: boolean
  codePrefix: string | null
  whatsappUrl: string | null
  messageEn: string
  messageAr: string
  activation: ActivationStatus
}

export interface ChannelReleaseInfo {
  channel: string
  currentVersion: string
  targetTag: string
  targetVersion: string
  available: boolean
  requiresShaderPrep: boolean
  summary: string
  publishedAt: string | null
}
