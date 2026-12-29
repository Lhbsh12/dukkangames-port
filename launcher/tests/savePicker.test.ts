import './_assetStub.ts'
import assert from 'node:assert/strict'
import test from 'node:test'
import { setLang } from '../src/i18n/index.ts'
import type { SaveProfileInfo } from '../src/types.ts'

const {
  createSaveProfile,
  deleteSaveProfile,
  escapeHtml,
  formatStoryPercent,
  listSaveProfiles,
  renameSaveProfile,
  renderSavePickerStrip,
  renderSaveProfileDialog,
  switchSaveProfile,
  visibleMissionTitle,
} = await import('../src/savePicker.ts')

function makeProfile(overrides: Partial<SaveProfileInfo> = {}): SaveProfileInfo {
  return {
    id: 'profile-1',
    name: 'Main Save',
    active: true,
    lastMission: 'Heavy Lifting',
    storyPercent: 69.3,
    isAutosave: false,
    updatedUnix: 1798325045,
    slots: 2,
    ...overrides,
  }
}

test('escapeHtml escapes &, <, >, double quotes, and single quotes', () => {
  assert.equal(
    escapeHtml(`<script>alert("xss")</script> & 'Bob's'`),
    '&lt;script&gt;alert(&quot;xss&quot;)&lt;/script&gt; &amp; &#39;Bob&#39;s&#39;',
  )
})

test('formatStoryPercent formats, rounds, and clamps percentages', () => {
  assert.equal(formatStoryPercent(null), '')
  assert.equal(formatStoryPercent(undefined), '')
  assert.equal(formatStoryPercent(Number.NaN), '')
  assert.equal(formatStoryPercent(-5), '0%')
  assert.equal(formatStoryPercent(120), '100%')
  assert.equal(formatStoryPercent(62.37), '62.37%')
  assert.equal(formatStoryPercent(69.300001), '69.3%')
})

