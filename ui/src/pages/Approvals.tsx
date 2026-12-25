import { ArrowLeft, Clock, Copy, Download, FileText, ShieldCheck } from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { api, withIdentity } from '../api/client'
import type { ActorNames, Approval, InputFile, Manifest, ResourceSchema, StoredResult } from '../api/types'
import { ActorChip, nameOf } from '../components/ActorChip'
import { useConfirm, useToast } from '../components/feedback'
import { APPROVALS_CHANGED, PageHeader } from '../components/Shell'
import { formatBytes, inWords, MaskedValue, Value } from '../components/Value'
import { Alert, Badge, Button, Card, EmptyState, ListError, Pending, Skeleton, StaleStatus, Tabs } from '../components/ui'
import { SkipReasons } from '../components/SkipReasons'
import { currentGeneration, rememberRowCount, rowCount, staleClass, staleLook, useData, useGeneration } from '../lib/data'
import { queryOfKey } from '../lib/keys'
import { approvalsRequest, type InboxView as View } from './routes'
import { ListProgress } from '../components/ListProgress'
import { now, usePendingFlag } from '../lib/pending'
import { decisionOf, describe, fieldOf, inputLabel, merge, NO_NAMES, type OneReply, onOutcome, outcome, outcomeOf, overdue, relatedTitle, runPath, runQuestion, sendDecision, shownStatus, statusLabel, targetsLabel, targetTitle } from '../lib/approvals'
import { inputDownload, slotFiles, uploadSlots } from '../lib/actionFiles'
import { readsAudit, surfaceLabel } from '../lib/audit'
import { progressWords, runStatusLabel } from '../lib/runs'
import { actionLabel, cn, display, formatDateTime, humanLabel, orList, relativeTime, roleLabel, toneFor } from '../lib/utils'
import { labelOf } from '../i18n/manifest'
import { Link, match, navigate, useLocation, useQuery } from '../router'
import { queryWords, ResultPanel } from './Run'
import { serverText, t, T } from '../i18n'
import { isPageOwner } from '../lib/pageOwner'
import { spaPath } from '../api/paths'

/** The inbox's page size: the route's request asks for it. */
const PER_PAGE = 25
const historyStatuses = ['approved', 'executed', 'rejected', 'failed', 'stale', 'expired', 'withdrawn'] as const

type ListReply = { data: Approval[]; has_more?: boolean; actors?: ActorNames }

/** `approval`, or how it ended here when the read still says it waits. */
const latestOf = (approval: Approval): Approval => (approval.status === 'pending' ? outcomeOf(approval.id)?.approval ?? approval : approval)

/** The one record a request names, when this viewer may open it; in trash too, where they may look. */
function recordOf(resource: ResourceSchema | undefined, approval: Approval): string | null {
  const only = (approval.target_count ?? approval.target_ids.length) === 1 && approval.target_ids.length === 1
  if (!only || !resource || isPageOwner(resource.slug) || !resource.abilities.get) return null
  const trash = resource.list_query?.trashed?.enum.includes('only')
  return spaPath.record(resource.slug, approval.target_ids[0], trash ? '?trashed=1' : '')
}

/** An all-matching request's frozen list query, in words (or that the viewer can't see it). */
function targetQuery(resource: ResourceSchema | undefined, approval: Approval): string | null {
  const count = approval.target_count ?? approval.target_ids.length
  if (approval.target_query) return t('run.matching_query', { count, query: queryWords(approval.target_query, resource) })
  return approval.target_query_hidden ? t('run.matching_hidden', { count }) : null
}

/**
 * A request that runs on the targets it can: how many of those it named will run, why the rest
 * won't, and the skipped records this viewer may open.
 */
function Skips({ approval }: { approval: Approval }) {
  const matched = approval.matched_count
  const count = approval.target_count ?? approval.target_ids.length
  if (approval.target_query || matched === null || matched <= count) return null
  const shown = approval.rejected.slice(0, 5)
  return (
    <div data-skips className="text-sm text-muted-foreground">
      <p>{t('approval.will_run', { count, matched, skipped: matched - count })}</p>
      <SkipReasons skips={approval.skips} className="" />
      {shown.length > 0 && (
        <ul className="mt-1 space-y-0.5">
          {shown.map((target) => (
            <li key={target.id} className="truncate">
              <Link to={spaPath.record(approval.resource_slug, target.id)} className="text-brand hover:underline">#{target.id}</Link>
              {target.reason ? ` ${serverText(target.reason)}` : ''}
            </li>
          ))}
          {approval.rejected.length > shown.length && <li>{t('action.more_count', { count: approval.rejected.length - shown.length })}</li>}
        </ul>
      )}
    </div>
  )
}

/** An approved request's run, linked with its status and counts. */
function RunSidecar({ approval }: { approval: Approval }) {
  const run = approval.run
  if (!run) return null
  return (
    <Link to={runPath(run.id)} className="inline-flex items-center gap-1.5 text-sm font-medium text-brand hover:underline">
      {t('run.view_run')} · {runStatusLabel(run.status)}{run.progress ? ` · ${progressWords({ progress: run.progress })}` : ''}
    </Link>
  )
}

