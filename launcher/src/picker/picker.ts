// The launcher's own list, in place of the one Windows draws under a <select>.
//
// The <select> stays where it is: it holds the value, takes the focus, and says
// `input` and `change` as before, so nothing that listens to it knows. Only the
// list is ours. A text field with suggestions (`data-suggest="<datalist id>"`)
// gets the same one.

type Field = HTMLSelectElement | HTMLInputElement

interface Choice {
  value: string
  row: HTMLElement
  label: string
}

export interface OpenPicker {
  field: Field
  panel: HTMLElement
  choices: Choice[]
  /** Which one the keyboard is on. */
  at: number
  watcher: MutationObserver
}

const FIELDS = 'select.select-native, input[data-suggest]'
const GAP = 6
const MARGIN = 10
const TALLEST = 380
const SHAPE = /^(\d+):(\d+)$/

let open: OpenPicker | undefined
let typed = ''
let typedAt = 0
let count = 0

function fieldAt(target: EventTarget | null): Field | undefined {
  const field = target instanceof Element ? target.closest<Field>(FIELDS) : null
  return field && !field.disabled ? field : undefined
}

export function isRtlField(field: Element): boolean {
  if (typeof getComputedStyle === 'function') {
    const dir = getComputedStyle(field).direction
    if (dir === 'rtl') return true
    if (dir === 'ltr') return false
  }
  const dirAttr = field.closest('[dir]')?.getAttribute('dir')
  if (dirAttr) return dirAttr.toLowerCase() === 'rtl'
  return typeof document !== 'undefined' && document.documentElement?.dir?.toLowerCase() === 'rtl'
}

export function computePickerLeft(
  from: { left: number; right: number },
  width: number,
  viewportWidth: number,
  isRtl: boolean,
): number {
  const preferred = isRtl ? from.right - width : from.left
  const maxLeft = Math.max(MARGIN, viewportWidth - width - MARGIN)
  return Math.max(MARGIN, Math.min(preferred, maxLeft))
}

/** A small picture of a shape such as 21:9. */
function shape(text: string): HTMLElement | undefined {
  const of = SHAPE.exec(text)
  if (!of) return undefined
  const [wide, high] = [Number(of[1]), Number(of[2])]
  const box = document.createElement('span')
  box.className = 'picker-shape'
  const picture = document.createElement('i')
  const size = Math.min(22 / wide, 14 / high)
  picture.style.width = `${Math.round(wide * size)}px`
  picture.style.height = `${Math.max(5, Math.round(high * size))}px`
  box.append(picture)
  return box
}

function heading(text: string): HTMLElement {
  const row = document.createElement('div')
  row.className = 'picker-group'
  const picture = shape(text)
  if (picture) row.append(picture)
  row.append(text)
  return row
}

function fill(field: Field, panel: HTMLElement): Choice[] {
  const choices: Choice[] = []
  const add = (option: HTMLOptionElement) => {
    const row = document.createElement('div')
    row.className = 'picker-option'
    row.id = `${panel.id}-${choices.length}`
    row.setAttribute('role', 'option')
    const label = option.label || option.value
    const picture = shape(label)
    if (picture) row.append(picture)
    const text = document.createElement('span')
    text.textContent = label
    row.append(text)
    const chosen = option.value === field.value
    row.setAttribute('aria-selected', String(chosen))
    if (option.disabled) {
      row.setAttribute('aria-disabled', 'true')
      panel.append(row)
      return
    }
    row.dataset.at = String(choices.length)
    panel.append(row)
    choices.push({ value: option.value, row, label })
  }
  const source = field instanceof HTMLSelectElement ? field : document.getElementById(field.dataset.suggest!)
  for (const child of source?.children ?? []) {
    if (child instanceof HTMLOptGroupElement) {
      panel.append(heading(child.label))
      for (const option of child.children) if (option instanceof HTMLOptionElement) add(option)
    } else if (child instanceof HTMLOptionElement) add(child)
  }
  return choices
}

