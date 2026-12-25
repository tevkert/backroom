import { ChevronDown, ChevronUp, LayoutDashboard, RefreshCw } from 'lucide-react'
import { useId, useState } from 'react'
import { bootstrap, panelKey, withIdentity } from '../api/client'
import type { BoardFilterDef, DashboardItem, DashboardManifest, Governance, ItemResult, Manifest } from '../api/types'
import { ResourceLists } from '../components/ResourceListCard'
import { Board, Slot } from '../components/Board'
import { BoardFilterBar, useBoardFilters } from '../components/BoardFilters'
import { cardState, GovernanceTile, ItemCard } from '../components/cards'
import { PageHeader } from '../components/Shell'
import { Button, Card, EmptyState } from '../components/ui'
import { type BoardValues, filterPairs, readFilters } from '../lib/boardFilters'
import { invalidate, prefetch, refresh, useData, useRevoked } from '../lib/data'
import { freshUrl, governanceKey, governanceUrl, itemKey, itemUrl, type Key } from '../lib/keys'
import { useMedia } from '../lib/hooks'
import { usePoll } from '../lib/poll'
import { dashboardTitle, relativeTime } from '../lib/utils'
import { t } from '../i18n'
import { boardDrawsChart, preloadCharts } from '../components/charts/LazyChart'

const NO_DASHBOARD: DashboardManifest = { columns: 4, flow: 'dense', poll: null, items: [] }
const NO_FILTERS: BoardFilterDef[] = []
const NO_VALUES: BoardValues = Object.create(null) as BoardValues

/**
 * Whether `item` is a metric whose period comes from one of `filters`' dates filters:
 * it has no ranges of its own and reads a dates filter, so its card reserves the period's box.
 */
export const datesBound = (item: DashboardItem, filters: readonly BoardFilterDef[]) =>
  item.kind === 'metric' && (item.ranges ?? []).length === 0 && (item.filters ?? []).some((name) => filters.some((filter) => filter.name === name && filter.kind === 'dates'))

export const dashboardOf = (manifest: Manifest): DashboardManifest => manifest.dashboard ?? NO_DASHBOARD

/**
 * The dashboard's preload: no gate — every frame comes from the manifest — but each
 * slot's request starts now, with the board filters the URL sets, checked as the page checks them.
 */
export function preloadDashboard(manifest: Manifest, search: string, navigationId: number): null {
  const dashboard = dashboardOf(manifest)
  const { values } = readFilters(search, dashboard.filters ?? NO_FILTERS)
  const visible = visibleItems(dashboard.items, isPhoneViewport(), readOpen())
  if (visible.some((item) => item.kind === 'governance')) void prefetch(governanceKey(), governanceUrl(), navigationId)
  // Each item is its own request. A browser opens only a few connections at a time to one host,
  // so the items most likely to answer fast (the server keeps them, `cache_secs`) go first and
  // free their connection for the next; the rest follow in board order, top first.
  // Only warm chart code for cards actually shown above the fold.
  if (boardDrawsChart(visible)) preloadCharts()
  for (const item of firstFast(visible)) {
    if (item.kind === 'governance') continue
    const pairs = filterPairs(values, item.filters ?? [])
    void prefetch(itemKey(item.id, null, pairs), itemUrl(item.id, null, pairs), navigationId)
  }
  return null
}

/** `items` with the server-cached ones first, each group in its own order. */
export function firstFast<T extends { cache_secs?: number | null }>(items: readonly T[]): T[] {
  const cached = (item: T) => (item.cache_secs ?? 0) > 0
  return [...items.filter(cached), ...items.filter((item) => !cached(item))]
}

/** The identity a dashboard item's data carries. */
const identityOf = (id: string) => (id.startsWith('metric:') ? id : `item:${id}`)

/** Where an item's feed reads and how it shows: the board's filters, its period box, its own route. */
export interface ItemFeedOptions {
  values?: BoardValues
  bound?: boolean
  at?: (range: string | null, filters: string) => [Key, string]
  identity?: string
  csv?: boolean
  /** Where the item sits, for its element's `context` (a list or record strip, a page board). */
  seam?: { resource?: string | null; recordId?: string | null; pageId?: string | null }
}

/**
 * One item's data and controls: its key and URL (the range and the filters it reads), the
 * read, polling, Refresh, the revocation, the CSV link and the card's state. `ItemSlotCard` renders
 * it; a page element gets it as an `ItemFeed`.
 */