export function Approvals({ manifest }: { manifest: Manifest }) {
  const path = useLocation()
  const params = new URLSearchParams(useQuery())
  const selectedId = match('/approvals/:id', path)?.id ?? null
  const view: View = params.get('view') === 'history' ? 'history' : 'waiting'
  const status = view === 'history' ? params.get('status') : null
  const linked = params.get('id')

  useEffect(() => {
    if (linked) navigate(`/approvals/${encodeURIComponent(linked)}`, { replace: true })
  }, [linked])

  const [knownNames, setNames] = useState<ActorNames>(NO_NAMES)
  const [paging, setPaging] = useState({ for: `${view}:${status ?? ''}`, page: 1 })
  const page = paging.for === `${view}:${status ?? ''}` ? paging.page : 1
  const setPage = (next: number) => setPaging({ for: `${view}:${status ?? ''}`, page: next })
  const [version, setVersion] = useState(0)

  const request = approvalsRequest(view, status, page)
  const list = useData<ListReply>(request.key, request.url, { keepPrevious: true })
  // Rows from a previous query are shown dimmed and inert: no auto-selection, no shortcuts.
  const frozen = list.previous
  const look = staleLook(list)
  // What the shown rows were asked with: the empty state and the footer describe them, not the
  // view or page that is loading.
  const shownQuery = new URLSearchParams(list.dataKey ? queryOfKey(list.dataKey) : '')
  const shownView: View = list.dataKey ? (shownQuery.get('view') === 'history' ? 'history' : 'waiting') : view
  const shownPage = list.dataKey ? Number(shownQuery.get('page')) || 1 : page
  const rows = list.data?.data ?? null
  const hasMore = !frozen && Boolean(list.data?.has_more)
  const error = list.error?.message ?? null
  // The rows paint with their own names in the same frame: a name that arrived a frame later would
  // change a chip's width under painted rows (measured CLS).
  const names = frozen ? knownNames : merge(knownNames, list.data?.actors)
  useEffect(() => {
    if (frozen || !list.data) return
    if (list.data.data.length === 0 && page > 1) setPage(page - 1)
    else rememberRowCount(request.key, list.data.data.length, ['approvals'])
    setNames((known) => merge(known, list.data?.actors))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [list.data, frozen])
  useEffect(() => {
    if (version > 0) void list.reload()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [version])

  const [selected, setSelected] = useState<Approval | null>(null)
  const [missingId, setMissingId] = useState<string | null>(null)
  // Opened without an id, a view shows its first row. A list row may carry less than the request
  // does (what changed since it was asked, its stored result), so a waiting one, an executed one
  // and one whose result is withheld read in full.
  const first = !selectedId && !frozen ? rows?.[0] : undefined
  const detailId = selectedId ?? (first && (first.status === 'pending' || first.status === 'executed' || first.result_withheld) ? first.id : null)
  // A sign-out or denial clears the cache's generation: the local copies (the selected request and
  // the names) go with it, and a detail request that started before it never fills the pane.
  const generation = useGeneration()
  useEffect(() => {
    setSelected(null)
    setNames(NO_NAMES)
  }, [generation])
  useEffect(() => {
    setSelected((loaded) => (loaded?.id === detailId ? loaded : null))
    if (!detailId) {
      setSelected(null)
      return
    }
    let current = true
    const started = currentGeneration()
    api.get<OneReply>(`/approvals/${encodeURIComponent(detailId)}`).then(
      (response) => {
        if (!current || started !== currentGeneration()) return
        setSelected(latestOf(response.data))
        setMissingId(null)
        setNames((known) => merge(known, response.actors))
      },
      () => {
        if (!current || started !== currentGeneration()) return
        const known = outcomeOf(detailId)
        setSelected(known?.approval ?? null)
        // How it ended here is known, whatever this read says.
        if (known) return setMissingId(null)
        // A first row read in advance isn't missing: its list row stands in for it.
        if (selectedId) setMissingId(detailId)
      },
    )
    return () => {
      current = false
    }
    // Opening the first row reads it again: its read in advance may have failed.
  }, [detailId, selectedId, version])

  // A request made or decided outside this page, as in the assistant's drawer over it.
  useEffect(() => {
    const onChange = () => setVersion((value) => value + 1)
    window.addEventListener(APPROVALS_CHANGED, onChange)
    const forget = onOutcome(({ approval, actors }) => {
      setNames((known) => merge(known, actors))
      setSelected((loaded) => (loaded?.id === approval.id ? approval : loaded))
      onChange()
    })
    return () => {
      window.removeEventListener(APPROVALS_CHANGED, onChange)
      forget()
    }
  }, [])

  // Re-render when a shown request's deadline passes (timers can't wait past 2^31 − 1 ms).
  const [, setClock] = useState(0)
  useEffect(() => {
    const tick = () => setClock((value) => value + 1)
    const deadlines = [...(rows ?? []), ...(selected ? [selected] : [])]
      .filter((approval) => approval.status === 'pending')
      .map((approval) => new Date(approval.expires_at).getTime() - Date.now())
      .filter((delay) => delay > 0)
    const timer = deadlines.length ? setTimeout(tick, Math.min(Math.min(...deadlines) + 50, 2_147_483_647)) : undefined
    const onVisible = () => document.visibilityState === 'visible' && tick()
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      clearTimeout(timer)
      document.removeEventListener('visibilitychange', onVisible)
    }
  })

  const shown = (rows ?? []).map(latestOf)
  const missing = selectedId !== null && missingId === selectedId
  const current = selectedId
    ? selected?.id === selectedId
      ? selected
      : missing
        ? null
        : frozen
          ? null
          : shown.find((approval) => approval.id === selectedId) ?? null
    : frozen
      ? null
      : selected && selected.id === shown[0]?.id
        ? selected
        : shown[0] ?? null
  const index = current ? shown.findIndex((approval) => approval.id === current.id) : -1
  const open = (approval: Approval | undefined, replace = false) => {
    if (approval) navigate(`/approvals/${encodeURIComponent(approval.id)}${viewQuery(view, status)}`, { replace })
  }

  const setView = (next: View) => navigate(`/approvals${viewQuery(next, null)}`)
  const setStatus = (next: string) => navigate(`/approvals${viewQuery('history', next || null)}`)

  return (
    <>
      <PageHeader title={t('approval.title')} description={t('approval.description')} />
      <div className="mb-4 flex flex-wrap items-center gap-3">
        <Tabs label={t('approval.view')} value={view} onChange={setView} options={[{ value: 'waiting', label: t('approval.waiting') }, { value: 'history', label: t('approval.history') }]} />
        {view === 'history' && (
          <select
            aria-label={t('run.status')}
            value={status ?? ''}
            onChange={(event) => setStatus(event.target.value)}
            className="h-8 rounded-md border border-input bg-surface px-2 text-sm"
          >
            <option value="">{t('approval.any_outcome')}</option>
            {historyStatuses.map((value) => <option key={value} value={value}>{statusLabel(value)}</option>)}
          </select>
        )}
      </div>
      {/* The split follows its container's width, not the viewport's. */}
      <div className="@container">
      <div className="grid items-start gap-4 @3xl:grid-cols-[360px_minmax(0,1fr)]">
        <Card className={cn('relative overflow-hidden', selectedId && 'hidden @3xl:block')}>
          <ListProgress active={frozen} since={list.since} />
          {error && <ListError message={error} overlay={Boolean(rows?.length)} />}
          {!rows && !error && (
            <Pending state={list.pending}>
              <ul aria-hidden className="divide-y">
                {Array.from({ length: rowCount(request.key, PER_PAGE, ['approvals']) }, (_, index) => <RowPlaceholder key={index} />)}
              </ul>
            </Pending>
          )}
          {/* An empty result stays, dimmed and inert, while the next view loads. */}
          {rows?.length === 0 && (
            <div data-stale={look} inert={frozen || undefined}>
              <EmptyState
                icon={<ShieldCheck />}
                title={shownView === 'waiting' ? t('approval.caught_up') : t('approval.nothing_yet')}
                description={shownView === 'waiting' ? t('approval.caught_up_help') : undefined}
              />
            </div>
          )}
          <StaleStatus stale={list.stale} />
          <ul key={list.dataKey ?? 'none'} data-swap aria-label={t('approval.requests')} data-stale={look} aria-busy={list.stale || undefined} className="divide-y">
            {shown.map((approval) => (
              <ListRow key={approval.id} manifest={manifest} approval={approval} names={names} active={approval.id === current?.id} inert={frozen} onOpen={() => open(approval)} />
            ))}
          </ul>
          {/* The footer belongs to the shown page (it had a page before or after it) or the one
              asked for: an empty first page never grows one while the next view loads. */}
          {rows && (page > 1 || shownPage > 1 || Boolean(list.data?.has_more)) && (
            <div data-approvals-footer className="flex h-11 items-center justify-between border-t px-3 text-sm">
              <Button size="sm" variant="ghost" disabled={page === 1} onClick={() => setPage(page - 1)}>{t('approval.previous')}</Button>
              <span data-list-status className={cn('text-muted-foreground', staleClass(list))}>{t('list.page', { page: frozen ? shownPage : page })}</span>
              <Button size="sm" variant="ghost" disabled={!hasMore} onClick={() => setPage(page + 1)}>{t('approval.next')}</Button>
            </div>
          )}
        </Card>
        <div className={cn(!selectedId && 'hidden @3xl:block')}>
          {selectedId && (
            <Link to={`/approvals${viewQuery(view, status)}`} className="mb-3 inline-flex items-center gap-1 text-sm text-muted-foreground hover:text-foreground @3xl:hidden">
              <ArrowLeft className="size-4" />{t('approval.all_requests')}
            </Link>
          )}
          {selectedId && !current && !missing && <DetailPlaceholder />}
          {missing && <Card><EmptyState icon={<ShieldCheck />} title={t('approval.not_found')} description={t('approval.not_found_help')} /></Card>}
          {current && (
            <Detail
              key={current.id}
              manifest={manifest}
              approval={current}
              names={names}
              onNames={(more) => setNames((known) => merge(known, more))}
              onDecided={(next, notified, outcome) => {
                setVersion((value) => value + 1)
                if (outcome) setSelected(outcome)
                // Waiting drops an ended request, and without an id in the URL the pane would move
                // on to the next one.
                if (next === 'ended') open(current, true)
                // A decision that succeeded already sent the write event (its one refresh path).
                if (!notified) window.dispatchEvent(new Event(APPROVALS_CHANGED))
                if (next === 'left') {
                  const after = shown.filter((approval) => approval.id !== current.id)
                  const following = after[Math.min(Math.max(index, 0), after.length - 1)]
                  if (following) open(following, true)
                  else navigate(`/approvals${viewQuery(view, status)}`, { replace: true })
                }
              }}
              onMove={(step) => open(shown[index + step])}
              frozen={frozen}
            />
          )}
        </div>
      </div>
      </div>
    </>
  )
}

function viewQuery(view: View, status: string | null): string {
  if (view === 'waiting') return ''
  return status ? `?view=history&status=${encodeURIComponent(status)}` : '?view=history'
}


/** The detail pane while its request loads: painted only once the load has taken `PLACEHOLDER_MS`. */
function DetailPlaceholder() {
  const [since] = useState(now)
  return <Pending state={usePendingFlag(true, since)}><Skeleton className="h-72 rounded-lg" /></Pending>
}

/** A placeholder request row: the same two fixed lines as a real one. */
function RowPlaceholder() {
  return (
    <li className="flex h-16 flex-col justify-center gap-1.5 px-3">
      <Skeleton className="h-4 w-3/4" />
      <Skeleton className="h-3.5 w-1/2" />
    </li>
  )
}

function ListRow({ manifest, approval, names, active, inert, onOpen }: { manifest: Manifest; approval: Approval; names: ActorNames; active: boolean; inert?: boolean; onOpen: () => void }) {
  const { resource, action } = describe(manifest, approval)
  const pending = approval.status === 'pending' && !overdue(approval)
  const soon = pending && new Date(approval.expires_at).getTime() - Date.now() < 10 * 60_000
  return (
    <li>
      <button
        type="button"
        onClick={onOpen}
        disabled={inert}
        aria-current={active ? 'true' : undefined}
        className={cn('flex h-16 w-full flex-col justify-center gap-1 px-3 text-left text-sm hover:bg-muted/60', active && 'bg-brand-soft/60')}
      >
        <span className="flex h-5 min-w-0 items-center gap-2 whitespace-nowrap">
          <span className="truncate font-medium">{action} · {targetsLabel(resource, approval)}</span>
          {approval.side_effect === 'destructive' && <Badge tone="critical" className="px-1 py-0 text-[10px]">{/^@(force_)?delete$/.test(approval.action_name) ? t('approval.deletes') : t('approval.cant_undo')}</Badge>}
          {approval.confirm_by_id && <Badge tone="info" className="px-1 py-0 text-[10px]">{t('approval.confirmation')}</Badge>}
        </span>
        <span className="flex h-5 min-w-0 items-center gap-2 overflow-hidden text-xs whitespace-nowrap text-muted-foreground">
          {/* The two times are short ("2 min. ago", and the clock's "in 59 min.", which a screen
              reader hears as "expires in 59 min."), so the requester's name has room to show whole;
              on a very narrow list it still gives way first. */}
          <ActorChip id={approval.requested_by_id} kind={approval.requested_by_kind} names={names} className="max-w-[55%] min-w-0" />
          <span className="shrink-0" title={formatDateTime(approval.created_at)}>{relativeTime(approval.created_at, 'short')}</span>
          {pending ? (
            <span className={cn('flex shrink-0 items-center gap-1', soon ? 'text-warning' : 'text-muted-foreground')} title={formatDateTime(approval.expires_at)}>
              <Clock aria-hidden className="size-3 shrink-0" />
              <span className="sr-only">{t('approval.expires_lower', { when: relativeTime(approval.expires_at, 'short') })}</span>
              <span aria-hidden>{relativeTime(approval.expires_at, 'short')}</span>
            </span>
          ) : (
            <span className="min-w-0 truncate">{outcome(approval, names, resource)}</span>
          )}
        </span>
      </button>
    </li>
  )
}

function Detail({ manifest, approval, names, onNames, onDecided, onMove, frozen = false }: {
  manifest: Manifest
  approval: Approval
  names: ActorNames
  onNames: (names: ActorNames) => void
  /** `notified`: the decision's request succeeded, so its write event already went out. */
  onDecided: (next: 'left' | 'ended' | 'stayed', notified: boolean, outcome?: Approval) => void
  onMove: (step: number) => void
  /** The list shows another query's rows: the shortcuts wait for the new list. */
  frozen?: boolean
}) {
  const { resource, action, description } = describe(manifest, approval)
  const confirm = useConfirm()
  const toast = useToast()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<{ title: string; text: string } | null>(null)
  const alive = useRef(true)
  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])
  const status = shownStatus(approval)
  const decision = decisionOf(approval)

  // The owner confirms or declines their own agent's request.
  const confirmation = Boolean(approval.confirm_by_id)
  const canWithdraw = approval.can_withdraw && status === 'pending'
  const decide = async (choice: 'approve' | 'reject' | 'withdraw') => {
    if (busy || !(choice === 'withdraw' ? canWithdraw : decision.can_decide)) return
    let reason: string | undefined
    if (choice === 'withdraw') {
      // An import's check is spent with its request, and its file is let go.
      const answer = await confirm({
        title: t('approval.withdraw_title'),
        description: approval.action_name === '@import' ? t('approval.withdraw_import') : t('approval.withdraw_description'),
        confirmLabel: t('approval.withdraw'),
        destructive: true,
      })
      if (!answer.confirmed) return
    } else if (choice === 'reject') {
      const answer = await confirm({
        title: confirmation ? t('approval.decline_title') : t('approval.reject_title'),
        description: confirmation ? t('approval.decline_description', { action }) : t('approval.reject_description', { action }),
        confirmLabel: confirmation ? t('approval.decline') : t('approval.reject'),
        destructive: true,
        reason: { label: t('approval.reject_note'), placeholder: t('approval.reject_placeholder') },
      })
      if (!answer.confirmed) return
      reason = answer.reason || undefined
    } else if (approval.side_effect === 'destructive') {
      // Whichever way it was asked for: the key takes one press, and the button can sit screens
      // below the "Can't be undone" in the header.
      const answer = await confirm(runQuestion(approval, action, resource))
      if (!answer.confirmed) return
    }
    // The dialog named this request: one that left the screen, or was decided meanwhile, isn't it.
    if (!alive.current || !(choice === 'withdraw' ? latest.current.withdrawable : latest.current.decidable)) return
    setBusy(true)
    setError(null)
    const decided = await sendDecision(approval.id, choice, reason)
    if (!decided) {
      if (alive.current) setBusy(false)
      return
    }
    const { after, actors, problem, failed } = decided
    const known = merge(names, actors)
    onNames(known)
    if (!alive.current) {
      if (failed) window.dispatchEvent(new Event(APPROVALS_CHANGED))
      return
    }
    setBusy(false)
    if (after && shownStatus(after) !== 'pending') {
      const words = outcome(after, known, resource)
      const record = recordOf(resource, after)
      toast({
        tone: after.status === 'executed' || after.status === 'approved' ? 'positive' : (after.status === 'rejected' || after.status === 'withdrawn') && !failed ? 'neutral' : 'warning',
        title: words,
        description: `${action} · ${targetsLabel(resource, after)}`,
        action: after.run ? { label: t('run.view_run'), onSelect: () => navigate(runPath(after.run!.id)) } : record ? { label: t('approval.open_record'), onSelect: () => navigate(record) } : undefined,
      })
      // Its requester stays on what they withdrew; an approver goes on to the next request.
      onDecided(choice === 'withdraw' ? 'ended' : 'left', !failed, after)
    } else {
      setError({
        title: choice === 'withdraw' ? t('approval.withdraw_failed') : t('approval.decision_failed'),
        text: problem,
      })
      onDecided('stayed', !failed)
    }
  }

  const now = { decide, onMove, approval, resource, frozen, decidable: decision.can_decide && status === 'pending', withdrawable: canWithdraw }
  const latest = useRef(now)
  latest.current = now
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null
      if (latest.current.frozen || event.metaKey || event.ctrlKey || event.altKey || document.querySelector('[role=dialog]')) return
      if (target && (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))) return
      const { decide, onMove, approval, resource } = latest.current
      if (event.key === 'j') onMove(1)
      else if (event.key === 'k') onMove(-1)
      // Held, the key would decide each request the page opens next.
      else if (event.key === 'a' || event.key === 'r') {
        if (!event.repeat) void decide(event.key === 'a' ? 'approve' : 'reject')
      }
      else if (event.key === 'o') {
        const record = recordOf(resource, approval)
        if (!record) return
        navigate(record)
      }
      else return
      event.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const provenance = approval.provenance
  const auditReader = readsAudit(manifest.actor)
  const query = targetQuery(resource, approval)
  return (
    <Card aria-label={t('approval.request')} className="overflow-hidden">
      <div className="space-y-2 border-b px-5 py-4">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="text-base font-semibold">{action} → {targetsLabel(resource, approval)}</h2>
          <Badge tone={toneFor(status)} dot>{statusLabel(status)}</Badge>
          {approval.side_effect === 'destructive' && <Badge tone="critical">{t('approval.cant_undo')}</Badge>}
        </div>
        {description && <p data-action-description className="text-sm">{description}</p>}
        <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-muted-foreground">
          <ActorChip id={approval.requested_by_id} kind={approval.requested_by_kind} names={names} />
          <span><T k="approval.asked" values={{ when: <span title={formatDateTime(approval.created_at)}>{relativeTime(approval.created_at)}</span> }} /></span>
          {provenance?.surface && <span className="rounded px-1 font-mono text-[11px] ring-1 ring-border">{surfaceLabel(provenance.surface)}</span>}
          {approval.on_behalf_of && <span title={approval.on_behalf_of}>{t('approval.for', { name: nameOf(names, 'human', approval.on_behalf_of) })}</span>}
          {provenance?.token_name && <span>{t('approval.token', { name: provenance.token_name })}</span>}
          {provenance?.trace_id && <TraceId trace={provenance.trace_id} linked={auditReader} />}
          {auditReader && (
            <Link to={`/audit?actor=${encodeURIComponent(approval.requested_by_id)}&actor_kind=${encodeURIComponent(approval.requested_by_kind)}`} className="text-brand hover:underline">{t('approval.their_activity')}</Link>
          )}
        </p>
        {approval.status === 'pending' && !overdue(approval) && (
          <p className="flex items-center gap-1 text-sm text-muted-foreground" title={formatDateTime(approval.expires_at)}>
            <Clock className="size-3.5" />{t('approval.expires', { when: relativeTime(approval.expires_at) })}
          </p>
        )}
        {status !== 'pending' && <p className="text-sm">{outcome(approval, names, resource)}</p>}
        {query && <p className="text-sm text-muted-foreground">{query}</p>}
        <Skips approval={approval} />
        {approval.status === 'executed' && typeof approval.result === 'object' && approval.result !== null && (
          <div className="text-sm"><ResultPanel result={approval.result as StoredResult} /></div>
        )}
        <RunSidecar approval={approval} />
        {approval.result_withheld && <p className="text-sm text-muted-foreground">{t('run.result_withheld')}</p>}
      </div>
      <div className="space-y-5 px-5 py-4 text-sm">
        {/* The requester's own words, as they typed them: never the panel's voice, never markup. */}
        {approval.request_reason && (
          <figure data-request-reason className="space-y-1">
            <figcaption className="text-muted-foreground">{t('approval.says', { name: nameOf(names, approval.requested_by_kind, approval.requested_by_id) })}</figcaption>
            <blockquote className="border-l-2 pl-3 break-words whitespace-pre-wrap">{approval.request_reason}</blockquote>
          </figure>
        )}
        <ImportPlan approval={approval} resource={resource} />
        <Changes approval={approval} resource={resource} />
        <Input approval={approval} resource={resource} />
        <Snapshot approval={approval} resource={resource} />
        <p className="text-muted-foreground">
          {approval.confirm_by_id
            ? approval.confirm_by_id === manifest.actor.id ? t('approval.needs_confirmation') : t('approval.needs_owner', { name: nameOf(names, 'human', approval.confirm_by_id) })
            : t('approval.needs', { roles: orList(approval.approver_roles.map(roleLabel)) })}
        </p>
      </div>
      <div className="border-t px-5 py-3">
        {status === 'pending' && <ChangedSince key={approval.id} approval={approval} resource={resource} />}
        {error && <Alert tone="critical" className="mb-3" title={error.title}>{error.text}</Alert>}
        {decision.can_decide ? (
          <div className="flex flex-wrap items-center gap-2">
            <Button variant="outline" disabled={busy} onClick={() => decide('reject')} title={confirmation ? t('approval.decline_hint') : t('approval.reject_hint')}>{confirmation ? t('approval.decline') : t('approval.reject')}</Button>
            <Button disabled={busy} onClick={() => decide('approve')} title={confirmation ? t('approval.confirm_hint') : t('approval.approve_hint')}>{confirmation ? t('approval.confirm') : t('approval.approve')}</Button>
            {canWithdraw && <Button variant="ghost" disabled={busy} onClick={() => decide('withdraw')}>{t('approval.withdraw')}</Button>}
            <span className="ml-auto hidden text-xs text-muted-foreground sm:inline">
              <kbd className="font-mono">j</kbd>/<kbd className="font-mono">k</kbd> {t('approval.key_move')} · <kbd className="font-mono">a</kbd> {t('approval.key_approve')} · <kbd className="font-mono">r</kbd> {t('approval.key_reject')} · <kbd className="font-mono">o</kbd> {t('approval.key_open')}
            </span>
          </div>
        ) : (
          <div className="flex flex-wrap items-center justify-between gap-2">
            {decision.reason && <p className="text-sm text-muted-foreground">{decision.reason}</p>}
            {canWithdraw && <Button variant="outline" disabled={busy} onClick={() => decide('withdraw')}>{t('approval.withdraw')}</Button>}
          </div>
        )}
      </div>
    </Card>
  )
}