test('renderSavePickerStrip HTML-escapes XSS mission titles and names in strip and <select>', () => {
  setLang('en')
  const xssMission = `<script>alert("pwn")</script> & 'Mission' "Zero"`
  const xssName = `<img src=x onerror=alert(1)>`
  const profiles: SaveProfileInfo[] = [
    makeProfile({
      id: 'p1" onclick="alert(1)',
      name: xssName,
      lastMission: xssMission,
      storyPercent: 62.37,
      isAutosave: true,
      slots: 1,
    }),
    makeProfile({
      id: 'p2',
      name: 'Second Run',
      active: false,
      lastMission: 'Vice Lights',
      storyPercent: 14.5,
      isAutosave: false,
      slots: 3,
    }),
  ]

  const html = renderSavePickerStrip({
    profiles,
    loading: false,
    busy: false,
    locked: false,
    compact: false,
  })

  assert.doesNotMatch(html, /<script>/i)
  assert.doesNotMatch(html, /<img\s/i)
  assert.doesNotMatch(html, /onclick="alert/)
  assert.match(html, /&lt;script&gt;alert\(&quot;pwn&quot;\)&lt;\/script&gt; &amp; &#39;Mission&#39; &quot;Zero&quot;/)
  assert.match(html, /&lt;img src=x onerror=alert\(1\)&gt;/)
  assert.match(html, /dir="ltr">62\.37%<\/span>/)
  assert.match(html, /class="save-meta-pill is-auto">Autosave<\/span>/)
  assert.match(html, /1 save/)
  assert.match(html, /data-save-action="open-create"/)
  assert.match(html, /data-save-action="open-rename"/)
  assert.match(html, /data-save-action="open-delete"/)
  // Delete is enabled when 2 profiles exist
  assert.doesNotMatch(html, /data-save-action="open-delete"[^>]*disabled/)
})

test('renderSavePickerStrip shows Manual badge and disables Delete when only 1 profile exists', () => {
  setLang('en')
  const html = renderSavePickerStrip({
    profiles: [makeProfile({ isAutosave: false, storyPercent: 62.37, slots: 3 })],
    loading: false,
    busy: false,
    locked: false,
    compact: false,
  })
  assert.match(html, /class="save-meta-pill is-manual">Manual<\/span>/)
  assert.match(html, /62\.37%/)
  assert.match(html, /3 saves/)
  assert.match(html, /data-save-action="open-delete" disabled/)
})

test('renderSavePickerStrip compact mode renders Quick Play picker with + New Save and escaped mission', () => {
  setLang('en')
  const html = renderSavePickerStrip({
    profiles: [makeProfile({ lastMission: 'A & <B> "C"', storyPercent: 45.25, isAutosave: true })],
    loading: false,
    busy: false,
    locked: false,
    compact: true,
  })
  assert.match(html, /class="save-picker-card is-compact"/)
  assert.match(html, /data-save-action="open-create"/)
  assert.match(html, /45\.25%/)
  assert.match(html, /Autosave/)
  assert.match(html, /A &amp; &lt;B&gt; &quot;C&quot;/)
})

test('renderSavePickerStrip omits visually reversed Arabic mission titles from save slots', () => {
  setLang('en')
  const reversed = 'ل اقتلأا ع فر (بي ناقلتلا ظفح)'
  const presentationForms = '\uFE8D\uFEDF\uFE9C\uFEAA\uFE8E\uFE91'
  assert.equal(visibleMissionTitle(reversed), '')
  assert.equal(visibleMissionTitle(presentationForms), '')
  assert.equal(visibleMissionTitle('Heavy Lifting'), 'Heavy Lifting')

  const html = renderSavePickerStrip({
    profiles: [makeProfile({ name: 'Main Save', lastMission: reversed, storyPercent: 69.3, isAutosave: true, slots: 2 })],
    loading: false,
    busy: false,
    locked: false,
  })
  assert.doesNotMatch(html, /ل اقتلأا/)
  assert.match(html, />Main Save \(69\.3%\)<\/option>/)
  assert.match(html, /Saved progress/)
  assert.doesNotMatch(html, /Fresh start/)
})

test('renderSavePickerStrip renders Arabic localization cleanly when lang=ar', () => {
  try {
    setLang('ar')
    const html = renderSavePickerStrip({
      profiles: [makeProfile({ isAutosave: true, storyPercent: 50 })],
      loading: false,
      busy: false,
      locked: false,
    })
    assert.match(html, /dir="ltr">50%<\/span>/)
    assert.match(html, /\+ تخزين جديد/)
  } finally {
    setLang('en')
  }
})

test('renderSaveProfileDialog renders create (+ New Save carry-settings), rename, and delete dialogs safely', () => {
  setLang('en')
  const createHtml = renderSaveProfileDialog({ kind: 'create' }, false)
  assert.match(createHtml, /id="save-profile-dialog"/)
  assert.match(createHtml, /id="save-name-input"/)
  assert.match(createHtml, /<input type="checkbox" id="save-carry-settings" checked>/)
  assert.match(createHtml, /Create New Save Profile/)

  const renameHtml = renderSaveProfileDialog(
    { kind: 'rename', profile: makeProfile({ name: `Run "2" <Alpha>` }) },
    false,
  )
  assert.match(renameHtml, /value="Run &quot;2&quot; &lt;Alpha&gt;"/)
  assert.match(renameHtml, /Rename Save Profile/)

  const deleteHtml = renderSaveProfileDialog(
    { kind: 'delete', profile: makeProfile({ name: `<script>bad</script>` }) },
    false,
  )
  assert.doesNotMatch(deleteHtml, /<script>bad<\/script>/)
  assert.match(deleteHtml, /&lt;script&gt;bad&lt;\/script&gt;/)
  assert.match(deleteHtml, /data-danger="true"/)
})

test('savePicker IPC helpers invoke exact backend commands and arguments', async () => {
  const calls: Array<{ cmd: string; args: unknown }> = []
  const prevWindow = (globalThis as { window?: unknown }).window
  ;(globalThis as { window?: unknown }).window = {
    __TAURI_INTERNALS__: {
      invoke: async (cmd: string, args: unknown) => {
        calls.push({ cmd, args })
        if (cmd === 'list_save_profiles' || cmd === 'switch_save_profile') return [makeProfile()]
        if (cmd === 'create_save_profile') return makeProfile({ id: 'profile-2', name: 'Second' })
        return undefined
      },
    },
  }
  try {
    const dataDir = 'C:\\Games\\DukkanGames Port\\data\\7952987A'
    await listSaveProfiles(dataDir)
    await createSaveProfile(dataDir, 'Second', true)
    await switchSaveProfile(dataDir, 'profile-2')
    await renameSaveProfile(dataDir, 'profile-2', 'Renamed')
    await deleteSaveProfile(dataDir, 'profile-2')

    assert.deepEqual(calls, [
      { cmd: 'list_save_profiles', args: { dataDir } },
      { cmd: 'create_save_profile', args: { dataDir, name: 'Second', carrySettings: true } },
      { cmd: 'switch_save_profile', args: { dataDir, id: 'profile-2' } },
      { cmd: 'rename_save_profile', args: { dataDir, id: 'profile-2', name: 'Renamed' } },
      { cmd: 'delete_save_profile', args: { dataDir, id: 'profile-2' } },
    ])
  } finally {
    if (prevWindow === undefined) delete (globalThis as { window?: unknown }).window
    else (globalThis as { window?: unknown }).window = prevWindow
  }
})
