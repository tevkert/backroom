import { AlertTriangle, ArrowDown, ArrowUp, BarChart3, Check, ChevronRight, ChevronsUpDown, Copy, Download, RefreshCw, Table2 } from 'lucide-react'
import { type CSSProperties, Fragment, memo, type ReactNode, type RefObject, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { bootstrap } from '../../api/client'
import type { ActorNames, ApiErrorBody, ChartData, ChartStat, CellKind, Format, KeyValueData, LinkCell, Num, Polarity, ProgressCard, RecordTitles, Shape, StatsData, TableData, TablePlot, ToneName, ValueCard, WidgetData } from '../../api/types'
import { cn, display, formatDateTime, formatDays, humanLabel, relativeTime } from '../../lib/utils'
import { Link } from '../../router'
import { columnsToDrop, nextSort, plotData, sortRows, type SortState } from './table'
import { ActorChip } from '../ActorChip'
import { ChartTable } from '../charts/ChartTable'
import { ChartView } from '../charts/LazyChart'
import { averageScope, formatChange, formatValue, rangeLabel, SentAsIs, toNumber, useChartLabel, useStatLabel } from '../charts/format'
import { Badge, Dot, Pending, Skeleton } from '../ui'
import { activeLocale, appText, serverText, t } from '../../i18n'
import type { ElementWidgetData } from '../../extensions/abi'
import { ExtensionElement } from '../../extensions/ExtensionElement'
import { type Landmark, target } from '../../lib/landmarks'
import { useScrollEdges } from '../../lib/hooks'
import { spaPath } from '../../api/paths'

// The cards of the board: every shape has fixed anatomy, so a placeholder and its card
// have the same box, and a range switch, an error, or a refresh never changes a card's height.

export interface CardMeta {
  id: string
  title: string
  shape: Shape
  ranges: string[]
  range: string | null
  onRange?: (range: string) => void
  /** The dates a date-bound metric covers, shown where the range select would be. */
  period?: { start: string; end: string } | null
  /** The item is date-bound: the period's box is there from the first frame, empty until the data says. */
  periodSlot?: boolean
  /** The item is cached: its title row reserves a Refresh button from the first frame. */
  cached?: boolean
  onRefresh?: () => void
  refreshing?: boolean
  /** A stats card's capacity. */
  stats?: number | null
  /** The item's CSV download, for a table that offers one. */
  csvUrl?: string | null
  /** A widget item's `widget:<id>` landmark, on the frame's root. */
  landmark?: Landmark
}

export interface CardState {
  data: WidgetData | null
  /** The item's own error (its envelope), shown inside the card when there is no data. */
  error: { message: string; trace_id?: string } | null
  /** A refresh failed while older data is shown: the status icon says so. */
  refreshError: boolean
  /** The failed refresh's trace id, for the status icon's tooltip. */
  refreshTrace?: string
  /** The failed refresh's message, for a widget element's `error`. */
  refreshMessage?: string
  /** When the shown data was computed (for the status icon's tooltip). */
  updatedAt: string | null
  pending: 'idle' | 'waiting' | 'shown'
  stale: boolean
  revoked?: boolean
  actors?: ActorNames
  records?: RecordTitles
  /** The item's data is in the viewer's language, shown as sent. */
  localized?: boolean
}

const toneText: Record<ToneName, string> = {
  neutral: 'text-muted-foreground',
  positive: 'text-positive',
  info: 'text-info',
  warning: 'text-warning',
  critical: 'text-critical',
}

/** `message`, with its trace id when there is one. */
const withTrace = (message: string, trace?: string | null) => (trace ? t('chart.with_trace', { message, trace }) : message)

/** The reserved 16 px status slot in every card header: empty, or an error / "couldn't refresh" icon. */
function StatusIcon({ state }: { state: CardState }) {
  const updated = state.updatedAt ? new Date(state.updatedAt).toLocaleTimeString(activeLocale(), { hour: '2-digit', minute: '2-digit' }) : null
  let icon: ReactNode = null
  let label: string | undefined
  if (state.refreshError && state.data) {
    label = withTrace(updated ? t('chart.refresh_failed_updated', { time: updated }) : t('chart.refresh_failed'), state.refreshTrace)
    icon = <RefreshCw className="size-4 text-warning" />
  } else if (state.error && !state.data) {
    label = withTrace(state.error.message, state.error.trace_id)
    icon = <AlertTriangle className="size-4 text-critical" />
  } else if (updated) {
    label = t('chart.updated', { time: updated })
  }
  return (
    <span data-status={icon ? (state.refreshError ? 'stale' : 'error') : undefined} title={label} aria-label={icon ? label : undefined} role={icon ? 'img' : undefined} className="inline-flex size-4 shrink-0 items-center justify-center">
      {icon}
    </span>
  )
}

/** Re-renders each minute, so "Updated 3 min ago" stays true. */
function useMinute() {
  const [, setTick] = useState(0)
  useEffect(() => {
    const timer = setInterval(() => setTick((tick) => tick + 1), 60_000)
    return () => clearInterval(timer)
  }, [])
}

/**
 * A cached item's Refresh, in every shape's title row from the first frame (the
 * placeholder's too). Its label says how old the shown numbers are; it asks for fresh ones.
 */
function RefreshButton({ meta, state }: { meta: CardMeta; state: CardState }) {
  useMinute()
  if (!meta.cached) return null
  const label = state.updatedAt && state.data ? t('board.updated_refresh', { when: relativeTime(state.updatedAt) }) : t('page.refresh')
  return (
    <button
      type="button"
      data-refresh
      aria-label={label}
      title={label}
      disabled={!meta.onRefresh || meta.refreshing || state.revoked}
      onClick={meta.onRefresh}
      className="-my-0.5 inline-flex size-6 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground disabled:opacity-40"
    >
      <RefreshCw className={cn('size-3.5', meta.refreshing && 'animate-spin')} />
    </button>
  )
}

function RangeSelect({ meta, className }: { meta: CardMeta; className?: string }) {
  // A fixed box with its text from the start: a new period's text moves neither.
  if (meta.periodSlot || meta.period) return <span data-period className={cn('w-28 shrink-0 truncate text-left text-xs text-muted-foreground', className)}>{meta.period ? formatDays(meta.period.start, meta.period.end) : null}</span>
  if (meta.ranges.length < 2 || !meta.onRange) return meta.range && meta.ranges.length === 1 ? <span className={cn('truncate text-xs text-muted-foreground', className)}>{rangeLabel(meta.range)}</span> : null
  return (
    <select
      aria-label={t('chart.range_for', { title: meta.title })}
      value={meta.range ?? ''}
      onChange={(event) => meta.onRange?.(event.target.value)}
      className={cn('h-5 min-w-0 truncate rounded border-0 bg-transparent p-0 pr-1 text-xs text-muted-foreground hover:text-foreground focus:ring-2 focus:ring-ring', className)}
    >
      {meta.ranges.map((range) => <option key={range} value={range}>{rangeLabel(range)}</option>)}
    </select>
  )
}

const frame = 'h-full min-h-0 overflow-hidden rounded-xl border bg-surface shadow-xs'
/**
 * Every card's title, whatever its shape: one size, weight and colour, so titles side by side on a
 * board read as one row. A long title takes a second line before it is cut.
 */
const cardTitle = 'text-[13px]/4 font-medium text-muted-foreground'

/** A widget's extension element: its tag and where the item sits. */
export interface CardElement {
  tag: string
  resource?: string | null
  recordId?: string | null
  pageId?: string | null
}

/**
 * A failed refresh, as an element's `error` (`null` without one). Left unannotated, as
 * the other seam builders are: `abi.check.ts` checks the object it builds, which an annotation
 * would hide.
 */
export const refreshFailure = (state: CardState) =>
  state.refreshError ? { message: state.refreshMessage ?? '', ...(state.refreshTrace ? { trace_id: state.refreshTrace } : {}) } : null

/** A widget element's `meta`: the sidecars its data came with. */
export const widgetMeta = (state: CardState) => ({ actors: state.actors, records: state.records, computedAt: state.updatedAt, localized: Boolean(state.localized) })

/** The item's element in place of the body's content (its fallback). */
function WidgetElement({ element, meta, state, fallback }: { element: CardElement; meta: CardMeta; state: CardState; fallback: ReactNode }) {
  const { resource = null, recordId = null, pageId = null } = element
  const sidecars = useMemo(() => widgetMeta(state), [state.actors, state.records, state.updatedAt, state.localized])
  const error = useMemo(() => refreshFailure(state), [state.refreshError, state.refreshMessage, state.refreshTrace])
  return (
    <ExtensionElement
      seam="widget"
      tag={element.tag}
      // Mounted only with data, and boot refuses an element on a `stats` widget.
      props={{ data: state.data as ElementWidgetData, shape: meta.shape, loading: state.stale, error, meta: sidecars }}
      context={{ widgetId: meta.id, resource, recordId, pageId }}
      fallback={fallback}
      className="h-full min-h-0 min-w-0"
      scope={{ page: pageId }}
    />
  )
}

/** The body region: placeholders paint late, stale content dims, the item's error stays inside. */
function Body({ state, className, placeholder, children, meta, element }: { state: CardState; className?: string; placeholder: ReactNode; children: ReactNode; meta?: CardMeta; element?: CardElement }) {
  if (state.revoked) return <div className={cn(className, 'flex items-center text-sm text-muted-foreground')}>{t('chart.not_available')}</div>
  if (!state.data && state.error) {
    return (
      <div role="alert" className={cn(className, 'flex min-w-0 items-center gap-1.5 text-sm text-critical')}>
        <span className="truncate" title={withTrace(state.error.message, state.error.trace_id)}>{state.error.message}</span>
      </div>
    )
  }
  if (!state.data) return <Pending state={state.pending === 'idle' ? 'waiting' : state.pending} className={className}>{placeholder}</Pending>
  // Only with data, so an element never sees the placeholder, the error or "unavailable".
  const content = element ? <WidgetElement element={element} meta={meta!} state={state} fallback={children} /> : children
  if (className?.split(' ').includes('card-scroll')) {
    return <ScrollArea label={meta?.title} data-stale={state.stale || undefined} aria-busy={state.stale || undefined} className={className}>{content}</ScrollArea>
  }
  return (
    <div data-stale={state.stale || undefined} aria-busy={state.stale || undefined} className={className}>
      {content}
    </div>
  )
}

/**
 * A card body that scrolls: while its content overflows, it is a tab stop (a group named by the
 * card) so a keyboard can scroll it too. A side with more columns past it fades out, so a table
 * wider than its card (a phone's) never looks cut off at a column.
 */
function ScrollArea({ label, className, children, ...rest }: { label?: string; className?: string; children: ReactNode; 'data-stale'?: boolean; 'aria-busy'?: boolean }) {
  const box = useRef<HTMLDivElement>(null)
  const [overflows, setOverflows] = useState(false)
  // More rows below the ones in sight: the row a table's pinned totals cut fades out above them.
  const [below, setBelow] = useState(false)
  useLayoutEffect(() => {
    const element = box.current
    if (!element) return
    const measure = () => {
      setOverflows(element.scrollHeight > element.clientHeight + 1 || element.scrollWidth > element.clientWidth + 1)
      setBelow(element.scrollTop + element.clientHeight < element.scrollHeight - 1)
    }
    measure()
    element.addEventListener('scroll', measure, { passive: true })
    const resized = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure)
    resized?.observe(element)
    const changed = typeof MutationObserver === 'undefined' ? null : new MutationObserver(measure)
    changed?.observe(element, { childList: true, subtree: true })
    return () => {
      element.removeEventListener('scroll', measure)
      resized?.disconnect()
      changed?.disconnect()
    }
  }, [])
  const edges = useScrollEdges(box)
  return (
    <div
      ref={box}
      {...rest}
      data-fade-start={edges.start || undefined}
      data-fade-end={edges.end || undefined}
      data-more-below={below || undefined}
      {...(overflows ? { tabIndex: 0, role: 'group', 'aria-label': label } : {})}
      className={cn(className, overflows && 'outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset')}
    >
      {children}
    </div>
  )
}