/** What this viewer sees changed on the records since the request. The decision checks for itself. */
function ChangedSince({ approval, resource }: { approval: Approval; resource?: ResourceSchema }) {
  const [all, setAll] = useState(false)
  const changed = approval.changed_since
  if (!changed?.length) return null
  const fields = (names: string[]) => names.map((name) => fieldOf(resource, name)?.title ?? humanLabel(name)).join(', ')
  return (
    <Alert tone="warning" className="mb-3" data-changed-since>
      {(approval.target_count ?? 1) === 1 ? t('approval.changed', { fields: fields(changed[0].fields) }) : (
        <>
          <p>{t('approval.changed_several')}</p>
          <ul className="mt-1 space-y-0.5">
            {(all ? changed : changed.slice(0, 5)).map((target) => <li key={target.id}>{targetTitle(approval, resource, target.id)}: {fields(target.fields)}</li>)}
            {!all && changed.length > 5 && <li><button type="button" className="font-medium hover:underline" onClick={() => setAll(true)}>{t('action.more_count', { count: changed.length - 5 })}</button></li>}
          </ul>
        </>
      )}
    </Alert>
  )
}

/** A trace id: shortened, copyable, and (for audit readers) a link to its events. */
function TraceId({ trace, linked }: { trace: string; linked: boolean }) {
  const [copied, setCopied] = useState(false)
  const short = <span className="font-mono text-xs" title={trace}>{trace.slice(0, 8)}…</span>
  return (
    <span className="inline-flex items-center gap-1">
      {linked ? <Link to={`/audit?trace=${encodeURIComponent(trace)}`} className="hover:underline">{short}</Link> : short}
      <button
        type="button"
        aria-label={t('audit.copy_trace')}
        title={copied ? t('action.copied') : t('audit.copy_trace')}
        onClick={() => void navigator.clipboard?.writeText(trace).then(() => setCopied(true), () => undefined)}
        className="rounded p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
      >
        <Copy className="size-3" />
      </button>
    </span>
  )
}

