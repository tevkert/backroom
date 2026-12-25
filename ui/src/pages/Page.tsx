import { MoreHorizontal, SearchX, Zap } from 'lucide-react'
import { type ReactNode, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { ApiError, api, isGenericInvalid, recordChanged } from '../api/client'
import type { ActionSchema, ApiErrorBody, BoardFilterDef, DashboardItem, Labels, Manifest, PageActions, PageBoard, PageManifest, PageRecord, PageSection, PageTab, Row, SectionResponse, WidgetData, WriteReply } from '../api/types'
import { ActionModal, refusedWhileReadOnly } from '../components/ActionModal'
import { ResourceLists } from '../components/ResourceListCard'
import { Board, Slot } from '../components/Board'
import { BoardFilterBar, useBoardFilters } from '../components/BoardFilters'
import { useToast } from '../components/feedback'
import { PageHeader } from '../components/Shell'
import { Alert, Button, Card, CardHeader, DropdownMenu, EmptyState, Pending, ReadOnlySession, Skeleton, tabArrowKeys } from '../components/ui'
import { objectFields, resourceFields, SchemaForm } from '../forms/SchemaForm'
import { prefetch, revoke, setData, startWrite, useData, useGeneration, useRevoked, writeCurrent, writeLanded } from '../lib/data'
import { useFailureFocus } from '../lib/failureFocus'
import { type BoardValues, filterPairs, readFilters } from '../lib/boardFilters'
import { pageItemKey, pageItemUrl, sectionIdentity, sectionKey, sectionUrl } from '../lib/keys'
import { usePendingFlag } from '../lib/pending'
import { cn } from '../lib/utils'
import { type ActionOwner, pageSections, resolveActions, type ResolvedAction } from '../lib/pageOwner'
import { navigate, useLocation, useQuery } from '../router'
import { datesBound, firstFast, ItemSlotCard, useItemFeed } from './Dashboard'
import { type CardMeta, type CardState, refreshFailure } from '../components/cards'
import { t } from '../i18n'
import { ExtensionElement } from '../extensions/ExtensionElement'
import { scope as region, target } from '../lib/landmarks'
import { useDefined } from '../extensions/registry'
import { boardDrawsChart, preloadCharts } from '../components/charts/LazyChart'

/** The page `id` the manifest lists for this actor, if any. */
export const pageOf = (manifest: Manifest, id: string): PageManifest | undefined => manifest.pages?.find((page) => page.id === id)

/** The tab `?tab=` names, or the first visible one (none on a page without tabs). */
export function activeTab(page: PageManifest | undefined, search: string): PageTab | null {
  const tabs = page?.tabs ?? []
  const id = new URLSearchParams(search).get('tab')
  return tabs.find((tab) => tab.id === id) ?? tabs[0] ?? null
}

/** `search` with its `tab` set to `id` (the filter parameters stay as they are). */
function withTab(search: string, id: string): string {
  const kept = search
    .replace(/^\?/, '')
    .split('&')
    .filter((pair) => pair !== '' && ([...new URLSearchParams(pair).keys()][0] ?? '') !== 'tab')
  return `?${[...kept, `tab=${encodeURIComponent(id)}`].join('&')}`
}

/**
 * The page route's preload: no gate (every box comes from the manifest), but each board item and
 * each record section is requested now, the section under the key its form reads. With tabs, only
 * the shared blocks and the active tab's.
 */
export function preloadPage(manifest: Manifest, id: string, search: string, navigationId: number, { navigation = true }: { navigation?: boolean } = {}): null {
  const page = pageOf(manifest, id)
  // The board filters the URL sets, checked as the page checks them.
  const { values } = readFilters(search, page?.filters ?? NO_FILTERS)
  for (const section of [...(page?.sections ?? []), ...(activeTab(page, search)?.sections ?? [])]) {
    if (section.kind === 'board') {
      // A navigation loads the charts' code beside a native board that may draw one; a hover only reads.
      if (navigation && !page?.element && boardDrawsChart(section.items)) preloadCharts()
      // Server-cached items first, as on the dashboard: they answer fast and free a connection.
      for (const item of firstFast(section.items)) {
        const pairs = filterPairs(values, item.filters ?? [])
        void prefetch(pageItemKey(id, item.id, null, pairs), pageItemUrl(id, item.id, null, pairs), navigationId)
      }
    } else if (section.kind === 'record') void prefetch(sectionKey(section.resource, id, section.section), sectionUrl(id, section.section), navigationId)
  }
  return null
}

/**
 * The identities a manifest's pages hold: their items and record sections, every tab's included
 * (a reload revokes the ones it drops, shown or not).
 */
export function pageIdentities(manifest: Manifest): string[] {
  return (manifest.pages ?? []).flatMap((page) =>
    pageSections(page).flatMap((section) =>
      section.kind === 'board' ? section.items.map((item) => `item:${page.id}/${item.id}`) : section.kind === 'record' ? [sectionIdentity(page.id, section.section)] : [],
    ),
  )
}

const NO_FILTERS: BoardFilterDef[] = []

function PageBoardView({ manifest, page, board, values, marks, label }: { manifest: Manifest; page: PageManifest; board: PageBoard; values: BoardValues; marks: boolean[]; label: string }) {
  return (
    <>
    <Board max={board.columns} flow={board.flow} label={label}>
      {board.items.map((item, index) => (
        <Slot key={item.id} id={item.id} span={item.span} rows={item.rows} label={item.title} stats={item.stats}>
          <ItemSlotCard
            item={{ ...item, poll: item.poll ?? board.poll }}
            values={values}
            bound={datesBound(item, page.filters ?? NO_FILTERS)}
            at={(range, filters) => [pageItemKey(page.id, item.id, range, filters), pageItemUrl(page.id, item.id, range, filters)]}
            identity={`item:${page.id}/${item.id}`}
            seam={{ pageId: page.id }}
            mark={marks[index]}
          />
        </Slot>
      ))}
    </Board>
    <ResourceLists manifest={manifest} lists={board.resource_lists} />
    </>
  )
}

/**
 * A record section's state: the read, the revocation, the form's snapshot (`start`, reset
 * on a sign-out, denial, identity change or revocation), the save in flight, its failure and a
 * conflict's notice, and `save`, which resolves the reply, or `null` when the save was superseded,
 * revoked, reloaded on a conflict, or failed. `RecordSection` renders it; a page element gets it as a
 * `SectionFeed`.
 */
export function useSectionFeed(page: PageManifest, section: PageRecord, follow = false) {
  const key = sectionKey(section.resource, page.id, section.section)
  const url = sectionUrl(page.id, section.section)
  const identity = sectionIdentity(page.id, section.section)
  const scope = `section:${page.id}:${section.section}`
  const state = useData<SectionResponse>(key, url)
  const revoked = useRevoked(identity)
  const generation = useGeneration()
  const toast = useToast()
  const readOnlySession = useContext(ReadOnlySession)
  const [start, setStart] = useState<SectionResponse | null>(null)
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<ApiError | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [discarded, setDiscarded] = useState<Record<string, unknown> | null>(null)
  // A sign-out, denial, identity change or revocation drops the form's snapshot and its conflict
  // state; the reply of a save in flight is then never stored (`writeCurrent`).
  const [seen, setSeen] = useState({ generation, revoked })
  if (seen.generation !== generation || seen.revoked !== revoked) {
    setSeen({ generation, revoked })
    setStart(null)
    setFailure(null)
    setNotice(null)
    setDiscarded(null)
  }
  // A page element's feed (`follow`) takes each read while no save is in flight,
  // so its next save sends the version it shows; the form keeps its snapshot.
  useEffect(() => {
    if (state.data && !revoked && (start === null || (follow && !busy)) && state.data !== start) setStart(state.data)
  }, [state.data, start, revoked, follow, busy])
  const save = async (values: Record<string, unknown>): Promise<WriteReply | null> => {
    if (!start) return null
    // After a conflict reload, clicking Save with no new edits would send an empty patch and claim success.
    if (notice && Object.keys(values).length === 0) return null
    // A session that can't write refuses here, as the server would, without sending the save.
    if (readOnlySession) {
      setNotice(null)
      setDiscarded(null)
      setFailure(new ApiError(403, { code: 'forbidden', key: 'impersonation.read_only', params: {}, message: t('impersonation.ui.read_only_form') }))
      return null
    }
    setBusy(true)
    setFailure(null)
    setNotice(null)
    setDiscarded(null)
    const ticket = startWrite(scope)
    const moved = () => writeLanded(ticket, []) && !writeCurrent(ticket, [])
    try {
      // The `resource` hint: the save refreshes its own resource's reads once, and no other's.
      const reply = await api.patch<WriteReply>(url, values, start.version, section.resource)
      if (!writeCurrent(ticket, [key])) {
        // The form started over, or went, with the person's new rights: a toast says that it saved.
        if (moved()) toast({ tone: 'positive', title: t('form.changes_saved') })
        return null
      }
      if (reply.data === null) {
        // (b) Saved, but the actor may no longer view the row: nothing of it is kept.
        revoke(identity, { revalidate: false })
        setStart(null)
        return null
      }
      // (a) The form restarts from the reply, so the next save sends its version.
      setData(key, reply, url)
      setStart(reply as SectionResponse)
      toast({ tone: 'positive', title: t('form.changes_saved') })
      return reply
    } catch (reason) {
      const refused = () => {
        if (moved()) toast({ tone: 'critical', title: t('form.save_failed'), description: (reason as Error).message })
        return null
      }
      if (!writeCurrent(ticket, [key])) return refused()
      let failed = reason
      if (recordChanged(reason)) {
        // The latest section, through its own route; the form restarts from it.
        try {
          const latest = await api.get<SectionResponse>(url)
          if (!writeCurrent(ticket, [key])) return refused()
          setData(key, latest, url)
          setStart(latest)
          setNotice(t('page.section_changed'))
          setDiscarded(Object.keys(values).length > 0 ? values : null)
          return null
        } catch (fetchFailure) {
          if (!writeCurrent(ticket, [key])) return refused()
          failed = fetchFailure
        }
      }
      // A current 404, from the save or its conflict reload, ends the section as
      // the no-data reply does: revoked, its row cleared, "unavailable".
      if (failed instanceof ApiError && failed.status === 404) {
        revoke(identity, { revalidate: false })
        setStart(null)
        return null
      }
      setFailure(failed instanceof ApiError ? failed : new ApiError(0, { code: 'network_error', message: (failed as Error).message }))
      return null
    } finally {
      setBusy(false)
    }
  }

  const unavailable = revoked || (!start && state.error instanceof ApiError && state.error.status === 404)
  // Edit authority comes from the latest successful read (a refresh that says
  // `editable: false` makes the form read-only); the form's values stay its snapshot's.
  const latest = state.data ?? start
  const editable = Boolean(latest) && section.abilities.update && latest!.editable !== false && latest!.abilities?.update !== false
  return { url, state, revoked, start, busy, failure, notice, discarded, clearDiscarded: () => setDiscarded(null), save, unavailable, editable, readOnlySession }
}

/**
 * A record section: the record's form, read and saved only through the section's routes and
 * key (its key column never reaches the browser). Read-only without `abilities.update` or when the
 * reply's `editable` is false; "unavailable" in the same box after a `404` or a revocation.
 */
function RecordSection({ page, section }: { page: PageManifest; section: PageRecord }) {
  const { url, state, revoked, start, busy, failure, notice, discarded, clearDiscarded, save, unavailable, editable } = useSectionFeed(page, section)
  const [restored, setRestored] = useState<Record<string, unknown> | undefined>(undefined)
  const failed = useFailureFocus(failure)
  const fields = resourceFields(section.fields, 'edit')
  const readOnlySession = useContext(ReadOnlySession)
  /**
   * The placeholder, "unavailable" and the load error fill the box of the section's own form: an
   * invisible, inert copy with no values (a fixed estimate missed the image
   * box, help text and the one-column grid on phones).
   * Fixed-height kinds match the loaded form exactly; a field a condition shows, or a repeater's
   * items, follow the data.
   */
  const sized = (cover: ReactNode) => (
    <div className="grid p-5">
      <div data-sizer inert aria-hidden="true" className="invisible [grid-area:1/1]">
        <SchemaForm fields={fields} resource={section.resource} submitLabel={t('form.save_changes')} changedOnly readOnly={!section.abilities.update} readOnlySession={readOnlySession} files={{ base: url }} onSubmit={() => {}} unmarked />
      </div>
      <div className="min-w-0 [grid-area:1/1]">{cover}</div>
    </div>
  )
  const placeholder = usePendingFlag(!start && !state.error && !revoked, state.since)

  let body
  if (unavailable) {
    body = sized(<div className="flex h-full items-center justify-center"><EmptyState icon={<SearchX />} title={t('page.section_unavailable')} description={t('page.section_unavailable_help')} /></div>)
  } else if (!start && state.error) {
    body = sized(<Alert tone="critical" title={t('page.section_load_failed')}>{state.error.message}</Alert>)
  } else if (!start) {
    body = <Pending state={placeholder === 'idle' ? 'waiting' : placeholder}>{sized(<Skeleton className="h-full w-full rounded-lg" />)}</Pending>
  } else {
    const fieldErrors = failure?.body.fields && Object.keys(failure.body.fields).length > 0
    body = (
      <div className="p-5">
        {notice && (
          <Alert className="mb-4" tone="warning" title={t('form.reloaded')}>
            <p>{notice}</p>
            {discarded && editable && (
              <div className="mt-2">
                <Button size="sm" variant="outline" onClick={() => { setRestored({ ...discarded }); clearDiscarded() }}>{t('record.overwrite')}</Button>
              </div>
            )}
          </Alert>
        )}
        {failure && (!fieldErrors || !isGenericInvalid(failure)) && <Alert ref={failed} tabIndex={-1} className="mb-4 scroll-mt-20 outline-none" tone="critical" title={t('form.save_failed')}>{failure.message}</Alert>}
        <SchemaForm
          fields={fields}
          initial={start.data}
          prefill={restored}
          resource={section.resource}
          labels={start.labels}
          relations={start.relations ?? {}}
          truncated={start.truncated}
          submitLabel={t('form.save_changes')}
          busy={busy}
          review={failure?.body}
          errors={failure?.body.fields}
          changedOnly
          readOnly={!editable}
          readOnlySession={readOnlySession}
          files={{ base: url }}
          onSubmit={async (values) => {
            const reply = await save(values)
            if (reply) setRestored(undefined)
          }}
        />
      </div>
    )
  }
  return (
    <Card data-section={section.section} {...region(`section:${section.section}`)}>
      {/* A settings page's one record is titled by the page itself: no second heading saying the same. */}
      {section.title !== page.title && <CardHeader title={section.title} />}
      {body}
    </Card>
  )
}

type Owner = ActionOwner

type Run = (resource: Owner, action: ActionSchema, preset?: Record<string, unknown>, onSync?: (input: Record<string, unknown>) => void) => void

/** One action a page element may run with `host.runAction`. */
export interface PageActionDescriptor {
  resource: string
  action: string
  label: string
  side_effect: string
  place: 'header' | 'group' | 'inline'
  section: string | null
}

/**
 * A page's actions with their schemas: the header's, each action section's (`of`), and
 * every one of them as descriptors (`all`: the header's, then the groups' of the shared sections and
 * every tab, each `resource:action` once).
 */
export function usePageActions(manifest: Manifest, page: PageManifest) {
  return useMemo(() => {
    const header = resolveActions(manifest, page.actions)
    const of = (section: PageActions) => resolveActions(manifest, section.actions)
    return { header, of }
  }, [manifest, page])
}

/** The page's actions as descriptors: the header's, then the groups' of the shared sections and every tab, each `resource:action` once. */
function describeActions(page: PageManifest, { header, of }: ReturnType<typeof usePageActions>): PageActionDescriptor[] {
  const all: PageActionDescriptor[] = []
  const seen = new Set<string>()
  const add = (entries: ResolvedAction[], place: PageActionDescriptor['place'], section: string | null) => {
    for (const { owner, schema } of entries) {
      const key = `${owner.slug}:${schema.name}`
      if (seen.has(key)) continue
      seen.add(key)
      all.push({ resource: owner.slug, action: schema.name, label: schema.label, side_effect: schema.side_effect, place, section })
    }
  }
  add(header, 'header', null)
  for (const section of pageSections(page)) {
    if (section.kind === 'actions') add(of(section), section.inline ? 'inline' : 'group', section.id)
  }
  return all
}

/** The page's header actions: at most two buttons, the rest in "⋯"; each opens the action's modal. */
function HeaderActions({ actions, onRun }: { actions: ResolvedAction[]; onRun: Run }) {
  const shown = actions.length > 2 ? actions.slice(0, 1) : actions
  const rest = actions.slice(shown.length)
  return (
    <>
      {shown.map(({ owner, schema }) => <Button key={`${owner.slug}:${schema.name}`} size="sm" variant="outline" {...target(`action:${owner.slug}:${schema.name}`)} onClick={() => onRun(owner, schema)}><Zap />{schema.label}</Button>)}
      {rest.length > 0 && (
        <DropdownMenu
          label={t('action.more_actions')}
          items={rest.map(({ owner, schema }) => ({ label: schema.label, icon: <Zap />, target: `action:${owner.slug}:${schema.name}`, onSelect: () => onRun(owner, schema) }))}
          trigger={<Button size="icon" variant="outline" aria-label={t('action.more_actions')}><MoreHorizontal /></Button>}
        />
      )}
    </>
  )
}

/**
 * A group of action buttons in a titled card, or (inline) one shared input form with a
 * submit button per action. Each button opens the action's own modal (with the form's values), so it
 * keeps its confirm, dry run, approval, queue and secret handling. Nothing shows without a button.
 */
function PageActionsSection({ actions, section, onRun }: { actions: ResolvedAction[]; section: PageActions; onRun: Run }) {
  const readOnlySession = useContext(ReadOnlySession)
  const [synced, setSynced] = useState<Record<string, unknown> | undefined>(undefined)
  if (actions.length === 0) return null
  const first = actions[0]
  // A session that can't write: the actions it would refuse say why; with none left, the form is read-only.
  const refused = (schema: ActionSchema) => readOnlySession && refusedWhileReadOnly(schema)
  const allRefused = actions.every(({ schema }) => refused(schema))
  const fields = section.inline ? objectFields(first.schema.input_schema) : []
  const fieldNames = new Set(fields.map((field) => field.name))
  // One action that writes among checks is the group's main button.
  const writers = actions.filter(({ schema }) => schema.side_effect !== 'read_only').length
  return (
    <Card data-section={section.id} data-actions={section.inline ? 'inline' : 'group'} {...region(`section:${section.id}`)}>
      {section.label && <CardHeader title={section.label} />}
      <div className={cn('p-5', section.label && 'pt-0')}>
        {section.inline ? (
          <SchemaForm
            initial={synced}
            fields={fields}
            resource={first.owner.slug}
            action={first.schema.name}
            submitLabel={first.schema.label}
            submits={actions.map(({ owner, schema }) => ({ key: `${owner.slug}:${schema.name}`, label: schema.label, destructive: schema.side_effect === 'destructive', primary: schema.side_effect === 'mutating' && writers === 1, target: `action:${owner.slug}:${schema.name}`, refused: refused(schema) }))}
            readOnlySession={allRefused}
            onSubmit={(values, key) => {
              const chosen = actions.find(({ owner, schema }) => `${owner.slug}:${schema.name}` === key) ?? first
              // Keep the shared inline form in sync if a file or value is replaced inside the action modal.
              const sync = (used: Record<string, unknown>) => {
                const next: Record<string, unknown> = { ...values }
                let changed = false
                for (const [name, value] of Object.entries(used)) {
                  if (!fieldNames.has(name)) continue
                  if (!Object.is(values[name], value)) {
                    next[name] = value
                    changed = true
                  }
                }
                if (changed) setSynced(next)
              }
              onRun(chosen.owner, chosen.schema, values, sync)
            }}
          />
        ) : (
          <div className="flex flex-wrap gap-2">
            {actions.map(({ owner, schema }) => (
              <Button key={`${owner.slug}:${schema.name}`} size="sm" variant={schema.side_effect === 'destructive' ? 'destructive' : 'outline'} {...target(`action:${owner.slug}:${schema.name}`)} onClick={() => onRun(owner, schema)}><Zap />{schema.label}</Button>
            ))}
          </div>
        )}
      </div>
    </Card>
  )
}

/**
 * The page's tabs: the active one (`?tab=`, else the first) and `select`, which replaces
 * the URL's `tab`, keeping its filters.
 */
export function usePageTabs(page: PageManifest) {
  const path = useLocation()
  const search = useQuery()
  const active = activeTab(page, search)
  const select = (id: string) => {
    if (id !== active?.id && (page.tabs ?? []).some((tab) => tab.id === id)) navigate(`${path}${withTab(search, id)}`, { replace: true })
  }
  return { active, tabs: page.tabs ?? [], select }
}

/** The tab strip; a switch replaces the URL's `tab`, keeping its filters. */
function TabStrip({ tabs, active, select }: { tabs: PageTab[]; active: PageTab; select: (id: string) => void }) {
  return (
    <div role="tablist" aria-label={t('page.tabs')} onKeyDown={tabArrowKeys} className="flex gap-1 overflow-x-auto border-b">
      {tabs.map((tab) => {
        const selected = tab.id === active.id
        return (
          <button
            key={tab.id}
            type="button"
            role="tab"
            id={`page-tab-${tab.id}`}
            aria-selected={selected}
            aria-controls="page-tab-panel"
            tabIndex={selected ? 0 : -1}
            onClick={() => !selected && select(tab.id)}
            className={cn('-mb-px shrink-0 border-b-2 px-3 py-2 text-sm font-medium whitespace-nowrap outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset', selected ? 'border-brand text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground')}
          >
            {tab.label}
          </button>
        )
      })}
    </div>
  )
}

/** `/pages/{id}`: the page's header actions, its shared sections, then its tabs. */
export function PageView({ manifest, page }: { manifest: Manifest; page: PageManifest }) {
  const [running, setRunning] = useState<{ resource: Owner; action: ActionSchema; preset?: Record<string, unknown>; onSync?: (input: Record<string, unknown>) => void } | null>(null)
  const filters = useBoardFilters(page.filters ?? NO_FILTERS)
  const { active: tab, select } = usePageTabs(page)
  // Switching tabs (by click or history) changes only the query, so the route preloader does not
  // run; warm the chart code when the newly active tab holds a native chart board.
  const prevTab = useRef<string | undefined>(tab?.id)
  useEffect(() => {
    if (tab?.id === prevTab.current) return
    prevTab.current = tab?.id
    if (!page.element && (tab?.sections ?? []).some((section) => section.kind === 'board' && boardDrawsChart(section.items))) preloadCharts()
  }, [tab?.id, tab?.sections, page.element])
  const actions = usePageActions(manifest, page)
  const run: Run = (resource, action, preset, onSync) => setRunning({ resource, action, preset, onSync })
  // A widget in both the shared board and the active tab is a landmark on its first card
  // only. Boards render in document order below, each marking the ids it is first to show.
  const seen = new Set<string>()
  // Each board is a region with a name of its own: the page's, or its tab's, numbered when a part
  // of the page holds more than one.
  const boardLabel = (sections: PageSection[], index: number, base: string) => {
    const boards = sections.flatMap((section, at) => (section.kind === 'board' ? [at] : []))
    return boards.length > 1 ? `${base} (${boards.indexOf(index) + 1})` : base
  }
  const render = (section: PageSection, index: number, scope: string) =>
    section.kind === 'board' ? (
      <PageBoardView
        manifest={manifest}
        key={`${scope}board:${index}`}
        page={page}
        board={section}
        values={filters.values}
        marks={section.items.map((item) => !seen.has(item.id) && !!seen.add(item.id))}
        label={scope && tab ? boardLabel(tab.sections, index, `${page.title} · ${tab.label}`) : boardLabel(page.sections, index, page.title)}
      />
    ) : section.kind === 'record' ? (
      <RecordSection key={section.section} page={page} section={section} />
    ) : (
      <PageActionsSection key={section.id} actions={actions.of(section)} section={section} onRun={run} />
    )
  const body = (
    <div className="space-y-4">
      {page.sections.map((section, index) => render(section, index, ''))}
      {tab && page.tabs && (
        <>
          <TabStrip tabs={page.tabs} active={tab} select={select} />
          <div role="tabpanel" id="page-tab-panel" aria-labelledby={`page-tab-${tab.id}`} className="space-y-4">
            {tab.sections.map((section, index) => render(section, index, `${tab.id}:`))}
          </div>
        </>
      )}
    </div>
  )
  return (
    <>
      <PageHeader title={page.title} actions={<HeaderActions actions={actions.header} onRun={run} />} />
      <BoardFilterBar filters={page.filters ?? NO_FILTERS} values={filters.values} onChange={filters.set} page={page.id} />
      {/* An element page keeps its header and filter bar; the element replaces the body. */}
      {page.element ? <PageElementHost tag={page.element} page={page} active={tab} select={select} filters={filters} actions={actions} fallback={body} /> : body}
      {running && (
        <ActionModal
          slug={running.resource.slug}
          action={running.action}
          targetIds={[]}
          noun={running.resource}
          preset={running.preset}
          page={page.id}
          onInputUsed={running.onSync}
          onClose={() => setRunning(null)}
        />
      )}
    </>
  )
}

// --- The page body's element --------------------------------------------------------

/** One board item's feed, as a page element gets it. */
export interface ItemFeed {
  item: DashboardItem
  data: WidgetData | null
  loading: boolean
  stale: boolean
  error: { message: string; trace_id?: string } | null
  revoked: boolean
  range: string | null
  setRange(range: string): void
  refresh(): void
}

/** One record section's feed, as a page element gets it. */
export interface SectionFeed {
  section: PageRecord
  data: Row | null
  labels?: Labels
  version: string | null
  editable: boolean
  loading: boolean
  saving: boolean
  error: ApiErrorBody | null
  notice: string | null
  revoked: boolean
  save(patch: Record<string, unknown>): Promise<WriteReply | null>
}

/** Drift minor 7: publishes a feed under its id (`undefined` removes it); headless sources call it. */
type Publish<T> = (id: string, feed: T | undefined) => void

/** A page's feeds by id, frozen once published to, and their `Publish`. */
function useFeeds<T>(): [Record<string, T>, Publish<T>] {
  const [feeds, setFeeds] = useState<Record<string, T>>({})
  const [publish] = useState(() => (id: string, feed: T | undefined) =>
    setFeeds((current) => {
      if (feed === undefined ? !Object.hasOwn(current, id) : current[id] === feed) return current
      const { [id]: _dropped, ...rest } = current
      return Object.freeze(feed === undefined ? rest : { ...current, [id]: feed })
    }),
  )
  return [feeds, publish]
}

/** Publishes `feed` under `id` while mounted. */
function usePublished<T>(publish: Publish<T>, id: string, feed: T) {
  useLayoutEffect(() => publish(id, feed), [publish, id, feed])
  useLayoutEffect(() => () => publish(id, undefined), [publish, id])
}

/** One board item's feed, its callbacks reaching the latest meta through `latest`. */
export const itemFeed = (item: DashboardItem, card: CardState, loading: boolean, range: string | null, latest: { current: CardMeta }) => ({
  item,
  data: card.data,
  loading,
  stale: card.stale,
  error: card.error ?? refreshFailure(card),
  revoked: Boolean(card.revoked),
  range,
  setRange: (next: string) => latest.current.onRange?.(next),
  refresh: () => latest.current.onRefresh?.(),
})

/** One record section's feed. */
export const sectionFeed = (
  section: PageRecord,
  { start, editable, loading, busy, error, notice, unavailable, save }: { start: { data: Row; labels?: Labels; version: string | null } | null; editable: boolean; loading: boolean; busy: boolean; error: ApiErrorBody | null; notice: string | null; unavailable: boolean; save: (patch: Record<string, unknown>) => Promise<WriteReply | null> },
) => ({
  section,
  data: start?.data ?? null,
  labels: start?.labels,
  version: start?.version ?? null,
  editable,
  loading,
  saving: busy,
  error,
  notice,
  revoked: unavailable,
  save,
})

/** A board item's feed source: `useItemFeed` with the page's key, URL and identity; renders nothing. */
function ItemFeedSource({ store, page, item, values }: { store: Publish<ItemFeed>; page: PageManifest; item: DashboardItem; values: BoardValues }) {
  const feed = useItemFeed(item, {
    values,
    bound: datesBound(item, page.filters ?? NO_FILTERS),
    at: (range, filters) => [pageItemKey(page.id, item.id, range, filters), pageItemUrl(page.id, item.id, range, filters)],
    identity: `item:${page.id}/${item.id}`,
  })
  const { meta, card, state } = feed
  const loading = state.revalidating || state.previous || Boolean(meta.refreshing) || (!card.data && !card.error && !card.revoked)
  // The callbacks reach the latest feed through `latest`, so the published feed changes only with its data.
  const latest = useRef(meta)
  latest.current = meta
  const stable = useMemo<ItemFeed>(
    () => itemFeed(item, card, loading, meta.range, latest),
    // A failed refresh (the shown data kept) is an `error` too, as a widget element's.
    [item, card.data, loading, card.stale, card.error?.message, card.error?.trace_id, card.refreshError, card.refreshMessage, card.refreshTrace, card.revoked, meta.range],
  )
  usePublished(store, item.id, stable)
  return null
}

/** A record section's feed source: `useSectionFeed`; renders nothing. */
function SectionFeedSource({ store, page, section }: { store: Publish<SectionFeed>; page: PageManifest; section: PageRecord }) {
  const { state, start, busy, failure, notice, save, unavailable, editable, readOnlySession } = useSectionFeed(page, section, true)
  const saveRef = useRef(save)
  saveRef.current = save
  const feed = useMemo<SectionFeed>(
    () =>
      sectionFeed(section, {
        start: start ?? null,
        // The section's own form shows Save disabled with the session's reason; an element is told it can't edit.
        editable: Boolean(editable) && !readOnlySession,
        loading: !start && !state.error && !unavailable,
        busy,
        // A load that failed without a reply is a `network_error`, as a failed save is.
        error: failure?.body ?? (!start && state.error && !unavailable ? (state.error instanceof ApiError ? state.error.body : { code: 'network_error', message: state.error.message }) : null),
        notice,
        unavailable,
        save: (patch: Record<string, unknown>) => saveRef.current(patch),
      }),
    [section, start, editable, readOnlySession, state.error, unavailable, busy, failure, notice],
  )
  usePublished(store, section.section, feed)
  return null
}

/**
 * The page body's element. Its feed sources mount only while the tag is live (drift
 * minor 7): before it is defined, and after it breaks, the standard body renders with its own reads.
 */
function PageElementHost({ tag, page, active, select, filters, actions, fallback }: { tag: string; page: PageManifest; active: PageTab | null; select: (id: string) => void; filters: { values: BoardValues; set: (values: BoardValues) => void }; actions: ReturnType<typeof usePageActions>; fallback: ReactNode }) {
  const live = useDefined(tag)
  // The element connects once its sources have published, never with empty feeds.
  const [ready, setReady] = useState(false)
  useLayoutEffect(() => setReady(live), [live])
  const descriptors = useMemo(() => describeActions(page, actions), [page, actions])
  const [itemFeeds, items] = useFeeds<ItemFeed>()
  const [sectionFeeds, sections] = useFeeds<SectionFeed>()
  // The shared sections and the active tab's, as the standard body fetches them.
  const { boardItems, records } = useMemo(() => {
    const shown = [...page.sections, ...(active?.sections ?? [])]
    return {
      boardItems: shown.flatMap((section) => (section.kind === 'board' ? section.items.map((item) => ({ ...item, poll: item.poll ?? section.poll })) : [])),
      records: shown.filter((section): section is PageRecord => section.kind === 'record'),
    }
  }, [page, active])
  const latest = useRef({ filters, select })
  latest.current = { filters, select }
  const tabs = useMemo(
    () => ({ activeId: active?.id ?? null, items: (page.tabs ?? []).map((tab) => ({ id: tab.id, label: tab.label })), select: (id: string) => latest.current.select(id) }),
    [active?.id, page.tabs],
  )
  const filterFeed = useMemo(
    () => ({
      values: filters.values,
      set: (name: string, value: unknown) => latest.current.filters.set({ ...latest.current.filters.values, [name]: String(value ?? '') }),
      reset: () => latest.current.filters.set(readFilters('', page.filters ?? NO_FILTERS).values),
    }),
    [filters.values, page.filters],
  )
  return (
    <>
      {live && boardItems.map((item) => <ItemFeedSource key={item.id} store={items} page={page} item={item} values={filters.values} />)}
      {live && records.map((section) => <SectionFeedSource key={section.section} store={sections} page={page} section={section} />)}
      {(!live || ready) && <ExtensionElement
        seam="page"
        tag={tag}
        props={{ page, tabs, filters: filterFeed, items: itemFeeds, sections: sectionFeeds, actions: descriptors }}
        context={{ pageId: page.id }}
        fallback={fallback}
        className="min-w-0"
        scope={{ page: page.id }}
      />}
    </>
  )
}
