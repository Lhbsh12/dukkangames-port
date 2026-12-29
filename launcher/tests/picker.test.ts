import assert from 'node:assert/strict'
import test from 'node:test'
import { computePickerLeft, isRtlField, place } from '../src/picker/picker.ts'

interface MockStyle {
  left: string
  top: string
  width: string
  minWidth: string
  maxHeight: string
}

function makeMockElement(opts: {
  dir?: string
  closestDir?: string | null
  rect?: { left: number; right: number; top: number; bottom: number; width: number; height: number }
  offsetWidth?: number
  offsetHeight?: number
}) {
  const style: MockStyle = { left: '', top: '', width: '', minWidth: '', maxHeight: '' }
  const dataset: Record<string, string> = {}
  const el = {
    dir: opts.dir ?? '',
    style,
    dataset,
    offsetWidth: opts.offsetWidth ?? 240,
    offsetHeight: opts.offsetHeight ?? 180,
    closest(selector: string) {
      if (selector === '[dir]' && opts.closestDir) {
        return { getAttribute: (attr: string) => (attr === 'dir' ? opts.closestDir! : null) }
      }
      return null
    },
    getBoundingClientRect() {
      if (opts.rect) return opts.rect
      const w = style.width ? Number.parseFloat(style.width) : (opts.offsetWidth ?? 240)
      return { left: 0, right: w, top: 0, bottom: 180, width: w, height: 180 }
    },
  }
  return el
}

test('computePickerLeft anchors LTR to from.left and RTL to from.right - width with MARGIN=10 clamping', () => {
  // LTR normal position
  assert.equal(computePickerLeft({ left: 120, right: 320 }, 240, 1280, false), 120)
  // LTR clamped near right edge (1280 - 240 - 10 = 1030)
  assert.equal(computePickerLeft({ left: 1120, right: 1260 }, 240, 1280, false), 1030)
  // LTR clamped near left edge
  assert.equal(computePickerLeft({ left: 2, right: 150 }, 240, 1280, false), 10)

  // RTL anchors right edge: from.right (500) - width (240) = 260
  assert.equal(computePickerLeft({ left: 320, right: 500 }, 240, 1280, true), 260)
  // RTL clamped near left edge: from.right (180) - width (240) = -60 -> clamped to 10
  assert.equal(computePickerLeft({ left: 40, right: 180 }, 240, 1280, true), 10)
  // RTL clamped near right edge: from.right (1278) - width (240) = 1038 -> clamped to 1030
  assert.equal(computePickerLeft({ left: 1100, right: 1278 }, 240, 1280, true), 1030)
})

test('isRtlField respects getComputedStyle, ancestor [dir], and documentElement.dir', () => {
  const g = globalThis as Record<string, unknown>
  const prevGetComputedStyle = g.getComputedStyle
  const prevDocument = g.document

  try {
    g.document = { documentElement: { dir: 'ltr' } }

    // 1. getComputedStyle returns rtl
    g.getComputedStyle = () => ({ direction: 'rtl' })
    const field1 = makeMockElement({ closestDir: 'ltr' })
    assert.equal(isRtlField(field1 as unknown as Element), true)

    // 2. getComputedStyle returns ltr
    g.getComputedStyle = () => ({ direction: 'ltr' })
    assert.equal(isRtlField(makeMockElement({ closestDir: 'rtl' }) as unknown as Element), false)

    // 3. No getComputedStyle: falls back to closest('[dir]') and then documentElement.dir
    delete g.getComputedStyle
    assert.equal(isRtlField(makeMockElement({ closestDir: 'rtl' }) as unknown as Element), true)
    assert.equal(isRtlField(makeMockElement({ closestDir: 'ltr' }) as unknown as Element), false)

    g.document = { documentElement: { dir: 'rtl' } }
    assert.equal(isRtlField(makeMockElement({ closestDir: null }) as unknown as Element), true)
  } finally {
    if (prevGetComputedStyle === undefined) delete g.getComputedStyle
    else g.getComputedStyle = prevGetComputedStyle
    if (prevDocument === undefined) delete g.document
    else g.document = prevDocument
  }
})