function Section({ title, aside, children }: { title: string; aside?: ReactNode; children: ReactNode }) {
  return (
    <section className="space-y-2">
      <div className="flex items-baseline justify-between gap-2">
        <h3 className="text-sm font-semibold">{title}</h3>
        {aside}
      </div>
      {children}
    </section>
  )
}

/** An import commit's request: its file, how it matches, what it writes and how much (never a row). */
function ImportPlan({ approval, resource }: { approval: Approval; resource?: ResourceSchema }) {
  const plan = approval.diff_preview?.import
  if (!plan) return null
  const mode = plan.mode === 'update' ? t('action.import_mode_update') : plan.mode === 'upsert' ? t('action.import_mode_upsert') : t('action.import_mode_create')
  const fieldTitle = (name: string) => fieldOf(resource, name)?.title ?? humanLabel(name)
  const rows: [string, ReactNode][] = [
    [t('approval.import_file'), t('approval.import_file_value', { name: plan.file.name, size: formatBytes(plan.file.size) })],
    [t('approval.import_mode'), mode],
    ...(plan.match_on ? [[t('approval.import_match'), fieldTitle(plan.match_on)] as [string, ReactNode]] : []),
    [t('approval.import_columns'), <span className="flex flex-wrap gap-1">{plan.columns.map((name) => <Badge key={name} data-chip>{fieldTitle(name)}</Badge>)}</span>],
    ...(plan.lookups?.length ? [[t('import.lookups'), plan.lookups.map(({ field, lookup }) => `${fieldTitle(field)} → ${lookup}`).join(', ')] as [string, ReactNode]] : []),
    [t('approval.import_rows'), plan.rows],
    [t('approval.import_would_write'), plan.would_write],
    [t('approval.import_write_bound'), plan.write_bound],
    [t('approval.import_invalid'), plan.invalid],
  ]
  return (
    <Section title={t('approval.import')}>
      <dl data-import-plan className="grid gap-x-4 gap-y-1 rounded-md border px-3 py-2 sm:grid-cols-[max-content_minmax(0,1fr)]">
        {rows.map(([label, value]) => (
          <div key={label} className="contents">
            <dt className="text-muted-foreground">{label}</dt>
            <dd className="min-w-0 break-words">{value}</dd>
          </div>
        ))}
      </dl>
    </Section>
  )
}

