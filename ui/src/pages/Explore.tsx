import { type MutableRefObject, type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { ApiError } from '../api/client'
import type { ExploreAbility, ItemResult, ResourceSchema } from '../api/types'
import { type CardMeta, cardState, ItemCard } from '../components/cards'
import { ListProgress } from '../components/ListProgress'
import { Card, Input, Select } from '../components/ui'
import { staleLook, useData } from '../lib/data'
import { presetLabel } from '../lib/filters'
import { cn } from '../lib/utils'
import { navigate } from '../router'
import { useTabSettled } from '../components/TabPanel'
import { t } from '../i18n'
import { apiPath, spaPath } from '../api/paths'


export interface ExploreQuery {
  measure: string
  /** The date dimension, grouped by `unit`. */
  date: string | null
  unit: string
  /** The other dimension. */
  field: string | null
  /** The date a range applies to when `by` has none. */
  over: string | null
  range: string | null
  top: string
}


/** The date a range applies to: the date dimension, else `over`, else the first date. */
function rangeDate(query: Pick<ExploreQuery, 'date' | 'over'>, ability: ExploreAbility): string | null {
  return query.date ?? query.over ?? ability.dimensions.find((d) => d.kind === 'date')?.field ?? null
}

/** The list's `within` token on `field` in `search`, when the list filters that date by one. */
export function withinOn(search: string, field: string | null): string | null {
  return field ? new URLSearchParams(search).get(`filter[${field}][within]`) : null
}

/**
 * The range a request asks for to cover `range`. A list's `within` filter can name a period the
 * aggregate's range has no word for (yesterday, last month): the request then asks for the
 * shortest run of days that holds it, and the filter itself keeps only that period.
 */
function coverOf(range: string): string {
  if (range === 'yesterday') return '2d'
  if (range === 'last_month') return '62d'
  return range
}

/**
 * Explore's state in `search`. A fresh tab counts records by the first date dimension, daily over
 * 30 days, or by the first other dimension when there is no date.
 */
export function parseExplore(search: string, ability: ExploreAbility): ExploreQuery {
  const params = new URLSearchParams(search)
  const isDate = (name: string) => ability.dimensions.some((d) => d.field === name && d.kind === 'date')
  const query: ExploreQuery = { measure: params.get('measure') ?? 'count', date: null, unit: 'day', field: null, over: params.get('over'), range: params.get('range'), top: params.get('top') ?? '' }
  const by = params.getAll('by')
  for (const item of by) {
    const [name, unit] = item.split(':')
    if (isDate(name)) {
      query.date = name
      query.unit = unit ?? 'day'
    } else query.field = name
  }
  if (!params.has('measure') && by.length === 0) {
    const date = ability.dimensions.find((d) => d.kind === 'date')
    if (date) {
      query.date = date.field
      query.range ??= '30d'
    } else query.field = ability.dimensions[0]?.field ?? null
  }
  // The list's own period on the same date is Explore's range: the two never disagree, and the
  // result is never a 30-day range quietly cut down to the filter's week.
  const within = withinOn(search, rangeDate(query, ability))
  if (within) query.range = within
  return query
}

/** The request's own pairs for `query` (without `explore=1`). */
export function exploreParams(query: ExploreQuery, ability: ExploreAbility): URLSearchParams {
  const params = new URLSearchParams({ measure: query.measure })
  if (query.date) params.append('by', `${query.date}:${query.unit}`)
  if (query.field) params.append('by', query.field)
  if (query.range) {
    params.set('range', coverOf(query.range))
    // Without a date in `by`, a range applies to `over` (the first date unless one was named).
    const over = query.over ?? ability.dimensions.find((d) => d.kind === 'date')?.field
    if (!query.date && query.range !== 'all' && over) params.set('over', over)
  }
  const text = ability.dimensions.some((d) => d.field === query.field && d.kind === 'text')
  if (query.top && text) params.set('top', query.top)
  return params
}


/** The most points a series draws; the server refuses more. */
const MAX_POINTS = 200
/** The largest `top` beside a date (the series drawn), and without one. */
const TOP_SPLIT = 8
const TOP = 20

/** The most days `range` spans, whatever today is, as the server counts them. */
function maxDays(range: string): number {
  range = coverOf(range)
  if (range === 'today') return 1
  if (range === 'mtd') return 31
  if (range === 'qtd') return 92
  if (range === 'ytd') return 366
  const days = /^(\d+)d$/.exec(range)
  return days ? Number(days[1]) : Number.POSITIVE_INFINITY
}

/** Whether a series of `unit` over `range` stays within the server's points. */
export function fits(range: string, unit: string): boolean {
  const days = maxDays(range)
  const points = unit === 'hour' ? days * 24 + 1 : unit === 'day' ? days : unit === 'week' ? Math.ceil(days / 7) + 1 : Math.ceil(days / 28) + 1
  return points <= MAX_POINTS
}

/** `unit` when the date and range take it, else the finest unit they do. */
function fitUnit(unit: string, range: string, hourly: boolean): string {
  if ((unit !== 'hour' || hourly) && fits(range, unit)) return unit
  return ['day', 'week'].find((finer) => fits(range, finer)) ?? 'month'
}

/** A minimum or maximum, which the server takes ungrouped only. */
const bounds = (measure: string) => /^(min|max):/.test(measure)

/** `top` within what the server takes beside a date or without one (`''` stays unset). */
function clampTop(top: string, date: boolean): string {
  if (top === '') return ''
  const n = Math.trunc(Number(top))
  if (!Number.isFinite(n)) return ''
  return String(Math.min(Math.max(n, 1), date ? TOP_SPLIT : TOP))
}

/**
 * `query` with what the server would refuse corrected, as the pickers would have it: a minimum or
 * maximum ungrouped, `top` within its cap, and the unit the finest that fits the date and range.
 */
export function correctExplore(query: ExploreQuery, ability: ExploreAbility): ExploreQuery {
  const fixed = { ...query }
  if (bounds(fixed.measure)) {
    fixed.date = null
    fixed.field = null
  }
  fixed.top = clampTop(fixed.top, fixed.date !== null)
  const date = ability.dimensions.find((d) => d.field === fixed.date)
  if (date) fixed.unit = fitUnit(fixed.unit, fixed.range ?? '30d', date.hourly ?? false)
  return fixed
}

/** The whole minutes left in this clock hour, when the hourly quota opens again. */
const minutesLeft = () => Math.max(1, Math.ceil((3600 - ((Date.now() / 1000) % 3600)) / 60))

function Picker({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="grid gap-1 text-xs font-medium text-muted-foreground">
      {label}
      {children}
    </label>
  )
}

/**
 * The Explore tab of a resource's list: one aggregate of the records the list shows (its view,
 * search, filters and trash mode), measured and grouped as the pickers say, all of it in the URL.
 * `list` is the list's query (`filterSearch` without its `?`); `views` and `controls` are the
 * list's own view tabs, search, filters and trash toggle.
 */
export function Explore({
  resource,
  ability,
  search,
  list,
  views,
  controls,
  enter,
}: {
  resource: ResourceSchema
  ability: ExploreAbility
  search: string
  list: string
  views: ReactNode
  controls: ReactNode
  /** Set to what Enter in the list's search does here (`changed`: Enter applies a new search, `nextList`: the list query it will produce). */
  enter?: MutableRefObject<((changed: boolean, nextList: string) => void) | null>
}) {
  const parsed = parseExplore(search, ability)
  // A link (or a hand-edited URL) with a combination the server refuses is corrected before
  // anything is asked, and the address follows.
  const query = correctExplore(parsed, ability)
  const corrected = exploreParams(query, ability).toString()
  const href = (params: string, rows = list) => spaPath.list(resource.slug, `?${[rows, 'explore=1', params].filter(Boolean).join('&')}`)
  useEffect(() => {
    // A range in the address that the list's period overrides is rewritten to that period too.
    const named = new URLSearchParams(search).get('range')
    const overridden = named !== null && named !== new URLSearchParams(corrected).get('range')
    if (overridden || corrected !== exploreParams(parsed, ability).toString()) navigate(href(corrected), { replace: true })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [search])
  const fieldTitle = (name: string) => resource.fields.find((field) => field['x-admin']?.name === name)?.title ?? name
  const measureLabel = (measure: string) => {
    const [op, field] = measure.split(':')
    return field ? t(`explore_tab.measure_${op}`, { field: fieldTitle(field) }) : t('explore_tab.measure_count')
  }
  const set = (next: Partial<ExploreQuery>, { replace = false } = {}) => {
    navigate(href(exploreParams({ ...query, ...next }, ability).toString()), { replace })
  }
  // A list that filters the range's date by a period follows the Range picker: the filter takes
  // the new period (all time drops it), so its chip, the list and Explore keep saying the same.
  const setRange = (range: string) => {
    const unit = date ? fitUnit(query.unit, range, Boolean(date.hourly)) : query.unit
    const field = rangeDate(query, ability)
    if (!withinOn(list, field)) return set({ range, unit })
    const rows = new URLSearchParams(list)
    if (range === 'all') rows.delete(`filter[${field}][within]`)
    else rows.set(`filter[${field}][within]`, range)
    navigate(href(exploreParams({ ...query, range, unit }, ability).toString(), rows.toString()))
  }
  // Typing a number is one edit: its first keystroke pushes a history entry, the next ones
  // rewrite it, so Back leaves the edit whole rather than one digit at a time.
  const topEdited = useRef(false)

  // The request waits for the pickers to settle, unless Enter in the search asked for it now.
  const request = [list, corrected].filter(Boolean).join('&')
  const [settled, setSettled] = useState(request)
  /**
   * The exact aggregate request Enter is waiting to flush without the picker pause. Bound to the
   * intended query so a picker change never inherits a stale flush.
   */
  const pendingFlush = useRef<string | null>(null)
  useEffect(() => {
    if (request === settled) {
      if (pendingFlush.current === request) pendingFlush.current = null
      return
    }
    if (pendingFlush.current !== null) {
      const target = pendingFlush.current
      pendingFlush.current = null
      if (request === target) {
        setSettled(request)
        return
      }
    }
    const timer = setTimeout(() => setSettled(request), 300)
    return () => clearTimeout(timer)
  }, [request, settled])
  const data = useData<{ data: ItemResult }>(['aggregate', resource.slug, settled], apiPath.collection(resource.slug, 'aggregate', `?${settled}`), { abortOnLeave: true, keepPrevious: true })
  // Enter in the search: a new search goes out as soon as its address arrives (or reloads at once
  // if that target is already settled); otherwise a pending picker change goes now, or the shown
  // aggregate is read again.
  useLayoutEffect(() => {
    if (!enter) return
    enter.current = (changed, nextList) => {
      if (changed) {
        const target = [nextList, corrected].filter(Boolean).join('&')
        if (target === settled) {
          pendingFlush.current = null
          void data.reload()
        } else {
          pendingFlush.current = target
        }
      } else {
        pendingFlush.current = null
        if (request !== settled) setSettled(request)
        else void data.reload()
      }
    }
    return () => {
      enter.current = null
    }
  })
  const error = data.error
  const code = error instanceof ApiError ? error.body.code : null
  // Too many requests in flight: one more try after the second the reply asks for.
  const retried = useRef('')
  // The query whose one retry has been sent: until then, and while it is in flight, the busy
  // reply is on its way out.
  const [retriedFor, setRetriedFor] = useState('')
  useEffect(() => {
    // Any other outcome lets the next busy reply to this query retry again.
    if (code !== 'rate_limited') {
      retried.current = ''
      setRetriedFor('')
      return
    }
    if (retried.current === settled) return
    retried.current = settled
    const timer = setTimeout(() => {
      setRetriedFor(settled)
      void data.reload()
    }, 1000)
    return () => clearTimeout(timer)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [code, settled])
  const retrying = code === 'rate_limited' && (retriedFor !== settled || data.since !== undefined)
  const fetchError = code === 'quota_exceeded' ? new Error(t('explore_tab.quota', { count: minutesLeft() })) : error
  const result = data.previous && error ? null : data.data?.data ?? null
  // The previous query's result stays, dimmed and inert, until this one's lands, with the card's
  // own hairline as the list has; a failure in its place is shown as it is.
  const frozen = data.previous && result !== null
  const look = result !== null ? staleLook(data) : undefined
  useTabSettled(Boolean(data.data || error))
  const grouped = query.date !== null || query.field !== null
  const shape = (result?.data?.kind ?? (grouped ? 'chart' : 'value')) === 'value' ? 'value' : 'chart'
  const meta: CardMeta = { id: 'aggregate', title: result?.title ?? measureLabel(query.measure), shape, ranges: [], range: result?.range ?? null, period: result?.period ?? null }

  const dates = ability.dimensions.filter((d) => d.kind === 'date')
  const date = dates.find((d) => d.field === query.date)
  // Beside a date, only the fields that split.
  const fields = ability.dimensions.filter((d) => d.kind !== 'date' && (!query.date || d.split))
  const text = ability.dimensions.find((d) => d.field === query.field)?.kind === 'text'
  const range = query.range ?? (query.date ? '30d' : 'all')
  const offered = ability.ranges.filter((candidate) => !(query.date && candidate === 'all'))
  // A list's period that isn't one of the presets is offered too, so the picker can show it.
  const ranges = offered.includes(range) ? offered : [...offered, range]
  // A minimum or maximum isn't grouped, so it hides the groupings, and a grouping hides it.
  const bounded = bounds(query.measure)
  const measures = ability.measures.filter((measure) => !(grouped && bounds(measure)))
  return (
    <Card className="relative" data-explore>
      {views}
      {/* As the list's toolbar: aligned to the top, so the search stays on the first line when the
          filter chips wrap. */}
      <div className="flex min-w-0 flex-wrap items-center gap-2 border-b p-3 sm:items-start">{controls}</div>
      <div className="flex flex-wrap items-end gap-3 border-b p-3">
        <Picker label={t('explore_tab.measure')}>
          <Select value={query.measure} onChange={(event) => set({ measure: event.target.value })}>
            {measures.map((measure) => <option key={measure} value={measure}>{measureLabel(measure)}</option>)}
          </Select>
        </Picker>
        {dates.length > 0 && !bounded && (
          <Picker label={t('explore_tab.date')}>
            <Select
              value={query.date ?? ''}
              onChange={(event) => {
                const next = event.target.value || null
                const keeps = !next || ability.dimensions.find((d) => d.field === query.field)?.split
                const nextRange = next && (!query.range || query.range === 'all') ? '30d' : query.range
                const hourly = dates.find((d) => d.field === next)?.hourly ?? false
                set({
                  date: next,
                  field: keeps ? query.field : null,
                  range: nextRange,
                  unit: next ? fitUnit(query.unit, nextRange ?? '30d', hourly) : query.unit,
                  top: clampTop(query.top, next !== null),
                })
              }}
            >
              <option value="">{t('explore_tab.none')}</option>
              {dates.map((d) => <option key={d.field} value={d.field}>{fieldTitle(d.field)}</option>)}
            </Select>
          </Picker>
        )}
        {date && (
          <Picker label={t('explore_tab.unit')}>
            <Select value={query.unit} onChange={(event) => set({ unit: event.target.value })}>
              {ability.units.filter((unit) => (unit !== 'hour' || date.hourly) && fits(range, unit)).map((unit) => <option key={unit} value={unit}>{t(`explore_tab.unit_${unit}`)}</option>)}
            </Select>
          </Picker>
        )}
        {fields.length > 0 && !bounded && (
          <Picker label={t('explore_tab.group_by')}>
            <Select value={query.field ?? ''} onChange={(event) => set({ field: event.target.value || null })}>
              <option value="">{t('explore_tab.none')}</option>
              {fields.map((d) => <option key={d.field} value={d.field}>{fieldTitle(d.field)}</option>)}
            </Select>
          </Picker>
        )}
        {text && (
          <Picker label={t('explore_tab.top')}>
            <Input
              type="number"
              min={1}
              max={query.date ? TOP_SPLIT : TOP}
              className="w-20"
              value={query.top}
              onFocus={() => (topEdited.current = false)}
              onChange={(event) => {
                set({ top: clampTop(event.target.value, query.date !== null) }, { replace: topEdited.current })
                topEdited.current = true
              }}
            />
          </Picker>
        )}
        {dates.length > 0 && (
          <Picker label={t('explore_tab.range')}>
            <Select value={range} onChange={(event) => setRange(event.target.value)}>
              {ranges.map((range) => <option key={range} value={range}>{range === 'all' ? t('explore_tab.range_all') : presetLabel(range)}</option>)}
            </Select>
          </Picker>
        )}
      </div>
      <div className="relative">
        <ListProgress active={frozen} since={data.since} />
        {/* The stale look is this box's, not the card's own as well, so it dims once. A busy reply
            being retried stays, dimmed, until the retry answers. */}
        <div
          aria-live="polite"
          data-stale={look}
          aria-busy={data.stale || retrying || undefined}
          inert={frozen || undefined}
          className={cn(shape === 'chart' ? 'min-h-[32rem] p-3 sm:h-[32rem] max-sm:[&_.chart-plot]:min-h-48' : 'h-40 p-3', retrying && 'opacity-60 transition-opacity')}
        >
          <ItemCard meta={meta} state={cardState(result, { pending: data.pending, stale: false, fetchError })} />
        </div>
      </div>
    </Card>
  )
}