function changeTone(change: number | null | undefined, polarity: Polarity | undefined): string {
  if (change === null || change === undefined || Math.abs(change) < 0.05) return 'text-muted-foreground'
  const good = polarity === 'lower_is_better' ? change < 0 : change > 0
  return good ? 'text-positive' : 'text-critical'
}

/**
 * A Table button that opens the spark's table in a popover: an overlay portalled to the body and
 * placed from the button, so the card's clipping can't cut it and the layout doesn't move.
 */
function SparkTable({ data, title }: { data: ChartData; title: string }) {
  const [at, setAt] = useState<{ top?: number; bottom?: number; left: number; maxHeight: number } | null>(null)
  const anchor = useRef<HTMLButtonElement>(null)
  const popover = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!at) return
    popover.current?.focus()
    const close = (event: Event) => {
      if (event instanceof KeyboardEvent) {
        if (event.key === 'Escape') {
          setAt(null)
          anchor.current?.focus()
        }
        return
      }
      const target = event.target as Node
      if (!anchor.current?.contains(target) && !popover.current?.contains(target)) setAt(null)
    }
    const dismiss = () => setAt(null)
    // The page scrolling moves the anchor away; the popover's own table scrolling doesn't.
    const scrolled = (event: Event) => {
      if (!popover.current?.contains(event.target as Node)) setAt(null)
    }
    window.addEventListener('keydown', close)
    window.addEventListener('mousedown', close)
    window.addEventListener('resize', dismiss)
    window.addEventListener('scroll', scrolled, true)
    return () => {
      window.removeEventListener('keydown', close)
      window.removeEventListener('mousedown', close)
      window.removeEventListener('resize', dismiss)
      window.removeEventListener('scroll', scrolled, true)
    }
  }, [at])
  const toggle = () => {
    if (at) return setAt(null)
    const rect = anchor.current?.getBoundingClientRect()
    const width = 256
    const left = Math.max(8, Math.min((rect?.right ?? width) - width, window.innerWidth - width - 8))
    const margin = 8
    const gap = 4
    const below = window.innerHeight - (rect?.bottom ?? 0) - gap - margin
    const above = (rect?.top ?? 0) - gap - margin
    if (below < 256 && above > below) {
      setAt({ bottom: Math.max(margin, window.innerHeight - (rect?.top ?? 0) + gap), left, maxHeight: Math.max(96, Math.min(256, above)) })
    } else {
      setAt({ top: Math.max(margin, (rect?.bottom ?? 0) + gap), left, maxHeight: Math.max(96, Math.min(256, below)) })
    }
  }
  return (
    <span className="relative inline-flex size-4 shrink-0">
      <button ref={anchor} type="button" aria-label={t('chart.table_for', { title })} aria-expanded={Boolean(at)} onClick={toggle} className="inline-flex size-4 items-center justify-center rounded text-muted-foreground hover:text-foreground">
        <Table2 className="size-3.5" />
      </button>
      {at && createPortal(
        <div ref={popover} tabIndex={-1} role="dialog" aria-label={t('chart.as_table', { title })} style={{ position: 'fixed', top: at.top, bottom: at.bottom, left: at.left, maxHeight: at.maxHeight }} className="z-50 flex max-h-64 w-64 flex-col overflow-hidden rounded-lg border bg-surface p-2 shadow-lg outline-none focus-visible:ring-2 focus-visible:ring-ring">
          <div className="flex min-h-0 flex-1 flex-col"><ChartTable data={data} title={title} /></div>
        </div>,
        document.body,
      )}
    </span>
  )
}