function Changes({ approval, resource }: { approval: Approval; resource?: ResourceSchema }) {
  const preview = approval.diff_preview
  const [expanded, setExpanded] = useState(false)
  if (preview?.changes_hidden) return <Alert tone="info">{t('approval.changes_hidden')}</Alert>
  // A relation request's keys, by title or #id; a redacted field (or none visible) says so.
  const relations = Object.entries(preview?.relations ?? {})
  if (relations.length) {
    return (
      <Section title={t('approval.what_changes')}>
        {relations.map(([rel, entry]) => {
          const sides = (['attach', 'detach'] as const).filter((side) => entry[side]?.length)
          if (entry.redacted || !sides.length) {
            return (
              <div key={rel} className="rounded-md border px-3 py-2">
                <p className="text-muted-foreground">{t('approval.hidden_related')}</p>
              </div>
            )
          }
          return (
            <dl key={rel} className="grid gap-x-4 gap-y-1 rounded-md border px-3 py-2 sm:grid-cols-[max-content_minmax(0,1fr)]">
              {sides.map((side) => (
                <div key={side} className="contents">
                  <dt className="text-muted-foreground">{actionLabel(`@${side}.${rel}`)}</dt>
                  <dd className="flex flex-wrap gap-1">{entry[side]!.map((key) => <Badge key={display(key.id)} data-chip>{relatedTitle(key)}</Badge>)}</dd>
                </div>
              ))}
            </dl>
          )
        })}
      </Section>
    )
  }
  const changes = preview?.changes
  if (!changes?.length) return null
  const shown = expanded ? changes : changes.slice(0, 3)
  // Until they are on the record, the values are only what the requester wrote.
  const proposed = approval.status !== 'executed'
  return (
    <Section title={t('approval.what_changes')}>
      {shown.map((change, index) => {
        const fields = Object.entries(change.fields)
        return (
          <div key={index} className="rounded-md border px-3 py-2">
            {changes.length > 1 && <p className="mb-1 text-xs font-medium text-muted-foreground">{targetTitle(approval, resource, change.id, index, changes.length)}</p>}
            {fields.length === 0 ? (
              <p className="text-muted-foreground">{t('approval.no_change', { label: resource ? labelOf(resource, true) : t('approval.record_lower') })}</p>
            ) : (
              <dl className="grid gap-x-4 gap-y-1 sm:grid-cols-[max-content_minmax(0,1fr)]">
                {fields.map(([name, { before, after }]) => (
                  <div key={name} className="contents">
                    <dt className="text-muted-foreground">{fieldOf(resource, name)?.title ?? humanLabel(name)}</dt>
                    <dd className="flex min-w-0 flex-wrap items-center gap-2">
                      <span className="text-muted-foreground line-through decoration-muted-foreground/40"><MaskedValue full inert={proposed} value={before} schema={fieldOf(resource, name)} /></span>
                      <span aria-hidden>→</span>
                      <span className="font-medium"><MaskedValue full inert={proposed} value={after} schema={fieldOf(resource, name)} /></span>
                    </dd>
                  </div>
                ))}
              </dl>
            )}
          </div>
        )
      })}
      {changes.length > 3 && (
        <Button size="sm" variant="ghost" onClick={() => setExpanded(!expanded)}>
          {expanded ? t('approval.show_fewer') : t('approval.show_more', { count: changes.length - 3 })}
        </Button>
      )}
    </Section>
  )
}

