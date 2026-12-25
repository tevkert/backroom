import { areaY, barX, barY, defineChart, dot, group, lineX, lineY, stack } from '@tanstack/charts'
import { crosshair } from '@tanstack/charts/crosshair'
import { pie, polar, radialArc } from '@tanstack/charts/polar'
import { Chart, type ChartTooltipBodyRenderContext } from '@tanstack/charts/react/tooltip'
import type { ChartInteractionController } from '@tanstack/charts'
import { scaleBand } from '@tanstack/charts/scales/band'
import { scaleLinear } from '@tanstack/charts/scales/linear'
import { scalePoint } from '@tanstack/charts/scales/point'
import { tooltip } from '@tanstack/charts/tooltip'
import { portal } from '@tanstack/charts/tooltip/portal'
import { memo, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { ChartData, ScatterPoint, Series } from '../../api/types'
import { categoryLabel, chartLabel, exactChange, formatValue, PLAIN, partialLast, SentAsIs, sumExact, toNumber } from './format'
import { smoothCurve } from './curve'
import { Legend } from './Legend'
import { DASH, fillOf, type SeriesPaint, seriesPaint, slicePaint, TONES } from './palette'
import { activeLocale, t } from '../../i18n'
import { cn } from '../../lib/utils'

// The only file that imports the chart engine. `ChartView` fills its parent's box,
// whose size CSS fixes before the chart's code or data arrives; it never re-renders on a theme or
// accent change, because every colour is a CSS variable or `currentColor`.

let renders = 0
declare global {
  interface Window {
    __backroomChartRenders?: number
  }
}

interface Datum {
  id: string
  /** The category (x) value. */
  x: string
  /** The category's index. */
  i: number
  y: number | null
  s: string
  paint: string
}

/** A scatter's point with its series and where it stands. */
interface Placed {
  point: ScatterPoint
  series: Series
  /** The series' index. */
  s: number
  x: number
  y: number
}

/** A scatter's points, series by series: what a datum's `i` indexes (the engine walks them by position). */
export function scatterPoints(data: ChartData): Placed[] {
  return data.series.flatMap((series, s) => (series.points ?? []).map((point) => ({ point, series, s, x: toNumber(point.x) ?? 0, y: toNumber(point.y) ?? 0 })))
}

/** Category `index` as a tip or sentence names it: the last bucket of a running week or month says it's a part. */
function pointTitle(data: ChartData, index: number, sent: boolean): string {
  const label = categoryLabel(data.categories[index] ?? '', data.x, true, sent)
  return index === data.categories.length - 1 && partialLast(data) ? t('chart.so_far', { label }) : label
}

/** The words for category `index`: its label, every visible series' value, and the comparison. */
export function describePoint(data: ChartData, index: number, hidden: ReadonlySet<string> = new Set(), sent = false): string {
  // A `localized` item's labels are shown as sent.
  const label = sent ? (text: string) => text : chartLabel
  if (data.chart === 'scatter') {
    const { title, rows } = describeTip(data, index, hidden, sent)
    return `${title}: ${rows.map((row) => `${row.label} ${row.value}`).join(', ')}`
  }
  const category = pointTitle(data, index, sent)
  if (data.chart === 'donut') {
    const series = data.series[0]
    const value = series?.values[index] ?? null
    const total = series?.values.reduce<number>((sum, entry) => sum + (toNumber(entry) ?? 0), 0) ?? 0
    const share = total > 0 ? ` (${new Intl.NumberFormat(activeLocale(), { maximumFractionDigits: 1 }).format(((toNumber(value) ?? 0) / total) * 100)} %)` : ''
    return `${category}: ${formatValue(value, data.format)}${share}`
  }
  const parts = data.series
    .filter((series) => !hidden.has(series.key))
    .map((series) => `${label(series.label)} ${formatValue(series.values[index] ?? null, series.format ?? data.format)}`)
  if (data.stacked && data.total_line && data.totals) {
    // The line's own total, hidden series included, as the server computed it.
    parts.push(t('chart.total_value', { value: formatValue(data.totals[index] ?? null, data.format) }))
  } else if (data.stacked && data.series.length > 1) {
    // Exact for integers and decimals; floats (already rounded on the server) add as floats.
    const values = data.series.filter((series) => !hidden.has(series.key)).map((series) => series.values[index] ?? null)
    const total = sumExact(values) ?? values.reduce<number>((sum, value) => sum + (toNumber(value) ?? 0), 0)
    parts.push(t('chart.total_value', { value: formatValue(total, data.format) }))
  }
  const previous = data.compare?.values?.[index]
  if (data.compare?.values && previous !== undefined) {
    parts.push(`${label(data.compare.label)} ${formatValue(previous, data.format)}`)
    const change = exactChange(data.series[0]?.values[index] ?? null, previous)
    if (change) parts.push(change)
  }
  return `${category}: ${parts.join(', ')}`
}

/** One line of a tooltip: a swatch (absent for a total), a label and its value. */
export interface TipRow {
  label: string
  value: string
  paint?: SeriesPaint
  line?: boolean
  /** A zero: shown, but quieter than the series that have something. */
  zero?: boolean
}

/** A tooltip's content: the category, a row per visible series, then the total and the comparison. */
export interface TipContent {
  title: string
  rows: TipRow[]
  total?: TipRow
  compare?: TipRow
  change?: string | null
}

/** The same facts as `describePoint`, laid out for the eye: one series per line, values aligned. */
export function describeTip(data: ChartData, index: number, hidden: ReadonlySet<string> = new Set(), sent = false): TipContent {
  const label = sent ? (text: string) => text : chartLabel
  if (data.chart === 'scatter') {
    // The point's own label (data, as sent), else its series'; then x and y by their axes' names.
    const placed = scatterPoints(data)[index]
    if (!placed) return { title: '', rows: [] }
    const { point, series, s } = placed
    return {
      title: point.label ?? label(series.label),
      rows: [
        { label: data.x_label ? label(data.x_label) : t('chart.x'), value: formatValue(point.x, data.x_format ?? PLAIN), paint: seriesPaint(s, series.tone, data.series.map((each) => each.tone)) },
        { label: label(data.y_label ?? series.label), value: formatValue(point.y, data.format) },
      ],
    }
  }
  const title = pointTitle(data, index, sent)
  if (data.chart === 'donut') {
    const series = data.series[0]
    const value = series?.values[index] ?? null
    const total = series?.values.reduce<number>((sum, entry) => sum + (toNumber(entry) ?? 0), 0) ?? 0
    const share = total > 0 ? `${new Intl.NumberFormat(activeLocale(), { maximumFractionDigits: 1 }).format(((toNumber(value) ?? 0) / total) * 100)} %` : null
    return {
      title,
      rows: [{ label: title, value: formatValue(value, data.format), paint: slicePaint(data, index) }],
      ...(share ? { total: { label: t('chart.share'), value: share } } : {}),
    }
  }
  const tones = data.series.map((series) => series.tone)
  const rows: TipRow[] = data.series.flatMap((series, at) =>
    hidden.has(series.key)
      ? []
      : [{
          label: label(series.label),
          value: formatValue(series.values[index] ?? null, series.format ?? data.format),
          paint: seriesPaint(at, series.tone, tones),
          line: data.chart === 'line' || series.axis === 'right',
          ...(data.series.length > 1 && toNumber(series.values[index] ?? null) === 0 ? { zero: true } : {}),
        }],
  )
  let total: TipRow | undefined
  if (data.stacked && data.total_line && data.totals) {
    total = { label: t('chart.total'), value: formatValue(data.totals[index] ?? null, data.format) }
  } else if (data.stacked && data.series.length > 1) {
    const values = data.series.filter((series) => !hidden.has(series.key)).map((series) => series.values[index] ?? null)
    const sum = sumExact(values) ?? values.reduce<number>((acc, value) => acc + (toNumber(value) ?? 0), 0)
    total = { label: t('chart.total'), value: formatValue(sum, data.format) }
  }
  const previous = data.compare?.values?.[index]
  const compare = data.compare?.values && previous !== undefined ? { label: label(data.compare.label), value: formatValue(previous, data.format), line: true } : undefined
  const change = compare ? exactChange(data.series[0]?.values[index] ?? null, previous) : null
  return { title, rows, total, compare, change }
}

/** The box's size, kept current as it resizes (`fallback` until the first measurement). */
function useBoxSize(box: React.RefObject<HTMLDivElement | null>, fallback: { width: number; height: number }): { width: number; height: number } {
  const [size, setSize] = useState(fallback)
  useLayoutEffect(() => {
    const element = box.current
    if (!element || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver((entries) => {
      const rect = entries[0]?.contentRect
      const width = Math.floor(rect?.width ?? 0)
      const height = Math.floor(rect?.height ?? 0)
      if (height > 0) setSize((current) => (current.width === width && current.height === height ? current : { width, height }))
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [box])
  return size
}

/** The hovered column's band: the axis ink at a whisper, under the bars. */
const BAND = { fill: 'currentColor', fillOpacity: 0.07, radius: 4 }
/** The hovered column's hairline on a line or area chart. */
const HAIRLINE = { stroke: 'currentColor', strokeOpacity: 0.45, strokeWidth: 1 }

/** Several bar series stack when the data says `stacked`, and stand side by side otherwise. */
function layoutFor(stacked: boolean, series: number) {
  if (series < 2) return {}
  return { layout: stacked ? stack() : group({ padding: 0.1 }) }
}

/**
 * The categories as plot positions: themselves when unique; otherwise a repeated label (a text
 * group named `Other` beside the remainder) gets its index too, so each keeps its own position.
 */
export function plotKeys(categories: readonly string[]): string[] {
  const seen = new Set<string>()
  return categories.map((category, index) => {
    const key = seen.has(category) ? `${category}\u0000${index}` : category
    seen.add(category)
    return key
  })
}

/** What the tip needs besides the data: the plot's size (to clear a column) and the words for a category. */
interface TipFrame {
  width: number
  height: number
  describe: (index: number) => string
}

/** A focused point's category index (a slice's datum is wrapped by `pie`). */
function indexOf(datum: unknown): number | undefined {
  const value = datum as (Partial<Datum> & { data?: Datum }) | null | undefined
  return value?.i ?? value?.data?.i
}

/**
 * The column a sweep's tip turns at: right of the columns before it, left of it and the rest, so it
 * turns exactly once. The tip stands at mid-height beside its column and is `span` columns wide,
 * so what it hides is the tall columns next to it; the turn goes where the tip hides the least
 * (`heights` run 0–1), the middle of the plot when it makes no difference. Past the plot's edge
 * the tip would cover the next card instead, which counts as much as a half-height column.
 */
export function flipColumn(heights: readonly number[], span: number): number {
  const count = heights.length
  if (count < 2 || !(span > 0)) return Math.ceil(count / 2)
  const covered = (from: number, to: number) => {
    let cost = 0
    for (let at = from; at <= to; at += 1) cost += at < 0 || at >= count ? 0.5 : Math.max(0, heights[at] ?? 0)
    return cost
  }
  const right = heights.map((_, at) => covered(at + 1, at + span))
  const left = heights.map((_, at) => covered(at - span, at - 1))
  const middle = count / 2
  let best = Math.ceil(middle)
  let bestCost = Number.POSITIVE_INFINITY
  for (let flip = 0; flip <= count; flip += 1) {
    let cost = 0
    for (let at = 0; at < count; at += 1) cost += at < flip ? right[at] : left[at]
    // A clear win moves the turn; a near tie keeps it nearest the middle.
    const better = cost < bestCost - 0.25 || (Math.abs(cost - bestCost) <= 0.25 && Math.abs(flip - middle) < Math.abs(best - middle))
    if (better) {
      best = flip
      bestCost = Math.min(cost, bestCost)
    }
  }
  return best
}

/** Where a tip goes: a plan of sides by column (cartesian charts), or away from the ring's centre (a donut). */
type TipSides = { columns: number; flip: number } | 'outward'

/**
 * The engine's portal, with the tip's side chosen here: a cartesian tip turns once, at the column
 * `flipColumn` picked, and a donut's tip stands outside the slice it describes, away from the
 * ring. The tip never glides: it is placed where it belongs at once, first show and every move
 * after, so it neither flies in nor trails behind the pointer.
 */
/**
 * The y a tip `tip` tall is centred on, moved so the whole tip stays between the plot's `top` and
 * `bottom`: a slice or a dot near the top would otherwise stand its tip over the card's title.
 * A tip taller than the plot is centred on it.
 */
export function clampTip(y: number, tip: number, top: number, bottom: number): number {
  if (!(tip > 0)) return y
  if (bottom - top <= tip) return (top + bottom) / 2
  return Math.min(Math.max(y, top + tip / 2), bottom - tip / 2)
}

function sidedPortal(sides: TipSides): typeof portal {
  return {
    id: 'portal',
    create(ctx, options) {
      const base = portal.create(ctx, options)
      return {
        update: (next) => base.update(next),
        position(raw) {
          const plot = raw.scene.chart
          if (!(plot.width > 0) || !Array.isArray(raw.placement) || raw.placement[0] !== 'right' || raw.placement[1] !== 'left') return base.position(raw)
          let left: boolean
          if (sides === 'outward') {
            left = raw.anchor.x < plot.x + plot.width / 2
          } else {
            const column = Math.min(sides.columns - 1, Math.max(0, Math.floor(((raw.anchor.x - plot.x) / plot.width) * sides.columns)))
            left = column >= sides.flip
          }
          // The tip's height in the scene's units (the surface may be drawn scaled).
          const drawn = raw.surface.element?.getBoundingClientRect().height ?? 0
          const scale = drawn > 0 && raw.scene.height > 0 ? drawn / raw.scene.height : 1
          const y = clampTip(raw.anchor.y, ctx.element.offsetHeight / scale, plot.y, plot.y + plot.height)
          const placed = { ...raw, anchor: { ...raw.anchor, y } }
          return base.position(left ? { ...placed, placement: ['left', 'right'] } : placed)
        },
        hide: () => base.hide(),
        destroy: () => base.destroy(),
      }
    },
  }
}

/** Each column's height as a share of the tallest (stacked bars add up; otherwise the tallest series). */
function columnHeights(data: ChartData, hidden: ReadonlySet<string>, columns: number): number[] {
  const shown = data.series.filter((series) => !hidden.has(series.key) && series.axis !== 'right')
  const heights = Array.from({ length: columns }, (_, at) => {
    const values = shown.map((series) => Math.max(0, toNumber(series.values[at]) ?? 0))
    return data.chart === 'bar' && data.stacked ? values.reduce((sum, value) => sum + value, 0) : Math.max(0, ...values)
  })
  const top = Math.max(0, ...heights)
  return top > 0 ? heights.map((height) => height / top) : heights
}

/**
 * The tip's options for the engine's own tooltip. The tip stands beside the hovered column, at the
 * same height for every column of the chart, so sweeping across it moves the tip sideways only:
 * never up and down from bar top to bar top, and never within one column. It turns once, at the
 * column where it hides the least (`flipColumn`), or earlier where the window runs out. `offset`
 * clears half a column (bars) or the hairline (lines), so the tip never covers what it describes.
 * It is portalled out of the card, so no card edge clips it.
 */
function tipOptions(data: ChartData, frame: TipFrame, columns: number, rightAxis: boolean, heights: readonly number[]) {
  const describe = (index: number | undefined) => (index === undefined ? '' : frame.describe(index))
  const common = {
    use: tooltip,
    className: 'chart-tip',
    // The tip moves at once, never in CSS, so it can't fly in from where it last was.
    motion: false as const,
    // Hover and keyboard focus show it; a click doesn't pin it.
    sticky: false,
    // The tip's own label is the same sentence the live region speaks.
    format: (point: { datum: unknown }) => describe(indexOf(point.datum)),
    formatGroup: (points: readonly { datum: unknown }[]) => describe(indexOf(points[0]?.datum)),
  }
  // A slice's tip stands at the slice's own point, outside the ring: it stays put while the
  // pointer moves within one slice. A scatter's beside its dot, the same way.
  if (data.chart === 'scatter') return { ...common, portal: sidedPortal('outward'), anchor: 'point' as const, placement: ['right', 'left'] as const, offset: 10 }
  if (data.chart === 'donut') return { ...common, portal: sidedPortal('outward'), anchor: 'point' as const, placement: ['right', 'left'] as const, offset: 12 }
  // Half a column: the bands take 80 % of each step (`padding(0.2)`); the axes take about 48 px.
  const half = (length: number) => (columns > 0 ? (Math.max(0, length) / columns) * 0.4 : 0)
  if (data.horizontal) {
    return { ...common, portal, anchor: { x: 'pointer', y: 'group-center' } as const, placement: ['bottom', 'top'] as const, offset: Math.round(half(frame.height - 32)) + 8 }
  }
  const plot = Math.max(1, frame.width - 48 - (rightAxis ? 48 : 8))
  const offset = data.chart === 'bar' ? Math.round(half(plot)) + 8 : 12
  // About how many columns a tip (some 160 px and its offset) covers beside its own.
  const span = columns > 0 ? Math.max(1, Math.ceil(((160 + offset) / plot) * columns)) : 1
  const flip = frame.width > 0 ? flipColumn(heights, span) : Math.ceil(columns / 2)
  return { ...common, portal: sidedPortal({ columns: Math.max(1, columns), flip }), anchor: { x: 'group-center', y: 'plot-center' } as const, placement: ['right', 'left'] as const, offset }
}

/**
 * A right axis' scale with room above its highest point: its line has no bars to sit among, and a
 * peak on the axis' last tick would draw its stroke over the plot's top edge. `null` without
 * values (the engine's own domain then).
 */
export function rightDomain(series: readonly Series[]): ReturnType<typeof scaleLinear> | null {
  const values = series.flatMap((one) => one.values.map((value) => toNumber(value ?? null))).filter((value): value is number => value !== null && Number.isFinite(value))
  if (!values.length) return null
  const low = Math.min(...values)
  const high = Math.max(...values)
  const span = high - low || Math.abs(high) || 1
  return scaleLinear().domain([low, high + span * 0.08])
}

function buildDefinition(data: ChartData, hidden: ReadonlySet<string>, spark: boolean, patterns: string, format: (value: number) => string, sent: boolean, frame: TipFrame) {
  const keys = plotKeys(data.categories)
  const labels = new Map(keys.map((key, index) => [key, data.categories[index] ?? key]))
  const tones = data.series.map((series) => series.tone)
  const shown = data.series.map((series, index) => ({ series, index, paint: seriesPaint(index, series.tone, tones) })).filter(({ series }) => !hidden.has(series.key))
  // A table's plot may put one series on a right axis, drawn as a line.
  const visible = shown.filter(({ series }) => series.axis !== 'right')
  const right = spark ? [] : shown.filter(({ series }) => series.axis === 'right')
  const rows = (only?: string): Datum[] =>
    shown
      .filter(({ series }) => (only === undefined ? series.axis !== 'right' : series.key === only))
      .flatMap(({ series, paint }) =>
        // A bar with no value is drawn at zero height (invisible), so its column can still be
        // hovered: the tip reads the value from the data and says "—".
        keys.map((x, i) => ({ id: `${series.key}:${i}`, x, i, y: toNumber(series.values[i]) ?? (data.chart === 'bar' ? 0 : null), s: series.key, paint: fillOf(paint, patterns) })),
      )
  const tickLabel = (value: unknown) => categoryLabel(labels.get(String(value)) ?? String(value), data.x, false, sent)
  // The stack's total (every series, hidden ones too), one point per category.
  const totals = data.chart === 'bar' && data.stacked && data.total_line && data.totals && !spark
    ? keys.map((x, i) => ({ id: `total:${i}`, x, i, y: toNumber(data.totals![i] ?? null), s: 'total', paint: 'currentColor' }))
    : null
  // A spark's scale starts at zero (for figures that can't go below it): a day-to-day wobble then
  // reads as one, not as a swing from the bottom of the card to its top.
  const sparkDomain = (): [number, number] => {
    const values = visible.flatMap(({ series }) => series.values.map((value) => toNumber(value))).filter((value): value is number => value !== null && Number.isFinite(value))
    const low = Math.min(0, ...values)
    const high = Math.max(0, ...values)
    return high === low ? [low, low + 1] : [low, high + (high - low) * 0.08]
  }
  const axes = spark
    ? { x: { scale: () => scalePoint<string>(), axis: false as const }, y: { scale: scaleLinear().domain(sparkDomain()), axis: false as const } }
    : null
  const common = spark ? { guides: false, margin: 0 } : {}
  if (data.chart === 'donut') {
    const series = visible[0]?.series ?? data.series[0]
    const slices = keys.map((x, i) => ({ id: `slice:${i}`, x, i, y: Math.max(0, toNumber(series?.values[i]) ?? 0), s: x, paint: fillOf(slicePaint(data, i), patterns) }))
    return defineChart({
      marks: [
        polar({
          inset: 4,
          marks: [radialArc(pie(slices, { value: 'y' }), { innerRadius: ({ radius }: { radius: number }) => radius * 0.62, key: 'id', fill: (datum: { data?: Datum } & Partial<Datum>) => (datum.data ?? datum).paint ?? 'currentColor' } as never)],
          scales: { angle: null, radius: null },
        } as never),
      ],
      scales: { x: null, y: null },
      // A slice is found by its painted shape: the default nearest focus.
      tooltip: tipOptions(data, frame, keys.length, false, columnHeights(data, hidden, keys.length)),
    } as never)
  }
  if (data.chart === 'scatter') return scatterDefinition(data, shown, format, frame)
  if (data.horizontal) {
    return defineChart({
      marks: [
        // A faint band behind the hovered row.
        crosshair({ x: false, y: { band: BAND } }),
        barX(rows(), { x: 'y', y: 'x', z: 's', key: 'id', fill: (datum: Datum) => datum.paint, ...layoutFor(data.stacked, visible.length) } as never),
        ...(totals ? [lineX(totals, { x: 'y', y: 'x', key: 'id', stroke: 'currentColor', strokeWidth: 1.5, id: 'total-line' } as never)] : []),
      ],
      scales: {
        x: { scale: scaleLinear, nice: true, grid: true, axis: { ticks: { format: (value: number) => format(value) } } },
        y: { scale: () => scaleBand<string>().padding(0.2), axis: { ticks: { format: tickLabel } } },
      },
      focus: 'group-y',
      // Every point along the axis snaps to its row: no dead gaps between bars.
      maxFocusDistance: Number.POSITIVE_INFINITY,
      // The hovered bar stands out by dimming the others (`markHot`), not by a dot on its end.
      focusRing: false,
      tooltip: tipOptions(data, frame, keys.length, false, columnHeights(data, hidden, keys.length)),
    } as never)
  }
  const x = axes?.x ?? { scale: data.chart === 'bar' ? () => scaleBand<string>().padding(0.2) : () => scalePoint<string>(), axis: { ticks: { format: tickLabel }, tickLabels: { thin: true } } }
  // A line of figures that can't go below zero (revenue, counts) starts its scale at zero, as bars
  // do: a scale from the lowest day up would make an ordinary dip look like a collapse.
  const zeroed = (): [number, number] | null => {
    if (data.chart === 'bar' || (data.chart === 'area' && data.stacked && visible.length > 1)) return null
    const values = [...visible.flatMap(({ series }) => series.values), ...(data.compare?.values ?? [])]
      .map((value) => toNumber(value ?? null))
      .filter((value): value is number => value !== null && Number.isFinite(value))
    if (!values.length || Math.min(...values) < 0) return null
    const high = Math.max(...values)
    return high > 0 ? [0, high] : null
  }
  const floor = spark ? null : zeroed()
  // With a second axis, each axis says whose it is (the left one when a single series reads on it).
  const axisLabel = (text: string) => {
    const words = sent ? text : chartLabel(text)
    return { text: words.length > 28 ? `${words.slice(0, 27)}…` : words, fill: 'currentColor', fontSize: 11, fontWeight: 500 }
  }
  const leftLabel = right.length && visible.length === 1 ? { label: axisLabel(visible[0].series.label) } : {}
  const y = axes?.y ?? { scale: floor ? scaleLinear().domain(floor) : scaleLinear, nice: true, grid: true, axis: { ticks: { format: (value: number) => format(value), count: 4 }, ...leftLabel } }
  const marks: unknown[] = []
  const rightScale = right.length
    ? {
        right: {
          scale: rightDomain(right.map(({ series }) => series)) ?? scaleLinear,
          channel: 'y',
          side: 'right',
          nice: true,
          axis: { ticks: { format: (value: number) => formatValue(value, right[0].series.format ?? data.format, { compact: true }), count: 4 }, label: axisLabel(right[0].series.label) },
        },
      }
    : {}
  // The previous period's dashed line, under any line or area chart (stacked too).
  if (data.chart !== 'bar' && data.compare?.values && !spark) {
    const previous = keys.map((category, i) => ({ id: `previous:${i}`, x: category, i, y: toNumber(data.compare!.values![i]), s: 'previous', paint: 'currentColor' }))
    marks.push(lineY(previous, { x: 'x', y: 'y', key: 'id', stroke: 'currentColor', strokeOpacity: 0.45, strokeDasharray: DASH, strokeWidth: 1.5, curve: smoothCurve } as never))
  }
  if (data.chart === 'bar') {
    // A faint band behind the hovered column, under the bars.
    marks.push(crosshair({ x: { band: BAND }, y: false }))
    marks.push(barY(rows(), { x: 'x', y: 'y', z: 's', key: 'id', fill: (datum: Datum) => datum.paint, ...layoutFor(data.stacked, visible.length) } as never))
  } else if (data.chart === 'area' && data.stacked && visible.length > 1 && !spark) {
    // Stacked areas, one band per series on top of the ones before it (no lines,
    // which would read at each series' own height rather than its band's).
    marks.push(areaY(rows(), { x: 'x', y: 'y', z: 's', key: 'id', fill: (datum: Datum) => datum.paint, fillOpacity: 0.6, layout: stack() } as never))
  } else {
    // Lines and single areas are drawn as smooth monotone curves through their points; a spark
    // has a faint wash under its line.
    // A running week or month ends its line in a dashed step, so its part-figure doesn't read as a drop.
    const partial = !spark && keys.length > 1 && partialLast(data)
    for (const { series, paint } of visible) {
      const own = rows(series.key)
      if (data.chart === 'area' || spark) marks.push(areaY(own, { x: 'x', y: 'y', key: 'id', fill: fillOf(paint, patterns), fillOpacity: paint.patterned ? 0.5 : spark ? 0.1 : 0.16, curve: smoothCurve } as never))
      const line = { x: 'x', y: 'y', key: 'id', stroke: paint.color, strokeWidth: spark ? 1.5 : 2, lineJoin: 'round', lineCap: 'round', curve: smoothCurve }
      const last = own.length - 1
      if (partial && own[last]?.y !== null && own[last - 1]?.y !== null) {
        marks.push(lineY(own.map((datum, at) => (at === last ? { ...datum, y: null } : datum)), { ...line, ...(paint.patterned ? { strokeDasharray: DASH } : {}) } as never))
        marks.push(lineY(own.slice(last - 1).map((datum) => ({ ...datum, id: `${datum.id}:so-far` })), { ...line, strokeDasharray: '3 3', id: `so-far:${series.key}` } as never))
      } else {
        marks.push(lineY(own, { ...line, ...(paint.patterned ? { strokeDasharray: DASH } : {}) } as never))
      }
      // Single-point series (such as Today) or isolated points surrounded by nulls have no line
      // segment to stroke, so draw a point marker for them.
      const isolated = own.filter((datum, at) => datum.y !== null && (at === 0 || own[at - 1]?.y === null) && (at === own.length - 1 || own[at + 1]?.y === null))
      if (isolated.length > 0) {
        marks.push(dot(isolated.map((datum) => ({ ...datum, id: `${datum.id}:dot` })), { x: 'x', y: 'y', key: 'id', r: spark ? 2.5 : 4, fill: paint.color, stroke: 'var(--surface)', strokeWidth: spark ? 1 : 1.5 } as never))
      }
    }
  }
  // The stack's total as a line over the bars.
  if (totals) marks.push(lineY(totals, { x: 'x', y: 'y', key: 'id', stroke: 'currentColor', strokeWidth: 1.5, id: 'total-line' } as never))
  for (const { series, paint } of right) {
    marks.push(lineY(rows(series.key), { x: 'x', y: 'y', key: 'id', yScale: 'right', stroke: paint.color, strokeWidth: 2, ...(paint.patterned ? { strokeDasharray: DASH } : {}) } as never))
  }
  // A line's hovered column is a hairline across the plot, over the lines.
  if (data.chart !== 'bar') marks.push(crosshair({ x: HAIRLINE, y: false }))
  // A bar is marked by dimming the others (`markHot`); a line's point by a ring in the card's own colour.
  const focusRing = data.chart === 'bar' ? false : { fill: 'var(--surface)', radius: 4, strokeWidth: 2 }
  return defineChart({
    marks,
    scales: { x, y, ...rightScale },
    focus: 'group-x',
    // Anywhere over the plot, above a column, between two or off the end of a line, snaps to the
    // nearest column: no dead gaps where the tip blinks out, and no empty bucket out of reach.
    maxFocusDistance: Number.POSITIVE_INFINITY,
    focusRing,
    tooltip: tipOptions(data, frame, keys.length, right.length > 0, columnHeights(data, hidden, keys.length)),
    ...common,
  } as never)
}

/**
 * A scatter: one dot mark per shown series on two linear scales. The x domain is the points'
 * span padded 5 % (zero only when the data spans it); a series past the palette's six slots is a
 * hollow ring, since a dot can't be dashed. Focus goes to the nearest dot within 24 px: a scatter
 * has real gaps, and snapping across the plot would point at nothing near the pointer.
 */
function scatterDefinition(data: ChartData, shown: { series: Series; paint: SeriesPaint }[], format: (value: number) => string, frame: TipFrame) {
  const points = scatterPoints(data)
  const keys = new Set(shown.map(({ series }) => series.key))
  const xs = points.filter(({ series }) => keys.has(series.key)).map(({ x }) => x)
  const low = xs.length ? Math.min(...xs) : 0
  const high = xs.length ? Math.max(...xs) : 1
  const pad = high > low ? (high - low) * 0.05 : 1
  const marks = shown.map(({ series, paint }) =>
    dot(
      points.flatMap((placed, i) => (placed.series === series ? [{ id: `${series.key}:${i}`, x: placed.x, y: placed.y, i, s: series.key }] : [])),
      { x: 'x', y: 'y', key: 'id', r: 4, fill: paint.patterned ? 'var(--surface)' : paint.color, stroke: paint.color, strokeWidth: paint.patterned ? 2 : 0 } as never,
    ),
  )
  const xFormat = data.x_format ?? PLAIN
  return defineChart({
    marks,
    scales: {
      x: { scale: scaleLinear().domain([low - pad, high + pad]), grid: true, axis: { ticks: { format: (value: number) => formatValue(value, xFormat, { compact: true }), count: 5 } } },
      y: { scale: scaleLinear, nice: true, grid: true, axis: { ticks: { format: (value: number) => format(value), count: 4 } } },
    },
    focus: 'nearest',
    maxFocusDistance: 24,
    focusRing: { fill: 'var(--surface)', radius: 6, strokeWidth: 2 },
    tooltip: tipOptions(data, frame, 0, false, []),
  } as never)
}

/** A diagonal hatch in `currentColor` over `color`: the second identity of a repeated series. */
function Hatch({ id, color }: { id: string; color: string }) {
  return (
    <pattern id={id} width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
      <rect width="6" height="6" style={{ fill: color }} />
      <line x1="0" y1="0" x2="0" y2="6" stroke="currentColor" strokeOpacity="0.55" strokeWidth="2.5" />
    </pattern>
  )
}

/** A tooltip swatch: a dot for areas, bars and slices, a short stroke for lines (dashed when patterned). */
function TipSwatch({ paint, line }: { paint: SeriesPaint; line?: boolean }) {
  return (
    <svg aria-hidden width="10" height="10" viewBox="0 0 10 10" className="shrink-0">
      {line
        ? <line x1="0" y1="5" x2="10" y2="5" style={{ stroke: paint.color }} strokeWidth="2.5" strokeLinecap="round" strokeDasharray={paint.patterned ? '3 2' : undefined} />
        : <circle cx="5" cy="5" r="4" style={{ fill: paint.color }} stroke={paint.patterned ? 'currentColor' : undefined} strokeOpacity="0.5" />}
    </svg>
  )
}

/**
 * The tip's card: the category, a row per visible series (swatch, label, aligned value), then the
 * total and the comparison. The engine's tooltip places it; this is only what it shows.
 */
function TipCard({ content }: { content: TipContent }) {
  const card = useRef<HTMLDivElement>(null)
  // The live region speaks the point; the card is for the eye, so its host status stays silent.
  useLayoutEffect(() => {
    card.current?.closest('.ts-chart-tooltip')?.setAttribute('aria-hidden', 'true')
  })
  const { title, rows, total, compare, change } = content
  const row = (entry: TipRow, key: string, className?: string) => (
    <div key={key} data-tip-row data-zero={entry.zero || undefined} className={cn('flex items-center gap-2', className)}>
      {entry.paint ? (
        // A zero's swatch dims; its text stays at full strength, for contrast.
        <span className={cn('inline-flex items-center', entry.zero && 'opacity-50')}>
          <TipSwatch paint={entry.paint} line={entry.line} />
        </span>
      ) : (
        <span aria-hidden className="w-2.5 shrink-0" />
      )}
      <span className="min-w-0 flex-1 truncate text-muted-foreground">{entry.label}</span>
      <span data-numeric className={cn('shrink-0 pl-2 text-right tabular-nums', entry.zero ? 'font-normal text-muted-foreground' : 'font-medium text-foreground')}>{entry.value}</span>
    </div>
  )
  return (
    <div
      ref={card}
      data-tip-card
      className="w-max max-w-64 min-w-36 rounded-lg border bg-surface px-2.5 py-2 text-xs leading-5 text-foreground shadow-lg ring-1 ring-black/5 dark:shadow-black/40 dark:ring-white/5"
    >
      <p data-tip-title className="mb-1 font-semibold text-foreground">{title}</p>
      {rows.map((entry, at) => row(entry, `r${at}`))}
      {(total || compare) && <div aria-hidden className="my-1 h-px bg-border" />}
      {total && row(total, 'total', 'font-semibold [&>span:nth-child(2)]:text-foreground')}
      {compare && row({ ...compare, paint: compare.paint ?? { color: 'var(--muted-foreground)', slot: 0, patterned: true } }, 'compare')}
      {change && (
        <div data-tip-change className="mt-0.5 flex justify-end">
          <span className="rounded bg-muted px-1.5 text-[11px] leading-4 font-medium text-muted-foreground tabular-nums">{change}</span>
        </div>
      )}
    </div>
  )
}

/**
 * Marks the bars of category `index` (`data-hot`) and the chart as focused, so CSS dims every other
 * bar; `null` clears the marks. Attributes only: the chart doesn't re-render as the pointer moves.
 */
function markHot(root: HTMLElement | null, index: number | null) {
  if (!root) return
  for (const bar of root.querySelectorAll('[data-hot]')) bar.removeAttribute('data-hot')
  const bars = index === null ? [] : [...root.querySelectorAll(`.ts-chart__marks [data-ts-key$=":${index}"]`)]
  for (const bar of bars) bar.setAttribute('data-hot', 'true')
  if (bars.length) root.dataset.focused = 'true'
  else delete root.dataset.focused
}

/** The keys of the series that start hidden, leaving at least one shown. */
export function initiallyHidden(data: ChartData): ReadonlySet<string> {
  const keys = data.series.filter((series) => series.hidden).map((series) => series.key)
  return new Set(keys.length >= data.series.length ? keys.slice(1) : keys)
}

/** The chart, filling its parent's box. `spark`: a one-series line without axes. */
export const ChartView = memo(function ChartView({ data, title, spark = false }: { data: ChartData; title: string; spark?: boolean }) {
  renders++
  if (__BACKROOM_TEST__ && typeof window !== 'undefined') window.__backroomChartRenders = renders
  const patterns = `br${useId().replace(/[^a-zA-Z0-9]/g, '')}`
  const box = useRef<HTMLDivElement>(null)
  const live = useRef<HTMLDivElement>(null)
  const size = useBoxSize(box, spark ? { width: 0, height: 32 } : { width: 0, height: 160 })
  // Series the server starts hidden (never every one: the first stays shown).
  const [hidden, setHidden] = useState<ReadonlySet<string>>(() => initiallyHidden(data))
  const hiddenRef = useRef(hidden)
  hiddenRef.current = hidden
  const dataRef = useRef(data)
  dataRef.current = data
  const sent = useContext(SentAsIs)
  // The tip's offset follows the plot's width in steps of 8 px, so a resize rebuilds it rarely.
  const width = Math.round(size.width / 8) * 8
  const definition = useMemo(
    () => buildDefinition(data, hidden, spark, patterns, (value) => formatValue(value, data.format, { compact: true }), sent, {
      width,
      height: size.height,
      describe: (index) => describePoint(data, index, hidden, sent),
    }),
    [data, hidden, spark, patterns, sent, width, size.height],
  )
  const totalLine = Boolean(data.chart === 'bar' && data.stacked && data.total_line && data.totals)
  // The previous period's line is drawn under lines and areas only (never bars, a donut or dots).
  const compareLine = !spark && data.chart !== 'bar' && data.chart !== 'donut' && data.chart !== 'scatter' && Boolean(data.compare?.values) ? (data.compare?.label ?? null) : null
  const legend = !spark && data.chart !== 'donut' && (data.series.length > 1 || totalLine || Boolean(compareLine))
  const root = useRef<HTMLDivElement>(null)
  const interaction = useRef<ChartInteractionController | null>(null)
  const clear = () => {
    if (live.current) live.current.textContent = ''
    markHot(root.current, null)
  }
  useEffect(() => clear, [])
  const onFocusChange = (point: { datum: unknown } | null) => {
    if (!point) return clear()
    const index = indexOf(point.datum)
    if (index === undefined) return
    if (live.current) live.current.textContent = describePoint(dataRef.current, index, hiddenRef.current, sent)
    if (dataRef.current.chart === 'bar' && !spark) markHot(root.current, index)
  }
  const renderTip = ({ primaryPoint }: ChartTooltipBodyRenderContext) => {
    const index = indexOf(primaryPoint?.datum)
    return index === undefined ? null : <TipCard content={describeTip(dataRef.current, index, hiddenRef.current, sent)} />
  }
  const total = data.chart === 'donut' ? (data.total ?? null) : null
  return (
    <div
      className={spark ? 'chart-view chart-spark relative h-full w-full' : 'chart-view relative flex h-full min-h-0 w-full flex-col'}
      onKeyDown={(event) => {
        // Escape lets go of keyboard focus too: the tip, the band and the dimming go with it.
        if (event.key !== 'Escape') return
        interaction.current?.setControlledFocus(null)
        clear()
      }}
      ref={root}
      onPointerLeave={() => markHot(root.current, null)}
    >
      <svg aria-hidden width="0" height="0" className="absolute">
        <defs>
          {[1, 2, 3, 4, 5, 6].map((slot) => <Hatch key={slot} id={`${patterns}-h${slot}`} color={`var(--chart-${slot})`} />)}
          {TONES.map((tone) => <Hatch key={tone} id={`${patterns}-t-${tone}`} color={`var(--${tone === 'neutral' ? 'muted-foreground' : tone})`} />)}
        </defs>
      </svg>
      <div ref={box} className="chart-plot relative min-h-0 flex-1 overflow-hidden">
        <Chart
          definition={definition as never}
          height={size.height}
          ariaLabel={title}
          onFocusChange={onFocusChange as never}
          onRender={(context) => {
            interaction.current = context.interaction as ChartInteractionController
          }}
          renderTooltipBody={renderTip as never}
        />
        {total !== null && (
          <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center text-center">
            <span className="text-[11px] text-muted-foreground">{t('chart.total')}</span>
            <span className="text-sm font-semibold tabular-nums">{formatValue(total, data.format)}</span>
          </div>
        )}
      </div>
      {legend && <Legend series={data.series} patterns={patterns} hidden={hidden} line={data.chart === 'line'} total={totalLine} compare={compareLine} onToggle={(key) => {
        const next = new Set(hidden)
        if (next.has(key)) next.delete(key)
        else if (next.size < data.series.length - 1) next.add(key)
        setHidden(next)
      }} />}
      <div ref={live} role="status" aria-live="polite" className="sr-only" />
    </div>
  )
})