const ValueBody = memo(function ValueBody({ card, title }: { card: ValueCard; title: string }) {
  return (
    // The figure keeps its full width; the sparkline takes what is left (up to 40 %), or none.
    // In a narrow cell (two a row on a phone) the figure scales with the cell and the spark goes,
    // so the figure is never cut.
    <div className="flex h-8 min-w-0 items-center gap-3 @max-[15rem]:h-7">
      <span data-kpi className="max-w-full shrink-0 truncate text-[28px]/8 font-semibold tracking-tight tabular-nums @max-[15rem]:text-[min(1.5rem,13.5cqi)]/7" title={formatValue(card.value, card.format)}>
        {formatValue(card.value, card.format)}
      </span>
      {card.spark && <span className="ml-auto h-8 max-w-[40%] min-w-0 flex-1 @max-[15rem]:hidden"><ChartView data={card.spark} title={t('chart.trend', { title })} spark /></span>}
    </div>
  )
})

function ValueFrame({ meta, state, heading, element, style }: { meta: CardMeta; state: CardState; heading?: ReactNode; element?: CardElement; style?: CSSProperties }) {
  const chartLabel = useChartLabel()
  const card = state.data?.kind === 'value' ? state.data : null
  const progress = state.data?.kind === 'progress' ? state.data : null
  const hasChange = Boolean(card?.compare && card.compare.change !== null && card.compare.change !== undefined)
  const tone = card?.tone && card.tone !== 'neutral' ? card.tone : null
  const caption = card?.label ? chartLabel(card.label) : null
  // A single fixed range (no choice, no dated period) is a caption, not a control.
  const lone = !progress && !meta.periodSlot && !meta.period && meta.range && meta.ranges.length === 1 ? rangeLabel(meta.range) : null
  return (
    // A size container: a narrow cell tightens its padding, lets its title take two lines and
    // scales its figure instead of cutting either.
    <div className={cn(frame, '@container')} style={style} data-shape={meta.shape} {...target(meta.landmark)}>
      {/* The title has room for two lines in every cell, so the figures of a row of cards sit on
          one line whether or not a title wraps. */}
      <div className="flex h-full min-w-0 flex-col px-4 py-3 @max-[15rem]:px-3">
      <div className="flex h-8 min-w-0 items-start gap-1.5">
        {heading ?? <p className={cn(cardTitle, 'line-clamp-2 min-w-0 flex-1 break-normal hyphens-auto')} title={meta.title}>{meta.title}</p>}
        <StatusIcon state={state} />
        {card?.spark && <span className="contents @max-[15rem]:hidden"><SparkTable data={card.spark} title={meta.title} /></span>}
        {/* Last, so a control the data adds (the spark's table) never moves it. */}
        <RefreshButton meta={meta} state={state} />
      </div>
      {/* With an element, the body's height is the element's. */}
      <Body state={state} meta={meta} element={element} className={cn('mt-1 min-w-0', element ? 'min-h-8' : 'h-8 @max-[15rem]:h-7')} placeholder={<Skeleton className="h-8 w-28" />}>
          {card && <ValueBody card={card} title={meta.title} />}
          {progress && <ProgressValue card={progress} />}
      </Body>
      <div className="mt-1 flex h-5 min-w-0 flex-nowrap items-center gap-2 overflow-hidden text-xs whitespace-nowrap">
        {card?.compare && card.compare.change !== null && card.compare.change !== undefined ? (
          // It truncates rather than push the period box: a new figure never moves the box.
          <span className={cn('min-w-0 truncate tabular-nums', changeTone(card.compare.change, card.polarity))} title={`${chartLabel(card.compare.label)}: ${formatValue(card.compare.value ?? null, card.format)}`}>
            {formatChange(card.compare.change)}
          </span>
        ) : caption || tone || lone ? (
          // A tone's dot leads the words it is about (or says its own name when there are none),
          // and a range nobody can change reads as part of the caption, where every card puts it.
          <span data-caption className="flex min-w-0 items-center gap-1.5 text-muted-foreground">
            {tone && <Dot tone={tone} label={Boolean(caption)} className="shrink-0" />}
            <span className="min-w-0 truncate">{[caption ?? (tone ? t(`tone.${tone}`) : null), lone].filter(Boolean).join(' · ')}</span>
          </span>
        ) : null}
        {progress && <ProgressBar card={progress} title={meta.title} />}
        {!(lone && !hasChange) && <RangeSelect meta={meta} className="ml-auto" />}
      </div>
      </div>
    </div>
  )
}

function ProgressValue({ card }: { card: ProgressCard }) {
  return (
    <p className="h-8 truncate text-[28px]/8 font-semibold tracking-tight tabular-nums">
      {formatValue(card.value, card.format)}
      <span className="ml-1 text-sm font-normal text-muted-foreground">/ {formatValue(card.target, card.format)}</span>
    </p>
  )
}

function ProgressBar({ card, title }: { card: ProgressCard; title: string }) {
  const value = toNumber(card.value) ?? 0
  const target = toNumber(card.target) ?? 1
  const ratio = Math.max(0, Math.min(1, value / target))
  const reached = value >= target
  const good = card.polarity === 'lower_is_better' ? !reached : reached
  // The bar's value stays within its range; past the target, the text says by how much.
  const max = Math.max(target, 0)
  const percent = new Intl.NumberFormat(activeLocale(), { maximumFractionDigits: 0 }).format(Math.round((value / (target || 1)) * 100))
  return (
    <span className="flex min-w-0 flex-1 items-center gap-2">
      <span
        role="progressbar"
        aria-label={title}
        aria-valuemin={0}
        aria-valuemax={max}
        aria-valuenow={Math.max(0, Math.min(max, value))}
        aria-valuetext={t('chart.progress_of', { value: formatValue(card.value, card.format), target: formatValue(card.target, card.format), percent: Math.round((value / (target || 1)) * 100) })}
        data-over={value > target || undefined}
        className="relative h-1.5 min-w-8 flex-1 overflow-hidden rounded-full bg-muted"
      >
        <span className={cn('block h-full rounded-full', good ? 'bg-positive' : card.polarity === 'lower_is_better' ? 'bg-critical' : 'bg-brand')} style={{ width: `${ratio * 100}%` }} />
        {/* Past the target: a notch at the right end says the bar ran out of room. */}
        {value > target && <span aria-hidden className="absolute inset-y-0 right-0 w-0.5 bg-surface/80" />}
      </span>
      {/* The figure is the real attainment (251 % past a target of 150); only the bar is clamped. */}
      <span data-attainment className={cn('shrink-0 tabular-nums', reached && good ? 'font-medium text-positive' : 'text-muted-foreground')}>{percent} %</span>
    </span>
  )
}