/** A stored file input: a chip with its name, type and size; on a pending detail, its download link. */
function InputFiles({ approval, files }: { approval: Approval; files: InputFile[] }) {
  return (
    <span className="flex flex-wrap gap-1.5">
      {files.map((file, index) => {
        const text = t('approval.input_file', { name: file.name, type: file.type, size: formatBytes(file.size) })
        const url = inputDownload(approval, file.download_url)
        return url ? (
          <a key={index} data-input-file href={withIdentity(url)} target="_blank" rel="noopener noreferrer" className="inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5 font-medium text-brand hover:underline">
            <Download className="size-3.5" />{text}
          </a>
        ) : (
          <span key={index} data-input-file className="inline-flex items-center gap-1.5 rounded-md border px-2 py-0.5">
            <FileText className="size-3.5 text-muted-foreground" />{text}
          </span>
        )
      })}
    </span>
  )
}

function Input({ approval, resource }: { approval: Approval; resource?: ResourceSchema }) {
  const input = approval.input && typeof approval.input === 'object' && Object.keys(approval.input).length ? (approval.input as Record<string, unknown>) : null
  if (!input) return null
  // Only the action's declared upload inputs are files (the server seals nothing else).
  const slots = uploadSlots(resource?.actions.find((candidate) => candidate.name === approval.action_name)?.input_schema)
  return (
    <Section title={t('approval.their_input')}>
      <dl className="grid gap-x-4 gap-y-1 rounded-md bg-muted/60 px-3 py-2 sm:grid-cols-[max-content_minmax(0,1fr)]">
        {Object.entries(input).map(([key, value]) => {
          const files = slotFiles(slots, key, value)
          return (
            <div key={key} className="contents">
              <dt className="text-muted-foreground">{inputLabel(resource, approval, key)}</dt>
              <dd className="min-w-0 break-words">{files ? <InputFiles approval={approval} files={files} /> : <Value value={value} schema={inWords(value)} full />}</dd>
            </div>
          )
        })}
      </dl>
    </Section>
  )
}

