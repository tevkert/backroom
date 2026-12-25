import { createColumnHelper, rowSelectionFeature, tableFeatures, useTable } from '@tanstack/react-table'
import type { RowSelectionState } from '@tanstack/react-table'
import {
  ArrowDown, ArrowUp, ChevronsUpDown, Download, ExternalLink, Eye, Inbox, Link2, MoreHorizontal, Pencil, Plus, Search, Trash2, VenetianMask, Zap,
} from 'lucide-react'
import { type ComponentType, Fragment, type MouseEvent, type ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { ApiError, api, bootstrap, withIdentity } from '../api/client'
import type { ActionSchema, CountResult, JsonSchema, Page, ResourceField, ResourceSchema, Row, TargetQuery, ViewSummary } from '../api/types'
import { ColumnTip, columnTip } from '../components/ColumnTip'
import { type ColumnChoice, ColumnsMenu, readColumns, writeColumns } from '../components/ColumnsMenu'
import { columnGrowth, defaultColumns, fieldsFor, listedColumns, relationHref as relationTo, viaHref } from '../lib/columns'
import { type ViewCounts, ViewTabs } from '../components/ViewTabs'
import { COUNT_FRESH_MS, currentGeneration, gate, identityChangeCount, knownRowCount, prefetch, prefetchUnlessFresh, rememberRowCount, rowCount, serialize, staleClass, staleLook, startWrite, useData, useGeneration, writeLanded } from '../lib/data'
import { byCursor } from '../lib/listPaging'
import { continuationsVersion, record, subscribeContinuations } from '../lib/cursors'
import { type Key, listKey, listUrl, metricsKey, metricsUrl, queryOfKey } from '../lib/keys'
import { ImportSheet } from './lazy'
import { ActionModal, placedIn, type RunEnd } from '../components/ActionModal'
import { TrashToggle } from '../components/TrashToggle'
import { MetricCards, stripDrawsChart } from '../components/MetricCard'
import { FilterBar } from '../components/FilterBar'
import { Pager } from '../components/Pager'
import { useConfirm, useToast } from '../components/feedback'
import { useViewAs } from '../components/Impersonation'
import { PageHeader } from '../components/Shell'
import { Chips, LinkIcon, linkItems, numeric, Value } from '../components/Value'
import { Badge, Button, buttonVariants, Card, Checkbox, DropdownMenu, EmptyPlaceholder, EmptyState, Input, ListError, type MenuItem, Pending, Select, Skeleton, StaleStatus, Tabs } from '../components/ui'
import { editableOnIndex, InlineEdit, useInlineEdits } from '../components/InlineEdit'
import { runsOnClick, useInstant } from '../lib/instant'
import { ListProgress } from '../components/ListProgress'
import { GroupMenu, GroupRow, groupLabel, ToneMark, TotalsFoot } from '../components/ListShape'
import { TabPanel, useTabSettled } from '../components/TabPanel'
import { useBottomInset, useMedia, useScrollEdges, useTyped } from '../lib/hooks'
import { type ListState, filterSearch, listSearch, parseListState } from '../lib/listState'
import { actionIcon } from '../lib/icons'
import { cn, compactCount, display, formatCount, optionsOf } from '../lib/utils'
import { Link, navigate, useQuery } from '../router'
import { labelOf, pluralOf, newRecordTitle } from '../i18n/manifest'
import { appText, serverText, t } from '../i18n'
import { scope, target } from '../lib/landmarks'
import { exploring as explored, keepExplore } from './exploreQuery'
import { explore } from './lazy'
import { gateWith } from '../lib/split'
import { preloadCharts } from '../components/charts/LazyChart'
import { moved, REORDER_ITEM, useReorder } from '../forms/Reorder'
import { apiPath, spaPath } from '../api/paths'
import { displayBody, useDisplays } from '../extensions/display'
import { type IndexScreenEntry, IndexScreenHost, movable, readScreenChoice, ScreenToggle, useScreenChoice } from '../extensions/screens'
import { requestTags, useBroken } from '../extensions/registry'
import { keyIsTaken } from '../extensions/focus'

/** The Explore tab's screen: a part of the bundle loaded when the tab first opens. */
const Explore = explore.Component

const features = tableFeatures({ rowSelectionFeature })
const helper = createColumnHelper<typeof features, Row>()

/** The drag handle's column, in rem, and the padding its header and cells share. */
const REORDER_REM = 2.25
const REORDER_CELL = 'pr-0 pl-2'
/** The checkbox column, in rem, and the padding its header and cells share: the select-all box sits right above the row boxes. */
const SELECT_REM = 2.5
const SELECT_CELL = 'pr-0 pl-4'
/** The first field's left padding when no handle or checkbox comes before it: the card's own inset. */
const EDGE_CELL = 'pl-4'
/** What the select-all header reads of the table. */
type SelectAll = {
  getIsAllPageRowsSelected: () => boolean
  getToggleAllPageRowsSelectedHandler: () => (event: unknown) => void
  getRowModel: () => { rows: { id: string; getIsSelected: () => boolean; toggleSelected: (value?: boolean) => void }[] }
}

/** A run on the page: its position and its key. */
function runId(group: { from: number; key: unknown }): string {
  return `${group.from}\u001f${JSON.stringify(group.key)}`
}

/** The page's rows a person can see: not in a collapsed group (by position on the page). */
function visibleRows(table: SelectAll, hidden: ReadonlySet<number>) {
  return table.getRowModel().rows.filter((_, index) => !hidden.has(index))
}

/** Whether every row a person can see is selected (the select-all box's state). */
function allVisibleSelected(table: SelectAll, hidden: ReadonlySet<number>): boolean {
  if (!hidden.size) return table.getIsAllPageRowsSelected()
  const rows = visibleRows(table, hidden)
  return rows.length > 0 && rows.every((row) => row.getIsSelected())
}

/** Selects every row on the page, or clears them; rows in a collapsed group are left as they are. */
function togglePage(table: SelectAll, hidden: ReadonlySet<number>, event?: unknown) {
  if (!hidden.size) return table.getToggleAllPageRowsSelectedHandler()(event)
  const rows = visibleRows(table, hidden)
  const all = rows.every((row) => row.getIsSelected())
  for (const row of rows) row.toggleSelected(!all)
}
const emptyRows: Row[] = []
const webBase = bootstrap.webPath === '/' ? '' : bootstrap.webPath

/** Whether a click landed on something that handles it itself (links, buttons, inputs, menus). */
function interactive(event: MouseEvent): boolean {
  return Boolean((event.target as HTMLElement).closest('a, button, input, label, select, [role="menu"]'))
}

/**
 * A count-like value loaded after the rows, through the one cache: a stored value younger
 * than `COUNT_FRESH_MS` is reused; otherwise it shows dimmed while the request runs (a dynamic-scope
 * resource always refetches first). A request for a key nobody reads any more is aborted.
 *
 * A new query keeps the previous query's value (`previous`), dimmed, until its own arrives: a count
 * that blanked on every page, sort or filter change would blink in the header and the footer.
 */
function useDeferred<T>(kind: 'count' | 'views', slug: string, key: string | null, dynamic: boolean): { value: T | null; stale: boolean; previous: boolean } {
  const path = apiPath.collection(slug, kind === 'count' ? 'count' : 'views', key ?? '')
  const state = useData<T>(key === null ? null : [kind, slug, key], key === null ? null : path, { freshFor: dynamic ? 0 : COUNT_FRESH_MS, abortOnLeave: true, keepPrevious: true })
  return { value: state.data, stale: state.stale, previous: state.previous }
}

/** Tells the List | Explore panel when the list has rows (or its error) to show. */
function ListSettled({ settled }: { settled: boolean }) {
  useTabSettled(settled)
  return null
}

/**
 * The list's API query for `state`: the query builder plus `fields=` and `count=false`; each row's
 * offered actions when the resource has its own row actions (`with=row_actions`; a trashed row's
 * built-ins come without asking); and each row's version when
 * a row sends it back (an instant row action's `expected_versions`, a cell edit's `If-Match`). The
 * route preload and the page both build it here, so they share one request.
 */
function listQuery(resource: ResourceSchema, state: ListState, fields: string | null | undefined, moves: boolean): string {
  const params = new URLSearchParams(listSearch(state).slice(1))
  if (fields) params.set('fields', fields)
  params.set('count', 'false')
  if (resource.actions.some((candidate) => !candidate.builtin && placedIn(candidate, 'row', state.view))) params.set('with', 'row_actions')
  // A screen's move sends the version its row was drawn with.
  const sendsVersions =
    moves ||
    resource.actions.some((candidate) => candidate.instant && !candidate.builtin && placedIn(candidate, 'row', state.view)) ||
    resource.fields.some((field) => field['x-admin']?.editable_on_index)
  if (sendsVersions) params.set('versions', '1')
  return `?${params}`
}

/** The list's `fields=`: a reorderable list always reads its partition column, so a run's rows
 * are known to share one even while that column is hidden. */
function listFields(resource: ResourceSchema, columns: JsonSchema[]): string {
  return fieldsFor(resource, columns, resource.reorder?.within ? [resource.reorder.within] : [])
}

/** The index screen that may draw `state`'s rows: on a plain list, not in the trash or grouped. */
export function screenFor(resource: ResourceSchema, state: ListState): IndexScreenEntry | null {
  const screen = resource.screens?.index
  return screen && !state.trashed && !state.groupBy ? screen : null
}

/**
 * The list's columns and its one request for `state` under the column `choice`: the preload, a
 * hover, the page and a fallback to the table all read this. Outside the trash the deletion time is
 * off unless chosen (every row's is empty). Where an index screen may draw the rows, the request
 * also reads the screen's fields and, when the rows offer moves, their versions; whether the screen
 * or the table shows doesn't change it.
 */
export function listPlan(resource: ResourceSchema, state: ListState, choice: ColumnChoice | null): { listed: ResourceField[]; apiQuery: string } {
  const listed = listColumns(resource, state.trashed, choice, state.view)
  return { listed, apiQuery: planQuery(resource, state, listed) }
}

const preset = (resource: ResourceSchema, name?: string | null) => resource.views?.find((view) => view.name === name && view.list_columns?.length)
function listColumns(resource: ResourceSchema, trashed: ListState['trashed'], choice: ColumnChoice | null, view?: string | null): ResourceField[] {
  return listedColumns(resource, choice, undefined, preset(resource, view)).filter((field) => {
    const name = field['x-admin']?.name
    return trashed || name === undefined || name !== resource.soft_delete_field || Boolean(choice?.on.includes(name))
  })
}

/** The one list request for `state` over the table's `listed` columns: by cursor where it can be. */
function planQuery(resource: ResourceSchema, state: ListState, listed: ResourceField[]): string {
  return byCursor(resource, state.page, offsetQuery(resource, state, listed))
}

/** The list request for `state` by page number. */
function offsetQuery(resource: ResourceSchema, state: ListState, listed: ResourceField[]): string {
  const screen = screenFor(resource, state)
  const named = new Set(listed.map((field) => field['x-admin']?.name))
  const needs = (screen?.fields ?? []).filter((name) => !named.has(name)).flatMap((name) => resource.fields.filter((field) => field['x-admin']?.name === name))
  return listQuery(resource, state, listFields(resource, [...listed, ...needs]), Boolean(screen) && movable(resource, 'row', state.view).length > 0)
}

/** The list request for a URL query, shared by the route preload and the page. */
export function listRequest(resource: ResourceSchema, search: string, actorId: string): { key: Key; url: string; apiQuery: string } {
  const named = new Set((resource.filters ?? []).map((filter) => filter.name))
  const state = parseListState(search, named)
  const { apiQuery } = listPlan(resource, state, readColumns(actorId, resource.slug, preset(resource, state.view)?.name))
  return { key: listKey(resource.slug, apiQuery), url: listUrl(resource.slug, apiQuery), apiQuery }
}

/**
 * The list's count key for `state` over the table's `listed` columns: the rows' filters, plus
 * `with=summaries` when a listed column totals; `null` when the resource counts nothing.
 */
function countKeyOf(resource: ResourceSchema, state: ListState, listed: ResourceField[]): string | null {
  if (resource.totals?.mode === 'off') return null
  const rowsQuery = filterSearch(state)
  return listed.some((field) => field['x-admin']?.summary) ? `${rowsQuery || '?'}${rowsQuery ? '&' : ''}with=summaries` : rowsQuery
}

/** The view tabs' counts key for `state`: its filters without its own view (`null` without tabs). */
const viewsKeyOf = (resource: ResourceSchema, state: ListState): string | null => ((resource.views ?? []).length ? filterSearch({ ...state, view: null }) : null)

/**
 * The list route's preload: its gate is the list request. A navigation also loads the index
 * screen's module beside it, unless this person chose the table; a hover loads no module.
 *
 * A navigation also starts the page's other reads (the metric strip, the view tabs' counts and the
 * count) beside the rows, each under the key and freshness rule the page reads it with, so they
 * run in parallel with the rows instead of after them. Only the rows gate the navigation: a slow
 * count or metric never holds the list back.
 */
export function preloadList(resource: ResourceSchema, search: string, actorId: string, navigationId: number, { navigation = true }: { navigation?: boolean } = {}) {
  // The Explore tab reads no rows: its gate is its screen's code.
  if (resource.abilities.explore && explored(search)) return navigation ? gateWith(null, explore) : null
  const state = parseListState(search, new Set((resource.filters ?? []).map((filter) => filter.name)))
  if (navigation) {
    const screen = screenFor(resource, state)
    if (screen && readScreenChoice(actorId, resource.slug, 'index') === 'custom') requestTags([screen.tag])
  }
  const { key, url } = listRequest(resource, search, actorId)
  // Abortable as the page's own read is: a search typed past before its first reply is cancelled.
  const rows = gate(key, url, navigationId, { abortable: true })
  if (navigation) {
    const freshFor = resource.scope_dynamic ? 0 : COUNT_FRESH_MS
    const metrics = resource.metrics ?? []
    // A chart the strip shows at once loads its code beside the data; a strip of figures loads none.
    if (stripDrawsChart(resource)) preloadCharts()
    if (metrics.length) {
      const strip = metrics.some((summary) => summary.sync) ? filterSearch(state).slice(1) : ''
      void prefetch(metricsKey(resource.slug, strip), metricsUrl(resource.slug, strip), navigationId)
    }
    const viewsKey = viewsKeyOf(resource, state)
    if (viewsKey !== null) void prefetchUnlessFresh(['views', resource.slug, viewsKey], apiPath.collection(resource.slug, 'views', viewsKey), navigationId, freshFor)
    const countKey = countKeyOf(resource, state, listPlan(resource, state, readColumns(actorId, resource.slug, preset(resource, state.view)?.name)).listed)
    if (countKey !== null) void prefetchUnlessFresh(['count', resource.slug, countKey], apiPath.collection(resource.slug, 'count', countKey), navigationId, freshFor)
  }
  return rows
}

/**
 * A column's narrowest width by its type, in rem: wide enough that its usual value (a number, a
 * bar and its figure, a badge, a date) shows whole, and its header too. The table is
 * `table-layout: fixed`: each column gets its minimum plus a share of the room past them all (text
 * grows, figures barely), so every column is where it'll stay before any row arrives: real rows
 * never move the headers (no layout shift). A list of the default columns that doesn't fit its
 * card leaves out its least important ones; below the sum of the rest it scrolls sideways inside
 * its card, before any figure would be cut; only long text truncates.
 */
function columnMin(field: ResourceField | undefined, title: boolean): number {
  const label = field?.title ?? ''
  // The header (its label at 12 px, the sort icon after it and the cell's padding) never runs into
  // the next one and never loses its icon: a plain count is often narrower than its header
  // ("Quantity" over "3"), so the header is what sizes it, in whatever language it's in.
  // A display element's declared width stands for its type's: only the app knows how wide its
  // element wants to be.
  const declared = title ? undefined : field?.['x-admin']?.display_element?.min_width
  const tipRem = field && columnTip(field) ? 1.75 : 0
  return Math.max(labelRem(label) + 3.1 + tipRem, declared ?? typeMin(field, title))
}

/**
 * About how wide `label` is at the header's 12 px medium weight, in rem, from the shapes of its
 * letters: narrow ones (i, l, t, punctuation), wide ones (m, w, capitals, Cyrillic ш, ж, ы) and the
 * rest. It errs a little wide, so a header is never cut by a letter.
 */
export function labelRem(label: string): number {
  let px = 0
  for (const char of label) {
    if (/[ilj.,:;'!|]/.test(char)) px += 3.2
    else if (/[ tfrI()\-/]/.test(char)) px += 4.4
    else if (/[mwMWшщжыюШЩЖЫЮ]/.test(char)) px += 9.6
    else if (char !== char.toLowerCase()) px += 8.2
    else px += 6.9
  }
  return px / 16
}

function typeMin(field: JsonSchema | undefined, title: boolean): number {
  const admin = field?.['x-admin']
  // A title written as a code (an order number) is short; a name needs room for a few words.
  if (title) return admin?.display?.type === 'code' || numeric(field) ? 6.5 : 9
  const kind = admin?.kind
  const display = admin?.display?.type
  if (display === 'progress') return 9.5
  if (display === 'image_url') return 4.5
  if (display === 'currency') return 7
  if (display === 'bytes' || display === 'compact') return 5.5
  // A value with named choices (an enum, or a number with `.choices(..)`) shows a name, not a figure.
  // A badge is as wide as its longest choice (its dot, padding and the cell's), when the choices are
  // known; edited in its cell, it also holds the control's border, its menu arrow and a little air
  // past the name. A boolean's labels name its two values too, but it has its own width below.
  const named = optionsOf(field)
  if (display === 'badge' || kind === 'enum' || Boolean(field?.enum) || (named.length > 0 && !isBoolean(field))) {
    const labels = named.map((option) => labelRem(option.label))
    const control = admin?.editable_on_index ? 2 : 0
    return (labels.length ? Math.min(10.5, Math.max(4.5, Math.max(...labels) + 3.3)) : 7.5) + control
  }
  if (numeric(field)) return kind === 'decimal' || kind === 'float' ? 6 : 4.5
  // A boolean with `.labels(..)` shows words, not an icon.
  if (isBoolean(field)) return field?.oneOf ? 7.5 : 4.5
  // A moment reads as relative time in a list ("3 days ago"), which fits where a full date wouldn't.
  if (display === 'relative' || kind === 'timestamp' || field?.format === 'date-time') return 7
  if (kind === 'date_time') return 9.5
  if (kind === 'date' || field?.format === 'date') return 7.5
  if (display === 'email' || display === 'url') return 9
  // A line of tags: one whole chip and its "+N".
  if (admin?.relation_kind === 'many') return 8
  return 8
}

/**
 * How much a column matters when room is short: the lowest go first when a list doesn't fit its
 * card (beside the table), and a phone's card shows the highest three. Money and state lead; an
 * image, a flag or a link to elsewhere go first.
 */
function columnPriority(field: JsonSchema | undefined, title: boolean): number {
  if (title) return 100
  const admin = field?.['x-admin']
  const kind = admin?.kind
  const display = admin?.display?.type
  if (display === 'currency') return 90
  if (display === 'badge' || kind === 'enum' || Boolean(field?.enum)) return 80
  if (display === 'progress') return 70
  if (admin?.relation || admin?.via) return 60
  if (kind === 'decimal' || kind === 'float' || display === 'bytes' || display === 'compact') return 55
  if (kind === 'timestamp' || kind === 'date_time' || kind === 'date' || field?.format === 'date-time' || field?.format === 'date' || display === 'relative') return 50
  if (numeric(field)) return 45
  if (display === 'email' || display === 'url') return 30
  if (isBoolean(field)) return field?.oneOf ? 40 : 20
  if (display === 'image_url' || kind === 'file') return 10
  return 40
}

/**
 * The width a column needs to read well when deciding what fits: its minimum, except that text
 * beside the title (a related record's name, free text) asks for enough to show a few words, so a
 * list would rather set aside a less important column than cut every product name short. The
 * title keeps its minimum here: it never steps aside, it takes the most of the spare width anyway,
 * and on a narrow card the money and the state matter more than a wider title.
 */
function columnWant(field: ResourceField, title: boolean): number {
  const min = columnMin(field, title)
  // A line of tags already reads at its minimum (one whole chip and "+N").
  const tags = field['x-admin']?.relation_kind === 'many'
  return !title && !tags && columnGrowth(field, false) >= 1 ? Math.max(min, 10) : min
}

/** The columns kept, lowest priority (then rightmost) dropped first, until what they need fits `room` rem. */
function fitColumns(fields: ResourceField[], isTitle: (field: JsonSchema) => boolean, room: number): ResourceField[] {
  const kept = [...fields]
  let total = kept.reduce((sum, field) => sum + columnWant(field, isTitle(field)), 0)
  while (total > room && kept.length > 2) {
    let drop = -1
    kept.forEach((field, index) => {
      if (isTitle(field)) return
      if (drop === -1 || columnPriority(field, false) <= columnPriority(kept[drop], false)) drop = index
    })
    if (drop === -1) break
    total -= columnWant(kept[drop], false)
    kept.splice(drop, 1)
  }
  return kept
}

type Look = NonNullable<ResourceSchema['row_button_look']>

const noPlaces: RowPlace[] = []

/** One item a row button's place may show: an action, a record link, `@edit` or `@view`. */
interface RowItem {
  item: string
  action?: ActionSchema
  label: string
  icon?: ComponentType<{ className?: string }>
}

/** One place of a row's own buttons (`row_buttons`): its items, of which a row shows the first that
 * applies, and its width in rem (its widest item's), the same on every row. */
interface RowPlace {
  key: string
  items: RowItem[]
  rem: number
}

/** How wide an item's button is, in rem, as `look` draws it. */
function buttonRem(item: RowItem, look: Look): number {
  // The button's 13 px label (`labelRem` measures 12 px and runs up to 8% short of Inter's medium
  // weight on real labels, more in Cyrillic), its padding and border (1.375rem), and a little room.
  const text = Math.ceil(((labelRem(item.label) * 13 * 1.08) / 12 + 1.75) * 4) / 4
  if (!item.icon || look === 'text') return text
  // An icon alone is a square button; before a label it adds its width and the gap.
  return look === 'icon' ? 2 : text + 1.25
}

/** The resource's row button places as this list shows them: none in Deleted (built-ins only there). */
function rowPlacesOf(resource: ResourceSchema, deleted: boolean, view?: string | null): RowPlace[] {
  if (deleted) return []
  const look = resource.row_button_look ?? 'text'
  return (resource.row_buttons ?? []).map((names) => {
    const items = names.map((item): RowItem => {
      const candidate = resource.actions.find((each) => each.name === item && !each.builtin && placedIn(each, 'row', view))
      const link = candidate ? undefined : resource.record_links?.find((each) => each.name === item)
      if (item === '@edit') return { item, label: t('list.edit'), icon: Pencil }
      if (item === '@view') return { item, label: t('list.view'), icon: Eye }
      return { item, action: candidate, label: candidate?.label ?? link?.label ?? item, icon: candidate ? actionIcon(candidate.icon) : link ? Link2 : undefined }
    })
    return { key: names.join('\u001f'), items, rem: Math.max(0, ...items.map((each) => buttonRem(each, look))) }
  })
}

/** Menu items without a separator first, last or after another. */
function tidy(items: (MenuItem | 'separator')[]): (MenuItem | 'separator')[] {
  const kept: (MenuItem | 'separator')[] = []
  for (const item of items) {
    if (item === 'separator' && (kept.length === 0 || kept.at(-1) === 'separator')) continue
    kept.push(item)
  }
  if (kept.at(-1) === 'separator') kept.pop()
  return kept
}

/** Whether the field is a boolean (nullable or not). */
function isBoolean(field: JsonSchema | undefined): boolean {
  const type = field?.type
  // A nullable flag is `["boolean", "null"]`; a raw JSON value lists every type, booleans among them,
  // and isn't a flag (it would size and rank as a tick).
  return field?.['x-admin']?.kind === 'bool' || type === 'boolean' || (Array.isArray(type) && type.includes('boolean') && type.every((one) => one === 'boolean' || one === 'null'))
}

/** A placeholder bar sized by the column's type: numbers right-aligned, badges as pills. */
function PlaceholderCell({ field, title }: { field: JsonSchema | undefined; title: boolean }) {
  const kind = field?.['x-admin']?.kind
  const badge = field?.['x-admin']?.display?.type === 'badge' || kind === 'enum' || Boolean(field?.enum)
  if (title) return <Skeleton className="h-4 w-[55%]" />
  if (numeric(field)) return <Skeleton className="ml-auto h-4 w-16" />
  if (badge) return <Skeleton className="h-5 w-20 rounded-full" />
  if (isBoolean(field)) return field?.oneOf ? <Skeleton className="h-4 w-16" /> : <Skeleton className="size-4" />
  if (kind === 'timestamp' || kind === 'date' || kind === 'date_time' || field?.format === 'date-time' || field?.format === 'date') return <Skeleton className="h-4 w-24" />
  return <Skeleton className="h-4 w-28" />
}

export function ResourceIndex({ resource, resources, actorId = '', impersonating = false, readOnlySession = false }: {
  resource: ResourceSchema
  resources: ResourceSchema[]
  actorId?: string
  impersonating?: boolean
  /** Viewing the panel as someone, read-only: no cell edits in place (every write is refused). */
  readOnlySession?: boolean
}) {
  const query = useQuery()
  const named = useMemo(() => new Set((resource.filters ?? []).map((filter) => filter.name)), [resource])
  const state = useMemo(() => parseListState(query, named), [query, named])
  const base = spaPath.list(resource.slug)
  // The Explore tab: an aggregate of the rows this list selects, in place of the rows.
  const ability = resource.abilities.explore ?? null
  const exploring = ability !== null && explored(query)
  const go = useCallback(
    (next: Partial<ListState>, { replace = false } = {}) => {
      const search = listSearch({ ...state, page: 1, ...next })
      navigate(base + (exploring ? keepExplore(search, query) : search), { replace })
    },
    [base, state, exploring, query],
  )
  // The index screen draws a plain list's rows unless the person chose the table, or it gave way
  // in this data generation (a fallback is never remembered).
  const declared = resource.screens?.index ?? null
  const eligible = exploring ? null : screenFor(resource, state)
  const [screenChoice, chooseScreen] = useScreenChoice(actorId, resource.slug, 'index')
  const generation = useGeneration()
  const [fellBack, setFellBack] = useState<number | null>(null)
  const screenBroken = useBroken(declared?.tag)
  const screenShown = Boolean(eligible && screenChoice === 'custom' && fellBack !== generation && !screenBroken)
  const [searchInput, search, setSearchInput, resetSearch] = useTyped(state.q)
  // The Explore tab's answer to Enter in the search (it reads its aggregate, not the rows).
  const exploreEnter = useRef<((changed: boolean, nextList: string) => void) | null>(null)
  useEffect(() => {
    if (search !== state.q) go({ q: search }, { replace: true })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [search])
  useEffect(() => {
    if (state.q !== search) resetSearch(state.q)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.q])

  const titleField = resource.title_field ?? null
  const defaults = preset(resource, state.view)
  const choiceKey = JSON.stringify([actorId, resource.slug, defaults?.name])
  const [choice, setChoice] = useState<ColumnChoice | null>(() => readColumns(actorId, resource.slug, defaults?.name))
  const choiceFor = useRef(choiceKey)
  if (choiceFor.current !== choiceKey) {
    choiceFor.current = choiceKey
    setChoice(readColumns(actorId, resource.slug, defaults?.name))
  }
  const choose = (next: ColumnChoice | null) => {
    setChoice(next)
    writeColumns(actorId, resource.slug, next, defaults?.name)
  }
  const allColumns = useMemo(() => defaultColumns(resource, defaults), [resource, defaults])
  // The index and the related lists choose columns the same way (`lib/columns`).
  // Outside the trash every row's deletion time is empty, so that column is off by default there
  // and on in the list of deleted records; a viewer who turns it on in Columns keeps it.
  const deletionOff = useCallback(
    (name: string | undefined) => !state.trashed && name !== undefined && name === resource.soft_delete_field,
    [state.trashed, resource.soft_delete_field],
  )
  const listed = useMemo(() => listColumns(resource, state.trashed, choice, state.view), [resource, state.trashed, choice, state.view])
  // The row's own buttons, in declared places (none in Deleted), each place as wide as its widest
  // item on every row: a row none of its items apply to leaves it empty, so the others stay put.
  // Below `40rem` they lead the row's menu instead.
  const wide = useMedia('(min-width: 40rem)', true)
  // A pointer that hovers can find buttons that wait for it; a touch screen can't.
  const canHover = useMedia('(hover: hover)', true)
  const places = useMemo(() => rowPlacesOf(resource, state.trashed === 'only', state.view), [resource, state.trashed, state.view])
  const buttonLook: Look = resource.row_button_look ?? 'text'
  // The room beside the table, in rem, while it is a table (a phone shows each row as a card).
  const [room, setRoom] = useState(Infinity)
  const isTitle = useCallback((field: JsonSchema) => {
    const name = field['x-admin']?.name
    return name === titleField || (!titleField && name === resource.id_field)
  }, [titleField, resource.id_field])
  const toggleable = allColumns
    .filter(({ field }) => field['x-admin']?.name !== titleField)
    .map(({ field, shown }) => ({ name: field['x-admin']!.name!, label: field.title, shownByDefault: shown && !deletionOff(field['x-admin']?.name) }))
  // `fields=` only names manifest (readable) fields: the visible columns, the key, and the title.
  useSyncExternalStore(subscribeContinuations, continuationsVersion)
  const offset = offsetQuery(resource, state, listed)
  const apiQuery = byCursor(resource, state.page, offset)
  // The rows through the one cache: a new query shows the previous rows frozen and dimmed.
  // A change made inside the card loads with the card's own hairline (`ListProgress`), not the
  // page-wide bar, which is for navigations.
  // A query nobody reads any more (a search typed past) is aborted, not left to finish.
  const list = useData<Page>(exploring ? null : listKey(resource.slug, apiQuery), exploring ? null : listUrl(resource.slug, apiQuery), { keepPrevious: true, abortOnLeave: true })
  const result = list.data
  const frozen = list.previous
  // The previous rows, kept while the next query loads; a query that failed is no longer loading
  // (its error shows over them), so nothing says it is.
  const waiting = frozen && !list.error
  // Each query the list moves to is a new turn, even one it held before: a screen's move kept
  // from an earlier visit to the same query is stale, whatever the row's version.
  const turn = useRef({ query: apiQuery, count: 0 })
  if (turn.current.query !== apiQuery) turn.current = { query: apiQuery, count: turn.current.count + 1 }
  const queryTurn = String(turn.current.count)
  // The turn and list state the rows on screen were read under: the current ones, or while the
  // next query loads, the last ones shown. A screen never draws rows read for the trash or a
  // grouping: they lack its fields and versions.
  const shownRead = useRef<{ turn: string; state: ListState } | null>(null)
  if (result && !frozen) shownRead.current = { turn: queryTurn, state }
  const shownTurn = frozen ? (shownRead.current?.turn ?? queryTurn) : queryTurn
  const rowsFit = !frozen || Boolean(shownRead.current && screenFor(resource, shownRead.current.state))
  // The state the shown rows were asked with: while the next query loads, what sits beside them
  // (the empty state's words, the busy sort header) describes them, not the URL's next query.
  const shownState = useMemo(() => (list.dataKey ? parseListState(queryOfKey(list.dataKey), named) : state), [list.dataKey, named, state])
  const error = (() => {
    const reason = list.error
    if (!reason) return null
    const fields = reason instanceof ApiError ? Object.values(reason.body.fields ?? {}).flat() : []
    return fields.length ? fields.join(' ') : reason.message
  })()
  useEffect(() => {
    // A grouped page's header rows count too, so its loading skeleton keeps its height.
    if (result && !frozen) rememberRowCount(listKey(resource.slug, apiQuery), result.data.length + (result.groups?.items.length ?? 0), ['list', resource.slug])
    // Only the reply shown for the current query says where its next page starts.
    if (result && !frozen && resource.paging === 'cursor' && list.dataKey === serialize(listKey(resource.slug, apiQuery))) {
      record(listKey(resource.slug, offset), listKey(resource.slug, offsetQuery(resource, { ...state, page: state.page + 1 }, listed)), result.next_cursor, currentGeneration(), identityChangeCount())
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [result, frozen])
  const [selection, setSelection] = useState<RowSelectionState>({})
  const [action, setAction] = useState<{ schema: ActionSchema; targets: string[]; query?: TargetQuery; release?: (end: RunEnd) => void } | null>(null)
  // "Select all matching": the list query it was chosen on; any other query clears it.
  const [matchingOn, setMatchingOn] = useState<string | null>(null)
  const confirm = useConfirm()
  const toast = useToast()
  const searchBox = useRef<HTMLInputElement>(null)
  // The footer sticks to the bottom of the screen, except on a phone, where each row is a card.
  const footer = useRef<HTMLDivElement>(null)
  useBottomInset(footer, useMedia('(min-width: 40rem)', true) && !exploring && Boolean(list.data))
  // The list scrolls sideways inside its card when it is wider than the card. Only a list that fits
  // lets its header row stick below the shell (a sideways scroller would hold the sticky header).
  const scroller = useRef<HTMLDivElement>(null)
  const sheet = useRef<HTMLTableElement>(null)
  const [scrolls, setScrolls] = useState(false)
  const edges = useScrollEdges(scroller, sheet)
  useLayoutEffect(() => {
    const box = scroller.current
    const inner = sheet.current
    if (!box || !inner) return
    const measure = () => {
      setScrolls(inner.offsetWidth > box.clientWidth + 1)
      // Below `sm` each row is a card: nothing needs to fit beside anything.
      const rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16
      const table = window.matchMedia?.('(min-width: 40rem)').matches ?? true
      setRoom(box.clientWidth > 0 && table ? Math.floor((box.clientWidth / rem) * 4) / 4 : Infinity)
    }
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(box)
    observer.observe(inner)
    return () => observer.disconnect()
    // The table mounts again when Explore or the screen gives way to it.
  }, [exploring, screenShown])

  const can = resource.capabilities
  const abilities = resource.abilities
  const perPageOptions = resource.per_page_options?.length ? resource.per_page_options : [25, 50, 100]
  const dynamic = Boolean(resource.scope_dynamic)
  // The count also totals the listed columns that declare a summary (one request, one key).
  const summarizing = listed.some((field) => field['x-admin']?.summary)
  const countKey = exploring ? null : countKeyOf(resource, state, listed)
  const counted = useDeferred<CountResult>('count', resource.slug, countKey, dynamic)
  const views: ViewSummary[] = resource.views ?? []
  // The tabs count under the current chips and search (and the Deleted list), so a tab never
  // promises rows its list then says aren't there. Its own view, the sort and the page are left
  // out: switching tabs or pages doesn't ask again.
  const viewsKey = viewsKeyOf(resource, state)
  const viewData = useDeferred<{ data: { name: string; count: number | null; exact: boolean }[] }>('views', resource.slug, viewsKey, dynamic)
  const viewCounts: ViewCounts | null = viewData.value
    ? { counts: Object.fromEntries(viewData.value.data.map((entry) => [entry.name, entry])), look: staleClass(viewData) }
    : null
  const searchable = can.searchable && resource.fields.some((field) => field['x-admin']?.searchable)
  const filtering = state.q !== '' || state.conditions.length > 0 || Boolean(state.view)
  const sort = state.sort ?? resource.default_sort ?? null

  // A new query starts with nothing selected, and so does a switch between the screen and the table.
  useEffect(() => {
    setSelection({})
    setMatchingOn(null)
  }, [apiQuery, screenShown])

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.metaKey || event.ctrlKey || event.altKey || keyIsTaken(event, '[role=dialog]')) return
      if (event.key === '/' && searchBox.current) {
        event.preventDefault()
        searchBox.current.focus()
      } else if (event.key === 'c' && abilities.create) {
        event.preventDefault()
        navigate(spaPath.create(resource.slug))
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [abilities.create, base])

  // The Deleted view lists trashed records (muted, opened with `?trashed=1`) and offers only
  // the built-in Restore / Delete permanently; the live view never offers them.
  const deletedView = state.trashed === 'only'
  // The Deleted view is offered wherever the server lists the trash for this actor: reading the
  // trash doesn't depend on being offered Restore or Delete permanently, whose own buttons follow
  // the actions.
  const trashListed = Boolean(resource.list_query?.trashed?.enum.includes('only'))
  // A row is trashed by the result it came from, never by the URL: while a switch between All and
  // Deleted loads, the frozen rows keep their own links and look (the `trashed` sidecar, or the
  // shown result's own `trashed=only` query). Both are kept by value, so a refetch with the same
  // answer doesn't rebuild the columns (and remount their header).
  const shownDeleted = list.dataKey ? /[?&]trashed=only(&|$)/.test(list.dataKey) : deletedView
  const trashedList = (result?.trashed ?? []).map((key) => String(key)).join('\u0000')
  const trashedRows = useMemo(() => new Set(trashedList ? trashedList.split('\u0000') : []), [trashedList])
  const rowTrashed = useCallback((id: string) => shownDeleted || trashedRows.has(id), [shownDeleted, trashedRows])
  const recordPath = useCallback(
    (row: Row) => {
      const id = String(row[resource.id_field])
      return spaPath.record(resource.slug, id, rowTrashed(id) ? '?trashed=1' : '')
    },
    [resource.slug, resource.id_field, rowTrashed],
  )
  const labels = result?.labels
  const links = result?.links
  // By row key, the many fields the server cut at `max_items`.
  const truncated = result?.truncated
  const relationHref = useCallback(
    (field: JsonSchema, value: unknown) => relationTo(field, value, resources),
    [resources],
  )

  const remove = useCallback(
    async (row: Row) => {
      const id = String(row[resource.id_field])
      const soft = Boolean(abilities.soft_delete)
      const restorable = resource.actions.some((candidate) => candidate.name === '@restore')
      const { confirmed } = await confirm(
        soft
          ? {
              title: t('list.trash_title', { label: labelOf(resource, true), id }),
              description: restorable ? t('list.trash_restorable') : t('list.trash_kept'),
              confirmLabel: t('list.move_to_trash'),
              destructive: true,
            }
          : {
              title: t('list.delete_title', { label: labelOf(resource, true), id }),
              description: t('list.delete_description'),
              confirmLabel: t('list.delete'),
              destructive: true,
            },
      )
      if (!confirmed) return
      // The reply's toast belongs to the session it was sent under. It carries no data, so it also
      // shows when only the person's rights changed meanwhile.
      const ticket = startWrite(`delete:${resource.slug}:${id}`)
      try {
        // The write path (`api`) refetches this resource's lists, counts and records (`afterWrite`).
        const { trashedAt } = await api.delete(apiPath.record(resource.slug, id))
        if (!writeLanded(ticket, [])) return
        // A deleted row can't stay selected (a bulk action would submit its id).
        setSelection((current) => {
          if (!(id in current)) return current
          const { [id]: _deleted, ...rest } = current
          return rest
        })
        // Undo's ticket is taken with its toast: an Undo from an older session, or one a newer
        // deletion of this record superseded, does nothing, and its late error shows nowhere.
        const undo = startWrite(`undo:${resource.slug}:${id}`)
        toast({
          tone: 'positive',
          title: soft ? t('list.moved_to_trash') : t('list.deleted_toast', { label: labelOf(resource) }),
          // Undo restores this deletion only (`if_trashed_at`, `409` once it was restored and
          // trashed again), and only when the server said this actor may restore this record.
          action: soft && trashedAt
            ? {
                label: t('list.undo'),
                onSelect: () => {
                  if (!writeLanded(undo, [])) return
                  void api
                    .post(apiPath.action(resource.slug, '@restore'), { target_ids: [id], if_trashed_at: trashedAt })
                    .catch((reason: unknown) => {
                      if (writeLanded(undo, [])) toast({ tone: 'critical', title: t('list.restore_failed'), description: (reason as Error).message })
                    })
                },
              }
            : undefined,
        })
      } catch (reason) {
        if (writeLanded(ticket, [])) toast({ tone: 'critical', title: t('list.delete_failed'), description: (reason as Error).message })
      }
    },
    [abilities.soft_delete, confirm, resource, toast],
  )

  const rowActions = useMemo(
    () => resource.actions.filter((candidate) => placedIn(candidate, 'row', state.view) && Boolean(candidate.builtin) === deletedView),
    [resource, deletedView, state.view],
  )
  // What each row offers comes from the list, checked per record (scopes differ by row): `null`
  // runs, a reason shows the action disabled with it (left out with `hide_when_refused`), and an
  // action the row doesn't name isn't offered (as when the list couldn't say).
  const perRow = result?.row_actions
  const entryOn = useCallback(
    (candidate: ActionSchema, id: string): string | null | undefined => {
      const entry = perRow?.[id]
      return entry && candidate.name in entry ? entry[candidate.name] : undefined
    },
    [perRow],
  )
  const offerOn = useCallback(
    (candidate: ActionSchema, id: string): { refusal: string | null } | null => {
      const refusal = entryOn(candidate, id)
      if (refusal === undefined || (refusal !== null && candidate.hide_when_refused)) return null
      // An app's own reason may have a translation in its catalog; the server wrote a keyed one already.
      return { refusal: refusal === null ? null : serverText(refusal) }
    },
    [entryOn],
  )
  const versions = result?.versions
  const instant = useInstant(resource.slug)
  const runInstant = instant.run
  const instantBusy = instant.busy
  const instantBusyRow = instant.busyRow
  // While a row's own run is busy, that row says the list is loading: the others don't dim for it.
  const look = instant.any && !frozen ? undefined : staleLook(list)
  // A list cell that edits its bool or small enum in place (not in trash, nor when viewing as
  // someone read-only, nor on rows frozen from the previous query). A row takes one write at a
  // time, a cell's or a one-click run's.
  const inline = useInlineEdits(resource.slug, versions, result, instant.running)
  const versionOf = inline.versionOf
  const cellWriting = inline.inFlight
  // One action on one row: an instant one runs on the click (with the version a cell write on the
  // row answered, if newer than the list's) unless a cell write holds the row, any other opens its
  // dialog.
  const runOn = useCallback(
    (candidate: ActionSchema, id: string) => {
      if (!runsOnClick(candidate)) setAction({ schema: candidate, targets: [id] })
      else if (!cellWriting(id)) void runInstant(candidate, id, versionOf(id))
    },
    [runInstant, versionOf, cellWriting],
  )
  const editable = useMemo(
    () => new Set(readOnlySession ? [] : resource.fields.filter((field) => editableOnIndex(field, Boolean(abilities.update))).map((field) => field['x-admin']!.name!)),
    [resource, abilities.update, readOnlySession],
  )
  // A row's button in its place, or nothing where it doesn't apply (refused, not offered, no link).
  // An icon alone names its button by its label, as the tooltip too; an item with no icon keeps its label.
  const rowButton = useCallback(
    (entry: RowItem, row: Row, id: string, links: (MenuItem & { name: string })[]) => {
      const alone = buttonLook === 'icon' && Boolean(entry.icon)
      const style = cn(buttonVariants({ variant: 'outline', size: 'sm' }), alone && 'w-7 px-0', '[&_svg]:size-3.5')
      const drawn = (Icon: RowItem['icon']) => (
        <>
          {buttonLook !== 'text' && Icon && <Icon aria-hidden />}
          {alone ? null : entry.label}
        </>
      )
      const face = drawn(entry.icon)
      const named = alone ? { 'aria-label': entry.label, title: entry.label } : {}
      if (entry.item === '@view') return <Link className={style} to={recordPath(row)} {...named}>{face}</Link>
      if (entry.item === '@edit') return abilities.update ? <Link className={style} to={`${recordPath(row)}/edit`} {...named}>{face}</Link> : null
      if (entry.action) {
        if (offerOn(entry.action, id)?.refusal !== null) return null
        const candidate = entry.action
        const busy = live.current.instantBusy(candidate.name, id)
        // Another run or a cell write on the row holds it too.
        const held = live.current.inline.busy(id) || live.current.instantBusyRow(id)
        return (
          <Button variant="outline" size="sm" className={cn(alone && 'w-7 px-0', '[&_svg]:size-3.5')} {...named} {...target(`action:${resource.slug}:${candidate.name}`)} aria-busy={busy || undefined} disabled={busy || held} onClick={() => live.current.runOn(candidate, id)}>
            {face}
          </Button>
        )
      }
      const link = links.find((each) => each.name === entry.item)
      if (!link) return null
      if (link.spa) return <Link className={style} to={link.spa} {...named}>{face}</Link>
      // A link that leaves the panel says so.
      return <a className={style} href={link.href} {...named} {...(link.external ? { target: '_blank', rel: 'noopener noreferrer' } : {})}>{link.external ? drawn(ExternalLink) : face}</a>
    },
    [abilities.update, recordPath, offerOn, resource.slug, buttonLook],
  )
  // A row's record links (none in Deleted).
  const rowLinks = useCallback(
    (row: Row) => (deletedView ? [] : linkItems(resource, links?.[String(row[resource.id_field])], 'row')),
    [deletedView, resource, links],
  )
  const bulkActions = resource.actions.filter((candidate) => placedIn(candidate, 'bulk', state.view) && Boolean(candidate.builtin) === deletedView)
  // Rows are selectable only where the bulk bar has something to offer them: a box that selects
  // for nothing would only invite clicks. The bar offers these actions and nothing else.
  const selectable = bulkActions.length > 0
  const standaloneActions = resource.actions.filter((candidate) => placedIn(candidate, 'index', state.view) &&
    !(candidate.name === '@import_check' && (impersonating || readOnlySession)))
  // "View as …" on the user resource's rows the actor may view the panel as.
  const viewAs = useViewAs(resource)
  const viewable = result?.impersonatable
  // What changes with a click or a reply (a run or a cell write in flight, the row versions, what
  // each row offers, its links and labels) reaches the cells through `live`: a new cell renderer
  // would remount every cell, closing an open menu and dropping the focus on the clicked control.
  // The cells render again with the page, reading it there.
  const reply = { versions, offerOn, rowButton, rowLinks, links, labels, truncated, viewable, tones: result?.tones }
  const live = useRef({ instantBusy, instantBusyRow, runOn, inline, frozen, ...reply })
  live.current = { instantBusy, instantBusyRow, runOn, inline, frozen, ...reply }
  // A header renderer with a new identity is a new component to React, which remounts the header
  // row and drops the focus on a sort button or the select-all box. So the headers are memoized
  // apart from the cells, which change with every reply, and read what changes with the query
  // (the sort, the frozen rows) from `latest` as they render.
  // The sort header last clicked: it shows busy until the rows sorted by it arrive.
  const sortClicked = useRef<string | null>(null)
  const sortLoading = waiting && shownState.sort !== state.sort
  // A collapsed group's rows, for this page view only: a new list read opens them all again. A
  // run goes by its position on the page and its key: two runs may share a key, a reader who
  // can't read the key sees the same (empty) one on every row, and a refetch after a write can
  // move another run to a collapsed run's position.
  const [collapsed, setCollapsed] = useState<{ on: string | null; runs: string[] }>({ on: null, runs: [] })
  const closed = collapsed.on === list.dataKey ? collapsed.runs : []
  const groups = result?.groups
  const hidden = new Set<number>()
  for (const group of groups?.items ?? []) {
    if (!closed.includes(runId(group))) continue
    for (let index = group.from; index < group.from + group.len; index++) hidden.add(index)
  }
  const latest = useRef({ sort, go, frozen, sortLoading, hidden, matchingOn })
  latest.current = { sort, go, frozen, sortLoading, hidden, matchingOn }
  // A reorderable list sorted by its position, ascending, outside the trash: each run (the page,
  // or a group) whose rows share one partition gets drag handles. A move shows at once, and its
  // order holds until the list read after it arrives (or the move fails).
  const order = resource.reorder
  const [shifted, setShifted] = useState<{ ids: string[]; done: boolean } | null>(null)
  const moving = Boolean(shifted && !shifted.done)
  const settled = Boolean(shifted?.done && !list.revalidating)
  // The row a move started from, and where its run began: when the list read after the move no
  // longer has the row (it went to another page), focus stays at its place within its run, on the
  // row now there (or the run's new last row), or on the table when that row has no handle.
  const left = useRef<{ from: number; first: number; id: string } | null>(null)
  useEffect(() => {
    if (!settled) return
    setShifted(null)
    const start = left.current
    left.current = null
    const data = result?.data ?? emptyRows
    const lost = !document.activeElement || document.activeElement === document.body
    if (!start || !lost || data.some((row) => String(row[resource.id_field]) === start.id)) return
    const { reorder, runOf, oneSide } = handleOf.current
    const run = data.length ? runOf(Math.min(start.first, data.length - 1)) : null
    if (run && oneSide(run)) reorder.refocus(Math.min(start.from, run[1]))
    else sheet.current?.focus()
    // Only when the read after a move arrives.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [settled])
  const rows = useMemo(() => {
    const data = result?.data ?? emptyRows
    if (!shifted || settled) return data
    const byId = new Map(data.map((row) => [String(row[resource.id_field]), row]))
    const next = shifted.ids.map((id) => byId.get(id))
    return next.length === data.length && next.every(Boolean) ? (next as Row[]) : data
  }, [result?.data, shifted, settled, resource.id_field])
  const runs: [number, number][] = groups ? groups.items.map((group) => [group.from, group.from + group.len - 1]) : [[0, rows.length - 1]]
  const runOf = (index: number) => runs.find(([first, last]) => index >= first && index <= last) ?? [index, index]
  const oneSide = ([first, last]: [number, number]) =>
    !order?.within || rows.slice(first, last + 1).every((row) => String(row[order.within!]) === String(rows[first]?.[order.within!]))
  // Whether this list may show handles at all (a read-only view-as session may not move rows),
  // and whether any run has them: a list whose every run is mixed has no handle column.
  const canReorder = Boolean(order && !frozen && sort === order.column && !deletedView && !readOnlySession)
  const mixed = canReorder && runs.some((run) => !oneSide(run))
  const handles = canReorder && runs.some(oneSide)
  // The columns before the fields: the handle's (2.25rem) and the checkbox's (2.5rem), each when shown.
  const lead = (selectable ? SELECT_REM : 0) + (handles ? REORDER_REM : 0)
  // How many of them there are (the group headers and the totals span them too).
  const leadCount = (selectable ? 1 : 0) + (handles ? 1 : 0)
  // The places some row of the page shows a button in (all of them until rows arrive): a place no
  // row uses takes no room.
  // Kept by their keys, so a reply that uses the same places keeps the cells (and the focus in them).
  const usedKeys = (
    !wide || rows.length === 0
      ? places
      : places.filter((place) =>
          rows.some((row) => {
            const id = String(row[resource.id_field])
            return place.items.some((entry) => rowButton(entry, row, id, rowLinks(row)) !== null)
          }),
        )
  )
    .map((place) => place.key)
    .join('\u001e')
  const shownPlaces = useMemo(() => (wide ? places.filter((place) => usedKeys.split('\u001e').includes(place.key)) : noPlaces), [wide, places, usedKeys])
  // The actions column: its "⋯" (3rem with the cell's padding), after the places.
  const fullActionsRem = 3 + shownPlaces.reduce((sum, place) => sum + place.rem + 0.25, 0)
  // The default columns fit the card: the least important step aside (the Columns menu still has
  // them, and they're still fetched, so a wider window brings them back without a request). Columns
  // the person chose are all shown, scrolling sideways if they must.
  const fitting = useMemo(() => (choice || !Number.isFinite(room) ? listed : fitColumns(listed, isTitle, room - lead - fullActionsRem)), [listed, choice, room, isTitle, fullActionsRem, lead])
  // The same columns keep the same array: the cells are built from it, and a reply that only moves
  // the room (a place no row uses any more) must not remount them.
  const fittedKey = fitting.map((field) => listed.indexOf(field)).join(',')
  const fitted = useMemo(() => fitting, [listed, fittedKey])
  // The field that starts the row when no handle or checkbox does (it takes the card's inset).
  const firstField = leadCount === 0 ? (fitted[0]?.['x-admin']?.name ?? null) : null
  // The default columns this width sets aside: the Columns menu says so beside their ticks.
  const narrowed = useMemo(() => new Set(listed.filter((field) => !fitted.includes(field)).map((field) => field['x-admin']?.name ?? '')), [listed, fitted])
  // When the row's buttons would make the list scroll sideways, they would sit over the columns in
  // the pinned actions column on every row. With a pointer that hovers they wait for it instead:
  // the pinned column is just the menu, and a row's buttons show beside it while the row is hovered
  // or holds the focus. A touch screen lists them first in the menu, as a phone does. The choice is
  // made from the layout with the buttons, so taking them out never turns it back.
  const crowded = shownPlaces.length > 0 && Number.isFinite(room) && lead + fullActionsRem + fitted.reduce((sum, field) => sum + columnMin(field, isTitle(field)), 0) > room
  const onHover = crowded && canHover
  const folded = !wide || (crowded && !canHover)
  const actionsRem = crowded ? 3 : fullActionsRem
  // The cells read the places through a ref too: a reply that drops a place no row uses any more
  // must not remount the cells (and drop the focus on a switch in one).
  const placing = useRef({ places, shownPlaces, folded, onHover })
  placing.current = { places, shownPlaces, folded, onHover }
  // Each column's width: its minimum plus its share of the room past them all. The table's minimum
  // width is the minimums plus the leading (handle and checkbox) and actions columns; below it the
  // list scrolls sideways.
  // The widths are plain lengths worked out from the measured room, because a fixed-layout table
  // treats a column width that mixes a length and a percentage as no width at all and splits the
  // row evenly. Before the room is known the minimums alone keep the columns in proportion.
  const widths = useMemo(() => {
    const mins = fitted.map((field) => columnMin(field, isTitle(field)))
    const growth = fitted.map((field) => columnGrowth(field, isTitle(field)))
    const total = growth.reduce((sum, weight) => sum + weight, 0) || 1
    const minRem = lead + actionsRem + mins.reduce((sum, min) => sum + min, 0)
    const spare = Number.isFinite(room) ? Math.max(0, room - minRem) : 0
    // Rounded down, so the columns never add up to a hair more than the card and scroll it sideways.
    return { cols: mins.map((min, index) => Math.floor((min + (spare * growth[index]) / total) * 100) / 100), minRem }
  }, [fitted, isTitle, room, actionsRem, lead])
  // On a phone, a card shows the title and the three most important other fields, in list order.
  const carded = useMemo(() => {
    const ranked = fitted
      .map((field, index) => ({ field, index }))
      .filter(({ field }) => !isTitle(field))
      .sort((a, b) => columnPriority(b.field, false) - columnPriority(a.field, false) || a.index - b.index)
    return new Set(ranked.slice(0, 3).map(({ field }) => field['x-admin']?.name))
  }, [fitted, isTitle])
  const rowName = (index: number) => String(rows[index]?.[titleField ?? resource.id_field] ?? rows[index]?.[resource.id_field] ?? '')
  const reorder = useReorder({
    count: rows.length,
    name: rowName,
    bounds: runOf,
    busy: moving,
    // Rows on other pages: an edge row still moves to the top or the bottom of its partition.
    beyond: {
      before: (result?.page ?? 1) > 1,
      after: Boolean(result && (result.has_more ?? (result.total !== null && result.page * result.per_page < result.total))),
    },
    say: (item, to, how) => {
      const [first, last] = runOf(to)
      return how ? t(`list.moved_${how}`, { item }) : t('form.moved', { item, position: to - first + 1, count: last - first + 1 })
    },
    move: (from, to, how) => {
      const ids = rows.map((row) => String(row[resource.id_field]))
      const next = moved(ids, from, to)
      const [first] = runOf(from)
      const key = (index: number) => rows.find((row) => String(row[resource.id_field]) === next[index])?.[resource.id_field]
      const id = rows[from][resource.id_field]
      const body = how === 'top' ? { id, after: null } : how === 'bottom' ? { id, before: null } : to > first ? { id, after: key(to - 1) } : { id, before: key(to + 1) }
      left.current = { from, first, id: String(id) }
      setShifted({ ids: next, done: false })
      // The write path refetches the list (`afterWrite`); the move needs no version, so a list
      // read a while ago still means what it showed.
      api.patch(apiPath.collection(resource.slug, 'reorder'), body).then(
        () => setShifted({ ids: next, done: true }),
        (reason: Error) => {
          // The row goes back to where it was, and so does focus.
          left.current = null
          handleOf.current.reorder.refocus(from, String(id))
          setShifted(null)
          toast({ tone: 'critical', title: t('list.reorder_failed'), description: reason.message })
        },
      )
    },
  })
  const handleOf = useRef({ reorder, runOf, oneSide })
  handleOf.current = { reorder, runOf, oneSide }
  const headers = useMemo(
    () => ({
      // The header isn't inert like the frozen rows below it: the box keeps its look and does
      // nothing until the rows it would select are the shown ones.
      select: ({ table }: { table: SelectAll }) => (
        <Checkbox aria-label={t('list.select_all')} checked={allVisibleSelected(table, latest.current.hidden)} onChange={(event) => {
          if (!latest.current.frozen) togglePage(table, latest.current.hidden, event)
        }} />
      ),
      actions: () => <span className="sr-only">{t('list.row_actions')}</span>,
      fields: Object.fromEntries(
        listed.map((field) => {
          const name = field['x-admin']!.name!
          return [name, () => {
            const { sort, go, sortLoading } = latest.current
            const label = field.title
            const tip = columnTip(field)
            const head = (control: ReactNode) => (tip ? <span className={cn('inline-flex items-center gap-0.5', numeric(field) && '-mr-1')}>{control}<ColumnTip label={label} text={tip} /></span> : control)
            if (!can.sortable || !field['x-admin']?.sortable) return head(label)
            const SortIcon = sort === name ? ArrowUp : sort === `-${name}` ? ArrowDown : ChevronsUpDown
            const sorted = sort?.replace('-', '') === name
            const onSort = () => {
              const fallback = resource.default_sort ?? null
              const next = sort === name ? `-${name}` : sort === `-${name}` ? (fallback === `-${name}` ? name : null) : name
              sortClicked.current = name
              go({ sort: next === fallback ? null : next })
            }
            const busy = sortLoading && sortClicked.current === name
            return head(
              <button
                type="button"
                aria-label={t('list.sort_by', { label })}
                aria-busy={busy || undefined}
                data-busy={busy ? '' : undefined}
                className={cn('inline-flex min-h-6 items-center gap-1 rounded px-1.5 py-0.5 hover:bg-muted hover:text-foreground', numeric(field) ? (!tip && '-mr-1.5') : '-ml-1.5', sorted && 'text-foreground')}
                onClick={onSort}
              >
                {label}
                <SortIcon className="size-3.5 opacity-70" />
              </button>
            )
          }]
        }),
      ),
    }),
    [listed, resource, can.sortable],
  )
  // The live display element of each fitted column, decided per column (never per cell): a column
  // without one keeps the built-in cell exactly.
  const displayOf = useDisplays(fitted)
  // Pick utility column IDs distinct from every listed field name so no field can collide with them.
  const utilityIds = useMemo(() => {
    const names = new Set(fitted.map((field) => field['x-admin']?.name ?? ''))
    let prefix = '__backroom_'
    while (names.has(`${prefix}reorder`) || names.has(`${prefix}select`) || names.has(`${prefix}actions`)) prefix += '_'
    return { reorder: `${prefix}reorder`, select: `${prefix}select`, actions: `${prefix}actions` }
  }, [fitted])
  const columns = useMemo(
    () =>
      helper.columns([
        ...(handles
          ? [
              helper.display({
                id: utilityIds.reorder,
                header: () => <span className="sr-only">{t('list.reorder_column')}</span>,
                cell: ({ row }) => {
                  const { reorder, runOf, oneSide } = handleOf.current
                  return oneSide(runOf(row.index)) ? reorder.handle(row.index, row.id) : null
                },
              }),
            ]
          : []),
        ...(selectable
          ? [
              helper.display({
                id: utilityIds.select,
                header: headers.select,
                cell: ({ row }) => <Checkbox aria-label={t('list.select_row')} checked={row.getIsSelected()} onChange={() => row.toggleSelected()} />,
              }),
            ]
          : []),
        ...fitted.map((field) => {
          const name = field['x-admin']!.name!
          const isTitle = name === titleField || (!titleField && name === resource.id_field)
          // The title (or the key standing in for it, when the actor can't read the declared one)
          // is the row's link: never replaced, whatever the field declares.
          const tag = isTitle ? null : displayOf(field)
          return helper.accessor((row: Row) => row[name], {
            id: name,
            header: headers.fields[name],
            cell: (info) => {
              const value = info.getValue()
              const key = String(info.row.original[resource.id_field])
              const { inline, versions, frozen, links, labels, truncated, instantBusyRow, tones } = live.current
              const link = links?.[key]?.[name]
              if (editable.has(name) && versions?.[key] && !frozen && !rowTrashed(key)) {
                return (
                  <InlineEdit
                    field={field}
                    value={inline.shown(key, name, value)}
                    rowTitle={titleField ? display(info.row.original[titleField]) || key : key}
                    busy={inline.busy(key, name)}
                    disabled={inline.busy(key) || instantBusyRow(key)}
                    onChange={(next) => void inline.write(key, field, next)}
                  />
                )
              }
              if (isTitle) {
                // Rows frozen from the previous query look exactly as they did (link, underline
                // and icon): their body is `inert`, which keeps every click, middle-click and key
                // from opening them while their state may be about to change.
                // A faint underline marks the title as the record's link at rest, not only on hover.
                return <><ToneMark tone={tones?.[key]} /><Link className="font-medium text-foreground underline decoration-foreground/20 underline-offset-[3px] hover:text-brand hover:decoration-brand" to={recordPath(info.row.original)}>{display(value)}</Link><LinkIcon link={link} /></>
              }
              if (field['x-admin']?.relation) {
                const key = value === null || value === undefined ? undefined : String(value)
                const label = key === undefined ? undefined : labels?.[name]?.[key]
                return <Value value={value} schema={field} label={label} href={label === undefined ? undefined : relationHref(field, value)} link={link} />
              }
              // [trim-3] A field-mode many field as one line of chips.
              if (field['x-admin']?.relation_kind === 'many') {
                return <Chips keys={value} labels={labels?.[name] as Record<string, unknown> | undefined} truncated={truncated?.[display(info.row.original[resource.id_field])]?.includes(name)} max={3} />
              }
              if (tag) {
                const body = displayBody(tag, info.row.original, field, { resource: resource.slug, recordId: key, placement: 'index' })
                if (body) return <Value value={value} schema={field} link={link} body={body} />
              }
              // A one-hop via cell links like a belongs-to cell.
              const href = viaHref(field, info.row.original, resources)
              // A file cell's image is served from the row's record.
              const file = field['x-admin']?.kind === 'file' ? { base: apiPath.record(resource.slug, String(info.row.original[resource.id_field])), trashed: deletedView } : undefined
              return <Value value={value} schema={field} via={href} link={link} file={file} />
            },
          })
        }),
        helper.display({
          id: utilityIds.actions,
          header: headers.actions,
          cell: ({ row }) => {
            const id = String(row.original[resource.id_field])
            const { rowLinks, offerOn, rowButton, viewable } = live.current
            const { places, shownPlaces, folded, onHover } = placing.current
            const links = rowLinks(row.original)
            // The places this row's buttons are listed in: beside the menu (or waiting for the
            // pointer), or first in the menu on a phone or a touch screen.
            const listed = folded ? places : shownPlaces
            const declared = new Set(listed.flatMap((place) => place.items.map((entry) => entry.item)))
            // Each place's button on this row: its first item that applies, or none.
            const chosen = listed.map((place) => {
              for (const entry of place.items) {
                const body = rowButton(entry, row.original, id, links)
                if (body) return { place, entry, body }
              }
              return { place, entry: null, body: null }
            })
            const actionItem = (candidate: ActionSchema): MenuItem | null => {
              const offer = offerOn(candidate, id)
              if (!offer) return null
              const Icon = actionIcon(candidate.icon) ?? Zap
              return {
                label: candidate.label,
                icon: <Icon />,
                target: `action:${resource.slug}:${candidate.name}`,
                disabled: offer.refusal !== null,
                hint: offer.refusal ?? undefined,
                onSelect: () => live.current.runOn(candidate, id),
              }
            }
            const view: MenuItem = { label: t('list.view'), icon: <Eye />, onSelect: () => navigate(recordPath(row.original)) }
            const edit: MenuItem | null = abilities.update && !deletedView ? { label: t('list.edit'), icon: <Pencil />, onSelect: () => navigate(`${recordPath(row.original)}/edit`) } : null
            const itemOf = (entry: RowItem): MenuItem | null =>
              entry.item === '@view' ? view : entry.item === '@edit' ? edit : entry.action ? actionItem(entry.action) : (links.find((each) => each.name === entry.item) ?? null)
            // Below `40rem` (or on a touch screen whose list is crowded) the row's buttons lead its
            // menu, in order, under the menu's rules: each place's button, or, where none applies,
            // its items (a refused one disabled with its reason).
            const lead = folded
              ? chosen.flatMap(({ place, entry }) => (entry ? [itemOf(entry)] : place.items.map(itemOf))).filter((item): item is MenuItem => item !== null)
              : []
            // A place this row shows no button in leaves its actions to the menu, which says why
            // they're refused; an alternative to a button the row shows stays out.
            const empty = new Set(chosen.filter(({ entry }) => !entry).flatMap(({ place }) => place.items.map((entry) => entry.item)))
            const inMenu = (candidate: ActionSchema) => !declared.has(candidate.name) || (!folded && empty.has(candidate.name) && Boolean(offerOn(candidate, id)?.refusal))
            const actionItems = rowActions.filter(inMenu).map(actionItem).filter((item): item is MenuItem => item !== null)
            const linkItems = links.filter((each) => !declared.has(each.name))
            const menu = tidy([
              ...lead,
              'separator',
              ...(declared.has('@view') ? [] : [view]),
              ...(edit && !declared.has('@edit') ? [edit] : []),
              ...(viewAs && !deletedView && viewable?.includes(id)
                ? [{
                    label: t('impersonation.ui.start'),
                    icon: <VenetianMask />,
                    target: 'impersonate' as const,
                    onSelect: () => void viewAs(id, titleField ? display(row.original[titleField]) || id : id),
                  }]
                : []),
              'separator',
              ...actionItems,
              // The row's record links, as anchors, after its
              // actions and before the destructive separator.
              ...linkItems,
              ...(abilities.delete && !deletedView
                ? ['separator' as const, { label: abilities.soft_delete ? t('list.move_to_trash') : t('list.delete'), icon: <Trash2 />, destructive: true, onSelect: () => remove(row.original) }]
                : []),
            ])
            // The menu's own instant runs show on its trigger (the row's buttons show their own).
            const menuBusy = rowActions.some((candidate) => !(!folded && declared.has(candidate.name)) && live.current.instantBusy(candidate.name, id))
            // A menu that would only say View, which a click on the row already does, isn't shown.
            const onlyView = menu.length === 1 && menu[0] === view
            const buttons = folded
              ? null
              : chosen.map(({ place, entry, body }) => (
                  <span key={place.key} data-row-button={place.key} data-row-item={entry?.item} aria-hidden={body ? undefined : true} className="inline-flex shrink-0 justify-end" style={{ width: `${place.rem}rem` }}>
                    {body}
                  </span>
                ))
            return (
              <div className="flex items-center justify-end gap-1">
                {onHover ? (
                  // Beside the pinned menu, over the row's last columns, while the row is hovered,
                  // holds the keyboard's focus (a transparent button still takes the focus, then
                  // shows) or has its menu open. A click leaves the focus on the "⋯" after its menu
                  // closes; that focus isn't the keyboard's, so the buttons go when the pointer does.
                  // A row with no button to show covers nothing.
                  chosen.some(({ body }) => body !== null) &&
                  <div
                    data-row-buttons="hover"
                    className="pointer-events-none absolute top-0 right-full bottom-0 flex items-center justify-end gap-1 bg-[color-mix(in_oklab,var(--muted)_40%,var(--surface))] pr-1 pl-2 opacity-0 shadow-[-8px_0_8px_-8px_var(--color-border)] group-hover:pointer-events-auto group-hover:opacity-100 group-has-[:focus-visible]:pointer-events-auto group-has-[:focus-visible]:opacity-100 group-has-[[aria-expanded=true]]:pointer-events-auto group-has-[[aria-expanded=true]]:opacity-100"
                  >
                    {buttons}
                  </div>
                ) : (
                  buttons
                )}
                {menu.length > 0 && !onlyView ? (
                  <DropdownMenu
                    label={t('list.row_actions')}
                    trigger={<Button variant="ghost" size="icon" aria-label={t('list.open_row_menu')} aria-busy={menuBusy || undefined} disabled={live.current.instantBusyRow(id)}><MoreHorizontal /></Button>}
                    items={menu}
                  />
                ) : (
                  <span aria-hidden="true" className="inline-block size-8 shrink-0" />
                )}
              </div>
            )
          },
        }),
      ]),
    [fitted, titleField, headers, resource, abilities.update, abilities.delete, abilities.soft_delete, deletedView, recordPath, remove, resources, relationHref, rowActions, viewAs, editable, rowTrashed, handles, selectable, displayOf, utilityIds],
  )

  const onRowSelectionChange = useCallback((updater: RowSelectionState | ((old: RowSelectionState) => RowSelectionState)) => {
    setSelection(updater)
    setMatchingOn(null)
  }, [])

  const table = useTable({
    features,
    columns,
    data: rows,
    getRowId: (row) => String(row[resource.id_field]),
    state: { rowSelection: selection },
    onRowSelectionChange,
  })

  // A view without boxes keeps no selection or "all matching" state: one made when boxes were shown is dropped.
  useEffect(() => {
    if (!selectable) {
      setSelection((current) => (Object.keys(current).length ? {} : current))
      setMatchingOn(null)
    }
  }, [selectable])
  const selected = selectable ? Object.keys(selection).filter((id) => selection[id]) : []
  // The toolbar row renders whenever there is a search, a filter, a column choice, or bulk actions,
  // so the bulk bar always has a row to occupy.
  const filterable = can.filterable && (resource.fields.some((field) => field['x-admin']?.filterable) || (resource.filters?.length ?? 0) > 0)
  // In Deleted, the bulk bar offers the built-ins every selected row may run. A live action is
  // offered as it is: the run skips the rows it can't take, each with its reason.
  const selectedActions = bulkActions.filter((candidate) => !candidate.builtin || selected.every((id) => entryOn(candidate, id) === null))
  // A grouped list shows the table: the screen says so, with the way back.
  const screenToggle = declared && !state.trashed && (
    <ScreenToggle
      tag={declared.tag}
      label={declared.label ? appText(declared.label) : t('screen.custom')}
      standard={t('screen.table')}
      value={screenShown ? 'custom' : 'standard'}
      blocked={
        state.groupBy ? (
          <>
            <span className="text-xs text-muted-foreground">{t('screen.ungrouped', { label: declared.label ? appText(declared.label) : t('screen.custom') })}</span>
            <Button size="sm" variant="ghost" onClick={() => {
              setFellBack(null)
              chooseScreen('custom')
              go({ groupBy: null })
            }}>{t('screen.clear_grouping')}</Button>
          </>
        ) : undefined
      }
      onChange={(next) => {
        setFellBack(null)
        chooseScreen(next)
        if (next === 'custom' && exploring) navigate(base + listSearch(state))
      }}
    />
  )
  const toolbar = trashListed || searchable || filterable || toggleable.length > 0 || bulkActions.length > 0 || Boolean(resource.group_by?.length) || Boolean(screenToggle)
  const bulking = selected.length > 0 && selectedActions.length > 0
  // All matching: offered once every row on the page is selected and some selected
  // action takes more than 100 targets (the kernel's rule, never compared with `per_page`).
  const largeActions = selectedActions.filter((candidate) => (candidate.max_targets ?? 0) > 100)
  const wholePage = bulking && selected.length === (result?.data.length ?? -1) && largeActions.length > 0
  const matching = wholePage && matchingOn === apiQuery
  const targetQuery = (): TargetQuery => {
    const filters: Record<string, Record<string, string>> = {}
    const inputs: Record<string, string> = {}
    for (const condition of state.conditions) {
      if (condition.op) filters[condition.field] = { ...filters[condition.field], [condition.op]: condition.value }
      else inputs[condition.field] = condition.value
    }
    return {
      ...(state.q ? { q: state.q } : {}),
      ...(Object.keys(filters).length ? { filters } : {}),
      ...(state.view ? { view: state.view } : {}),
      ...(Object.keys(inputs).length ? { inputs } : {}),
    }
  }
  const toolbarRow = useRef<HTMLDivElement>(null)
  const idleHeight = useRef<number | null>(null)
  useLayoutEffect(() => {
    if (!bulking && toolbarRow.current && toolbarRow.current.offsetHeight > 0) idleHeight.current = toolbarRow.current.offsetHeight
  })
  useLayoutEffect(() => {
    if (bulking || typeof ResizeObserver === 'undefined') return
    const row = toolbarRow.current
    if (!row) return
    const observer = new ResizeObserver(() => {
      if (row.offsetHeight > 0) idleHeight.current = row.offsetHeight
    })
    observer.observe(row)
    return () => observer.disconnect()
    // The row mounts again when Explore gives way to the list.
  }, [bulking, exploring])
  const placeholderRows = rowCount(listKey(resource.slug, apiQuery), state.perPage ?? perPageOptions[0], ['list', resource.slug])
  // This exact query came back empty before: its placeholder is the empty state's box.
  const knownEmpty = knownRowCount(listKey(resource.slug, apiQuery)) === 0
  const total = counted.value?.total ?? null
  const known = total !== null
  const exact = counted.value?.exact ?? true
  const page = state.page
  // Numbered pages stop at the counted window; past it the pager offers only Next. A previous
  // query's count is shown (dimmed) in the header and the footer, but never numbers this one's
  // pages. While the count is on its way, a shown page known to be the last one still numbers them
  // (an empty result searched again keeps its "1", rather than flipping to "Page 1" and back).
  const lastShown = result && result.has_more === false && result.has_more_exact !== false ? result.page : null
  const pages = known && result && !counted.previous ? Math.max(1, Math.ceil(total / result.per_page)) : countKey !== null && (counted.previous || counted.value === null) ? lastShown : null
  // Rows from a previous query can't page on: Next waits for the target page.
  const hasNext = !frozen && (result?.has_more ?? (pages !== null ? page < pages : Boolean(can.paginate && result && result.page === page && result.data.length >= result.per_page)))
  const countText = !known ? (counted.value === null && countKey !== null ? '…' : '') : formatCount(total, exact)
  const shownFiltering = shownState.q !== '' || shownState.conditions.length > 0 || Boolean(shownState.view)
  const first = result && result.data.length ? (result.page - 1) * result.per_page + 1 : 0
  const last = result ? first + result.data.length - Math.min(1, result.data.length) : 0
  // Beside the pager: where the shown rows are in their list. It stays as it is, dimmed, until the
  // next rows land. Rows and count are read apart, so either may be older (rows from the cache, a
  // refresh that failed): a total the rows go past isn't theirs and is left out.
  const rangeText = first ? (countText && !(known && exact && last > total) ? t('list.range_of', { first, last, total: countText }) : t('list.range', { first, last })) : ''
  const shownRange = useRef({ result, text: rangeText })
  if (!frozen && (!list.revalidating || shownRange.current.result !== result)) shownRange.current = { result, text: rangeText }
  const exportQuery = new URLSearchParams(listSearch({ ...state, page: 1, perPage: null }).slice(1))
  exportQuery.delete('cursor')
  exportQuery.set('format', 'csv')
  const exportHref = withIdentity(bootstrap.apiBase + apiPath.collection(resource.slug, 'export', `?${exportQuery}`))
  // No CSV export while viewing as someone (the server refuses it too).
  const moreItems = [
    ...standaloneActions.map((candidate) => ({ label: candidate.label, icon: <Zap />, target: `action:${resource.slug}:${candidate.name}` as const, onSelect: () => setAction({ schema: candidate, targets: [] }) })),
    ...(standaloneActions.length && !impersonating ? ['separator' as const] : []),
    ...(impersonating ? [] : [{ label: t('list.export_csv'), icon: <Download />, onSelect: () => window.location.assign(exportHref) },
      { label: t('list.export_import'), icon: <Download />, onSelect: () => window.location.assign(exportHref + '&with_version=1') }]),
  ]
  const clear = () => {
    resetSearch('')
    go({ q: '', conditions: [] })
  }
  const viewTabs = views.length > 0 && <ViewTabs views={views} active={state.view ?? null} counts={viewCounts} onSelect={(view) => go({ view })} />
  const searchField = searchable && (
    <Input
      ref={searchBox}
      className="w-full sm:w-52 xl:w-56 2xl:w-72"
      icon={<Search />}
      placeholder={t('list.search_placeholder', { label: pluralOf(resource, true) })}
      aria-label={t('list.search')}
      value={searchInput}
      onChange={(event) => setSearchInput(event.target.value)}
      // Enter searches at once, without waiting out the typing pause, and never submits a form
      // around the list. Enter on the search already shown reads it again. A key that only
      // confirms an IME composition is the composition's, not a search.
      // On the Explore tab the same goes for its aggregate.
      onKeyDown={(event) => {
        if (event.key !== 'Enter' || event.nativeEvent.isComposing || event.keyCode === 229) return
        event.preventDefault()
        const value = event.currentTarget.value
        const changed = value !== search || value !== state.q
        if (exploring) exploreEnter.current?.(changed, filterSearch({ ...state, q: value }).slice(1))
        if (changed) resetSearch(value)
        else if (!exploring) void list.reload()
      }}
      // Clearing applies at once (no typing pause to wait out).
      onClear={() => resetSearch('')}
    />
  )
  // While exploring, a filter change keeps the Explore tab and its pickers, as `go` does.
  const keepExploring = exploring ? (search: string) => keepExplore(search, query) : undefined
  const filterBar = can.filterable && <FilterBar resource={resource} query={query} base={base} keep={keepExploring} labels={labels} total={counted.previous ? null : total} />
  // Schema-driven, so it is in the row from the first paint (no layout shift).
  const trashToggle = trashListed && <TrashToggle deleted={deletedView} onChange={(deleted) => go({ trashed: deleted ? 'only' : null })} />
  const openRow = (event: MouseEvent, row: Row) => {
    if (interactive(event) || frozen) return
    const path = recordPath(row)
    if (event.metaKey || event.ctrlKey || event.button === 1) window.open(webBase + path, '_blank', 'noopener')
    else navigate(path)
  }

  return (
    <>
      <PageHeader
        title={resource.plural_label}
        // Explore counts nothing here, but keeps the count's slot, so the title row stays put.
        meta={countKey !== null || (exploring && resource.totals?.mode !== 'off') ? (
          <span data-count-badge className={cn('inline-block min-w-[5ch] tabular-nums', countKey !== null && staleClass(counted))}>
            {known && countKey !== null ? <Badge>{compactCount(total, exact)}</Badge> : null}
          </span>
        ) : undefined}
        actions={
          <>
            {ability && (
              <Tabs
                label={t('explore_tab.tabs')}
                value={exploring ? 'explore' : 'list'}
                options={[{ value: 'list', label: t('explore_tab.list') }, { value: 'explore', label: t('explore_tab.explore') }]}
                onChange={(tab) => {
                  const rows = filterSearch(state)
                  navigate(base + (tab === 'list' ? listSearch(state) : rows ? `${rows}&explore=1` : '?explore=1'))
                }}
              />
            )}
            {abilities.create && <Button {...target('create')} onClick={() => navigate(spaPath.create(resource.slug))}><Plus />{newRecordTitle(resource)}</Button>}
            {moreItems.length > 0 && (
              <DropdownMenu
                label={t('list.more')}
                trigger={<Button variant="outline" size="icon" aria-label={t('list.more')}><MoreHorizontal /></Button>}
                items={moreItems}
              />
            )}
          </>
        }
      />
      {/* List and Explore swap like tabs: the card keeps the height it had until the other side
          has its content, so the page doesn't drop to a placeholder and grow back. */}
      <TabPanel tab={exploring ? 'explore' : 'list'}>
      {exploring ? (
        <Explore
          resource={resource}
          ability={ability}
          search={query}
          list={filterSearch(state).slice(1)}
          enter={exploreEnter}
          views={viewTabs}
          controls={
            <>
              {searchField}
              {filterBar}
              {trashToggle}
              {screenToggle}
            </>
          }
        />
      ) : (
      <>
      <ListSettled settled={Boolean(result || error)} />
      <MetricCards resource={resource} list={filterSearch(state).slice(1)} />
      <Card className="relative">
        {viewTabs}
        {toolbar && (
          // One row for the search and filters, and for the bulk bar while a selection exists: its
          // height is locked when the selection starts, so nothing below moves.
          <div ref={toolbarRow} data-toolbar style={bulking && idleHeight.current !== null ? { height: idleHeight.current } : undefined} className="flex border-b">
            {bulking ? (
              <div data-bulk className="flex min-w-0 flex-1 flex-nowrap items-center gap-2 overflow-x-auto bg-brand-soft/60 px-4 py-3 text-sm whitespace-nowrap">
                {matching ? (
                  <span className="shrink-0 font-medium">{t('list.all_matching')}</span>
                ) : wholePage ? (
                  <>
                    <span className="shrink-0 font-medium">{t('list.page_selected', { count: selected.length })}</span>
                    <Button variant="ghost" className="shrink-0 font-semibold text-brand" onClick={() => setMatchingOn(apiQuery)}>{t('list.select_all_matching')}</Button>
                  </>
                ) : (
                  <span className="shrink-0 font-medium">{t('list.selected', { count: selected.length })}</span>
                )}
                <span className="text-muted-foreground">·</span>
                {(matching ? largeActions : selectedActions).map((candidate) => (
                  <Button
                    key={candidate.name}
                    className="shrink-0"
                    variant={candidate.side_effect === 'destructive' ? 'destructive' : 'outline'}
                    {...target(`action:${resource.slug}:${candidate.name}`)}
                    // A row that is busy takes no second run from here either.
                    disabled={instant.any && (matching || selected.some(instantBusyRow))}
                    onClick={() => setAction(matching ? { schema: candidate, targets: [], query: targetQuery() } : { schema: candidate, targets: selected })}
                  >
                    {/* The label alone: one icon on every action would say nothing about any. */}
                    {candidate.label}
                  </Button>
                ))}
                <Button variant="ghost" className="ml-auto shrink-0" onClick={() => { setSelection({}); setMatchingOn(null) }}>{t('list.clear_selection')}</Button>
              </div>
            ) : (
              // Wider than a phone, aligned to the top: the search and Columns stay on the filter
              // toolbar's first line when its chips wrap (each is one control high). Its width is
              // what Group by and Columns ask, to show their words or their icons alone.
              <div className="@container flex min-w-0 flex-1 flex-wrap items-center gap-2 p-3 sm:items-start">
                {searchField}
                {filterBar}
                <div className="ml-auto flex shrink-0 items-center gap-2">
                  <GroupMenu resource={resource} value={state.groupBy ?? null} onChange={(groupBy) => go({ groupBy })} />
                  {toggleable.length > 0 && !screenShown && (
                    <ColumnsMenu
                      columns={toggleable}
                      title={titleField ? { name: titleField, label: resource.fields.find((field) => field['x-admin']?.name === titleField)?.title ?? titleField } : null}
                      choice={choice}
                      narrowed={narrowed}
                      onChange={choose}
                    />
                  )}
                  {trashToggle}
                  {screenToggle}
                </div>
              </div>
            )}
          </div>
        )}
        {/* A list wider than its card scrolls sideways; a soft shadow at each edge with more past it
            says so (beside the pinned row menus on the right). */}
        <div className="relative">
        <ListProgress active={waiting} since={list.since} />
        {edges.start && <div aria-hidden="true" data-scroll-edge="start" className="scroll-edge scroll-edge-start max-sm:hidden" />}
        {edges.end && <div aria-hidden="true" data-scroll-edge="end" className="scroll-edge scroll-edge-end max-sm:hidden" style={{ right: scrolls ? `${actionsRem}rem` : 0 }} />}
        {mixed && (
          <p className="border-b px-4 py-2 text-xs text-muted-foreground">
            {t('list.reorder_hint', { field: resource.fields.find((field) => field['x-admin']?.name === order?.within)?.title ?? order?.within ?? '' })}
          </p>
        )}
        {/* A list that could show its screen says the table stands in for it (the screen's frame says so while it shows). */}
        <div ref={scroller} data-scrolls={scrolls || undefined} data-screen={eligible && !screenShown ? 'index' : undefined} data-body={eligible && !screenShown ? 'native' : undefined} className={cn('relative overflow-x-auto', !scrolls && 'lg:overflow-x-visible')}>
          {error && <ListError message={error} overlay={!screenShown && Boolean(result?.data.length)} />}
          <StaleStatus stale={list.stale} />
          {screenShown && eligible ? (
            <IndexScreenHost
              view={state.view}
              resource={resource}
              screen={eligible}
              result={rowsFit ? result : null}
              state={list.error ? 'error' : !result || !rowsFit ? 'loading' : frozen ? 'stale' : 'ready'}
              error={list.error}
              epoch={queryTurn}
              rowsEpoch={shownTurn}
              reload={list.reload}
              readOnly={readOnlySession}
              onNative={() => setFellBack(generation)}
            />
          ) : (
          <>
          {/* Below `sm` each row is a stacked card: the title, a few labelled fields, its menu. */}
          <table ref={sheet} tabIndex={-1} className="w-full table-fixed text-[13px] outline-none max-sm:block max-sm:min-w-0!" style={{ minWidth: `${widths.minRem}rem` }}>
            <colgroup className="max-sm:hidden">
              {handles && <col data-col="reorder" style={{ width: `${REORDER_REM}rem` }} />}
              {selectable && <col data-col="select" style={{ width: `${SELECT_REM}rem` }} />}
              {fitted.map((field, index) => (
                <col key={field['x-admin']?.name} style={{ width: `${widths.cols[index]}rem` }} />
              ))}
              <col style={{ width: `${actionsRem}rem` }} />
            </colgroup>
            <thead className="max-sm:sr-only">
              {table.getHeaderGroups().map((group) => (
                <tr key={group.id} className="border-b">
                  {group.headers.map((header) => {
                    const field = fitted.find((candidate) => candidate['x-admin']?.name === header.id)
                    return (
                      <th
                        key={header.id}
                        aria-sort={sort === header.id ? 'ascending' : sort === `-${header.id}` ? 'descending' : undefined}
                        onClick={header.id === utilityIds.select && selectable ? (event) => {
                          if (!frozen && !(event.target as HTMLElement).closest('input')) togglePage(table, hidden)
                        } : undefined}
                        className={cn(
                          'h-9 bg-table-head text-left text-xs font-medium whitespace-nowrap text-muted-foreground',
                          // The handle and checkbox headers pad exactly as their cells do, so the
                          // select-all box sits right above the row boxes; with neither, the first
                          // field starts at the card's inset.
                          header.id === utilityIds.reorder ? REORDER_CELL : header.id === utilityIds.select ? cn(SELECT_CELL, 'cursor-pointer') : header.id === utilityIds.actions ? 'px-2' : cn('px-3', header.id === firstField && EDGE_CELL),
                          // Flush below the shell's sticky top-stack (banner and header), whatever its height.
                          !scrolls && 'lg:sticky lg:top-[var(--shell-top,3.5rem)] lg:z-10',
                          // A sideways-scrolling list keeps its row menus in view at the right edge.
                          scrolls && header.id === utilityIds.actions && 'sticky right-0 z-10 shadow-[-1px_0_0_var(--color-border)]',
                          numeric(field) && 'text-right',
                        )}
                      >
                        {header.isPlaceholder ? null : <table.FlexRender header={header} />}
                      </th>
                    )
                  })}
                </tr>
              ))}
            </thead>
            {!result && !error && !knownEmpty && (
              <tbody data-pending={list.pending} aria-hidden className="divide-y">
                {Array.from({ length: placeholderRows }, (_, index) => (
                  <tr key={index} className="h-11 max-sm:flex max-sm:h-16 max-sm:items-center max-sm:gap-3 max-sm:px-4">
                    {handles && <td className={cn(REORDER_CELL, 'max-sm:hidden')} />}
                    {selectable && <td className={cn(SELECT_CELL, 'max-sm:w-4 max-sm:p-0')} />}
                    {fitted.map((field, column) => {
                      const name = field['x-admin']?.name
                      const title = isTitle(field)
                      return <td key={name} className={cn('px-3 max-sm:p-0', name === firstField && EDGE_CELL, title ? 'max-sm:flex-1' : column > 0 && 'max-sm:hidden')}><PlaceholderCell field={field} title={title} /></td>
                    })}
                    <td className={cn('max-sm:hidden', scrolls && 'sticky right-0 bg-surface shadow-[-1px_0_0_var(--color-border)]')} />
                  </tr>
                ))}
              </tbody>
            )}
            {/* A trashed row is muted by color alone: same height and cells, so nothing moves. Rows
                of the previous query stay exactly as they were, inert, until the next ones swap in. */}
            <tbody key={list.dataKey ?? 'none'} data-swap className="divide-y max-sm:block" data-stale={look} aria-busy={list.stale || undefined} inert={frozen || undefined}>
              {table.getRowModel().rows.map((row, index) => {
                const group = groups?.items.find((candidate) => candidate.from === index)
                return (
                <Fragment key={row.id}>
                {group && groups ? (
                  <GroupRow
                    group={group}
                    label={groupLabel(resource.fields.find((field) => field['x-admin']?.name === groups.by), groups, group.key, labels)}
                    span={fitted.length + leadCount + 1}
                    open={!closed.includes(runId(group))}
                    onToggle={() => {
                      const run = runId(group)
                      setCollapsed({ on: list.dataKey, runs: closed.includes(run) ? closed.filter((other) => other !== run) : [...closed, run] })
                    }}
                    fields={resource.fields}
                  />
                ) : null}
                <tr
                  {...(handles ? reorder.item(index) : {})}
                  hidden={hidden.has(index) || undefined}
                  data-tone={result?.tones?.[row.id]?.tone}
                  onClick={(event) => openRow(event, row.original)}
                  onAuxClick={(event) => event.button === 1 && openRow(event, row.original)}
                  data-trashed={rowTrashed(row.id) || undefined}
                  {...scope(`row:${String(row.original[resource.id_field])}`)}
                  className={cn(
                    'group h-11 scroll-mb-16 [&_:is(a,button,input,select)]:scroll-mb-16 cursor-pointer whitespace-nowrap transition-colors hover:bg-muted/40',
                    'max-sm:relative max-sm:flex max-sm:h-auto max-sm:flex-wrap max-sm:items-center max-sm:gap-x-2 max-sm:gap-y-1 max-sm:py-2.5 max-sm:pr-12 max-sm:pl-4',
                    row.getIsSelected() && 'bg-brand-soft/40 hover:bg-brand-soft/70',
                    rowTrashed(row.id) && 'text-muted-foreground',
                    handles && REORDER_ITEM,
                  )}
                >
                  {row.getAllCells().map((cell) => {
                    const id = cell.column.id
                    const field = fitted.find((candidate) => candidate['x-admin']?.name === id)
                    const isTitle = id === titleField || (!titleField && id === resource.id_field)
                    if (id === utilityIds.reorder) {
                      return (
                        <td key={cell.id} onClick={(event) => event.stopPropagation()} onAuxClick={(event) => event.stopPropagation()} className={cn(REORDER_CELL, 'max-sm:order-[-3] max-sm:p-0')}>
                          <table.FlexRender cell={cell} />
                        </td>
                      )
                    }
                    if (id === utilityIds.select && selectable) {
                      return (
                        <td
                          key={cell.id}
                          onClick={(event) => {
                            event.stopPropagation()
                            if (!frozen && !(event.target as HTMLElement).closest('input')) row.toggleSelected()
                          }}
                          onAuxClick={(event) => event.stopPropagation()}
                          className={cn(SELECT_CELL, 'cursor-pointer max-sm:order-[-2] max-sm:p-0')}
                        >
                          <table.FlexRender cell={cell} />
                        </td>
                      )
                    }
                    if (id === utilityIds.actions) {
                      return (
                        <td
                          key={cell.id}
                          className={cn(
                            'px-2 py-1.5 max-sm:absolute max-sm:top-1.5 max-sm:right-1 max-sm:p-0',
                            // The buttons that wait for the pointer sit beside this cell.
                            onHover && !scrolls && 'relative',
                            scrolls && 'sticky right-0 bg-surface shadow-[-1px_0_0_var(--color-border)] transition-colors group-hover:bg-[color-mix(in_oklab,var(--muted)_40%,var(--surface))]',
                            scrolls && row.getIsSelected() && 'bg-[color-mix(in_oklab,var(--brand-soft)_40%,var(--surface))]',
                          )}
                        >
                          <table.FlexRender cell={cell} />
                        </td>
                      )
                    }
                    // Below `sm`: the title fills the first line; the three most important other
                    // fields follow as labelled lines (their header is the label); the rest are left out.
                    return (
                      <td
                        key={cell.id}
                        data-label={field?.title ?? id}
                        className={cn(
                          'max-w-80 truncate px-3 py-1.5 max-sm:max-w-none max-sm:p-0',
                          id === firstField && EDGE_CELL,
                          numeric(field) && 'text-right max-sm:text-left',
                          isTitle
                            ? 'max-sm:order-[-1] max-sm:min-w-0 max-sm:flex-1 max-sm:text-sm'
                            : carded.has(id)
                              ? cn('max-sm:block max-sm:basis-full max-sm:text-xs max-sm:before:mr-2 max-sm:before:inline-block max-sm:before:w-24 max-sm:before:truncate max-sm:before:align-bottom max-sm:before:text-muted-foreground max-sm:before:content-[attr(data-label)]', selectable && 'max-sm:pl-6')
                              : 'max-sm:hidden',
                        )}
                      >
                        {/* A phone shows no header row: a card's label and its title carry the
                            column's explanation instead. */}
                        {(isTitle || carded.has(id)) && field && columnTip(field) && (
                          <ColumnTip label={field.title} text={columnTip(field)!} className="mr-1 sm:hidden" />
                        )}
                        <table.FlexRender cell={cell} />
                      </td>
                    )
                  })}
                </tr>
                </Fragment>
                )
              })}
            </tbody>
            {summarizing && result && result.data.length > 0 && (
              <TotalsFoot fitted={fitted} counted={counted.value} cap={resource.totals?.cap ?? null} lead={leadCount} className={staleClass(counted)} />
            )}
          </table>
          {!result && !error && knownEmpty && (
            <Pending state={list.pending}><EmptyPlaceholder description={filtering} action={filtering} /></Pending>
          )}
          {/* An empty result is content: it stays, dimmed and inert like rows, while the next query
              loads, and says what it is about the query it answered. */}
          {result && result.data.length === 0 && (
            <div data-stale={look} inert={frozen || undefined}>
              <EmptyState
                icon={shownFiltering ? <Search /> : <Inbox />}
                title={shownFiltering ? t('list.none_match', { label: pluralOf(resource, true) }) : t('list.empty_yet', { label: pluralOf(resource, true) })}
                description={shownFiltering ? t('list.none_match_help') : undefined}
                action={shownFiltering ? <Button variant="outline" size="sm" onClick={clear}>{t('list.clear_filters')}</Button> : undefined}
              />
            </div>
          )}
          </>
          )}
        </div>
        </div>
        {/* The footer appears with the first rows, below everything. */}
        {result && (
          // Whether the status shares the controls' row follows the card's width, never the status's
          // text: a narrow card gives it a row of its own, a wide one truncates it in one row.
          // It sticks to the bottom of the screen: the pager stays in reach on a long page, and a
          // short last page that becomes a full one moves it only to the screen's edge, never
          // off-screen. A row it covers in part scrolls clear like one at the screen's edge, and a
          // focused one does so by itself (`scroll-mb-16`).
          <div ref={footer} data-list-footer className="@container rounded-b-lg border-t bg-surface px-4 py-2.5 text-sm sm:sticky sm:bottom-0 sm:z-10">
            <div className="flex flex-wrap items-center justify-between gap-2 @lg:flex-nowrap">
              <span data-list-status className={cn('h-5 basis-full truncate text-muted-foreground tabular-nums @lg:min-w-0 @lg:flex-1 @lg:basis-auto', staleClass(look ? list : counted))}>
                {shownRange.current.text}
              </span>
              <div className="ml-auto flex min-w-0 flex-wrap items-center justify-end gap-1.5 @lg:shrink-0">
                {/* As wide as its longest choice in this language ("50 на странице"), never cut. */}
                <Select aria-label={t('list.rows_per_page')} style={{ width: `max(8rem, calc(${0.85 * Math.max(...perPageOptions.map((option) => t('list.per_page', { count: option }).length))}ch + 2.75rem))` }} value={String(state.perPage ?? perPageOptions[0])} onChange={(event) => {
                  const value = Number(event.target.value)
                  go({ perPage: value === perPageOptions[0] ? null : value })
                }}>
                  {perPageOptions.map((option) => <option key={option} value={option}>{t('list.per_page', { count: option })}</option>)}
                </Select>
                <Pager page={page} pages={pages !== null && page <= pages ? pages : null} hasNext={hasNext} loading={frozen} onPage={(entry) => go({ page: entry })} />
              </div>
            </div>
          </div>
        )}
      </Card>
      </>
      )}
      </TabPanel>
      {action?.schema.name === '@import_check' && action.schema.import_options && !impersonating ? (
        <ImportSheet slug={resource.slug} action={action.schema} onClose={() => setAction(null)} />
      ) : action && (
        <ActionModal
          slug={resource.slug}
          action={action.schema}
          targetIds={action.targets}
          targetQuery={action.query}
          titles={action.targets.map((id) => {
            const row = result?.data.find((candidate) => String(candidate[resource.id_field]) === id)
            return row && titleField ? display(row[titleField]) : `#${id}`
          })}
          noun={resource}
          // An instant action opens its dialog only for a selection (or its owner's confirmation):
          // there it waits for the Run button, with the count in view.
          autoRun={!action.schema.instant}
          onClose={() => setAction(null)}
          // The rows it runs on wait for its end and then for the list, whether or not the dialog is
          // still open. They hear of an outcome as it lands, so they are free again as it closes.
          onRun={() => (action.release = instant.hold(action.query ? rows.map((row) => String(row[resource.id_field])) : action.targets))}
          onOutcome={(outcome) => action.release?.({ outcome })}
          // Only what it ran on: the person may have selected other rows since they closed it.
          onDone={() => {
            // "All matching" chosen since stays whole: it is never cut down to a page's rows.
            if (latest.current.matchingOn !== matchingOn) return
            setMatchingOn(null)
            setSelection((current) => Object.fromEntries(Object.entries(current).filter(([id]) => !matchingOn && !action.targets.includes(id))))
          }}
        />
      )}
      {instant.result && (
        <ActionModal
          slug={resource.slug}
          action={instant.result.action}
          targetIds={[instant.result.key]}
          titles={[(() => {
            const key = instant.result.key
            const row = result?.data.find((candidate) => String(candidate[resource.id_field]) === key)
            return row && titleField ? display(row[titleField]) : `#${key}`
          })()]}
          noun={resource}
          outcome={instant.result.outcome}
          onClose={instant.dismiss}
        />
      )}
    </>
  )
}