/** One header figure: a quiet label, then the figure; `note` says what the figure covers. */
function SummaryChip({ label, value, tone, note, title, below, ...rest }: { label: string; value: string; tone?: ToneName | null; note?: string | null; title?: string; below?: boolean; 'data-chart-total'?: boolean }) {
  const [open, setOpen] = useState(false)
  const pointer = useRef(false)
  const tipId = useId()
  const resolvedTitle = title ?? (note ? `${label}: ${value} · ${note}` : `${label}: ${value}`)
  const body = (
    <>
      {/* The space reads "Avg €4,236.73" to a screen reader, not "Avg€4,236.73". A dotted label
          says more context is available on hover, focus or tap. */}
      <span className={cn('text-muted-foreground', note && 'underline decoration-dotted underline-offset-2')}>{label}</span>{' '}
      <span className={cn('font-semibold tabular-nums', tone && tone !== 'neutral' && toneText[tone])}>{value}</span>
      {note && <span className="sr-only">{` (${note})`}</span>}
    </>
  )
  if (!note) {
    return (
      <span {...rest} title={resolvedTitle} className="inline-flex h-6 shrink-0 items-center gap-1 rounded-md bg-muted px-1.5 text-xs whitespace-nowrap">
        {body}
      </span>
    )
  }
  return (
    <button
      {...rest}
      type="button"
      title={resolvedTitle}
      aria-describedby={open ? tipId : undefined}
      onPointerDown={() => { pointer.current = true }}
      onClick={() => { pointer.current = false; setOpen((was) => !was) }}
      onMouseEnter={() => setOpen(true)}
      onMouseLeave={() => setOpen(false)}
      onFocus={() => { if (!pointer.current) setOpen(true) }}
      onBlur={() => { pointer.current = false; setOpen(false) }}
      onKeyDown={(event) => {
        if (event.key === 'Escape' && open) {
          event.stopPropagation()
          setOpen(false)
        }
      }}
      className="relative inline-flex h-6 shrink-0 cursor-pointer items-center gap-1 rounded-md bg-muted px-1.5 text-xs whitespace-nowrap focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      {body}
      {open && (
        <span
          id={tipId}
          role="tooltip"
          className={cn(
            'pointer-events-none absolute top-full z-30 mt-1.5 w-max max-w-56 rounded-md border bg-surface px-2 py-1 text-left text-[11px] leading-snug font-normal whitespace-normal text-foreground shadow-md',
            below ? 'left-0' : 'right-0',
          )}
        >
          {note}
        </span>
      )}
    </button>
  )
}

/**
 * A chart's header figures, each a whole chip. They sit beside the title when the row has room for
 * the title on one line, every chip and the controls; otherwise they move to a row of their own
 * under the header, wrapping there, so every figure is always on screen and none hides from sight
 * while a screen reader still reads it. An "Avg" that leaves out incomplete buckets says so.
 */
function StatChips({ stats, data, below, lane }: { stats: ChartStat[]; data: ChartData; below: boolean; lane: RefObject<HTMLSpanElement | null> }) {
  const statLabel = useStatLabel()
  return (
    <span ref={lane} data-chart-stats data-chart-summary={below ? 'below' : 'inline'} className={summaryLane(below)}>
      {stats.map((stat, index) => {
        const scope = stat.label === 'Avg' ? averageScope(data, stat.value) : null
        const note = scope ? t('chart.avg_complete', { count: scope.count, total: scope.total }) : null
        return <SummaryChip key={stat.label + index} label={statLabel(stat.label)} value={formatValue(stat.value ?? null, stat.format)} tone={stat.tone} note={note} below={below} />
      })}
    </span>
  )
}

/** The lane the header figures sit in: beside the title, or on their own row, wrapping. */
const summaryLane = (below: boolean) => cn('flex min-w-0 items-center gap-1', below ? 'mt-1.5 shrink-0 flex-wrap' : 'shrink-0 flex-nowrap')

/**
 * A chart's total in its header, named as a stat chip names its figure ("Total €57,548.70", or
 * "Avg 2.1" for an average trend's), so a bare number never leaves the reader guessing what it
 * adds up. It moves under the header as the figures do when the row is short of room.
 */
function ChartTotal({ value, average, below, lane }: { value: string; average: boolean; below: boolean; lane: RefObject<HTMLSpanElement | null> }) {
  const label = average ? t('chart.avg') : t('chart.total')
  return (
    <span ref={lane} data-chart-summary={below ? 'below' : 'inline'} className={summaryLane(below)}>
      <SummaryChip data-chart-total label={label} value={value} title={`${label} ${value}`} />
    </span>
  )
}

/**
 * Whether a chart's header figures go under its header: when the title on one line, the figures
 * and the controls don't fit the row together. Measured before paint, again when the row's width
 * changes. New figures at the same width only ever move the lane down (when they no longer fit),
 * never back up, so a refresh or a new range never moves the chart under them.
 */
function useSummaryBelow(row: RefObject<HTMLDivElement | null>, title: RefObject<HTMLElement | null>, lane: RefObject<HTMLElement | null>, figures: string): boolean {
  const [below, setBelow] = useState(false)
  const width = useRef(0)
  const measure = useRef(() => {})
  measure.current = () => {
    const header = row.current
    const words = title.current
    const chips = lane.current
    const room = header?.clientWidth ?? 0
    if (!header || !words || !chips || room <= 0) return
    const gap = Number.parseFloat(getComputedStyle(header).columnGap) || 0
    const chipGap = Number.parseFloat(getComputedStyle(chips).columnGap) || 0
    const controls = [...header.children].filter((child) => child !== words && child !== chips) as HTMLElement[]
    const controlsWidth = controls.reduce((sum, control) => sum + control.offsetWidth, 0)
    const chipsWidth = [...chips.children].reduce((sum, chip, index) => sum + (chip as HTMLElement).offsetWidth + (index ? chipGap : 0), 0)
    // The title's width on one line, read with its wrapping briefly off (before paint).
    const wrap = words.style.whiteSpace
    words.style.whiteSpace = 'nowrap'
    const titleWidth = words.scrollWidth
    words.style.whiteSpace = wrap
    const fits = titleWidth + chipsWidth + controlsWidth + gap * (controls.length + 1) <= room + 0.5
    const resized = width.current !== room
    width.current = room
    setBelow((current) => (fits ? (resized ? false : current) : true))
  }
  useLayoutEffect(() => measure.current(), [figures])
  useLayoutEffect(() => {
    const header = row.current
    if (!header || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => {
      if (header.clientWidth !== width.current) measure.current()
    })
    observer.observe(header)
    return () => observer.disconnect()
  }, [row])
  return below
}

const ChartBody = memo(function ChartBody({ data, title, table }: { data: ChartData; title: string; table: boolean }) {
  return table ? <ChartTable data={data} title={title} /> : <ChartView data={data} title={title} />
})

