import './_assetStub.ts'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import type { NativeProgress, NativeState } from '../src/types.ts'

const {
  ALLOW_STAGE2_PLAY_NOW,
  cancelNativePrep,
  renderNativePrepDock,
  resolveNativeStage,
  updateNativePrepLive,
} = await import('../src/nativePrep.ts')

const HERE = path.dirname(fileURLToPath(import.meta.url))
const LAUNCHER_ROOT = path.resolve(HERE, '..')

function makeState(overrides: Partial<NativeState> = {}): NativeState {
  return {
    folder: 'C:\\Games\\DukkanGames Port\\native',
    missing: [],
    running: false,
    made: false,
    ready: false,
    madeBytes: 0,
    pipelineBytes: 0,
    freeBytes: 50 * 1024 ** 3,
    cacheFreeBytes: 50 * 1024 ** 3,
    cacheNeededBytes: 0,
    lacksRoom: false,
    neededBytes: 8 * 1024 ** 3,
    ...overrides,
  }
}

function makeProgress(overrides: Partial<NativeProgress> = {}): NativeProgress {
  return {
    phase: 'prepare',
    title: 'Building Native Render Assets…',
    about: 'Converting assets once for smooth gameplay.',
    stepLine: 'Translating shaders',
    countLine: '120 / 400',
    doingLine: 'shader_pack_01',
    percent: 30,
    indeterminate: false,
    canPlayNow: true, // Intentionally true to verify UI ignores Play Now bypass!
    playLabel: 'Play Now',
    playAbout: 'Skip wait',
    begins: false,
    hastens: false,
    ...overrides,
  }
}