export function useItemFeed(item: DashboardItem, { values = NO_VALUES, bound = false, at, identity = identityOf(item.id), csv = true }: Omit<ItemFeedOptions, 'seam'> = {}) {
  const [range, setRange] = useState<string | null>(null)
  const pairs = filterPairs(values, item.filters ?? [])
  const [key, url] = at ? at(range, pairs) : [itemKey(item.id, range, pairs), itemUrl(item.id, range, pairs)]
  const state = useData<{ data: ItemResult }>(key, url, { keepPrevious: true, progressOnChange: true })
  const [refreshing, setRefreshing] = useState(false)
  // A one-shot `fresh=1` load into the item's own key; polls and later loads never carry it.
  const onRefresh = () => {
    setRefreshing(true)
    void refresh(key, freshUrl(url)).finally(() => setRefreshing(false))
  }
  usePoll(key, url, item.poll)
  const revoked = useRevoked(identity)
  // A range that failed shows its error, not the previous range's numbers.
  const result = state.previous && state.error ? null : state.data?.data ?? null
  const meta = {
    id: item.id,
    title: item.title,
    shape: item.shape ?? 'value',
    ranges: item.ranges ?? result?.ranges ?? [],
    range: range ?? result?.range ?? item.range ?? null,
    onRange: setRange,
    // Only a date-bound item shows its period, in a box reserved from the first frame; a ranged one keeps its select.
    period: bound ? result?.period ?? null : null,
    periodSlot: bound,
    cached: Boolean(item.cache_secs),
    onRefresh,
    refreshing,
    stats: item.stats ?? null,
    // The same item as a file (the server implies `fresh=1`).
    // A list widget's route has no CSV (`csv={false}`).
    csvUrl: csv ? withIdentity(`${bootstrap.apiBase}${url}${url.includes('?') ? '&' : '?'}format=csv`) : null,
  }
  // A fresh result wins over a revocation (a request that started after it succeeded).
  const card = cardState(result, { pending: state.pending, stale: state.stale, fetchError: state.error, revoked: revoked && !result, computedAt: result ? state.computedAt : null })
  return { state, meta, card }
}

/**
 * One item's card: the dashboard's by default; a page's item or a record widget passes
 * its own data key and URL (`at`) and identity. `values` are the board's filters: the key
 * and URL carry only those the item reads, so a filter it doesn't read never refetches it.
 */
export function ItemSlotCard({ item, seam, mark = true, ...options }: { item: DashboardItem; mark?: boolean } & ItemFeedOptions) {
  const feed = useItemFeed(item, options)
  // A widget's card is `widget:<id>`; a page marks only a widget's first appearance.
  return <ItemCard meta={mark && item.kind === 'widget' ? { ...feed.meta, landmark: `widget:${item.id}` } : feed.meta} state={feed.card} element={item.element ? { tag: item.element, ...seam } : undefined} />
}

/** An item's title: a governance tile's is backroom's own text (by its tile), a widget's the app's. */
const titleOf = (item: DashboardItem) => (item.kind === 'governance' && item.tile ? t(`page.governance.${item.tile}`) : item.title)

function tileOf(item: DashboardItem, governance: Governance | null, pending: 'idle' | 'waiting' | 'shown', error: string | null, stale: boolean) {
  const window = governance?.window
  const audit = (filters: string) => (window ? `/audit?${filters}&from=${encodeURIComponent(window.from)}&to=${encodeURIComponent(window.to)}` : undefined)
  // The outcomes the server counted, so the link lists exactly those rows.
  const agentOutcomes = (governance?.agent_outcomes ?? ['ok', 'error', 'pending_approval', 'expired']).join(',')
  const common = { title: titleOf(item), pending, error, loaded: governance !== null, stale }
  switch (item.tile) {
    case 'waiting': {
      const waiting = governance?.waiting
      return <GovernanceTile {...common} value={waiting?.count} to="/approvals" warn={(waiting?.count ?? 0) > 0} sub={waiting?.oldest ? t('page.governance.oldest', { when: relativeTime(waiting.oldest) }) : waiting ? t('page.governance.none_waiting') : null} />
    }
    case 'agent_actions':
      return <GovernanceTile {...common} value={governance?.agent_actions} to={audit(`actor_kind=agent&outcome=${agentOutcomes}`)} sub={t('page.governance.last_day')} />
    case 'refused':
      return <GovernanceTile {...common} value={governance?.refused} to={audit('outcome=denied')} sub={t('page.governance.last_day')} />
    default: {
      // A guardrail's trip waits for a person: the tile says how many and warns.
      const tripped = governance?.tripped_tokens ?? 0
      return <GovernanceTile {...common} value={governance?.active_tokens} to="/tokens" warn={tripped > 0} sub={tripped > 0 ? t('page.governance.tripped_tokens', { count: tripped }) : t('page.governance.tokens_sub')} />
    }
  }
}

/** A phone: the board is one card a row there (its container is under 30 rem). */
const PHONE = '(max-width: 39.999rem)'

/** About this many board rows of cards (a few screens) show on a phone before the rest fold away. */
const PHONE_ROWS = 18

const foldKey = () => panelKey('insights:@dashboard')

function readOpen(): boolean {
  try {
    return localStorage.getItem(foldKey()) === '1'
  } catch {
    return false
  }
}