function ChartFrame({ meta, state, element }: { meta: CardMeta; state: CardState; element?: CardElement }) {
  const [toggled, setTable] = useState(false)
  const chart = state.data?.kind === 'chart' ? state.data : null
  // The table under the chart, with no toggle.
  const both = Boolean(chart?.with_table)
  const table = toggled && !both
  const stats = chart?.stats?.length ? chart.stats : null
  const total = !stats && chart?.total !== undefined && chart?.total !== null && chart.chart !== 'donut' ? formatValue(chart.total, chart.format) : null
  const row = useRef<HTMLDivElement>(null)
  const heading = useRef<HTMLParagraphElement>(null)
  const lane = useRef<HTMLSpanElement>(null)
  const figures = stats ? stats.map((stat) => `${stat.label}\u0000${formatValue(stat.value ?? null, stat.format)}`).join('\u0001') : (total ?? '')
  const below = useSummaryBelow(row, heading, lane, figures)
  const summary = stats ? (
    <StatChips stats={stats} data={chart!} below={below} lane={lane} />
  ) : total !== null ? (
    <ChartTotal value={total} average={chart!.total_kind === 'average'} below={below} lane={lane} />
  ) : null
  return (
    <div className={cn(frame, 'flex flex-col p-4')} data-shape="chart" {...target(meta.landmark)}>
      {/* The figures arrive with the data; beside the title they shrink nothing (they move under
          the header instead), so their arrival never moves the controls. */}
      <div ref={row} data-chart-head className="@container flex h-8 min-w-0 shrink-0 items-center gap-1.5">
        {/* A long title wraps to a second line between words before it is cut, and never splits a
            word: the controls beside it give way first ("Публикации" stays whole). */}
        <p ref={heading} className={cn(cardTitle, 'line-clamp-2 min-w-min flex-1 break-normal hyphens-manual')} title={meta.title}>{meta.title}</p>
        {!below && summary}
        <RefreshButton meta={meta} state={state} />
        <StatusIcon state={state} />
        {/* Pressed, the table is on screen and the button looks it, as a plotted table's toggles do. */}
        {!both && (
          <button type="button" aria-label={table ? t('chart.chart_for', { title: meta.title }) : t('chart.table_for', { title: meta.title })} aria-pressed={table} disabled={!chart} onClick={() => setTable(!table)} className={cn(iconButton, table ? 'bg-muted text-foreground' : 'text-muted-foreground', 'disabled:opacity-40')}>
            <Table2 className="size-4" />
          </button>
        )}
        <RangeSelect meta={meta} className="max-w-28 shrink-0" />
      </div>
      {below && summary}
      <Body state={state} meta={meta} element={table ? undefined : element} className={cn('mt-2 min-h-0 flex-1', both && 'flex flex-col gap-2')} placeholder={<Skeleton className="h-full w-full" />}>
          {chart && both ? (
            <>
              <div className="min-h-0 flex-1"><ChartView data={chart} title={meta.title} /></div>
              <div className="max-h-[45%] min-h-0 shrink-0 overflow-auto"><ChartTable data={chart} title={meta.title} /></div>
            </>
          ) : (
            chart && <ChartBody data={chart} title={meta.title} table={table} />
          )}
      </Body>
    </div>
  )
}

function badgeTone(tones: [unknown, ToneName][], value: unknown): ToneName {
  return tones.find(([candidate]) => candidate === value)?.[1] ?? 'neutral'
}

/** `num`'s sign: 1, -1 or 0 (`null` when it isn't a number). */
function signOf(num: Num): number | null {
  const n = toNumber(num)
  return n === null ? null : Math.sign(n)
}

/** `num` without its sign, keeping every digit of an exact decimal. */
function magnitude(num: Num): Num {
  if (typeof num === 'number') return Math.abs(num)
  if (typeof num === 'string') return num.replace(/^-/, '')
  return { digits: num.digits.replace(/^-/, '') }
}

/** ▲ or ▼ and the magnitude, toned by polarity; zero is neutral with no arrow. */
function DeltaCell({ value, format, polarity }: { value: Num; format: Format; polarity: Polarity }) {
  const sign = signOf(value)
  const text = formatValue(magnitude(value), format)
  if (!sign) return <span className="tabular-nums text-muted-foreground">{text}</span>
  return <span className={cn('tabular-nums', changeTone(sign, polarity))}>{sign > 0 ? '▲' : '▼'} {text}</span>
}

/** Cells that read as numbers: right-aligned. */
const numeric = (kind: CellKind | undefined) => kind?.type === 'number' || kind?.type === 'delta'

function Cell({ kind, value, actors, records }: { kind: CellKind; value: unknown; actors?: ActorNames; records?: RecordTitles }) {
  const sent = useContext(SentAsIs)
  if (value === null || value === undefined) return <span className="text-muted-foreground">—</span>
  switch (kind.type) {
    case 'number':
      return <span className="tabular-nums">{formatValue(value as Num, kind.format)}</span>
    case 'delta':
      return <DeltaCell value={value as Num} format={kind.format} polarity={kind.polarity} />
    case 'date':
      return <span className="tabular-nums" title={String(value)}>{new Date(`${String(value)}T00:00:00`).toLocaleDateString(activeLocale(), { dateStyle: 'medium' })}</span>
    case 'instant':
      return <time dateTime={String(value)} className="tabular-nums" title={String(value)}>{formatDateTime(String(value))}</time>
    case 'badge':
      // A `localized` item's badge text is already in the viewer's language.
      return <Badge tone={badgeTone(kind.tones, value)} dot>{sent ? display(value) : humanLabel(display(value))}</Badge>
    case 'actor': {
      const actor = value as { kind?: string; id?: string }
      return actor.id ? <ActorChip id={actor.id} kind={actor.kind ?? 'human'} names={actors} /> : <span>{display(value)}</span>
    }
    case 'record': {
      const key = display(value)
      const known = records?.[kind.resource]?.[key]
      const label = known?.title || `#${key}`
      // A record reads as the list's title link does: ink with a faint underline, brand on hover.
      return known?.link ? <Link to={spaPath.record(kind.resource, key)} className="font-medium text-foreground underline decoration-foreground/20 underline-offset-[3px] hover:text-brand hover:decoration-brand">{label}</Link> : <span>{label}</span>
    }
    case 'link':
      return <LinkValue link={value as LinkCell} />
    default:
      return <span>{display(value)}</span>
  }
}

/**
 * A link cell. A URL under the panel's own web path navigates in the app; another
 * same-origin URL loads as a page; any other opens in a new tab, with no opener.
 */
function LinkValue({ link, className = 'font-medium text-brand hover:underline', children }: { link: LinkCell; className?: string; children?: ReactNode }) {
  let url: URL | null = null
  const text = children ?? link.label
  try {
    url = new URL(link.href, window.location.href)
  } catch {
    return <span>{text}</span>
  }
  if (url.origin === window.location.origin) {
    const base = bootstrap.webPath.replace(/\/$/, '')
    if (url.pathname === base || url.pathname.startsWith(`${base}/`)) {
      return <Link to={`${url.pathname.slice(base.length) || '/'}${url.search}${url.hash}`} className={className}>{text}</Link>
    }
    return <a href={url.href} className={className}>{text}</a>
  }
  return <a href={url.href} target="_blank" rel="noopener noreferrer" className={className}>{text}</a>
}

const NONE: ReadonlySet<number> = new Set()
/** A table card's cell padding: a phone keeps the card's own edge and tightens the gaps between columns. */
const CELL = 'px-4 max-sm:px-2.5 max-sm:first:pl-4 max-sm:last:pr-4'

/**
 * The columns a table card sets aside on a phone so the rest fit its card, the way the index list
 * does, rather than scrolling the money or the outcome out of sight. Each new set of rows, and
 * each change of the card's width, shows every column again for one measurement before paint.
 */
function usePhoneColumns(table: RefObject<HTMLTableElement | null>, data: TableData): ReadonlySet<number> {
  const [round, setRound] = useState(0)
  const [fit, setFit] = useState<{ data: TableData; round: number; dropped: ReadonlySet<number> } | null>(null)
  const current = fit !== null && fit.data === data && fit.round === round
  useLayoutEffect(() => {
    if (current) return
    const element = table.current
    const box = element?.closest<HTMLElement>('.card-scroll') ?? element?.parentElement
    // Phone and tablet viewports (< 64 rem / 1024 px) collapse secondary columns into the inline
    // aside when a table card would overflow, keeping outcomes and figures visible without scrolling.
    const compact = !(window.matchMedia?.('(min-width: 64rem)').matches ?? true)
    const heads = element?.tHead?.rows[0] ? [...element.tHead.rows[0].cells] : []
    const room = box?.clientWidth ?? 0
    const dropped = compact && room > 0 && heads.length > 2 ? columnsToDrop(data.columns.map((column) => column.cell), heads.map((head) => head.offsetWidth), room) : NONE
    setFit({ data, round, dropped })
  }, [current, data, round, table])
  useLayoutEffect(() => {
    const element = table.current
    const box = element?.closest<HTMLElement>('.card-scroll') ?? element?.parentElement
    if (!box || typeof ResizeObserver === 'undefined') return
    let last = box.clientWidth
    const observer = new ResizeObserver(() => {
      if (box.clientWidth === last) return
      last = box.clientWidth
      setRound((value) => value + 1)
    })
    observer.observe(box)
    return () => observer.disconnect()
  }, [table])
  return current ? fit.dropped : NONE
}

