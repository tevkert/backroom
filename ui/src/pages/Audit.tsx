import { Activity, Check, ChevronLeft, ChevronRight, Copy, Plus, X } from 'lucide-react'
import { type KeyboardEvent, type ReactNode, useEffect, useRef, useState } from 'react'
import type { ActorNames, AuditRow, Manifest, Page, ResourceSchema } from '../api/types'
import { sentence, sentenceParts, subjectLabel } from '../components/Activity'
import { ActorAvatar, ActorChip, actorTitle, BotLabel, kindOf, nameOf } from '../components/ActorChip'
import { Pager } from '../components/Pager'
import { PageHeader } from '../components/Shell'
import { MaskedValue } from '../components/Value'
import { Badge, Button, Card, Dialog, EmptyState, Input, ListError, Pending, Popover, Skeleton, StaleStatus } from '../components/ui'
import { moveAmongRows } from '../components/FilterPanel'
import { rememberRowCount, rowCount, staleClass, staleLook, useData, useGeneration } from '../lib/data'
import { queryOfKey } from '../lib/keys'
import { auditRequest, auditSearch as search } from './routes'
import { ListProgress } from '../components/ListProgress'
import { changedKeys, outcomeBadge, surfaceLabel } from '../lib/audit'
import { addDays, localDay, startOfDay } from '../lib/listState'
import { cn, formatDateTime, humanLabel } from '../lib/utils'
import { labelOf } from '../i18n/manifest'
import { Link, navigate, useQuery } from '../router'
import { activeLocale, T, t } from '../i18n'
import { isPageOwner, pageOwners, resourceOrPage } from '../lib/pageOwner'
import { spaPath } from '../api/paths'

type Reply = Page<AuditRow> & { actors?: ActorNames }

const PER_PAGE = 50
/** The audit page's own row-count family: a record's Activity tab, which reads `/audit` too, never shares it. */
const FAMILY = ['audit-page']

type FilterKind = { type: 'text' } | { type: 'one'; options: [string, string][] } | { type: 'many'; options: [string, string][] } | { type: 'day' }
interface FilterDef {
  key: string
  label: string
  kind: FilterKind
}

const outcomes = (): [string, string][] => [['ok', t('audit.filter.ok')], ['denied', t('audit.filter.refused')], ['error', t('audit.filter.failed')], ['pending_approval', t('audit.filter.pending')], ['expired', t('audit.filter.expired')]]
const surfaces = (): [string, string][] => ['web', 'api', 'mcp', 'cli', 'system', 'app'].map((surface) => [surface, surfaceLabel(surface)])
const events = [
  'resource.created', 'resource.updated', 'resource.reordered', 'resource.deleted', 'action.executed', 'action.requested', 'approval.requested',
  'approval.executed', 'approval.rejected', 'approval.denied', 'approval.expired', 'approval.stale', 'approval.withdrawn', 'resource.exported',
  'token.minted', 'token.updated', 'token.revoked', 'token.restored', 'resource.restored', 'resource.force_deleted',
  'impersonation.started', 'impersonation.stopped', 'impersonation.ended',
]

function filterDefs(manifest: Manifest): FilterDef[] {
  return [
    { key: 'actor', label: t('audit.filter.actor'), kind: { type: 'text' } },
    { key: 'actor_kind', label: t('audit.filter.actor_kind'), kind: { type: 'one', options: [['human', t('audit.filter.person')], ['agent', t('audit.filter.agent')], ['service', t('audit.filter.service')]] } },
    { key: 'resource', label: t('audit.filter.resource'), kind: { type: 'one', options: [...manifest.resources.map((resource) => [resource.slug, resource.plural_label] as [string, string]), ...pageOwners(manifest)] } },
    { key: 'event', label: t('audit.filter.event'), kind: { type: 'one', options: events.map((event) => [event, event]) } },
    { key: 'outcome', label: t('audit.filter.outcome'), kind: { type: 'many', options: outcomes() } },
    { key: 'surface', label: t('audit.filter.surface'), kind: { type: 'many', options: surfaces() } },
    { key: 'trace', label: t('audit.filter.trace'), kind: { type: 'text' } },
    { key: 'token', label: t('audit.filter.token'), kind: { type: 'text' } },
    // What was done while viewing as someone, and by which admin.
    { key: 'impersonated', label: t('audit.filter.impersonated'), kind: { type: 'one', options: [['true', t('audit.filter.impersonated_yes')], ['false', t('audit.filter.impersonated_no')]] } },
    { key: 'impersonator', label: t('audit.filter.impersonator'), kind: { type: 'text' } },
    // What agents did for a person.
    { key: 'on_behalf_of', label: t('audit.filter.on_behalf_of'), kind: { type: 'text' } },
    { key: 'from', label: t('audit.filter.from'), kind: { type: 'day' } },
    { key: 'to', label: t('audit.filter.until'), kind: { type: 'day' } },
  ]
}