test('place() sets panel.dir, right-edge aligns in RTL, and handles viewport zoom & clamping', () => {
  const g = globalThis as Record<string, unknown>
  const prevGetComputedStyle = g.getComputedStyle
  const prevDocument = g.document
  const prevInnerWidth = g.innerWidth
  const prevInnerHeight = g.innerHeight

  try {
    g.document = { documentElement: { dir: 'rtl' } }
    g.innerWidth = 1000
    g.innerHeight = 700

    // Case 1: RTL with 0.8 zoom (zero.width = 320 when panel.style.width = '400px')
    g.getComputedStyle = () => ({ direction: 'rtl' })
    const fieldRtl = makeMockElement({
      rect: { left: 420, right: 620, top: 100, bottom: 136, width: 200, height: 36 },
    })
    const panelRtl = {
      dir: '',
      style: { left: '', top: '', width: '', minWidth: '', maxHeight: '' },
      dataset: {} as Record<string, string>,
      offsetWidth: 300, // visual width = 300 * 0.8 = 240
      offsetHeight: 200, // visual height = 200 * 0.8 = 160
      getBoundingClientRect() {
        const w = this.style.width ? Number.parseFloat(this.style.width) * 0.8 : this.offsetWidth * 0.8
        return { left: 20, right: 20 + w, top: 10, bottom: 10 + 160, width: w, height: 160 }
      },
    }
    place({
      field: fieldRtl as unknown as HTMLSelectElement,
      panel: panelRtl as unknown as HTMLElement,
    })

    assert.equal(panelRtl.dir, 'rtl')
    assert.equal(panelRtl.dataset.side, 'below')
    // Preferred RTL left = 620 - 240 = 380; zero.left = 20; k = 0.8 -> (380 - 20) / 0.8 = 450px
    assert.equal(panelRtl.style.left, '450px')
    assert.equal(panelRtl.style.minWidth, `${200 / 0.8}px`)

    // Case 2: RTL near left edge clamps to MARGIN (10)
    const fieldNearLeft = makeMockElement({
      rect: { left: 10, right: 120, top: 600, bottom: 636, width: 110, height: 36 },
    })
    const panelNearLeft = {
      ...panelRtl,
      style: { left: '', top: '', width: '', minWidth: '', maxHeight: '' },
      dataset: {} as Record<string, string>,
      getBoundingClientRect() {
        const w = this.style.width ? Number.parseFloat(this.style.width) * 0.8 : this.offsetWidth * 0.8
        return { left: 0, right: w, top: 0, bottom: 160, width: w, height: 160 }
      },
    }
    place({
      field: fieldNearLeft as unknown as HTMLSelectElement,
      panel: panelNearLeft as unknown as HTMLElement,
    })
    // from.right (120) - 240 = -120 -> clamped to 10; (10 - 0) / 0.8 = 12.5px; placed above because below < height
    assert.equal(panelNearLeft.dir, 'rtl')
    assert.equal(panelNearLeft.dataset.side, 'above')
    assert.equal(panelNearLeft.style.left, '12.5px')

    // Case 3: LTR anchors to from.left at zoom = 1
    g.getComputedStyle = () => ({ direction: 'ltr' })
    const fieldLtr = makeMockElement({
      rect: { left: 150, right: 350, top: 100, bottom: 136, width: 200, height: 36 },
    })
    const panelLtr = {
      dir: '',
      style: { left: '', top: '', width: '', minWidth: '', maxHeight: '' },
      dataset: {} as Record<string, string>,
      offsetWidth: 260,
      offsetHeight: 160,
      getBoundingClientRect() {
        const w = this.style.width ? Number.parseFloat(this.style.width) : this.offsetWidth
        return { left: 0, right: w, top: 0, bottom: 160, width: w, height: 160 }
      },
    }
    place({
      field: fieldLtr as unknown as HTMLSelectElement,
      panel: panelLtr as unknown as HTMLElement,
    })
    assert.equal(panelLtr.dir, 'ltr')
    assert.equal(panelLtr.style.left, '150px')
  } finally {
    if (prevGetComputedStyle === undefined) delete g.getComputedStyle
    else g.getComputedStyle = prevGetComputedStyle
    if (prevDocument === undefined) delete g.document
    else g.document = prevDocument
    if (prevInnerWidth === undefined) delete g.innerWidth
    else g.innerWidth = prevInnerWidth
    if (prevInnerHeight === undefined) delete g.innerHeight
    else g.innerHeight = prevInnerHeight
  }
})