function assertNoPlayNowRendered(html: string): void {
  assert.doesNotMatch(html, /play\s*now/i)
  assert.doesNotMatch(html, /data-action=["']native-prep-play["']/i)
  assert.doesNotMatch(html, /data-action=["']play-now["']/i)
  assert.doesNotMatch(html, /id=["']native-prep-play["']/i)
}

test('ALLOW_STAGE2_PLAY_NOW is hard-locked to false', () => {
  assert.equal(ALLOW_STAGE2_PLAY_NOW, false)
})

test('resolveNativeStage distinguishes idle, stage1, stage2, and ready accurately', () => {
  assert.equal(resolveNativeStage(undefined, null), 'idle')
  assert.equal(resolveNativeStage(makeState({ made: false }), null), 'idle')
  assert.equal(resolveNativeStage(makeState({ made: true, missing: ['a.bin'] }), null), 'stage2')
  assert.equal(resolveNativeStage(makeState({ made: true, missing: [] }), null), 'ready')
  assert.equal(resolveNativeStage(makeState({ stage: 'stage1' }), null), 'stage1')
  assert.equal(resolveNativeStage(makeState(), makeProgress({ phase: 'prepare' })), 'stage1')
  assert.equal(resolveNativeStage(makeState(), makeProgress({ phase: 'waiting' })), 'stage2')
})

test('Stage 1 and Stage 2 never render Play Now even if NativeProgress sets canPlayNow=true', () => {
  for (const phase of ['prepare', 'waiting'] as const) {
    for (const compact of [false, true]) {
      const html = renderNativePrepDock({
        state: makeState({ running: true }),
        progress: makeProgress({
          phase,
          percent: phase === 'waiting' ? 65 : 42,
          canPlayNow: true,
          playLabel: 'Play Now',
          begins: false,
        }),
        active: true,
        canceling: false,
        compact,
      })
      assertNoPlayNowRendered(html)
      assert.match(html, /id="native-prep-cancel"/)
      assert.match(html, /data-action="native-prep-cancel"/)
      assert.match(html, phase === 'waiting' ? /Stage 2 of 2/ : /Stage 1 of 2/)
      assert.match(html, phase === 'waiting' ? /65%/ : /42%/)
    }
  }
})

test('when progress.begins is true, Cancel button is hidden and Play Now stays absent', () => {
  const html = renderNativePrepDock({
    state: makeState({ running: true }),
    progress: makeProgress({ phase: 'waiting', begins: true, canPlayNow: true }),
    active: true,
    canceling: false,
  })
  assertNoPlayNowRendered(html)
  assert.doesNotMatch(html, /id="native-prep-cancel"/)
})

test('low-space state formats GB values for folder or cache shortage and renders Recheck Space', () => {
  const folderShortHtml = renderNativePrepDock({
    state: makeState({
      lacksRoom: true,
      freeBytes: Math.round(3.5 * 1024 ** 3),
      neededBytes: Math.round(8.0 * 1024 ** 3),
      cacheFreeBytes: Math.round(40.0 * 1024 ** 3),
      cacheNeededBytes: Math.round(5.0 * 1024 ** 3),
    }),
    progress: null,
    active: false,
    canceling: false,
  })
  assertNoPlayNowRendered(folderShortHtml)
  assert.match(folderShortHtml, /3\.5 GB/)
  assert.match(folderShortHtml, /8\.0 GB/)
  assert.match(folderShortHtml, /data-action="recheck-native-state"/)

  const cacheShortHtml = renderNativePrepDock({
    state: makeState({
      lacksRoom: true,
      freeBytes: Math.round(25.0 * 1024 ** 3),
      neededBytes: Math.round(8.0 * 1024 ** 3),
      cacheFreeBytes: Math.round(2.2 * 1024 ** 3),
      cacheNeededBytes: Math.round(5.0 * 1024 ** 3),
    }),
    progress: null,
    active: false,
    canceling: false,
  })
  assertNoPlayNowRendered(cacheShortHtml)
  assert.match(cacheShortHtml, /2\.2 GB/)
  assert.match(cacheShortHtml, /5\.0 GB/)
})

test('ready and idle states render expected UI without Play Now bypasses', () => {
  const readyHtml = renderNativePrepDock({
    state: makeState({ made: true, missing: [], stage: 'ready' }),
    progress: null,
    active: false,
    canceling: false,
  })
  assert.match(readyHtml, /id="hero-shader-ready-note"/)
  assertNoPlayNowRendered(readyHtml)

  const idleStage2Html = renderNativePrepDock({
    state: makeState({ made: true, missing: ['pipeline.bin'], stage: 'stage2' }),
    progress: null,
    active: false,
    canceling: false,
  })
  assert.match(idleStage2Html, /One-Time Pipeline Compile Needed/)
  assertNoPlayNowRendered(idleStage2Html)
})

test('renderNativePrepDock escapes XSS characters in progress text', () => {
  const html = renderNativePrepDock({
    state: makeState({ running: true }),
    progress: makeProgress({
      title: '<script>alert(1)</script>',
      stepLine: 'A & B "quoted"',
      about: '<img src=x onerror=alert(2)>',
    }),
    active: true,
    canceling: false,
  })
  assert.doesNotMatch(html, /<script>/)
  assert.doesNotMatch(html, /<img\s/)
  assert.match(html, /&lt;script&gt;alert\(1\)&lt;\/script&gt;/)
  assert.match(html, /A &amp; B &quot;quoted&quot;/)
})

test('cancelNativePrep invokes native_progress_action with action=quit only', async () => {
  const calls: Array<{ cmd: string; args: unknown }> = []
  const prevWindow = (globalThis as { window?: unknown }).window
  ;(globalThis as { window?: unknown }).window = {
    __TAURI_INTERNALS__: {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args })
        return undefined
      },
    },
  }
  try {
    await cancelNativePrep()
    assert.deepEqual(calls, [{ cmd: 'native_progress_action', args: { action: 'quit' } }])
  } finally {
    if (prevWindow === undefined) delete (globalThis as { window?: unknown }).window
    else (globalThis as { window?: unknown }).window = prevWindow
  }
})

test('nativePrep.ts and main.ts enforce ALLOW_STAGE2_PLAY_NOW and expose no play action', () => {
  const nativePrepSrc = fs.readFileSync(path.join(LAUNCHER_ROOT, 'src', 'nativePrep.ts'), 'utf8')
  const mainSrc = fs.readFileSync(path.join(LAUNCHER_ROOT, 'src', 'main.ts'), 'utf8')
  assert.match(nativePrepSrc, /export const ALLOW_STAGE2_PLAY_NOW = false as const/)
  assert.doesNotMatch(nativePrepSrc, /native_progress_action['"],\s*\{\s*action:\s*['"]play['"]/i)
  assert.match(mainSrc, /ALLOW_STAGE2_PLAY_NOW/)
})

test('updateNativePrepLive updates cancelBtn label to Canceling and toggles hidden on begins', () => {
  const cancelSpan = { textContent: 'Cancel' }
  const cancelBtn = {
    hidden: false,
    disabled: false,
    textContent: 'Cancel',
    querySelector: (sel: string) => (sel === 'span' ? cancelSpan : null),
  }
  const bar = {
    max: 100,
    value: 0,
    removeAttribute: () => {},
  }
  const els = new Map<string, unknown>([
    ['native-prep-dock', {}],
    ['native-prep-title', { textContent: '' }],
    ['native-prep-status', { textContent: '' }],
    ['native-prep-pct', { textContent: '' }],
    ['native-prep-progress', bar],
    ['native-prep-cancel', cancelBtn],
  ])
  const prevDoc = (globalThis as { document?: unknown }).document
  ;(globalThis as { document?: unknown }).document = {
    getElementById: (id: string) => els.get(id) ?? null,
  }
  try {
    const updated1 = updateNativePrepLive({
      state: makeState({ running: true }),
      progress: makeProgress({ percent: 55, begins: false }),
      active: true,
      canceling: true,
    })
    assert.equal(updated1, true)
    assert.equal(cancelBtn.disabled, true)
    assert.equal(cancelBtn.hidden, false)
    assert.equal(cancelSpan.textContent, 'Canceling…')

    const updated2 = updateNativePrepLive({
      state: makeState({ running: true }),
      progress: makeProgress({ phase: 'waiting', percent: 90, begins: true }),
      active: true,
      canceling: false,
    })
    assert.equal(updated2, true)
    assert.equal(cancelBtn.disabled, false)
    assert.equal(cancelBtn.hidden, true)
    assert.equal(cancelSpan.textContent, 'Cancel')
  } finally {
    if (prevDoc === undefined) delete (globalThis as { document?: unknown }).document
    else (globalThis as { document?: unknown }).document = prevDoc
  }
})