const TableRows = memo(function TableRows({ data, actors, records }: { data: TableData; actors?: ActorNames; records?: RecordTitles }) {
  const chartLabel = useChartLabel()
  const sent = useContext(SentAsIs)
  // The viewer's sort of the fetched rows; the totals stay in the footer.
  const [sort, setSort] = useState<SortState>(null)
  const rows = useMemo(() => sortRows(data, sort, records, actors), [data, sort, records, actors])
  const sheet = useRef<HTMLTableElement>(null)
  const dropped = usePhoneColumns(sheet, data)
  // The totals row's label goes in the first column still shown.
  const firstShown = data.columns.findIndex((_, index) => !dropped.has(index))
  // What a phone sets aside still reads, small, under the first text column still shown ("Ada
  // Admin · Dec 9, 10:16"): who before when, so the times line up at the end.
  const lead = dropped.size ? data.columns.findIndex((column, index) => !dropped.has(index) && !numeric(column.cell)) : -1
  const when = (index: number) => ['instant', 'date'].includes(data.columns[index]?.cell.type ?? '')
  const aside = [...dropped].sort((a, b) => Number(when(a)) - Number(when(b)) || a - b)
  return (
    <table ref={sheet} className="w-full text-sm">
      <thead className="sticky top-0 z-[1] bg-surface">
        <tr className="h-8 border-b">
          {data.columns.map((column, index) => {
            if (dropped.has(index)) return null
            const sorted = sort?.column === index ? (sort.descending ? 'descending' : 'ascending') : undefined
            return (
              <th key={column.key} scope="col" aria-sort={data.sortable ? sorted ?? 'none' : undefined} className={cn(CELL, 'text-left text-xs font-medium whitespace-nowrap text-muted-foreground', numeric(column.cell) && 'text-right')}>
                {data.sortable ? (
                  <button type="button" onClick={() => setSort(nextSort(sort, index))} aria-label={t('table.sort_by', { column: sent ? column.label : { app: column.label } })} className={cn('inline-flex items-center gap-1 hover:text-foreground', numeric(column.cell) && 'flex-row-reverse')}>
                    {chartLabel(column.label)}
                    {/* Unsorted, a faint up-down mark still says the column sorts, as a list's headers do. */}
                    {sorted === 'ascending' ? <ArrowUp className="size-3" /> : sorted === 'descending' ? <ArrowDown className="size-3" /> : <ChevronsUpDown aria-hidden="true" className="size-3 opacity-50" />}
                  </button>
                ) : chartLabel(column.label)}
              </th>
            )
          })}
        </tr>
      </thead>
      <tbody className="divide-y">
        {rows.map((row, index) => (
          <tr key={index} className="h-8">
            {row.map((cell, column) => dropped.has(column) ? null : (
              <td key={column} className={cn(CELL, 'max-w-64 truncate whitespace-nowrap', numeric(data.columns[column]?.cell) && 'text-right', column === lead && 'min-w-[5.5rem] py-1')}>
                <Cell kind={data.columns[column]?.cell ?? { type: 'text' }} value={cell} actors={actors} records={records} />
                {column === lead && (
                  // No width of its own: the line never widens the column it sits in.
                  <div data-row-aside className="w-0 min-w-full truncate text-xs text-muted-foreground [&_span]:text-xs">
                    {aside.map((index, at) => (
                      <Fragment key={index}>
                        {at > 0 && ' · '}
                        {/* An instant reads as "3 min. ago" here: the full date doesn't fit a phone's line. */}
                        {data.columns[index]?.cell.type === 'instant' && typeof row[index] === 'string'
                          ? <time dateTime={row[index] as string} title={formatDateTime(row[index] as string)} className="tabular-nums">{relativeTime(row[index] as string, 'short')}</time>
                          : <Cell kind={data.columns[index]?.cell ?? { type: 'text' }} value={row[index]} actors={actors} records={records} />}
                      </Fragment>
                    ))}
                  </div>
                )}
              </td>
            ))}
          </tr>
        ))}
        {data.rows.length === 0 && <tr className="h-9"><td colSpan={data.columns.length - dropped.size} className="px-4 text-center text-muted-foreground">{data.empty_text ? (sent ? data.empty_text : appText(data.empty_text)) : t('chart.no_rows')}</td></tr>}
      </tbody>
      {data.totals && (
        <tfoot data-totals className="sticky bottom-0 bg-surface font-medium">
          <tr className="h-9 border-t">
            {data.totals.map((cell, column) => dropped.has(column) ? null : (
              // Truncate inside the cell rather than on the `td` itself so overflow clipping never
              // hides the fade strip drawn above the pinned totals row.
              <td key={column} className={cn(CELL, 'max-w-64 whitespace-nowrap', numeric(data.columns[column]?.cell) && 'text-right')}>
                <span className="block truncate">
                  {column === firstShown && (cell === null || cell === undefined) ? (
                    <span>{t('table.total')}</span>
                  ) : cell === null || cell === undefined ? null : (
                    <Cell kind={data.columns[column]?.cell ?? { type: 'text' }} value={cell} actors={actors} records={records} />
                  )}
                </span>
              </td>
            ))}
          </tr>
        </tfoot>
      )}
    </table>
  )
})

/**
 * The table's plot above it. A picker replaces the left series in the browser only;
 * the right axis stays.
 */
function TablePlotView({ table, plot, title }: { table: TableData; plot: TablePlot; title: string }) {
  const chartLabel = useChartLabel()
  const [picked, setPicked] = useState<string | null>(null)
  const left = picked !== null && plot.picker.includes(picked) ? [picked] : plot.series
  const chart = useMemo(() => plotData(table, plot, left), [table, plot, left.join('\u0000')])
  const labelOf = (key: string) => table.columns.find((column) => column.key === key)?.label ?? key
  return (
    <div className="flex h-full min-h-0 flex-col gap-1 px-4 pt-2 pb-1">
      {plot.picker.length > 0 && (
        <select
          aria-label={t('chart.series')}
          value={picked ?? ''}
          onChange={(event) => setPicked(event.target.value || null)}
          className="h-6 w-fit max-w-full self-end truncate rounded border bg-transparent px-1 text-xs text-muted-foreground"
        >
          <option value="">{plot.series.map((key) => chartLabel(labelOf(key))).join(', ')}</option>
          {plot.picker.filter((key) => !(plot.series.length === 1 && plot.series[0] === key)).map((key) => <option key={key} value={key}>{chartLabel(labelOf(key))}</option>)}
        </select>
      )}
      <div className="min-h-0 flex-1">{chart ? <ChartView data={chart} title={title} /> : null}</div>
    </div>
  )
}

/** A card's header row; `trailing` goes last, flush with the rows' right edge (a "View all" link ends where the last column does). */
function HeaderRow({ meta, state, children, trailing }: { meta: CardMeta; state: CardState; children?: ReactNode; trailing?: ReactNode }) {
  return (
    <div className="flex h-11 shrink-0 items-center gap-2 border-b px-4">
      <p className={cn(cardTitle, 'line-clamp-2 min-w-0 flex-1 break-normal hyphens-auto')} title={meta.title}>{meta.title}</p>
      {children}
      <RefreshButton meta={meta} state={state} />
      <StatusIcon state={state} />
      <RangeSelect meta={meta} className="max-w-28 shrink-0" />
      {trailing}
    </div>
  )
}

const iconButton = 'inline-flex size-6 shrink-0 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground'

