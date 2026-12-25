import { ChevronDown } from 'lucide-react'
import { useLayoutEffect, useRef, useState } from 'react'
import type { ViewSummary } from '../api/types'
import { cn, compactCount } from '../lib/utils'
import { Button, DropdownMenu, tabArrowKeys } from './ui'
import { appText, t } from '../i18n'
import { useScrollEdges } from '../lib/hooks'

/** Tabs shown inline before the rest fold into "More". */
const INLINE = 4

export interface ViewCounts {
  counts: Record<string, { count: number | null; exact: boolean }>
  /**
   * The class that dims stored counts shown while fresh ones load, timed like the list's own stale
   * look (`stale-refresh` stays quiet for a background refetch).
   */
  look?: string
}

/**
 * A counted view's count, as a small pill beside its label. The pill is there, invisible, before
 * its count arrives, and holds three digits beside its padding: the counts follow the list's chips
 * and search, so "217" turning into "0" under a new filter never moves the tabs after it.
 */
function Slot({ view, counts, active }: { view: ViewSummary; counts: ViewCounts | null; active: boolean }) {
  if (!view.count) return null
  const entry = counts?.counts[view.name]
  const text = entry && entry.count !== null ? compactCount(entry.count, entry.exact) : ''
  return (
    <span
      data-count={view.name}
      className={cn(
        'inline-block min-w-[calc(3ch+0.75rem)] rounded-full px-1.5 py-0.5 text-center text-[11px] leading-none font-medium tabular-nums',
        active ? 'bg-brand-soft text-brand' : 'bg-muted text-muted-foreground',
        !text && 'invisible',
        counts?.look,
      )}
    >
      {text}
    </span>
  )
}

/**
 * How many views show as tabs beside "All": as many of the first `INLINE` as fit `room` whole
 * (each tab with its count), leaving room for "More" when any view goes in it. `widths` are the
 * tabs' widths by key ("All" is `null`); a tab never measured counts as fitting, so a first render
 * shows it and the next measures it. `active` is a view that shows as a tab wherever it is.
 */
export function fitTabs(views: readonly string[], widths: ReadonlyMap<string | null, number>, room: number, more: number, gap: number, active: string | null): number {
  const most = Math.min(INLINE, views.length)
  if (!(room > 0)) return most
  const width = (key: string | null) => widths.get(key) ?? 0
  const need = (count: number) => {
    const shown = views.slice(0, count)
    const extra = active !== null && views.includes(active) && !shown.includes(active) ? [active] : []
    const tabs = [null, ...shown, ...extra]
    const folded = count < views.length
    return tabs.reduce((sum, key) => sum + width(key), 0) + gap * (tabs.length - 1) + (folded ? gap + more : 0)
  }
  let count = most
  while (count > 0 && need(count) > room + 0.5) count -= 1
  return count
}

/** "All", then each view, with counts loaded after the rows. */
export function ViewTabs({ views, active, counts, onSelect }: {
  views: ViewSummary[]
  active: string | null
  counts: ViewCounts | null
  onSelect: (view: string | null) => void
}) {
  // A tab that doesn't fit whole (its count included) goes in "More" instead of sitting half
  // under the strip's fade, where "172" would read as "1". Measured before paint, again when the
  // bar's width changes; the widths are kept by tab, so one folded away still counts.
  const bar = useRef<HTMLDivElement>(null)
  const strip = useRef<HTMLDivElement>(null)
  const widths = useRef(new Map<string | null, number>())
  const moreWidth = useRef(0)
  const [fit, setFit] = useState(INLINE)
  const names = views.map((view) => view.name)
  const measure = useRef(() => {})
  measure.current = () => {
    const box = bar.current
    const tabs = strip.current
    if (!box || !tabs) return
    for (const tab of tabs.children) {
      const key = (tab as HTMLElement).dataset.view
      if (key !== undefined && (tab as HTMLElement).offsetWidth > 0) widths.current.set(key === '' ? null : key, (tab as HTMLElement).offsetWidth)
    }
    const trigger = box.querySelector<HTMLElement>('[data-more-views]')
    if (trigger?.offsetWidth) moreWidth.current = trigger.offsetWidth
    const style = getComputedStyle(box)
    const room = box.clientWidth - (Number.parseFloat(style.paddingLeft) || 0) - (Number.parseFloat(style.paddingRight) || 0)
    const gap = Number.parseFloat(getComputedStyle(tabs).columnGap) || 0
    // Before "More" was ever drawn, a guess at its width (its word and arrow).
    const next = fitTabs(names, widths.current, room, moreWidth.current || 72, gap, active)
    setFit((current) => (current === next ? current : next))
  }
  useLayoutEffect(() => measure.current())
  useLayoutEffect(() => {
    const box = bar.current
    if (!box || typeof ResizeObserver === 'undefined') return
    let last = box.clientWidth
    const observer = new ResizeObserver(() => {
      if (box.clientWidth === last) return
      last = box.clientWidth
      measure.current()
    })
    observer.observe(box)
    return () => observer.disconnect()
  }, [])
  const inline = views.slice(0, Math.min(INLINE, fit))
  const more = views.slice(inline.length)
  const activeMore = more.find((view) => view.name === active)
  const shown: [string | null, string, ViewSummary | undefined][] = [
    [null, t('list.all'), undefined],
    ...inline.map((view): [string, string, ViewSummary] => [view.name, appText(view.label), view]),
    ...(activeMore ? [[activeMore.name, appText(activeMore.label), activeMore] as [string, string, ViewSummary]] : []),
  ]
  // One tab stop: the selected tab (or "All"); the arrows, Home and End move between tabs.
  const current = shown.some(([name]) => name === active) ? active : null
  const edges = useScrollEdges(strip)
  return (
    <div ref={bar} className="flex items-center gap-1 border-b px-2">
      {/* Tabs that still don't fit (a phone too narrow for "All" and the active view) scroll
          sideways inside the card instead of widening the page; the edge with more tabs past it
          fades out, so a cut tab reads as "more". */}
      <div
        ref={strip}
        role="tablist"
        aria-label={t('list.views')}
        onKeyDown={tabArrowKeys}
        data-fade-start={edges.start || undefined}
        data-fade-end={edges.end || undefined}
        className="edge-fade flex min-w-0 items-center gap-1 overflow-x-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden"
      >
        {shown.map(([name, label, view]) => (
          <button
            key={name ?? '__all'}
            type="button"
            role="tab"
            data-view={name ?? ''}
            aria-selected={active === name}
            tabIndex={current === name ? 0 : -1}
            title={view?.help ?? undefined}
            className={cn(
              // A transparent top border as thick as the underline keeps the label centred in the bar.
              'inline-flex h-9 shrink-0 items-center gap-1.5 border-y-2 border-t-transparent px-3 text-sm whitespace-nowrap outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset',
              active === name ? 'border-b-brand font-medium text-foreground' : 'border-b-transparent text-muted-foreground hover:text-foreground',
            )}
            onClick={() => onSelect(name)}
          >
            {label}
            {view && <Slot view={view} counts={counts} active={active === name} />}
          </button>
        ))}
      </div>
      {more.length > 0 && (
        <span data-more-views className="inline-flex shrink-0">
          <DropdownMenu
            label={t('list.more_views')}
            className="shrink-0"
            trigger={<Button variant="ghost" size="sm">{t('list.more')}<ChevronDown /></Button>}
            items={more.map((view) => ({ label: appText(view.label), onSelect: () => onSelect(view.name) }))}
          />
        </span>
      )}
    </div>
  )
}
