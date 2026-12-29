import './_assetStub.ts'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import test from 'node:test'
import { fileURLToPath } from 'node:url'
import { setLang } from '../src/i18n/index.ts'
import en from '../src/i18n/en.json' with { type: 'json' }
import ar from '../src/i18n/ar.json' with { type: 'json' }

const { STANDARD_MODS, VISE_MANAGED_COMPANIONS } = await import('../src/standardMods.ts')
const { mountModsView } = await import('../src/mods.ts')

const HERE = path.dirname(fileURLToPath(import.meta.url))
const LAUNCHER_ROOT = path.resolve(HERE, '..')

test('STANDARD_MODS and VISE_MANAGED_COMPANIONS preserve VISE host, menus, and bilingual metadata', () => {
  assert.deepEqual(
    STANDARD_MODS.map(m => m.fileName),
    ['xinput1_4.dll', 'vise-menu.asi', 'MangoMenu.asi'],
  )
  const host = STANDARD_MODS.find(m => m.isHost)
  assert.equal(host?.fileName, 'xinput1_4.dll')
  assert.equal(VISE_MANAGED_COMPANIONS.has('vicehook.dll'), true)
  assert.equal(VISE_MANAGED_COMPANIONS.has('vise_core.dll'), true)
  for (const mod of STANDARD_MODS) {
    assert.ok(mod.displayName.en && mod.displayName.ar)
    assert.ok(mod.description.en && mod.description.ar)
    assert.doesNotMatch(`${mod.displayName.en} ${mod.description.en}`, /tequila|both engines/i)
  }
})