/** The targets as they were when asked, with the fields that will change first. */
function Snapshot({ approval, resource }: { approval: Approval; resource?: ResourceSchema }) {
  const targets = approval.diff_preview?.targets ?? []
  const [all, setAll] = useState(!approval.diff_preview?.changes?.length)
  if (!targets.length) return null
  const record = recordOf(resource, approval)
  const planned = new Set((approval.diff_preview?.changes ?? []).flatMap((change) => Object.keys(change.fields)))
  return (
    <Section
      title={(approval.target_count ?? targets.length) === 1 ? t('approval.record_then') : t('approval.records_then')}
      aside={record && <Link to={record} className="text-brand hover:underline">{t('approval.open_record')}</Link>}
    >
      {targets.map((target, index) => {
        const columns = Object.keys(target).filter((column) => all || planned.has(column) || column === resource?.title_field)
        return (
          <dl key={index} className="grid gap-x-4 gap-y-1 rounded-md border px-3 py-2 sm:grid-cols-[max-content_minmax(0,1fr)]">
            {columns.map((column) => (
              <div key={column} className="contents">
                <dt className="text-muted-foreground">{fieldOf(resource, column)?.title ?? humanLabel(column)}</dt>
                <dd className="min-w-0 break-words"><MaskedValue full value={target[column]} schema={fieldOf(resource, column)} /></dd>
              </div>
            ))}
          </dl>
        )
      })}
      {!all && (
        <Button size="sm" variant="ghost" onClick={() => setAll(true)}>{t('approval.show_unchanged')}</Button>
      )}
    </Section>
  )
}
