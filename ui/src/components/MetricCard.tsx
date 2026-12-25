import { ChevronDown, ChevronUp } from 'lucide-react'
import { useId, useState } from 'react'
import { panelKey } from '../api/client'
import type { ItemResult, MetricSummary, ResourceSchema } from '../api/types'
import { type DataState, keyIdentities, useData, useRevoked } from '../lib/data'
import { listWidgetKey, listWidgetUrl, metricKey, metricsKey, metricsUrl, metricUrl } from '../lib/keys'
import { usePoll } from '../lib/poll'
import { ItemSlotCard } from '../pages/Dashboard'
import { Board, Slot } from './Board'
import { cardState, ItemCard } from './cards'
import { preloadCharts } from './charts/LazyChart'
import { Button } from './ui'
import { cn } from '../lib/utils'
import { t } from '../i18n'

export { rangeLabel } from './charts/format'

type StripState = DataState<{ data: ItemResult[] }>

/**
 * One card of a resource's strip: filled by the strip's one request, then by its own range switches
 * and polls. `list` is the list's query for a synced metric, `null` for an unsynced one.
 */
function StripCard({ slug, summary, strip, list }: { slug: string; summary: MetricSummary; strip: StripState; list: string | null }) {
  const [range, setRange] = useState<string | null>(null)
  const key = metricKey(slug, summary.name, range, list)
  const url = metricUrl(slug, summary.name, range, list)
  // Before a range switch the card's own key is filled only by polls; after one, it loads.
  const own = useData<{ data: ItemResult }>(key, url, { passive: range === null, keepPrevious: true, progressOnChange: true })
  usePoll(key, url, summary.poll)
  const revoked = useRevoked(`metric:${slug}:${summary.name}`)
  const fromStrip = strip.data?.data.find((item) => item.metric === summary.name) ?? null
  // Before a range switch the card reads the strip entry, which its polls also update (each metric
  // keeps its own computed_at); a failed poll of its own shows the status icon over the strip value.
  const result = range === null ? fromStrip : own.previous && own.error ? null : own.data?.data ?? null
  const pending = range === null ? strip.pending : own.pending
  const stale = range === null ? strip.stale : own.stale
  const fetchError = range === null ? own.error ?? strip.error : own.error
  const meta = {
    id: summary.name,
    title: summary.label,
    shape: shapeOf(summary),
    ranges: summary.ranges ?? result?.ranges ?? [],
    range: range ?? result?.range ?? summary.range ?? null,
    onRange: setRange,
  }
  // The strip's item vanished (the metric became hidden): the omission revoked it.
  return <ItemCard meta={meta} state={cardState(result, { pending, stale, fetchError, revoked: revoked && !result })} />
}

/** At most this many cards show above a list before the rest fold away. */
const FIRST_ROW = 4

const foldKey = (slug: string) => panelKey(`insights:${slug}`)

function readOpen(slug: string): boolean {
  try {
    return localStorage.getItem(foldKey(slug)) === '1'
  } catch {
    return false
  }
}

/** The card a strip metric shows: its own shape, else a figure for a value and a chart for the rest. */
const shapeOf = (summary: MetricSummary) => summary.shape ?? (summary.kind === 'value' ? 'value' : 'chart')

/**
 * Which of the strip's items show before the viewer opens it: with more than four cards, only the
 * first row of one-slot value figures, and the list widgets only once opened.
 */
function stripShown(metrics: readonly MetricSummary[], widgetCount: number, open: boolean) {
  const folds = metrics.length + widgetCount > FIRST_ROW
  const figure = (summary: MetricSummary) => summary.kind === 'value' && (summary.span ?? 1) === 1 && (summary.rows ?? 1) === 1
  const first = new Set(folds ? metrics.filter(figure).slice(0, FIRST_ROW).map((summary) => summary.name) : metrics.map((summary) => summary.name))
  return { folds, first, metric: (summary: MetricSummary) => open || first.has(summary.name), widgets: open || !folds }
}

/**
 * Whether the strip draws a chart as soon as the list opens: a chart card it shows unfolded. A
 * figure's sparkline or a plotted table loads the chart code when it draws, so a list of plain
 * figures never downloads it.
 */