test('mods.ts preserves ARABIC_MANAGED_NAMES, standard-mods-progress, mods_install, mods_undo_remove, and proper VISE diagnostics', () => {
  const modsSrc = fs.readFileSync(path.join(LAUNCHER_ROOT, 'src', 'mods.ts'), 'utf8')
  assert.match(modsSrc, /ARABIC_MANAGED_NAMES\s*=\s*new Set\(\[/)
  assert.match(modsSrc, /gta6_arabic_fr\.dll/)
  assert.match(modsSrc, /gta6_arabic_subs\.dll/)
  assert.match(modsSrc, /standard-mods-progress/)
  assert.match(modsSrc, /standard-mods-updated/)
  assert.match(modsSrc, /'mods_install'/)
  assert.match(modsSrc, /'mods_undo_remove'/)
  assert.match(modsSrc, /mods\.problemNeedsVise/)
  assert.doesNotMatch(modsSrc, /tequila|تكيلا|both engines|recompdev|vodka/i)

  assert.doesNotMatch(en.mods.problemNeedsVise, /tequila|both engines|lacks/i)
  assert.doesNotMatch(ar.mods.problemNeedsVise, /تكيلا|tequila/i)
  assert.match(en.mods.problemNeedsVise, /VISE/)
  assert.match(ar.mods.problemNeedsVise, /VISE/)
})

test('mountModsView renders Standard Mods, Arabic read-only row, VISE diagnostic, and invokes remove + undo_remove IPC', async () => {
  const g = globalThis as Record<string, unknown>
  const prevWindow = g.window
  const prevDocument = g.document

  const ipcCalls: Array<{ cmd: string; args: unknown }> = []
  const notices: Array<{ message: string; isError: boolean }> = []
  const listeners = new Map<string, Array<(e: { payload: unknown }) => void>>()

  const baseList = {
    dir: 'C:\\Games\\DukkanGames Port\\mods',
    allOff: false,
    envOff: false,
    gameFolder: null,
    mods: [
      {
        name: 'xinput1_4.dll',
        path: 'C:\\Games\\DukkanGames Port\\mods\\xinput1_4.dll',
        kind: 'dll',
        size: 102400,
        enabled: true,
        position: 1,
        isHost: true,
        managedBy: null,
      },
      {
        name: 'vise-menu.asi',
        path: 'C:\\Games\\DukkanGames Port\\mods\\vise-menu.asi',
        kind: 'asi',
        size: 204800,
        enabled: true,
        position: 2,
        host: 'ViceHook.dll',
        managedBy: null,
      },
      {
        name: 'MangoMenu.asi',
        path: 'C:\\Games\\DukkanGames Port\\mods\\MangoMenu.asi',
        kind: 'asi',
        size: 153600,
        enabled: false,
        position: null,
        managedBy: null,
      },
      {
        name: 'gta6_arabic_fr.dll',
        path: 'C:\\Games\\DukkanGames Port\\mods\\gta6_arabic_fr.dll',
        kind: 'dll',
        size: 512000,
        enabled: true,
        position: 0,
        managedBy: 'arabic_localization',
      },
      {
        name: 'custom_test.asi',
        path: 'C:\\Games\\DukkanGames Port\\mods\\custom_test.asi',
        kind: 'asi',
        size: 40960,
        enabled: true,
        position: 3,
        problem: { code: 'missingDlls', names: ['vise_core.dll'] },
        managedBy: null,
      },
    ],
  }

  let currentList = structuredClone(baseList)

  g.window = {
    __TAURI_EVENT_PLUGIN_INTERNALS__: {
      unregisterListener: () => {},
    },
    __TAURI_INTERNALS__: {
      transformCallback: (fn: (event: { payload: unknown }) => void) => {
        const id = listeners.size + 1
        listeners.set(String(id), [fn])
        return id
      },
      unregisterListener: () => {},
      invoke: async (cmd: string, args: Record<string, unknown>) => {
        ipcCalls.push({ cmd, args })
        if (cmd === 'mods_list') return currentList
        if (cmd === 'mods_standard_busy') return false
        if (cmd === 'mods_remove') {
          const name = String(args.name)
          currentList = {
            ...currentList,
            mods: currentList.mods.filter(m => m.name !== name),
          }
          return currentList
        }
        if (cmd === 'mods_undo_remove') {
          currentList = structuredClone(baseList)
          return currentList
        }
        if (cmd === 'mods_set_all_off') {
          currentList = { ...currentList, allOff: Boolean(args.off) }
          return currentList
        }
        if (cmd === 'plugin:event|listen') return 1
        if (cmd === 'plugin:event|unlisten') return undefined
        return undefined
      },
    },
  }
  g.document = {
    documentElement: { dir: 'ltr' },
  }

  const clickHandlers: Array<(e: unknown) => void> = []
  const changeHandlers: Array<(e: unknown) => void> = []
  const container = {
    innerHTML: '',
    contains: () => true,
    addEventListener(type: string, fn: (e: unknown) => void) {
      if (type === 'click') clickHandlers.push(fn)
      if (type === 'change') changeHandlers.push(fn)
    },
    removeEventListener() {},
  }

  try {
    setLang('en')
    const controller = mountModsView({
      container: container as unknown as HTMLElement,
      getConfig: () => ({} as never),
      onNotice: (message, isError = false) => notices.push({ message, isError }),
      onOpenArabicSelector: () => {},
    })

    await new Promise(resolve => setTimeout(resolve, 20))

    assert.match(container.innerHTML, /Trainer &amp; Cheats Menu/)
    assert.match(container.innerHTML, /Mango Menu \(Trainer\)/)
    assert.match(container.innerHTML, /gta6_arabic_fr\.dll/)
    assert.match(container.innerHTML, /custom_test\.asi/)
    assert.match(container.innerHTML, /needs Mod Engine \(VISE\)/)
    assert.doesNotMatch(container.innerHTML, /tequila|تكيلا|both engines/i)

    // Simulate clicking Remove on custom_test.asi -> triggers mods_remove and renders Undo banner
    const makeButtonEvent = (dataset: Record<string, string>) => ({
      target: {
        closest: () => ({ dataset }),
      },
    })
    for (const fn of clickHandlers) fn(makeButtonEvent({ modRemove: 'custom_test.asi' }))
    await new Promise(resolve => setTimeout(resolve, 20))

    assert.ok(ipcCalls.some(c => c.cmd === 'mods_remove'))
    assert.match(container.innerHTML, /data-mods-action="undo-remove"/)

    // Click Undo -> triggers mods_undo_remove and restores custom_test.asi
    for (const fn of clickHandlers) fn(makeButtonEvent({ modsAction: 'undo-remove' }))
    await new Promise(resolve => setTimeout(resolve, 20))

    assert.ok(ipcCalls.some(c => c.cmd === 'mods_undo_remove'))
    assert.match(container.innerHTML, /custom_test\.asi/)

    controller.unmount()
    await new Promise(resolve => setTimeout(resolve, 10))
  } finally {
    setLang('en')
    if (prevWindow === undefined) delete g.window
    else g.window = prevWindow
    if (prevDocument === undefined) delete g.document
    else g.document = prevDocument
  }
})