/** A table's link to the whole list its rows were taken from: "View all orders →", in its header. */
function MoreLink({ link }: { link: LinkCell }) {
  const chartLabel = useChartLabel()
  return (
    // The chevron's own side bearing hangs past the edge, so the link's ink ends where a right-aligned figure does.
    <span data-more className="-mr-1 shrink-0 text-xs">
      <LinkValue link={link} className="inline-flex items-center gap-0.5 rounded font-medium text-muted-foreground hover:text-foreground hover:underline">
        {chartLabel(link.label)}<ChevronRight aria-hidden className="size-3.5" />
      </LinkValue>
    </span>
  )
}

/**
 * One of a plotted table's two view toggles. A view on screen is pressed and looks it; a press hides
 * it. The last view on screen stays pressed and looking active, and a press on it does nothing (it is
 * `aria-disabled`, not faded: fading it would make the view you see look like the one switched off).
 */
function ViewToggle({ view, hide, onHide, label, children }: { view: 'chart' | 'table'; hide: 'chart' | 'table' | null; onHide: (hide: 'chart' | 'table' | null) => void; label: string; children: ReactNode }) {
  const shown = hide !== view
  const last = shown && hide !== null
  return (
    <button
      type="button"
      data-view-toggle={view}
      aria-pressed={shown}
      aria-disabled={last || undefined}
      aria-label={label}
      onClick={() => !last && onHide(shown ? view : null)}
      className={cn(iconButton, shown ? 'bg-muted text-foreground' : 'text-muted-foreground', last && 'cursor-default hover:bg-muted')}
    >
      {children}
    </button>
  )
}

function TableFrame({ meta, state, element }: { meta: CardMeta; state: CardState; element?: CardElement }) {
  const table = state.data?.kind === 'table' ? state.data : null
  // A plotted table shows its chart above the rows; either half collapses.
  const [hide, setHide] = useState<'chart' | 'table' | null>(null)
  const plot = table?.chart ?? null
  return (
    <div className={cn(frame, 'flex flex-col')} data-shape="table" {...target(meta.landmark)}>
      <HeaderRow meta={meta} state={state} trailing={table?.more && <MoreLink link={table.more} />}>
        {plot && (
          <>
            <ViewToggle view="chart" hide={hide} onHide={setHide} label={hide === 'chart' ? t('chart.show_chart') : t('chart.chart_for', { title: meta.title })}>
              <BarChart3 className="size-4" />
            </ViewToggle>
            <ViewToggle view="table" hide={hide} onHide={setHide} label={hide === 'table' ? t('chart.show_table') : t('chart.table_for', { title: meta.title })}>
              <Table2 className="size-4" />
            </ViewToggle>
          </>
        )}
        {table?.export_csv && meta.csvUrl && (
          <a href={meta.csvUrl} download aria-label={t('table.download_csv')} title={t('table.download_csv')} className={iconButton}>
            <Download className="size-4" />
          </a>
        )}
      </HeaderRow>
      <Body state={state} meta={meta} element={element} className={cn('min-h-0 flex-1', plot ? 'flex flex-col' : 'card-scroll')} placeholder={<div className="space-y-3 p-4">{[0, 1, 2, 3].map((index) => <Skeleton key={index} className="h-5 w-full" />)}</div>}>
          {table && plot && hide !== 'chart' && (
            <div className={cn('min-h-0', hide === 'table' ? 'flex-1' : 'h-1/2 shrink-0')}><TablePlotView table={table} plot={plot} title={meta.title} /></div>
          )}
          {table && (!plot || hide !== 'table') && (
            plot ? <ScrollArea label={meta.title} className="card-scroll min-h-0 flex-1"><TableRows data={table} actors={state.actors} records={state.records} /></ScrollArea> : <div><TableRows data={table} actors={state.actors} records={state.records} /></div>
          )}
      </Body>
    </div>
  )
}

/** A code entry: escaped, scrollable preformatted text, with a copy button. */
function CodeEntry({ label, text }: { label: string; text: string }) {
  const chartLabel = useChartLabel()
  const sent = useContext(SentAsIs)
  const [copied, setCopied] = useState(false)
  const pre = useRef<HTMLPreElement>(null)
  useEffect(() => {
    if (!copied) return
    const timer = setTimeout(() => setCopied(false), 1500)
    return () => clearTimeout(timer)
  }, [copied])
  // Without the clipboard (an insecure origin, a denied permission) the text is selected instead,
  // ready to copy by hand.
  const select = () => {
    const node = pre.current
    const selection = node ? window.getSelection() : null
    if (!node || !selection) return
    const range = document.createRange()
    range.selectNodeContents(node)
    selection.removeAllRanges()
    selection.addRange(range)
  }
  const copy = () => {
    if (!navigator.clipboard) return select()
    void navigator.clipboard.writeText(text).then(() => setCopied(true), select)
  }
  return (
    <div data-code className="space-y-1 px-4 py-2">
      <dt className="flex items-center justify-between gap-2 text-muted-foreground">
        <span className="truncate">{chartLabel(label)}</span>
        <button type="button" onClick={copy} aria-label={copied ? t('key_value.copied') : t('key_value.copy', { label: sent ? label : { app: label } })} title={copied ? t('key_value.copied') : undefined} className={iconButton}>
          {copied ? <Check className="size-3.5 text-positive" /> : <Copy className="size-3.5" />}
        </button>
      </dt>
      <dd><pre ref={pre} className="max-h-64 overflow-auto rounded-md bg-muted p-2 font-mono text-xs whitespace-pre">{text}</pre></dd>
    </div>
  )
}

function KeyValueFigure({ entry }: { entry: KeyValueData['entries'][number] }) {
  const text = entry.format ? formatValue(entry.value as Num, entry.format) : display(entry.value)
  return <dd title={text} className={cn('ml-auto max-w-full shrink-0 truncate text-right font-medium tabular-nums', entry.tone && toneText[entry.tone])}>{text}</dd>
}

const KeyValueRows = memo(function KeyValueRows({ data }: { data: KeyValueData }) {
  const chartLabel = useChartLabel()
  return (
    // A wide card (a page's full row) flows its entries into two columns, side by side, so a short
    // list doesn't stretch each label a page away from its value.
    <div className="@container">
    <dl className="text-sm @max-xl:divide-y @xl:columns-2 @xl:gap-0 @xl:[column-rule:1px_solid_var(--border)] @xl:[&>*]:break-inside-avoid @xl:[&>*]:border-b">
      {data.entries.map((entry) => entry.code ? <CodeEntry key={entry.label} label={entry.label} text={typeof entry.value === 'string' ? entry.value : display(entry.value)} /> : (
        <div key={entry.label} className="flex min-h-9 flex-wrap items-center justify-between gap-x-3 px-4 py-1">
          {/* A figure or a time shows whole: the label takes a second line first, and when the
              label's first words and the value still can't share the row, the value moves under
              the label (right-aligned) rather than being cut. Only a value wider than the whole
              row is cut, its full text as the title. */}
          <dt className="flex min-w-0 flex-[1_1_3.5rem] items-center gap-2 text-muted-foreground" title={chartLabel(entry.label)}>{entry.tone && <Dot tone={entry.tone} label className="shrink-0" />}<span className="line-clamp-2 min-w-0 leading-tight text-balance break-normal hyphens-auto">{chartLabel(entry.label)}</span></dt>
          <KeyValueFigure entry={entry} />
        </div>
      ))}
    </dl>
    </div>
  )
})