/** Under the field, or above it where there is more room (RTL-aware right-edge alignment). */
export function place({ field, panel }: Pick<OpenPicker, 'field' | 'panel'>): void {
  const isRtl = isRtlField(field)
  panel.dir = isRtl ? 'rtl' : 'ltr'
  panel.style.left = panel.style.top = '0'
  panel.style.maxHeight = `${TALLEST}px`
  const from = field.getBoundingClientRect()
  // (What one of the panel's pixels is on the screen, should the page be zoomed.)
  panel.style.width = '400px'
  const zero = panel.getBoundingClientRect()
  const k = zero.width / 400 || 1
  panel.style.width = ''
  panel.style.minWidth = `${from.width / k}px`
  const [width, height] = [panel.offsetWidth * k, panel.offsetHeight * k]
  const [below, above] = [innerHeight - from.bottom - GAP - MARGIN, from.top - GAP - MARGIN]
  const up = height > below && above > below
  const tall = Math.min(height, Math.max(120, up ? above : below))
  const left = computePickerLeft(from, width, innerWidth, isRtl)
  panel.style.maxHeight = `${tall / k}px`
  panel.style.left = `${(left - zero.left) / k}px`
  panel.style.top = `${((up ? from.top - GAP - tall : from.bottom + GAP) - zero.top) / k}px`
  panel.dataset.side = up ? 'above' : 'below'
}

function stand(on: number, scroll = true): void {
  if (!open || !open.choices.length) return
  open.at = Math.max(0, Math.min(open.choices.length - 1, on))
  open.choices.forEach(({ row }, i) => row.classList.toggle('is-at', i === open!.at))
  const { row } = open.choices[open.at]
  open.field.setAttribute('aria-activedescendant', row.id)
  if (scroll) row.scrollIntoView({ block: 'nearest' })
}

export function closePicker(): void {
  if (!open) return
  const { field, panel, watcher } = open
  open = undefined
  watcher.disconnect()
  field.removeAttribute('aria-activedescendant')
  field.removeAttribute('data-picking')
  panel.remove()
}

function show(field: Field): void {
  closePicker()
  const panel = document.createElement('div')
  panel.className = 'picker'
  panel.id = `picker-${++count}`
  panel.setAttribute('role', 'listbox')
  panel.dir = isRtlField(field) ? 'rtl' : 'ltr'
  const name = field.getAttribute('aria-label') || field.labels?.[0]?.textContent?.trim()
  if (name) panel.setAttribute('aria-label', name)
  const choices = fill(field, panel)
  if (!choices.length) return
  document.body.append(panel)
  // The page may be drawn again meanwhile: the list goes on for the same field.
  const watcher = new MutationObserver(() => {
    if (!open || open.field.isConnected) return
    const again = open.field.id ? document.getElementById(open.field.id) : null
    if (again && again.matches(FIELDS) && fieldAt(again) && (again as Field).value === open.field.value) {
      open.field = again as Field
      open.field.setAttribute('data-picking', '')
    } else closePicker()
  })
  watcher.observe(document.getElementById('app') ?? document.body, { childList: true, subtree: true })
  open = { field, panel, choices, at: 0, watcher }
  field.setAttribute('data-picking', '')
  place(open)
  const chosen = choices.findIndex(choice => choice.value === field.value)
  stand(Math.max(0, chosen), false)
  if (chosen > 0) choices[chosen].row.scrollIntoView({ block: 'center' })
}

function choose(at: number): void {
  const choice = open?.choices[at]
  if (!open || !choice) return
  const { field } = open
  closePicker()
  field.focus({ preventScroll: true })
  if (field.value === choice.value) return
  field.value = choice.value
  field.dispatchEvent(new Event('input', { bubbles: true }))
  field.dispatchEvent(new Event('change', { bubbles: true }))
}