const pad = (value: number) => String(value).padStart(2, '0')


/** One placeholder day: its header and rows of the real rows' fixed height. */
function AuditPlaceholder({ count }: { count: number }) {
  return (
    <div aria-hidden>
      <div className="flex h-[29px] items-center border-b bg-muted/40 px-4"><Skeleton className="h-3 w-16" /></div>
      <ul className="divide-y">
        {Array.from({ length: count }, (_, index) => (
          <li key={index} className="flex h-12 items-center gap-3 px-4">
            <Skeleton className="h-3.5 w-10" />
            <Skeleton className="size-5 rounded-full" />
            <Skeleton className="h-3.5 flex-1" />
          </li>
        ))}
      </ul>
    </div>
  )
}

export function Audit({ manifest }: { manifest: Manifest }) {
  const params = new URLSearchParams(useQuery())
  const query = search(params)
  const page = Number(params.get('page') ?? 1) || 1
  const defs = filterDefs(manifest)
  const request = auditRequest(query)
  const list = useData<Reply>(request.key, request.url, { keepPrevious: true })
  const result = list.data
  const frozen = list.previous
  const look = staleLook(list)
  const error = list.error?.message ?? null
  const [open, setOpen] = useState<AuditRow | null>(null)
  // The open sheet is a copy of a row: a sign-out or denial (a new cache generation) closes it.
  const generation = useGeneration()
  useEffect(() => setOpen(null), [generation])
  const [drafts, setDrafts] = useState<string[]>([])
  useEffect(() => {
    if (list.data && !frozen) rememberRowCount(request.key, list.data.data.length, FAMILY)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [list.data, frozen])

  const set = (key: string, value: string | null, { replace = false } = {}) => {
    const next = new URLSearchParams(params)
    if (value) next.set(key, value)
    else next.delete(key)
    next.delete('page')
    setDrafts((list) => list.filter((draft) => draft !== key))
    navigate(`/audit${search(next)}`, { replace })
  }
  const chips = useRef<HTMLDivElement>(null)
  // A filter typed into its chip (text, a day): the chip shows and its field takes focus.
  const edit = (key: string) => {
    if (!drafts.includes(key) && !params.get(key)) setDrafts((list) => [...list, key])
    requestAnimationFrame(() => chips.current?.querySelector<HTMLElement>(`[data-audit-filter="${key}"] input, [data-audit-filter="${key}"] select`)?.focus())
  }
  const setPage = (next: number) => {
    const out = new URLSearchParams(params)
    if (next > 1) out.set('page', String(next))
    else out.delete('page')
    navigate(`/audit${search(out)}`)
  }
  const active = defs.filter((def) => params.get(def.key) || drafts.includes(def.key))
  const names = result?.actors
  const resourceOf = (slug: string | null) => resourceOrPage(manifest, slug)

  const days: { day: string; rows: AuditRow[] }[] = []
  for (const row of result?.data ?? []) {
    const day = localDay(new Date(row.created_at))
    const last = days.at(-1)
    if (last?.day === day) last.rows.push(row)
    else days.push({ day, rows: [row] })
  }
  const today = localDay(new Date())
  const yesterday = addDays(today, -1)
  const pages = result?.total != null ? Math.max(1, Math.ceil(result.total / result.per_page)) : null
  // Whether the shown events were filtered: the empty state describes the query it answered.
  const shownParams = new URLSearchParams(list.dataKey ? queryOfKey(list.dataKey) : query)
  const shownFiltered = defs.some((def) => shownParams.get(def.key))

  return (
    <>
      <PageHeader title={t('audit.title')} description={t('audit.description')} />
      <div ref={chips} className="mb-3 flex flex-wrap items-center gap-2">
        {active.map((def) => (
          <FilterChip key={def.key} def={def} value={params.get(def.key) ?? ''} onChange={(value) => set(def.key, value)} onRemove={() => set(def.key, null)} />
        ))}
        <AddFilter defs={defs} params={params} onEdit={edit} onSet={set} />
        {active.length > 0 && (
          <Button size="sm" variant="ghost" onClick={() => {
            setDrafts([])
            navigate('/audit')
          }}><X />{t('form.clear')}</Button>
        )}
      </div>
      <Card className="relative overflow-hidden">
        <ListProgress active={frozen} since={list.since} />
        {error && <ListError message={error} overlay={Boolean(result?.data.length)} />}
        {!result && !error && <Pending state={list.pending}><AuditPlaceholder count={rowCount(request.key, PER_PAGE, FAMILY)} /></Pending>}
        {/* An empty result stays, dimmed and inert, while the next filter loads: the card never
            shrinks to its border and grows back. */}
        {result?.data.length === 0 && (
          <div data-stale={look} inert={frozen || undefined}>
            <EmptyState icon={<Activity />} title={shownFiltered ? t('audit.none_matching') : t('audit.none')} />
          </div>
        )}
        <StaleStatus stale={list.stale} />
        <div key={list.dataKey ?? 'none'} data-swap data-stale={look} aria-busy={list.stale || undefined} inert={frozen || undefined}>
          {days.map(({ day, rows }) => (
            <section key={day} aria-label={day}>
              <h2 className="flex h-[29px] items-center border-b bg-muted/40 px-4 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
                {day === today ? t('time.today') : day === yesterday ? t('time.yesterday') : startOfDay(day).toLocaleDateString(activeLocale(), { dateStyle: 'medium' })}
              </h2>
              <ul className="divide-y">
                {rows.map((row) => (
                  <AuditLine key={row.id} row={row} resource={resourceOf(row.resource_slug)} names={names} onOpen={() => setOpen(row)} />
                ))}
              </ul>
            </section>
          ))}
        </div>
        {result && (result.data.length > 0 || page > 1 || result.page > 1) && (
          <div className="flex h-12 items-center justify-between gap-2 border-t px-4 text-sm">
            <span data-list-status className={cn('text-muted-foreground tabular-nums', staleClass(list))}>{result.total != null ? t('audit.events', { count: result.total }) : ''}</span>
            <Pager page={page} pages={pages} hasNext={!frozen && (pages !== null ? page < pages : result.data.length >= PER_PAGE)} loading={frozen} onPage={setPage} />
          </div>
        )}
      </Card>
      <Dialog open={open !== null} onClose={() => setOpen(null)} size="sheet" title={open ? sentence(open, resourceOf(open.resource_slug), { names, target: subjectLabel(open, resourceOf(open.resource_slug)) }) : ''}>
        {open && <Sheet row={open} resource={resourceOf(open.resource_slug)} names={names} onTrace={(trace) => {
          setOpen(null)
          navigate(`/audit?trace=${encodeURIComponent(trace)}`)
        }} />}
      </Dialog>
    </>
  )
}

/** One event: the time, who, the sentence (the record's title linked), the surface, and the outcome when it isn't OK. */
function AuditLine({ row, resource, names, onOpen }: { row: AuditRow; resource?: ResourceSchema; names?: ActorNames; onOpen: () => void }) {
  const time = new Date(row.created_at)
  const target = subjectLabel(row, resource)
  const parts = sentenceParts(row, resource, { names, target })
  const outcome = outcomeBadge(row.outcome)
  const link = resource && !isPageOwner(resource.slug) && row.subject_id && target ? spaPath.record(resource.slug, row.subject_id) : null
  const body: ReactNode =
    parts.length === 3 && link ? <>{parts[0]}<Link to={link} className="font-medium text-brand hover:underline">{parts[1]}</Link>{parts[2]}</> : parts.join('')
  const who = [row.impersonator_id && actorTitle(row.impersonator_id, 'human'), actorTitle(row.actor_id, row.actor_kind), row.on_behalf_of && t('audit.for_title', { who: actorTitle(row.on_behalf_of, 'human') }), row.requested_by_id && t('audit.requested_by_title', { who: row.requested_by_kind ? actorTitle(row.requested_by_id, row.requested_by_kind) : row.requested_by_id })]
  return (
    <li
      className="flex h-12 cursor-pointer items-center gap-3 px-4 text-sm whitespace-nowrap hover:bg-muted/40"
      onClick={(event) => {
        if (!(event.target as HTMLElement).closest('a, button')) onOpen()
      }}
    >
      <time dateTime={row.created_at} title={formatDateTime(row.created_at)} className="w-11 shrink-0 text-xs text-muted-foreground tabular-nums">
        {pad(time.getHours())}:{pad(time.getMinutes())}
      </time>
      <ActorAvatar id={row.actor_id} name={nameOf(names, row.actor_kind, row.actor_id)} kind={kindOf(row.actor_kind)} className="size-5 text-[10px]" />
      <span className="min-w-0 flex-1 truncate" title={who.filter(Boolean).join('; ')}>
        {body}
        {kindOf(row.actor_kind) !== 'human' && <span className="ml-1.5"><BotLabel /></span>}
        {row.on_behalf_of && <span className="ml-1.5 text-xs text-muted-foreground">{t('audit.for_title', { who: nameOf(names, 'human', row.on_behalf_of) })}</span>}
      </span>
      {outcome && <Badge tone={outcome.tone}>{row.outcome === 'denied' ? `⊘ ${outcome.label}` : outcome.label}</Badge>}
      <span className="rounded px-1 font-mono text-[11px] text-muted-foreground ring-1 ring-border">{surfaceLabel(row.surface)}</span>
      <Button variant="ghost" size="icon" aria-label={t('form.details')} onClick={onOpen}><ChevronRight /></Button>
    </li>
  )
}


function Sheet({ row, resource, names, onTrace }: { row: AuditRow; resource?: ResourceSchema; names?: ActorNames; onTrace: (trace: string) => void }) {
  const before = (row.before && typeof row.before === 'object' ? row.before : {}) as Record<string, unknown>
  const after = (row.after && typeof row.after === 'object' ? row.after : {}) as Record<string, unknown>
  // A lifecycle row's `after` is its own record (who, which row, why), not field changes.
  const keys = row.event.startsWith('impersonation.') ? [] : changedKeys(before, after)
  const schemaOf = (name: string) => resource?.fields.find((field) => field['x-admin']?.name === name)
  const [copied, setCopied] = useState(false)
  const record = resource && !isPageOwner(resource.slug) && row.subject_id ? spaPath.record(resource.slug, row.subject_id) : null
  return (
    <div className="space-y-4 text-sm">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-muted-foreground">
        {row.impersonator_id && (
          <>
            <ActorChip id={row.impersonator_id} kind="human" names={names} />
            <span>{t('audit.impersonation.acting_as')}</span>
          </>
        )}
        <ActorChip id={row.actor_id} kind={row.actor_kind} names={names} />
        {row.on_behalf_of && (
          <>
            <span>{t('audit.for')}</span>
            <ActorChip id={row.on_behalf_of} kind="human" names={names} />
          </>
        )}
        <span>{t('audit.via', { surface: surfaceLabel(row.surface) })}</span>
        {row.token_id && <span>· <T k="audit.via_token" values={{ token: <code className="font-mono text-xs">{row.token_id.slice(0, 8)}…</code> }} /></span>}
        <span>· {formatDateTime(row.created_at)}</span>
      </div>
      {row.approved_by_id && (
        <p className="text-muted-foreground">
          {t('audit.approved_requested', {
            approver: nameOf(names, 'human', row.approved_by_id),
            requester: row.requested_by_id ? (row.requested_by_kind ? nameOf(names, row.requested_by_kind, row.requested_by_id) : row.requested_by_id) : t('audit.someone'),
          })}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-muted-foreground">{t('audit.filter.trace')}</span>
        <code className="font-mono text-xs">{row.trace_id}</code>
        <Button size="icon" variant="ghost" aria-label={t('audit.copy_trace')} onClick={() => {
          void navigator.clipboard?.writeText(row.trace_id).then(() => setCopied(true), () => undefined)
        }}><Copy /></Button>
        {copied && <span className="text-xs text-muted-foreground">{t('action.copied')}</span>}
        <Button size="sm" variant="ghost" onClick={() => onTrace(row.trace_id)}>{t('audit.show_trace')}</Button>
      </div>
      {record && <Link to={record} className="inline-block font-medium text-brand hover:underline">{resource ? t('audit.open_the', { label: labelOf(resource, true) }) : t('run.open_record')}</Link>}
      {keys.length > 0 && (
        <dl aria-label={t('audit.changes')} className="grid gap-x-4 gap-y-1.5 rounded-md border px-3 py-2 sm:grid-cols-[max-content_minmax(0,1fr)]">
          {keys.map((key) => (
            <div key={key} className="contents">
              <dt className="font-medium text-muted-foreground">{schemaOf(key)?.title ?? humanLabel(key)}</dt>
              <dd className="flex min-w-0 flex-wrap items-center gap-1.5 break-words">
                <MaskedValue audit value={before[key]} schema={schemaOf(key)} />
                <span className="text-muted-foreground">→</span>
                <MaskedValue audit value={after[key]} schema={schemaOf(key)} />
              </dd>
            </div>
          ))}
        </dl>
      )}
      <details>
        <summary className="cursor-pointer text-muted-foreground">{t('audit.raw_json')}</summary>
        <pre className="mt-2 max-h-72 overflow-auto rounded-md bg-muted p-3 font-mono text-xs leading-relaxed">{JSON.stringify(row, null, 2)}</pre>
      </details>
    </div>
  )
}

/** A filter as a chip: its name and an editor for its value, removable with ✕. */
/** A choice filter's short value, for its row in the "+ Filter" menu. */
function chosenText(def: FilterDef, value: string): string {
  if (!value || (def.kind.type !== 'one' && def.kind.type !== 'many')) return value
  const options = def.kind.options
  return value.split(',').map((item) => options.find(([option]) => option === item)?.[1] ?? item).join(', ')
}

/**
 * "+ Filter": a popover of the log's filters that stays open while values are picked, as a list's
 * does. A choice filter opens its values in place: a multiple one's toggles apply at once (the first
 * pushes a history entry, the next ones rewrite it), a single one's pick applies and closes. A text
 * or day filter closes the popover and puts focus in its chip. ↓ ↑ Home End move between rows.
 */
function AddFilter({ defs, params, onEdit, onSet }: {
  defs: FilterDef[]
  params: URLSearchParams
  onEdit: (key: string) => void
  onSet: (key: string, value: string | null, options?: { replace?: boolean }) => void
}) {
  const [open, setOpen] = useState(false)
  const [level, setLevel] = useState<FilterDef | null>(null)
  const pushed = useRef(false)
  const trigger = useRef<HTMLButtonElement>(null)
  const list = useRef<HTMLDivElement>(null)
  useEffect(() => {
    // Back at the list, or into a filter's values: the first row takes focus.
    if (open) list.current?.querySelector<HTMLElement>('[data-panel-row]')?.focus()
  }, [open, level])
  const close = () => {
    setOpen(false)
    setLevel(null)
  }
  const choose = (def: FilterDef) => {
    if (def.kind.type === 'one' || def.kind.type === 'many') {
      pushed.current = false
      return setLevel(def)
    }
    close()
    onEdit(def.key)
  }
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (moveAmongRows(event)) event.preventDefault()
    else if (event.key === 'Backspace' && level) {
      event.preventDefault()
      setLevel(null)
    }
  }
  const row = 'flex min-h-8 w-full items-center gap-2 rounded-md px-2 text-left text-sm outline-none hover:bg-muted focus-visible:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset'
  let body: ReactNode
  if (!level) {
    body = (
      <div role="menu" aria-label={t('audit.add_filter')} className="menu-scroll -mx-1 max-h-80 overflow-y-auto">
        {defs.map((def) => {
          const value = chosenText(def, params.get(def.key) ?? '')
          return (
            <button key={def.key} type="button" role="menuitem" data-panel-row onClick={() => choose(def)} className={row}>
              <span className="min-w-0 flex-1 truncate">{def.label}</span>
              {value && (
                <span data-active-filter className="flex max-w-[55%] min-w-0 shrink-0 items-center gap-1.5 text-xs text-muted-foreground">
                  <span className="truncate">{value}</span>
                  <span aria-hidden className="size-1.5 shrink-0 rounded-full bg-brand" />
                </span>
              )}
            </button>
          )
        })}
      </div>
    )
  } else {
    const kind = level.kind as Extract<FilterKind, { options: [string, string][] }>
    const many = level.kind.type === 'many'
    const value = params.get(level.key) ?? ''
    const chosen = value ? value.split(',') : []
    const pick = (option: string) => {
      if (!many) {
        close()
        trigger.current?.focus()
        if (option !== value) onSet(level.key, option || null)
        return
      }
      const next = chosen.includes(option) ? chosen.filter((item) => item !== option) : [...chosen, option]
      // In the options' order, as the chips write it.
      const text = kind.options.map(([candidate]) => candidate).filter((candidate) => next.includes(candidate)).join(',')
      onSet(level.key, text || null, { replace: pushed.current })
      pushed.current = true
    }
    body = (
      <div className="space-y-1">
        <div className="flex items-center gap-1">
          <button type="button" aria-label={t('filter.back')} onClick={() => setLevel(null)} className="inline-flex size-7 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"><ChevronLeft className="size-4" /></button>
          <span className="truncate text-sm font-medium">{level.label}</span>
        </div>
        <div role="group" aria-label={level.label} className="menu-scroll -mx-1 max-h-72 overflow-y-auto">
          {!many && (
            <button type="button" data-panel-row aria-pressed={!value} onClick={() => pick('')} className={row}>
              <span className="min-w-0 flex-1 truncate">{t('audit.any')}</span>
              {!value && <Check aria-hidden className="size-4 text-brand" />}
            </button>
          )}
          {kind.options.map(([option, label]) => {
            const on = chosen.includes(option)
            return (
              <button key={option} type="button" data-panel-row aria-pressed={on} onClick={() => pick(option)} className={row}>
                <span className="min-w-0 flex-1 truncate">{label}</span>
                {on && <Check aria-hidden className="size-4 text-brand" />}
              </button>
            )
          })}
        </div>
      </div>
    )
  }
  return (
    <>
      <Button ref={trigger} size="sm" variant="outline" aria-haspopup="dialog" aria-expanded={open} onClick={() => (open ? close() : setOpen(true))}>
        <Plus />
        {t('filter.filter')}
      </Button>
      {open && trigger.current && (
        <Popover anchor={trigger.current} label={t('audit.add_filter')} onClose={close} className="w-72 p-2">
          <div ref={list} onKeyDown={onKeyDown}>{body}</div>
        </Popover>
      )}
    </>
  )
}

function FilterChip({ def, value, onChange, onRemove }: { def: FilterDef; value: string; onChange: (value: string | null) => void; onRemove: () => void }) {
  const [text, setText] = useState(value)
  useEffect(() => setText(value), [value])
  let editor: ReactNode
  const kind = def.kind
  if (kind.type === 'text') {
    editor = (
      <Input
        aria-label={def.label}
        className="h-6 w-40 border-0 bg-transparent px-1 shadow-none"
        value={text}
        autoFocus={!value}
        onChange={(event) => setText(event.target.value)}
        onBlur={() => text !== value && onChange(text.trim() || null)}
        onKeyDown={(event) => {
          if (event.key === 'Enter') onChange(text.trim() || null)
        }}
      />
    )
  } else if (kind.type === 'one') {
    editor = (
      <select aria-label={def.label} value={value} onChange={(event) => onChange(event.target.value || null)} className="h-6 rounded bg-transparent text-sm">
        <option value="">{t('audit.any')}</option>
        {kind.options.map(([option, label]) => <option key={option} value={option}>{label}</option>)}
      </select>
    )
  } else if (kind.type === 'many') {
    const chosen = value ? value.split(',') : []
    editor = (
      <span role="group" aria-label={def.label} className="flex flex-wrap gap-0.5">
        {kind.options.map(([option, label]) => {
          const on = chosen.includes(option)
          return (
            <button
              key={option}
              type="button"
              aria-pressed={on}
              onClick={() => {
                const next = on ? chosen.filter((item) => item !== option) : [...chosen, option]
                onChange(kind.options.map(([candidate]) => candidate).filter((candidate) => next.includes(candidate)).join(',') || null)
              }}
              className={cn('rounded px-1.5 text-xs', on ? 'bg-brand-soft text-brand' : 'text-muted-foreground hover:bg-muted')}
            >
              {label}
            </button>
          )
        })}
      </span>
    )
  } else {
    const exact = value && !Number.isNaN(Date.parse(value)) ? new Date(value) : null
    const day = exact ? localDay(def.key === 'to' ? new Date(exact.getTime() - 1) : exact) : ''
    const precise = exact && startOfDay(localDay(exact)).getTime() !== exact.getTime()
    editor = precise ? (
      <span className="px-1 tabular-nums">{formatDateTime(value)}</span>
    ) : (
      <input
        type="date"
        aria-label={def.label}
        value={day}
        onChange={(event) => {
          const picked = event.target.value
          if (!picked) return onChange(null)
          onChange(startOfDay(def.key === 'to' ? addDays(picked, 1) : picked).toISOString())
        }}
        className="h-6 rounded bg-transparent text-sm"
      />
    )
  }
  return (
    <span data-audit-filter={def.key} className="inline-flex h-8 items-center gap-1 rounded-md border bg-surface pr-1 pl-2 text-sm">
      <span className="text-muted-foreground">{def.label}</span>
      {editor}
      <button type="button" aria-label={t('audit.remove_filter', { label: def.label })} onClick={onRemove} className="rounded p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground">
        <X className="size-3.5" />
      </button>
    </span>
  )
}