export function stripDrawsChart(resource: ResourceSchema): boolean {
  const metrics = resource.metrics ?? []
  const widgets = resource.list_widgets ?? []
  const shown = stripShown(metrics, widgets.length, readOpen(resource.slug))
  return metrics.some((summary) => shown.metric(summary) && shapeOf(summary) === 'chart') || (shown.widgets && widgets.some((widget) => !widget.element && widget.shape === 'chart'))
}

/**
 * The strip above a resource's list: its metric cards, then its list widgets, in one
 * `Board` of up to four columns (nothing when the actor may see neither). `list` is the list's
 * current query (`filterSearch` without its `?`): synced items send it, so changing the list
 * refetches them, and unsynced ones keep their key across list changes.
 *
 * The list is the page's main job: with more than four cards, only the first row of figures (up to
 * four one-slot value cards) shows, and the rest (charts, tables, more figures) fold behind
 * "Show more insights", which the viewer can open (remembered per resource in this browser).
 */
export function MetricCards({ resource, list = '' }: { resource: ResourceSchema; list?: string }) {
  const metrics = resource.metrics ?? []
  const widgets = resource.list_widgets ?? []
  const any = metrics.length > 0
  const boardId = useId()
  const [open, setOpen] = useState(() => readOpen(resource.slug))
  // The strip is one request; it carries the list's query only when one of its metrics reads it.
  const stripList = metrics.some((summary) => summary.sync) ? list : ''
  const strip = useData<{ data: ItemResult[] }>(any ? metricsKey(resource.slug, stripList) : null, any ? metricsUrl(resource.slug, stripList) : null, { keepPrevious: true })
  if (!any && widgets.length === 0) return null
  const { folds, first, metric: shown } = stripShown(metrics, widgets.length, open)
  const hidden = folds ? metrics.length - first.size + widgets.length : 0
  const toggle = () => {
    const next = !open
    if (next && (metrics.some((summary) => !first.has(summary.name) && shapeOf(summary) === 'chart') || widgets.some((widget) => !widget.element && widget.shape === 'chart'))) {
      preloadCharts()
    }
    setOpen(next)
    try {
      localStorage.setItem(foldKey(resource.slug), next ? '1' : '0')
    } catch {
      // Storage is a convenience: the fold still works on this page.
    }
  }
  return (
    <div className="mb-4">
      {(first.size > 0 || open || !folds) && (
        <div id={boardId}>
          <Board max={4} label={t('list.metrics', { label: { app: resource.plural_label } })}>
            {metrics.filter(shown).map((summary) => (
              <Slot key={summary.name} id={`metric:${resource.slug}:${summary.name}`} span={summary.span ?? 1} rows={summary.rows ?? (summary.kind === 'value' ? 1 : 2)} label={summary.label}>
                <StripCard slug={resource.slug} summary={summary} strip={strip} list={summary.sync ? list : null} />
              </Slot>
            ))}
            {(open || !folds) && widgets.map((widget) => {
              const query = widget.sync ? list : ''
              return (
                <Slot key={`list:${widget.id}`} id={`list:${resource.slug}:${widget.id}`} span={widget.span} rows={widget.rows} label={widget.title} stats={widget.stats}>
                  <ItemSlotCard
                    item={widget}
                    at={(range) => [listWidgetKey(resource.slug, widget.id, range, query), listWidgetUrl(resource.slug, widget.id, range, query)]}
                    identity={keyIdentities(listWidgetKey(resource.slug, widget.id, null))[0]}
                    csv={false}
                    seam={{ resource: resource.slug }}
                  />
                </Slot>
              )
            })}
          </Board>
        </div>
      )}
      {hidden > 0 && (
        <div className={cn('flex justify-center', (first.size > 0 || open) && 'mt-2')}>
          <Button variant="ghost" size="sm" data-insights aria-expanded={open} aria-controls={boardId} onClick={toggle}>
            {open ? <ChevronUp /> : <ChevronDown />}
            {open ? t('list.insights_hide') : t('list.insights_more', { count: hidden })}
          </Button>
        </div>
      )}
    </div>
  )
}