/** To the next one that begins with what is typed. */
function type(letter: string): void {
  if (!open) return
  const now = performance.now()
  typed = now - typedAt > 800 ? letter : typed + letter
  typedAt = now
  const same = [...typed].every(c => c === typed[0])
  const [word, from] = same ? [typed[0], open.at + 1] : [typed, open.at]
  const { choices } = open
  for (let i = 0; i < choices.length; i++) {
    const at = (from + i) % choices.length
    if (choices[at].label.toLowerCase().startsWith(word)) return stand(at)
  }
}

function key(event: KeyboardEvent): void {
  if (event.defaultPrevented || event.isComposing) return
  if (!open) {
    const field = fieldAt(event.target)
    if (!field) return
    const arrow = event.key === 'ArrowDown' || event.key === 'ArrowUp'
    const asked = field instanceof HTMLSelectElement
      ? event.key === 'Enter' || event.key === ' ' || event.key === 'F4' || (arrow && event.altKey)
      : event.key === 'F4' || arrow
    if (!asked) return
    event.preventDefault()
    event.stopPropagation()
    show(field)
    return
  }
  const { at, choices, field } = open
  const page = 8
  const steps: Record<string, number> = {
    ArrowDown: at + 1, ArrowUp: at - 1, PageDown: at + page, PageUp: at - page, Home: 0, End: choices.length - 1,
  }
  const writes = field instanceof HTMLInputElement
  if (event.key === 'Tab') return choose(at)
  if (event.key === 'Escape' || event.key === 'F4' || (event.altKey && event.key.startsWith('Arrow'))) closePicker()
  else if (event.key === 'Enter' || (event.key === ' ' && !writes)) choose(at)
  else if (event.key in steps && !(writes && (event.key === 'Home' || event.key === 'End'))) stand(steps[event.key])
  else if (writes) return
  else if (event.key.length === 1 && !event.ctrlKey && !event.metaKey) type(event.key.toLowerCase())
  else return
  event.preventDefault()
  event.stopPropagation()
}

export function initPicker(): void {
  document.addEventListener('mousedown', event => {
    if (event.defaultPrevented) return
    if (open?.panel.contains(event.target as Node)) {
      // The field keeps the focus; the bar at the side still scrolls.
      if ((event.target as Element).closest('.picker-option, .picker-group')) event.preventDefault()
      return
    }
    const field = event.button === 0 ? fieldAt(event.target) : undefined
    const again = field && open?.field === field
    closePicker()
    if (!field) return
    if (field instanceof HTMLSelectElement) {
      event.preventDefault()
      field.focus({ preventScroll: true })
    }
    if (!again) show(field)
  }, true)

  document.addEventListener('mouseup', event => {
    if (!open || event.button !== 0 || !(event.target instanceof Element) || !open.panel.contains(event.target)) return
    const row = event.target.closest<HTMLElement>('.picker-option[data-at]')
    if (row) choose(Number(row.dataset.at))
  }, true)

  document.addEventListener('mousemove', event => {
    if (!open || !(event.target instanceof Element)) return
    const row = event.target.closest<HTMLElement>('.picker-option[data-at]')
    if (row && open.panel.contains(row) && Number(row.dataset.at) !== open.at) stand(Number(row.dataset.at), false)
  }, { capture: true, passive: true })

  document.addEventListener('keydown', key, true)
  // Typing a value of one's own.
  document.addEventListener('input', event => {
    if (open && event.target === open.field) closePicker()
  }, true)
  document.addEventListener('focusin', event => {
    if (open && event.target !== open.field) closePicker()
  }, true)
  document.addEventListener('scroll', event => {
    if (open && !(event.target instanceof Node && open.panel.contains(event.target))) closePicker()
  }, { capture: true, passive: true })
  window.addEventListener('resize', closePicker)
  window.addEventListener('blur', closePicker)
}
