import { type CSSProperties, type ReactNode, type RefObject, useLayoutEffect, useRef } from 'react'
import type { Span } from '../api/types'

/**
 * The one grid: the dashboard and every metric strip. Columns come from the container's
 * width (`@container board` bands in `app.css`), capped by `max`; rows are a fixed 7.5 rem; flow is
 * dense unless `flow="rows"`.
 */
export function Board({ max = 4, flow = 'dense', label, children }: { max?: number; flow?: 'dense' | 'rows'; label?: string; children: ReactNode }) {
  const grid = useRef<HTMLDivElement>(null)
  usePacked(grid, flow)
  return (
    <div className="board" data-max={max} data-flow={flow} aria-label={label} role={label ? 'region' : undefined}>
      <div ref={grid} className="board-grid">{children}</div>
    </div>
  )
}

/** A slot's place on the board: its first column and row (from 0) and its size. */
export interface Placed {
  col: number
  row: number
  span: number
  rows: number
}

/**
 * Where the grid's flow puts each slot (`dense`: the first gap it fits, as CSS does; `rows`: never
 * before the slot ahead), then each one grown into the holes beside or under it: a slot widens
 * while the cells on its right (then its left) are empty all down its height, and lengthens while
 * the cells under it are empty and some slot reaches lower. So a band of the board too narrow for
 * the spans it was packed for (a tablet's three columns) has no holes, and its last row is full.
 */
export function packBoard(slots: { span: number; rows: number }[], cols: number, flow: 'dense' | 'rows' = 'dense'): Placed[] {
  const cells: (number | undefined)[][] = []
  const at = (row: number, col: number) => cells[row]?.[col]
  const take = (index: number, place: Placed) => {
    for (let row = place.row; row < place.row + place.rows; row++) {
      cells[row] ??= []
      for (let col = place.col; col < place.col + place.span; col++) cells[row][col] = index
    }
  }
  const free = (row: number, col: number, span: number, rows: number) => {
    for (let r = row; r < row + rows; r++) for (let c = col; c < col + span; c++) if (at(r, c) !== undefined) return false
    return true
  }
  const placed: Placed[] = []
  let cursor = { row: 0, col: 0 }
  slots.forEach((slot, index) => {
    const span = Math.min(Math.max(1, slot.span), cols)
    const rows = Math.max(1, slot.rows)
    let row = flow === 'dense' ? 0 : cursor.row
    let col = flow === 'dense' ? 0 : cursor.col
    for (;;) {
      if (col + span > cols) {
        row++
        col = 0
        continue
      }
      if (free(row, col, span, rows)) break
      col++
    }
    const place = { col, row, span, rows }
    placed.push(place)
    take(index, place)
    cursor = { row, col: col + span }
  })
  const bottom = Math.max(0, ...placed.map((place) => place.row + place.rows))
  for (let changed = true; changed;) {
    changed = false
    placed.forEach((place, index) => {
      while (place.col + place.span < cols && free(place.row, place.col + place.span, 1, place.rows)) {
        place.span++
        take(index, place)
        changed = true
      }
      while (place.col > 0 && free(place.row, place.col - 1, 1, place.rows)) {
        place.col--
        place.span++
        take(index, place)
        changed = true
      }
    })
    if (changed) continue
    placed.forEach((place, index) => {
      if (changed) return
      if (place.row + place.rows < bottom && free(place.row + place.rows, place.col, place.span, 1)) {
        place.rows++
        take(index, place)
        changed = true
      }
    })
  }
  return placed
}

/**
 * Places a board's slots by `packBoard` for the columns its width gives (the `--cols` its band in
 * `app.css` sets), as each slot's grid lines; without layout (no `ResizeObserver`) the CSS flow
 * stands. Only styles change, so no card re-renders when the board's width crosses a band.
 */
function usePacked(grid: RefObject<HTMLDivElement | null>, flow: 'dense' | 'rows') {
  useLayoutEffect(() => {
    const element = grid.current
    if (!element || typeof ResizeObserver === 'undefined') return
    let last = ''
    const place = () => {
      const cols = Number.parseInt(getComputedStyle(element).getPropertyValue('--cols'), 10)
      const slots = [...element.children].filter((child): child is HTMLElement => child instanceof HTMLElement && child.hasAttribute('data-slot'))
      if (!Number.isFinite(cols) || cols < 1 || !slots.length) return
      // A stats card is the full width, with its own rows for the board's width.
      const wide = element.clientWidth >= 48 * Number.parseFloat(getComputedStyle(document.documentElement).fontSize || '16')
      // A phone's one column becomes two halves when the board has short counts that pair up
      // (`pair`): each of those takes a half, side by side, and every other card both.
      const halves = cols === 1 && slots.filter((slot) => slot.hasAttribute('data-pair')).length >= 2
      const sizes = slots.map((slot) => {
        const stats = slot.hasAttribute('data-stats')
        if (halves) return { span: slot.hasAttribute('data-pair') && slot.dataset.rows === '1' ? 1 : 2, rows: stats ? Number(slot.style.getPropertyValue('--stats-narrow')) || 1 : Number(slot.dataset.rows) || 1 }
        const span = slot.dataset.span === 'full' || stats ? cols : Number(slot.dataset.span) || 1
        const rows = stats ? Number(slot.style.getPropertyValue(wide ? '--stats-wide' : '--stats-narrow')) || 1 : Number(slot.dataset.rows) || 1
        return { span, rows }
      })
      // A strip of equal tiles that doesn't divide into the columns (four KPIs on three) takes the
      // next fewer columns that it does divide into (two rows of two), rather than a lone wide tile.
      const even = sizes.length > cols && sizes.length % cols !== 0 && sizes.every((size) => size.span === 1 && size.rows === 1)
      const fewer = even ? [...Array(cols - 2).keys()].map((step) => cols - 1 - step).find((count) => sizes.length % count === 0) : undefined
      const used = halves ? 2 : fewer ?? cols
      const key = `${used}|${sizes.map((size) => `${size.span}x${size.rows}`).join(',')}`
      if (key === last) return
      last = key
      element.style.gridTemplateColumns = used !== cols ? `repeat(${used}, minmax(0, 1fr))` : ''
      packBoard(sizes, used, flow).forEach((spot, index) => {
        slots[index].style.gridColumn = `${spot.col + 1} / span ${spot.span}`
        slots[index].style.gridRow = `${spot.row + 1} / span ${spot.rows}`
      })
    }
    place()
    const resized = new ResizeObserver(place)
    resized.observe(element)
    const changed = new MutationObserver(place)
    changed.observe(element, { childList: true })
    return () => {
      resized.disconnect()
      changed.disconnect()
    }
  }, [grid, flow])
}

/**
 * A slot: its box (`span` × `rows`) is laid out by the same rule for the placeholder and the card.
 * A stats card's (`stats`: its capacity) is full width, and its rows follow the board's width.
 */
export function Slot({ id, span, rows, label, stats, pair, children }: { id: string; span: Span; rows: number; label?: string; stats?: number | null; /** A short count that may share a phone's row with another. */ pair?: boolean; children: ReactNode }) {
  const style = { '--span': span === 'full' ? 1 : span, '--rows': rows, ...(stats ? { '--stats-wide': Math.ceil(stats / 4), '--stats-narrow': Math.ceil(stats / 2) } : {}) } as CSSProperties
  return (
    <section data-slot={id} data-span={span} data-rows={rows} data-stats={stats || undefined} data-pair={pair || undefined} style={style} aria-label={label} className="min-h-0 min-w-0">
      {children}
    </section>
  )
}