function KeyValueFrame({ meta, state, element }: { meta: CardMeta; state: CardState; element?: CardElement }) {
  const data = state.data?.kind === 'key_value' ? state.data : null
  return (
    <div className={cn(frame, 'flex flex-col')} data-shape="key_value" {...target(meta.landmark)}>
      <HeaderRow meta={meta} state={state} />
      <Body state={state} meta={meta} element={element} className="card-scroll min-h-0 flex-1" placeholder={<div className="space-y-3 p-4">{[0, 1, 2].map((index) => <Skeleton key={index} className="h-5 w-full" />)}</div>}>
          {data && <KeyValueRows data={data} />}
      </Body>
    </div>
  )
}

/**
 * A stats card: a grid of value cells, four a row on boards 48 rem and wider and two
 * below (`.stats-grid` in `app.css`), each one board row tall, for the declared capacity. It has no
 * heading of its own (its title names the region); the first cell carries the card's controls, and
 * the card's error or "unavailable".
 */
function StatsFrame({ meta, state }: { meta: CardMeta; state: CardState }) {
  const data: StatsData | null = state.data?.kind === 'stats' ? state.data : null
  const capacity = Math.max(1, meta.stats ?? data?.stats.length ?? 1)
  const cells = Array.from({ length: capacity }, (_, index) => data?.stats[index] ?? null)
  // Twelve tracks: at most four cells a row wide (two narrow), spread over the fewest rows as evenly
  // as they go (five wide are three and two, not four and a lone cell stretched across the card), so
  // the card never ends in a hole or one oversized figure.
  const share = (index: number, perRow: number) => {
    const rows = Math.ceil(capacity / perRow)
    const base = Math.floor(capacity / rows)
    const longer = capacity % rows
    // The first `longer` rows hold one cell more than the rest.
    const row = index < longer * (base + 1) ? Math.floor(index / (base + 1)) : longer + Math.floor((index - longer * (base + 1)) / base)
    return 12 / (row < longer ? base + 1 : base)
  }
  const place = (index: number) => ({ '--wide': share(index, 4), '--narrow': share(index, 2) }) as CSSProperties
  return (
    <div className="stats-grid" data-shape="stats" data-stats={capacity} {...target(meta.landmark)}>
      {cells.map((stat, index) => {
        const first = index === 0
        // Fewer entries than the capacity leave empty cells; so does a failed or withdrawn card past its first.
        // A cached card that came back empty keeps its first cell, for its Refresh.
        // It stays loaded (no busy cell, its age and refresh failure intact) and shows no title.
        if (data && !stat && first && meta.cached) return <ValueFrame key={index} style={place(index)} meta={{ ...meta, shape: 'value', landmark: undefined }} state={state} heading={<span className="min-w-0 flex-1" />} />
        if ((data && !stat) || (!data && !first && (state.error || state.revoked))) return <div key={index} style={place(index)} aria-hidden="true" />
        const cell: CardMeta = { ...meta, id: `${meta.id}#${index}`, title: stat?.title ?? meta.title, shape: 'value', landmark: undefined, ...(first ? {} : { ranges: [], range: null, period: null, periodSlot: false, cached: false }) }
        const cellState: CardState = {
          ...state,
          data: stat ? { kind: 'value', ...stat.card } : null,
          // The card's error and "unavailable" show once, in the first cell.
          error: first ? state.error : null,
          revoked: first ? state.revoked : false,
          refreshError: first && state.refreshError,
        }
        const failed = !data && (state.error || state.revoked)
        const heading = stat || failed ? undefined : <Pending state={state.pending === 'idle' ? 'waiting' : state.pending} className="min-w-0 flex-1"><Skeleton className="h-4 w-24" /></Pending>
        return <ValueFrame key={index} style={place(index)} meta={cell} state={cellState} heading={heading} />
      })}
    </div>
  )
}

/** One card in its slot, with the anatomy of its declared shape (never the data's). */
export function ItemCard({ meta, state, element }: { meta: CardMeta; state: CardState; element?: CardElement }) {
  // A `localized` item's data is shown as sent; its title still translates.
  return <SentAsIs.Provider value={Boolean(state.localized)}><Frame meta={meta} state={state} element={element} /></SentAsIs.Provider>
}

function Frame({ meta, state, element }: { meta: CardMeta; state: CardState; element?: CardElement }) {
  switch (meta.shape) {
    // A stats card has a body per cell, none for an element.
    case 'stats':
      return <StatsFrame meta={meta} state={state} />
    case 'chart':
      return <ChartFrame meta={meta} state={state} element={element} />
    case 'table':
      return <TableFrame meta={meta} state={state} element={element} />
    case 'key_value':
      return <KeyValueFrame meta={meta} state={state} element={element} />
    default:
      return <ValueFrame meta={meta} state={state} element={element} />
  }
}

/** A governance tile: its frame and label from the manifest, the number (and its link) once loaded. */
export function GovernanceTile({ title, value, sub, to, warn, pending, error, loaded, stale = false }: {
  title: string
  value: number | null | undefined
  sub?: ReactNode
  to?: string
  warn?: boolean
  pending: 'idle' | 'waiting' | 'shown'
  error?: string | null
  /** The governance numbers arrived (a `null` number then reads "—"). */
  loaded: boolean
  /** `/governance` is revalidating past `PLACEHOLDER_MS`: the number looks stale. */
  stale?: boolean
}) {
  const body = (
    <div className={cn(frame, 'flex flex-col px-4 py-3', loaded && to && 'transition-colors hover:bg-muted/40', warn && 'border-warning/50 bg-warning-soft/40')} data-shape="value">
      <div className="flex h-8 min-w-0 items-start gap-1.5">
        <p className={cn(cardTitle, 'line-clamp-2 min-w-0 flex-1 break-normal hyphens-auto')} title={title}>{title}</p>
        <span className="inline-flex size-4 shrink-0" title={error ?? undefined}>{error && <AlertTriangle className="size-4 text-critical" />}</span>
      </div>
      {loaded ? (
        <div className="mt-1 h-8" data-stale={stale || undefined} aria-busy={stale || undefined}>
          <p className="h-8 truncate text-[28px]/8 font-semibold tracking-tight tabular-nums">{value ?? '—'}</p>
        </div>
      ) : (
        <Pending state={pending === 'idle' ? 'waiting' : pending} className="mt-1 h-8">{!error && <Skeleton className="h-8 w-16" />}</Pending>
      )}
      <div className="mt-1 h-5 truncate text-xs text-muted-foreground" title={loaded && typeof sub === 'string' ? sub : undefined}>{loaded ? sub : null}</div>
    </div>
  )
  return loaded && to ? <Link to={to} className="block h-full">{body}</Link> : body
}

const traceOf = (error: Error): string | undefined => (error as { body?: { trace_id?: string } }).body?.trace_id

/** The card state from a useData result over an `ItemResult`. */
export function cardState(item: { data?: WidgetData; error?: ApiErrorBody; actors?: ActorNames; records?: RecordTitles; computed_at?: string; localized?: boolean } | null, extra: { pending: CardState['pending']; stale: boolean; fetchError: Error | null; revoked?: boolean; computedAt?: string | null }): CardState {
  return {
    data: item?.data ?? null,
    error: item?.error ? { message: serverText(item.error.message ?? '', item.error.key, item.error.params), trace_id: item.error.trace_id } : extra.fetchError && !item ? { message: extra.fetchError.message, trace_id: traceOf(extra.fetchError) } : null,
    refreshError: Boolean(extra.fetchError && item && !item.error),
    refreshTrace: extra.fetchError && item ? traceOf(extra.fetchError) : undefined,
    refreshMessage: extra.fetchError && item && !item.error ? extra.fetchError.message : undefined,
    // The entry's freshness: an unchanged poll keeps the item object, but not its time.
    updatedAt: extra.computedAt ?? item?.computed_at ?? null,
    pending: extra.pending,
    stale: extra.stale,
    revoked: extra.revoked,
    actors: item?.actors,
    records: item?.records,
    localized: item?.localized,
  }
}