/**
 * How many of `items` a phone shows above the fold: whole cards, in the board's order, while they
 * fit in `budget` board rows (a stats card takes a row per two figures there). The first card always
 * shows, and a fold that would hide a single card shows it instead.
 */
export function phoneShown(items: readonly Pick<DashboardItem, 'rows' | 'stats'>[], budget = PHONE_ROWS): number {
  let used = 0
  for (let index = 0; index < items.length; index++) {
    const item = items[index]
    const rows = item.stats ? Math.ceil(item.stats / 2) : Math.max(1, item.rows)
    if (index > 0 && used + rows > budget) return items.length - index > 1 ? index : items.length
    used += rows
  }
  return items.length
}

function isPhoneViewport(): boolean {
  try {
    return typeof window !== 'undefined' && Boolean(window.matchMedia?.(PHONE).matches)
  } catch {
    return false
  }
}

function visibleItems(items: readonly DashboardItem[], phone: boolean, open: boolean): readonly DashboardItem[] {
  const fold = phone ? phoneShown(items) : items.length
  return items.length > fold && !open ? items.slice(0, fold) : items
}

/**
 * The dashboard. On a phone every card is a row of its own, so a whole board runs to many screens:
 * its first few screens of cards show, and the rest wait behind "Show N more insights", as they do
 * above a resource's list (open or shut is remembered in this browser). Wider screens show it all.
 */
export function Dashboard({ manifest }: { manifest: Manifest }) {
  const dashboard = dashboardOf(manifest)
  const phone = useMedia(PHONE)
  const [open, setOpen] = useState(readOpen)
  const boardId = useId()
  const fold = phone ? phoneShown(dashboard.items) : dashboard.items.length
  const hidden = dashboard.items.length - fold
  const items = visibleItems(dashboard.items, phone, open)
  const toggle = () => {
    const next = !open
    if (next && hidden > 0 && boardDrawsChart(dashboard.items.slice(fold))) preloadCharts()
    setOpen(next)
    try {
      localStorage.setItem(foldKey(), next ? '1' : '0')
    } catch {
      // Storage is a convenience: the fold still works on this page.
    }
  }
  const filters = useBoardFilters(dashboard.filters ?? NO_FILTERS)
  const tiles = dashboard.items.filter((item) => item.kind === 'governance')
  const governance = useData<{ data: Governance }>(tiles.length ? governanceKey() : null, tiles.length ? governanceUrl() : null)
  usePoll(tiles.length ? governanceKey() : null, governanceUrl(), tiles[0]?.poll ?? dashboard.poll)
  const lists = dashboard.resource_lists ?? []
  const empty = !dashboard.items.length && !lists.length
  const [refreshing, setRefreshing] = useState(false)
  const refresh = () => {
    setRefreshing(true)
    const resources = new Set(lists.map((list) => list.resource))
    void Promise.all([
      invalidate({ kind: 'item' }, { progress: true }),
      invalidate({ kind: 'governance' }, { progress: true }),
      ...[...resources].map((resource) => invalidate({ kind: 'list', resource }, { progress: true })),
    ]).finally(() => setRefreshing(false))
  }
  return (
    <>
      <PageHeader
        title={dashboardTitle(manifest)}
        actions={!empty && <Button variant="outline" size="sm" aria-label={t('page.refresh_dashboard')} disabled={refreshing} onClick={refresh}><RefreshCw />{t('page.refresh')}</Button>}
      />
      <BoardFilterBar filters={dashboard.filters ?? NO_FILTERS} values={filters.values} onChange={filters.set} />
      {empty ? (
        <Card><EmptyState icon={<LayoutDashboard />} title={t('page.dashboard_empty')} description={t('page.dashboard_empty_help')} /></Card>
      ) : (
        <>
        <div id={boardId}>
        <Board max={dashboard.columns} flow={dashboard.flow} label={dashboardTitle(manifest)}>
          {items.map((item) => (
            <Slot key={item.id} id={item.id} span={item.span} rows={item.rows} label={titleOf(item)} stats={item.stats} pair={item.kind === 'governance' && (item.tile === 'agent_actions' || item.tile === 'refused')}>
              {item.kind === 'governance'
                ? tileOf(item, governance.data?.data ?? null, governance.pending, governance.error && !governance.data ? governance.error.message : null, governance.stale)
                : <ItemSlotCard item={item} values={filters.values} bound={datesBound(item, dashboard.filters ?? NO_FILTERS)} />}
            </Slot>
          ))}
        </Board>
        </div>
        <ResourceLists manifest={manifest} lists={lists} />
        {hidden > 0 && (
          <div className="mt-3 flex justify-center">
            <Button variant="outline" size="sm" data-insights aria-expanded={open} aria-controls={boardId} onClick={toggle}>
              {open ? <ChevronUp /> : <ChevronDown />}
              {open ? t('list.insights_hide') : t('list.insights_more', { count: hidden })}
            </Button>
          </div>
        )}
        </>
      )}
    </>
  )
}
