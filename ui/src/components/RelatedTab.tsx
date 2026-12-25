import { ArrowDown, ArrowUp, ChevronsUpDown, Inbox, MoreHorizontal, Plus } from 'lucide-react'
import { type MouseEvent, type ReactNode, useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { api, bootstrap } from '../api/client'
import { currentGeneration, identityChangeCount, serialize, knownRowCount, rememberRowCount, rowCount, staleClass, staleLook, startWrite, useData, writeCurrent, writeLanded } from '../lib/data'
import { type Key, listKey, recordKey } from '../lib/keys'
import type { ActionOutcome, JsonSchema, Manifest, Page, RelatedList, RelationAffordance, ResourceListEntry, ResourceField, ResourceSchema, Row } from '../api/types'
import { RelationPicker } from '../forms/SchemaForm'
import { useConfirm, useToast } from './feedback'
import { fieldsFor, listedColumns, relationHref, viaHref } from '../lib/columns'
import { byCursor } from '../lib/listPaging'
import { continuationsVersion, record, subscribeContinuations } from '../lib/cursors'
import { CompactListBar } from './CompactListBar'
import { ColumnTip, columnTip } from './ColumnTip'
import { cn, display, formatCount, orList, roleLabel } from '../lib/utils'
import { Link, navigate } from '../router'
import { Pager } from './Pager'
import { Chips, numeric, Value } from './Value'
import { Button, Card, DropdownMenu, EmptyPlaceholder, EmptyState, ListError, Pending, Skeleton, StaleStatus } from './ui'
import { ListProgress } from './ListProgress'
import { ToneMark } from './ListShape'
import { useTabSettled } from './TabPanel'
import { serverText, t } from '../i18n'
import { scope } from '../lib/landmarks'
import { pluralOf, newRecordTitle } from '../i18n/manifest'
import { apiPath, spaPath } from '../api/paths'
import { displayBody, useDisplays } from '../extensions/display'

const PER_PAGE = 10
/**
 * Placeholder rows for a related tab never seen before: a record's related list is most often
 * empty or short, so the placeholder (its header and three rows) is about as tall as the compact
 * empty state, whichever arrives.
 */
const COLD_ROWS = 3
const webBase = bootstrap.webPath === '/' ? '' : bootstrap.webPath

/**
 * A relation view's cache key: it carries the parent's identity (`record:S:id`) as a
 * dependency, so a reply landing after the parent was revoked is dropped and never restores it.
 */
const relationKey = (slug: string, id: string, view: string, query: string): Key => ['relation', slug, id, view, query]

/** A related list's columns: its declared `columns` (honoured from E1 on), else the
 * child's index columns less the parent key, at most five. */
function relatedColumns(child: ResourceSchema, list: RelatedList | ResourceListEntry): ResourceField[] {
  if (list.columns) return list.columns.map((name) => child.fields.find((field) => field['x-admin']?.name === name)).filter((field): field is ResourceField => Boolean(field))
  if ('query' in list) {
    const view = new URLSearchParams(list.query).get('view')
    return listedColumns(child, null, undefined, child.views?.find((preset) => preset.name === view))
  }
  // A through tab's column to its intermediate is information (the order a payment belongs to),
  // not the parent, so it stays.
  return listedColumns(child, null, list.kind === 'many' || list.kind === 'through' ? undefined : list.field).slice(0, 5)
}

/** One related row's cells: the title links to the record, relations by their label, many fields as
 * chips, one-hop via cells to their target, and a many tab's pivot columns, typed and read-only. */
function RelatedCells({ child, columns, row, page, manifest, pivot, displayOf }: {
  child: ResourceSchema
  columns: ResourceField[]
  /** The table's live display elements (`useDisplays` over its columns, once per table). */
  displayOf: (field: ResourceField) => string | null
  row: Row
  page: Page
  manifest: Manifest
  pivot: { name: string; schema: JsonSchema }[]
}) {
  const key = display(row[child.id_field])
  const to = child.abilities.get && row[child.id_field] != null ? spaPath.record(child.slug, key) : null
  const title = columns.some((field) => field['x-admin']?.name === child.title_field)
  const open = to && <Link to={to} className="mr-2 text-brand hover:underline" aria-label={t('action.open', { target: display(row[child.title_field ?? ''] ?? key) || key })}>#{key}</Link>
  return (
    <>
      {!columns.length && <td className="px-4 max-sm:p-0">{open ?? key}</td>}
      {columns.map((field, index) => {
        const name = field['x-admin']!.name!
        const value = row[name]
        const label = field['x-admin']?.relation && value !== null && value !== undefined ? page.labels?.[name]?.[display(value)] : undefined
        const via = viaHref(field, row, manifest.resources)
        const tag = displayOf(field)
        const admin = field['x-admin']!
        const first = !index && !title
        const isTitle = name === child.title_field || first
        const tip = columnTip(field)
        const plain = typeof value === 'string' && value.trim() && !tag && !admin.relation && !admin.relation_kind && !admin.via && !admin.display && !admin.toggle && !admin.hints?.copyable && !field.enum && !field.oneOf && (!admin.kind || admin.kind === 'string' || admin.kind === 'text')
        const body = displayBody(tag, row, field, { resource: child.slug, recordId: key, placement: 'related' })
        return (
          <td
            key={name}
            data-label={field.title}
            className={cn(
              'max-w-80 truncate px-3 py-1.5 first:pl-4 max-sm:max-w-none max-sm:p-0 max-sm:first:pl-0',
              numeric(field) && 'text-right max-sm:text-left',
              isTitle
                ? 'max-sm:order-[-1] max-sm:min-w-0 max-sm:basis-full max-sm:text-sm'
                : 'max-sm:flex max-sm:basis-full max-sm:items-center max-sm:gap-2 max-sm:text-xs max-sm:before:w-20 max-sm:before:shrink-0 max-sm:before:truncate max-sm:before:text-muted-foreground max-sm:before:content-[attr(data-label)]',
            )}
          >
            {first && !plain && open}
            {name === child.title_field || (first && plain && to) ? (
              <><ToneMark tone={page.tones?.[key]} />{to ? <Link to={to} className="font-medium hover:underline">{value == null || value === '' ? `#${key}` : display(value)}</Link> : display(value)}</>
            ) : field['x-admin']?.relation_kind === 'many' ? (
              <Chips keys={value} labels={page.labels?.[name] as Record<string, unknown> | undefined} truncated={page.truncated?.[key]?.includes(name)} max={3} />
            ) : body ? (
              <Value value={value} schema={field} body={body} />
            ) : (
              <Value value={value} schema={field} label={via ? undefined : label} via={via} href={!via && label !== undefined ? relationHref(field, value, manifest.resources) : undefined} />
            )}
            {tip && <ColumnTip label={field.title} text={tip} className="ml-1 sm:hidden" />}
          </td>
        )
      })}
      {pivot.map((column) => (
        <td
          key={`pivot.${column.name}`}
          data-label={column.schema.title ?? column.name}
          className="px-3 py-1.5 first:pl-4 max-sm:flex max-sm:basis-full max-sm:items-center max-sm:gap-2 max-sm:p-0 max-sm:text-xs max-sm:before:w-20 max-sm:before:shrink-0 max-sm:before:truncate max-sm:before:text-muted-foreground max-sm:before:content-[attr(data-label)]"
        >
          <Value value={page.pivot?.[key]?.[column.name]} schema={column.schema} />
        </td>
      ))}
    </>
  )
}

/**
 * The header row of a related table (`menu`: a last column for the rows' menus). `placeholder`: in
 * the placeholder table, which draws the header its rows will come with, so they don't push it in.
 */
function RelatedHead({ columns, pivot, menu, placeholder = false, sort, onSort }: { sort?: string; onSort?: (sort: string) => void; columns: ResourceField[]; pivot: { name: string; label: string }[]; menu?: boolean; placeholder?: boolean }) {
  // A placeholder's labels are skeletons on a line as tall as the text: an empty result has no
  // header, so its words never show before the rows they head.
  const label = (text: string) => (placeholder ? <span className="inline-flex h-4 w-full items-center"><Skeleton className="h-3 w-full max-w-16" /></span> : text)
  return (
    <thead data-placeholder-head={placeholder || undefined} className="bg-table-head text-left text-xs text-muted-foreground max-sm:sr-only">
      <tr className="h-8">
        {!columns.length && <th>{label(t('record.open_record'))}</th>}
        {columns.map((field) => {
          const name = field['x-admin']!.name!
          const sortable = Boolean(!placeholder && onSort && field['x-admin']?.sortable)
          const direction = sort === name ? 'ascending' : sort === `-${name}` ? 'descending' : undefined
          const SortIcon = direction === 'ascending' ? ArrowUp : direction === 'descending' ? ArrowDown : ChevronsUpDown
          const tip = !placeholder ? columnTip(field) : undefined
          const isNumeric = numeric(field)
          const control = sortable ? (
            <button
              type="button"
              aria-label={t('list.sort_by', { label: field.title })}
              className={cn(
                'inline-flex items-center gap-1 rounded px-1.5 py-0.5 hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring',
                isNumeric ? (!tip && '-mr-1.5') : '-ml-1.5',
                direction && 'text-foreground',
              )}
              onClick={() => onSort!(direction === 'ascending' ? `-${name}` : name)}
            >
              {field.title}
              <SortIcon className="size-3.5 opacity-70" aria-hidden="true" />
            </button>
          ) : label(field.title)
          return (
            <th key={name} aria-sort={sortable ? (direction ?? 'none') : undefined} className={cn('px-3 py-2 font-medium first:pl-4', isNumeric && 'text-right')}>
              {tip ? (
                <span className={cn('inline-flex items-center gap-0.5', isNumeric && '-mr-1')}>
                  {control}
                  <ColumnTip label={field.title} text={tip} />
                </span>
              ) : control}
            </th>
          )
        })}
        {pivot.map((column) => <th key={`pivot.${column.name}`} className="px-3 py-2 font-medium first:pl-4">{label(column.label)}</th>)}
        {menu && <th />}
      </tr>
    </thead>
  )
}

/** A many relation's per-parent affordances from the record's `relations` sidecar. */
export type RelatedTabRel = Partial<RelationAffordance> | undefined

/**
 * A related list's tab: the child records that point at the record (`has_many`), or the
 * targets a many relation links it to (`many`, read through the relation route, with
 * the link's pivot columns), ten to a page. A many tab attaches through the picker
 * (`purpose=attach`) and detaches from a row's menu (on rows whose `row_actions` name it), both by
 * the relation built-ins, as the parent's affordances allow.
 */
type TabProps = {
  manifest: Manifest
  parent: ResourceSchema
  /** The record's id as its route names it: the relation key's parent identity. */
  parentId: string
  list: RelatedList
  parentKey: unknown
  rel?: RelatedTabRel
  page: number
  onPage: (page: number) => void
}

export function RelatedTab(props: TabProps) {
  return <CompactList manifest={props.manifest} tab={props} page={props.page} onPage={props.onPage} />
}

type CompactProps = Pick<TabProps, 'manifest' | 'page' | 'onPage'> & (
  | { tab: TabProps; card?: never }
  | { tab?: never; card: ResourceListEntry }
)

export function CompactList({ manifest, tab, card, page, onPage }: CompactProps) {
  const list = card ?? tab.list
  const parent = tab?.parent
  const parentId = tab?.parentId ?? ''
  const rel = tab?.rel
  const field = tab?.list.field ?? ''
  const child = manifest.resources.find((resource) => resource.slug === list.resource)
  const many = tab?.list.kind === 'many'
  const key = display(tab?.parentKey)
  const pivot = useMemo(() => (many && parent ? parent.fields.find((field) => field['x-admin']?.name === tab?.list.relation)?.['x-admin']?.many?.pivot ?? [] : []), [many, parent, tab?.list.relation])
  // `fields=` names only manifest (readable) fields: the shown columns, the key, and the title.
  // The data key carries `fields=`, so a different projection is a different entry.
  const columns = useMemo(() => (child ? relatedColumns(child, list) : []), [child, list])
  // One display subscription for the table, whatever its length.
  const displayOf = useDisplays(columns)
  const fieldsParam = useMemo(() => (child ? fieldsFor(child, columns, many || card ? [] : [field]) : ''), [child, columns, many, card, field])
  const fields = fieldsParam ? `&fields=${encodeURIComponent(fieldsParam)}` : ''
  const [q, setQ] = useState('')
  const [sort, setSort] = useState(() => new URLSearchParams(card?.query).get('sort') ?? '')
  const offset = (number: number) => {
    const params = new URLSearchParams(card?.query)
    if (card) params.set('count', 'false')
    else if (!many && !tab?.list.via_tab) params.set(`filter[${field}][eq]`, key)
    if (q) params.set('q', q)
    if (sort) params.set('sort', sort)
    const prefix = String(params)
    return `?${prefix && prefix + '&'}per_page=${card?.per_page ?? PER_PAGE}${number > 1 ? `&page=${number}` : ''}${fields}`
  }
  useSyncExternalStore(subscribeContinuations, continuationsVersion)
  const query = offset(page)
  const search = card && child ? byCursor(child, page, query) : query
  const viaTab = tab?.list.via_tab && tab.list.tab
  const url = many
    ? apiPath.related(parent!.slug, parentId, tab?.list.relation ?? field, search)
    : viaTab ? apiPath.tab(parent!.slug, parentId, viaTab, search) : apiPath.list(list.resource, search)
  const dataKey = card ? listKey(card.resource, search) : relationKey(tab.parent.slug, parentId, tab.list.key, search)
  // This tab's own row-count family (every record's tab of this list): another tab of the same
  // record, or of another resource, never sizes its placeholder.
  const family = card ? ['list', card.resource] : ['relation', tab.parent.slug, tab.list.key]
  const state = useData<Page>(dataKey, url, { keepPrevious: true })
  const result = state.data
  const frozen = state.previous
  const look = staleLook(state)
  const error = state.error?.message ?? null
  useTabSettled(Boolean(result || error))
  useEffect(() => {
    if (card && child?.paging === 'cursor' && result && !frozen && state.dataKey === serialize(dataKey)) {
      record(listKey(child.slug, query), listKey(child.slug, offset(page + 1)), result.next_cursor, currentGeneration(), identityChangeCount())
    }
    if (state.data && !frozen) rememberRowCount(dataKey, state.data.data.length, family)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.data, state.dataKey, frozen])
  const [attaching, setAttaching] = useState(false)
  const toast = useToast()
  const confirm = useConfirm()
  /** `@attach.<rel>` / `@detach.<rel>` on the parent: its result shows only while
   * its ticket on the parent is current; a 403 is its own error (the client revalidates `S`). */
  const run = async (op: 'attach' | 'detach', id: unknown) => {
    if (!parent) return
    // A change that waits for someone says so first and takes a reason; any other runs in one step.
    const rule = rel?.approval
    let reason = ''
    if (rule) {
      const answer = await confirm({
        title: op === 'attach' ? t('record.attach_waits') : t('record.detach_waits'),
        description: t('action.needs_approval_from', { roles: orList(rule.by.map(roleLabel)) }),
        confirmLabel: t('action.request_approval'),
        reason: { label: t('approval.reason_label'), placeholder: t('approval.reason_placeholder'), maxLength: 2_000 },
      })
      if (!answer.confirmed) return
      reason = answer.reason
    }
    const ticket = startWrite(`record:${parent.slug}:${parentId}`)
    try {
      const out = await api.post<ActionOutcome>(apiPath.action(parent.slug, `@${op}.${field}`), { target_ids: [parentId], input: { ids: [id] }, ...(reason ? { reason } : {}) })
      // Said also when only the person's rights changed meanwhile, then without the server's words.
      if (!writeLanded(ticket, [recordKey(parent.slug, parentId)])) return
      const done = out.status === 'completed'
      const request = out.status === 'pending_approval' ? out.approval_id : null
      const result = out.result as Record<string, unknown> | undefined
      // A committed write whose reply couldn't be projected lists no keys at all and says so in
      // its message: that is a success, not "Nothing changed".
      const unlisted = ['attached', 'detached', 'unchanged'].every((name) => Array.isArray(result?.[name]) && !(result[name] as unknown[]).length)
      const nothing = done && !unlisted && !(result?.[`${op}ed`] as unknown[] | undefined)?.length
      toast(nothing ? { tone: 'neutral', title: t('action.nothing_changed') } : { tone: 'positive', title: done ? (out.message && writeCurrent(ticket, []) ? serverText(out.message) : t('action.done')) : t('action.request_sent'), ...(request ? { action: { label: t('approval.view_request'), onSelect: () => navigate(`/approvals/${encodeURIComponent(request)}`) } } : {}) })
    } catch (reason) {
      if (writeLanded(ticket, [recordKey(parent.slug, parentId)])) toast({ tone: 'critical', title: (reason as Error).message })
    }
  }

  if (!child) return null
  const via = tab?.list.through ? manifest.resources.find((resource) => resource.slug === tab?.list.through) : undefined
  const fieldSchema = child.fields.find((schema) => schema['x-admin']?.name === field)
  // A many tab's Attach comes with relation writes; "New" is a has-many child's.
  const canCreate = !card && !many && !viaTab && Boolean(child.abilities.create && fieldSchema?.['x-admin']?.writable_on_create)
  const viewAll = card?.query ?? tab?.list.view_all?.replace('{key}', encodeURIComponent(key))
  const recordPath = (row: Row) => spaPath.record(child.slug, display(row[child.id_field]))
  const open = (event: MouseEvent, row: Row) => {
    if (!child.abilities.get || row[child.id_field] == null || (event.target as HTMLElement).closest('a, button')) return
    if (event.metaKey || event.ctrlKey || event.button === 1) window.open(webBase + recordPath(row), '_blank', 'noopener')
    else navigate(recordPath(row))
  }
  const total = result?.total ?? null
  const pages = total !== null && result ? Math.max(1, Math.ceil(total / result.per_page)) : null
  const first = result && result.data.length ? (result.page - 1) * result.per_page + 1 : 0
  const last = result ? first + result.data.length - Math.min(1, result.data.length) : 0
  // Whether the shown page has rows after it: the footer is the shown page's, so it neither appears
  // nor goes while the next page loads. Next itself waits for that page.
  const shownMore = result?.has_more ?? (pages !== null && result ? result.page < pages : Boolean(result && result.data.length >= PER_PAGE))
  const hasNext = !frozen && shownMore
  const newChild = (
    <Button size="sm" onClick={() => navigate(spaPath.create(child.slug, `?fill%5B${encodeURIComponent(field)}%5D=${encodeURIComponent(key)}`))}>
      <Plus />{newRecordTitle(child)}
    </Button>
  )

  return (
    <Card data-resource-list={card?.id} className="relative overflow-hidden">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b px-4 py-2.5">
        <p className="text-sm font-medium">
          {list.label}
          {total !== null && <span className="ml-1.5 text-muted-foreground tabular-nums">{formatCount(total, result?.total_exact ?? true)}</span>}
          {tab?.list.through && <span className="ml-1.5 font-normal text-muted-foreground">{t('record.via', { label: via ? pluralOf(via, true) : tab?.list.through })}</span>}
        </p>
        <div className="flex items-center gap-2">
          <CompactListBar
            searchable={card?.search ?? (child.capabilities.searchable && child.fields.some((f) => f['x-admin']?.searchable))}
            onSearch={(value) => { setQ(value); if (page !== 1) onPage(1) }}
            href={viewAll == null ? undefined : spaPath.list(child.slug, viewAll ? `?${viewAll}` : '')}
          />
          {canCreate && newChild}
          {many && rel?.can_attach && (attaching
            ? <RelationPicker resource={parent!.slug} field={field} value={null} disabled={false} nullable={false} purpose="attach" onChange={(choice) => void run('attach', (choice as { value: unknown }).value)} />
            : <Button size="sm" onClick={() => setAttaching(true)}><Plus />{t('record.attach')}</Button>)}
        </div>
      </div>
      <div className="relative">
      <ListProgress active={frozen} since={state.since} />
      {error && <ListError message={error} overlay={Boolean(result?.data.length)} />}
      {!result && !error && (
        // Known empty: the empty state's own box. Otherwise the header the rows come with and
        // their remembered count (three when unseen), never shorter than the compact empty state.
        <Pending state={state.pending} className={canCreate ? 'min-h-[188px]' : 'min-h-[140px]'}>
          {knownRowCount(dataKey) === 0 ? <EmptyPlaceholder compact action={canCreate} /> : (
            <div className="overflow-x-auto">
              <table aria-hidden className="w-full text-sm">
                <RelatedHead columns={columns} pivot={pivot} menu={many && rel?.can_detach} placeholder />
                <tbody className="divide-y">
                  {Array.from({ length: rowCount(dataKey, COLD_ROWS, family) }, (_, index) => (
                    <tr key={index} className="h-10">{[...columns, ...pivot, ...(many && rel?.can_detach ? [null] : [])].map((_, cell) => <td key={cell} className="px-3 first:pl-4"><Skeleton className="h-4 w-full max-w-32" /></td>)}</tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Pending>
      )}
      {/* An empty page stays, dimmed and inert, while another page loads. */}
      {result && result.data.length === 0 && (
        <div data-stale={look} inert={frozen || undefined}>
          <EmptyState compact icon={<Inbox />} title={t('list.empty_yet', { label: pluralOf(child, true) })} action={canCreate ? newChild : undefined} />
        </div>
      )}
      <StaleStatus stale={state.stale} />
      {result && result.data.length > 0 && (
        <div className="overflow-x-auto">
          <table data-swap className="w-full text-sm max-sm:block">
            <RelatedHead columns={columns} pivot={pivot} menu={many && rel?.can_detach} sort={sort || child.default_sort || ''} onSort={child.capabilities.sortable ? (value) => { setSort(value); if (page !== 1) onPage(1) } : undefined} />
            <tbody key={state.dataKey ?? "none"} className="divide-y max-sm:block" data-stale={look} aria-busy={state.stale || undefined} inert={frozen || undefined}>
              {result.data.map((row) => (
                <tr key={display(row[child.id_field])} {...scope(`row:${display(row[child.id_field])}`)} data-tone={result.tones?.[display(row[child.id_field])]?.tone} className={cn('h-10 max-sm:relative max-sm:flex max-sm:h-auto max-sm:flex-wrap max-sm:items-center max-sm:gap-x-2 max-sm:gap-y-1 max-sm:px-4 max-sm:py-2.5', many && rel?.can_detach && 'max-sm:pr-12', child.abilities.get && 'cursor-pointer hover:bg-muted/40')} onClick={(event) => open(event, row)}>
                  <RelatedCells child={child} columns={columns} row={row} page={result} manifest={manifest} pivot={pivot} displayOf={displayOf} />
                  {many && rel?.can_detach && (
                    <td className="w-10 pr-2 max-sm:absolute max-sm:top-1.5 max-sm:right-1 max-sm:w-auto max-sm:p-0">
                      {result.row_actions?.[display(row[child.id_field])]?.[`@detach.${field}`] === null && (
                        <DropdownMenu label={t('list.row_actions')} items={[{ label: t('record.detach'), destructive: true, onSelect: () => void run('detach', row[child.id_field]) }]} trigger={<Button variant="ghost" size="icon" aria-label={t('list.open_row_menu')}><MoreHorizontal /></Button>} />
                      )}
                    </td>
                  )}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      </div>
      {result && (page > 1 || result.page > 1 || shownMore || (pages !== null && pages > 1)) && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-t px-4 py-2 text-sm">
          <span data-list-status className={cn('text-muted-foreground tabular-nums', staleClass(state))}>
            {result.data.length > 0 ? (total !== null ? t('list.range_of', { first, last, total: formatCount(total, result.total_exact ?? true) }) : t('list.range', { first, last })) : ''}
          </span>
          <Pager page={page} pages={pages !== null && page <= pages ? pages : null} hasNext={hasNext} loading={frozen} onPage={onPage} />
        </div>
      )}
    </Card>
  )
}

/**
 * [trim-2] A latest-child panel: a one-row card of a fixed height, reading the child's own
 * list with the published `query_template` filled in with the record's key. Its placeholder
 * reserves the row, so the row's arrival moves nothing.
 */
export function LatestPanel({ manifest, parent, parentId, list, parentKey }: {
  manifest: Manifest
  parent: ResourceSchema
  parentId: string
  list: RelatedList
  parentKey: unknown
}) {
  const child = manifest.resources.find((resource) => resource.slug === list.resource)
  const columns = useMemo(() => (child ? relatedColumns(child, list) : []), [child, list])
  const displayOf = useDisplays(columns)
  // A filtered or morph panel reads its newest child through the tab route.
  const viaTab = Boolean(list.via_tab && list.tab && list.sort)
  const params = viaTab
    ? new URLSearchParams({ sort: list.sort!, per_page: '1' })
    : new URLSearchParams((list.query_template ?? '').replace('{key}', encodeURIComponent(display(parentKey))))
  const fields = child ? fieldsFor(child, columns) : ''
  if (fields) params.set('fields', fields)
  const url = viaTab ? apiPath.tab(parent.slug, parentId, list.tab!, `?${params}`) : apiPath.list(list.resource, `?${params}`)
  const state = useData<Page>(relationKey(parent.slug, parentId, list.key, ''), url)
  if (!child || (!list.query_template && !viaTab)) return null
  const row = state.data?.data[0]
  // The record's tab of the same children, when it has one: the panel shows the newest, the tab all.
  const tabOfAll = (parent.related ?? []).find((other) => other.kind !== 'latest' && other.resource === list.resource && other.field === list.field)
  const table = (body: ReactNode) => (
    <table className="w-full table-fixed text-sm">
      <RelatedHead columns={columns} pivot={[]} />
      <tbody>{body}</tbody>
    </table>
  )
  return (
    <Card data-latest={list.key} className="h-[7.125rem] overflow-hidden">
      <div className="flex h-10 items-center justify-between gap-3 border-b px-4 text-sm">
        <p className="min-w-0 truncate font-medium">{list.label}</p>
        {tabOfAll && (
          <Link data-latest-all to={spaPath.record(parent.slug, parentId, `?tab=${encodeURIComponent(tabOfAll.key)}`)} className="shrink-0 text-brand hover:underline">
            {t('record.view_all_of', { label: pluralOf(child, true) })}
          </Link>
        )}
      </div>
      {state.error && !state.data ? (
        <ListError message={state.error.message} overlay={false} />
      ) : !state.data ? (
        <Pending state={state.pending}>
          {table(<tr className="h-10">{columns.map((field) => <td key={field['x-admin']!.name} className="px-3 first:pl-4"><Skeleton className="h-4 w-full max-w-32" /></td>)}</tr>)}
        </Pending>
      ) : row ? (
        table(
          <tr className="h-10 hover:bg-muted/40">
            <RelatedCells child={child} columns={columns} row={row} page={state.data} manifest={manifest} pivot={[]} displayOf={displayOf} />
          </tr>,
        )
      ) : (
        <p className="flex h-[4.5rem] items-center px-4 text-sm text-muted-foreground">{t('record.none_visible', { label: pluralOf(child, true) })}</p>
      )}
    </Card>
  )
}
