import { Download, ExternalLink, FileText, SearchX } from 'lucide-react'
import { type ReactNode, useEffect, useState } from 'react'
import { ApiError, api, withIdentity } from '../api/client'
import type { ActorNames, Manifest, ResourceSchema, RunView, StoredResult, TargetQuery, WireLink } from '../api/types'
import { ActionView } from '../components/ActionView'
import { ActorChip } from '../components/ActorChip'
import { useConfirm, useToast } from '../components/feedback'
import { summarize } from '../components/FilterBar'
import { formatBytes } from '../components/Value'
import { Alert, Badge, Button, Card, EmptyState, Pending, Skeleton, StaleStatus } from '../components/ui'
import { gate, startWrite, useData, writeLanded } from '../lib/data'
import { runKey, runUrl } from '../lib/keys'
import { RUN_POLL_SECONDS, usePoll } from '../lib/poll'
import { isLive, progressWords, runErrorTitle, runStatusLabel, runTone, watchRun } from '../lib/runs'
import { formatCount, formatDateTime, humanize, humanLabel, relativeTime } from '../lib/utils'
import { Link } from '../router'
import { ProgressBar } from './Runs'
import { appText, serverText, t } from '../i18n'
import { isPageOwner, resourceOrPage } from '../lib/pageOwner'
import { ImportReview } from './lazy'
import { spaPath } from '../api/paths'

/** The route preload's gate: the run. */
export function preloadRun(id: string, navigationId: number) {
  return gate(runKey(id), runUrl(id), navigationId)
}

/** The notices this tab already marked read from their run page: each is sent once. */
const marked = new Set<string>()

/** A frozen list query in words: "search “mug”, status is Draft". */
export function queryWords(target: TargetQuery, resource: ResourceSchema | undefined): string {
  const parts: string[] = []
  if (target.view) parts.push(t('run.query_view', { view: resource?.views?.find((view) => view.name === target.view)?.label ?? appText(humanize(target.view)) }))
  if (target.q) parts.push(t('run.query_search', { q: target.q }))
  for (const [name, operators] of Object.entries(target.filters ?? {})) {
    const field = resource?.fields.find((candidate) => candidate['x-admin']?.name === name) ?? { title: humanLabel(name), 'x-admin': { name } }
    const conditions = Object.entries(operators && typeof operators === 'object' ? operators : { eq: operators }).map(([op, value]) => ({ field: name, op, value: String(value) }))
    parts.push(summarize(field, conditions))
  }
  for (const [name, value] of Object.entries(target.inputs ?? {})) {
    // A plain `field=value` arrives here too: the same words as `field[eq]=value`.
    const named = resource?.filters?.some((filter) => filter.name === name)
    const field = named ? undefined : resource?.fields.find((candidate) => candidate['x-admin']?.name === name)
    parts.push(field ? summarize(field, [{ field: name, op: 'eq', value: String(value) }]) : t('filter.named_chip', { label: resource?.filters?.find((filter) => filter.name === name)?.label ?? appText(humanize(name)), values: String(value) }))
  }
  return parts.join(t('filter.list_separator')) || t('run.query_every')
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex h-7 min-w-0 items-center gap-3">
      <dt className="w-28 shrink-0 text-muted-foreground">{label}</dt>
      <dd className="flex min-w-0 flex-1 items-center truncate">{children}</dd>
    </div>
  )
}

const when = (time: string | null | undefined) => (time ? <span title={formatDateTime(time)}>{relativeTime(time)}</span> : '—')

/** The `open` link an executed run stored (the server sends it only to viewers who may see it). */
export function StoredOpen({ result }: { result: unknown }) {
  const open = (result as { open?: WireLink | null } | null | undefined)?.open
  if (!open?.href) return null
  const className = 'inline-flex items-center gap-1.5 text-sm font-medium text-brand hover:underline'
  if (open.spa) {
    return <Link to={open.spa} className={className}>{t('run.open')}</Link>
  }
  let label = open.href
  if (open.external) {
    try {
      label = new URL(open.href).host
    } catch {
      label = open.href
    }
  }
  return (
    <a href={open.href} {...(open.external ? { target: '_blank', rel: 'noopener noreferrer' } : {})} className={className}>
      {open.external && <ExternalLink className="size-4" />}{t('action.open', { target: label })}
    </a>
  )
}

/** A stored result as its requester sees it: the message, the structured view, and its links. */
export function ResultPanel({ result }: { result: StoredResult }) {
  return (
    <div className="space-y-3">
      {result.message && <p className="font-medium">{serverText(result.message)}</p>}
      {result.view && <ActionView view={result.view} />}
      {result.view_unavailable && <p className="text-muted-foreground">{t('run.result_unavailable')}</p>}
      {result.download && (
        <a href={withIdentity(result.download.url)} target="_blank" rel="noopener noreferrer" className="inline-flex items-center gap-1.5 font-medium text-brand hover:underline">
          <Download className="size-4" />{result.artifact ? t('action.artifact', { name: result.artifact.name, size: formatBytes(result.artifact.size) }) : t('action.download', { name: result.download.name })}
        </a>
      )}
      {/* An artifact this surface can't fetch shows as its name and size. */}
      {result.artifact && !result.download && (
        <p className="inline-flex items-center gap-1.5 text-muted-foreground"><FileText className="size-4" />{t('run.artifact_file', { name: result.artifact.name, type: result.artifact.type, size: formatBytes(result.artifact.size) })}</p>
      )}
      {result.visit && <Link to={spaPath.record(result.visit.resource, result.visit.id)} className="block font-medium text-brand hover:underline">{t('run.open_record')}</Link>}
      <StoredOpen result={result} />
    </div>
  )
}

/** `/runs/{id}`: one run, polled every 2 s while it is live. */
export function Run({ manifest, id }: { manifest: Manifest; id: string }) {
  const key = runKey(id)
  const url = runUrl(id)
  const state = useData<{ data: RunView; actors?: ActorNames }>(key, url)
  const run = state.data?.data ?? null
  const names = state.data?.actors
  const live = Boolean(run && isLive(run.status))
  usePoll(key, url, live ? RUN_POLL_SECONDS : null)
  const confirm = useConfirm()
  const toast = useToast()
  const [cancelling, setCancelling] = useState(false)
  useEffect(() => {
    if (live) watchRun(id)
  }, [id, live])
  // The viewer's own unread run notice is marked read from here, once (a GET never marks anything).
  const notice = run?.notification_id
  useEffect(() => {
    if (!notice || marked.has(notice)) return
    marked.add(notice)
    void api.post(`/notifications/${encodeURIComponent(notice)}/read`).catch(() => undefined)
  }, [notice])

  if (state.error instanceof ApiError && state.error.status === 404) {
    return <Card><EmptyState icon={<SearchX />} title={t('run.not_found')} description={t('run.not_found_help')} /></Card>
  }
  const resource = resourceOrPage(manifest, run?.resource)
  const cancel = async () => {
    const { confirmed } = await confirm({ title: t('run.cancel_title'), description: t('run.cancel_description'), confirmLabel: t('run.cancel'), destructive: true })
    if (!confirmed) return
    const ticket = startWrite(`cancel:${id}`)
    setCancelling(true)
    try {
      await api.post(`/runs/${encodeURIComponent(id)}/cancel`)
      if (writeLanded(ticket, [key])) toast({ tone: 'info', title: t('run.cancelling_toast') })
    } catch (reason) {
      if (writeLanded(ticket, [key])) toast({ tone: 'critical', title: t('run.cancel_failed'), description: (reason as Error).message })
    } finally {
      setCancelling(false)
    }
  }
  const canCancel = Boolean(run && live && run.can_cancel && !run.cancel_requested_at)
  const result = run?.result as StoredResult | null
  const kind = (result?.data as { kind?: string } | undefined)?.kind
  const isImport = run?.action === '@import_check' || run?.action === '@import'
  const reviewing = !live && !state.stale && !state.error && isImport
  const ownView = reviewing && (run?.action === '@import' ? kind === 'import' : run?.status === 'succeeded' && kind === 'import_check')
  const failed = run?.outcomes?.failed ?? []
  const skips = run?.skips ?? []

  return (
    <>
      <div className="mb-6 flex items-start justify-between gap-4">
        <div className="min-w-0">
          <h1 className="flex h-7 items-center text-xl/7 font-semibold tracking-tight">
            {run ? <span className="truncate">{appText(run.action_label)}</span> : <Pending state={state.pending}><Skeleton className="h-6 w-48" /></Pending>}
          </h1>
          <p className="mt-1 h-5 truncate text-sm text-muted-foreground">
            {run && (
              <>
                {resource?.plural_label ?? humanize(run.resource)}
                {!(isImport && run.target_count === 0) && (
                  <> · {run.matched_count && run.matched_count !== run.target_count ? t('run.targets_of_matching', { count: run.target_count, matched: run.matched_count }) : t('run.targets', { count: run.target_count })}</>
                )}
              </>
            )}
          </p>
        </div>
        <div className="flex h-9 shrink-0 items-center">
          {canCancel && <Button variant="outline" disabled={cancelling} onClick={cancel}>{t('run.cancel')}</Button>}
        </div>
      </div>
      <StaleStatus stale={state.stale} />
      {state.error && !run ? (
        <Alert tone="critical" title={t('run.load_failed')}>{state.error.message}</Alert>
      ) : !run ? (
        <Pending state={state.pending} className="space-y-4" aria-label={t('run.loading')}>
          <Card className="h-[7.75rem] p-5"><Skeleton className="h-5 w-1/3" /><Skeleton className="mt-4 h-2 w-full" /><Skeleton className="mt-4 h-4 w-1/2" /></Card>
          {/* The six rows of the loaded card, at the same height. */}
          <Card className="p-5">{[0, 1, 2, 3, 4, 5].map((index) => <div key={index} className="flex h-7 items-center"><Skeleton className="h-4 w-2/3" /></div>)}</Card>
        </Pending>
      ) : (
        <div className="space-y-4 text-sm" data-stale={state.stale || undefined} aria-busy={state.stale || undefined}>
          <Card className="h-[7.75rem] p-5">
            <div className="flex h-6 items-center gap-3">
              <span className="w-28 shrink-0"><Badge tone={runTone(run)} dot>{run.cancel_requested_at && live ? t('run.cancelling') : runStatusLabel(run.status)}</Badge></span>
              <span className="min-w-0 flex-1 truncate tabular-nums">{progressWords(run)}</span>
            </div>
            <ProgressBar run={run} className="mt-3 h-2" />
            <p className="mt-3 h-5 truncate text-muted-foreground">
              {run.status === 'succeeded' && run.cancel_requested_at ? t('run.finished_before_stop') : run.note ? serverText(run.note) : run.waiting_for_worker ? t('run.waiting_for_worker') : ''}
            </p>
          </Card>
          <Card className="p-5">
            <dl>
              <Row label={t('run.requested_by')}><ActorChip id={run.requested_by} kind={run.requested_by_kind} names={names} /></Row>
              <Row label={t('run.approved_by')}>{run.approved_by ? <ActorChip id={run.approved_by} kind="human" names={names} /> : '—'}</Row>
              <Row label={t('run.queued')}>{when(run.queued_at)}</Row>
              <Row label={t('run.started')}>{when(run.started_at)}</Row>
              <Row label={t('run.finished')}>{when(run.finished_at)}</Row>
              {!(isImport && run.target_count === 0 && !run.target_query && !run.target_query_hidden) && (
                <Row label={t('run.targets_label')}>
                  {run.target_query ? t('run.matching_query', { count: run.target_count, query: queryWords(run.target_query, resource) }) : run.target_query_hidden ? t('run.matching_hidden', { count: run.target_count }) : formatCount(run.target_count)}
                </Row>
              )}
            </dl>
          </Card>
          {(failed.length > 0 || skips.length > 0) && (
            <Card className="space-y-3 p-5">
              {skips.length > 0 && (
                <ul className="space-y-1">
                  {skips.map((skip, index) => <li key={index}>{skip.reason ? t('action.dry_skipped_because', { count: skip.count, reason: serverText(skip.reason) }) : t('action.dry_skipped', { count: skip.count })}</li>)}
                </ul>
              )}
              {failed.length > 0 && (
                <div>
                  <p className="font-medium">{run.outcomes_truncated ? t('run.failed_first', { count: 100 }) : t('run.failed')}</p>
                  <ul className="mt-1 space-y-1">
                    {failed.map((failure) => (
                      <li key={failure.id} className="truncate">
                        {isPageOwner(run.resource) || (run.action === '@import' && failure.id.startsWith('row:')) ? <span className="font-medium">#{failure.id}</span> : <Link to={spaPath.record(run.resource, failure.id)} className="font-medium text-brand hover:underline">#{failure.id}</Link>}
                        {failure.reason && <span className="text-muted-foreground"> · {serverText(failure.reason)}</span>}
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </Card>
          )}
          {run.error && <Alert tone="critical" title={runErrorTitle(run.error.code)}>{run.error.message && serverText(run.error.message, run.error.key, run.error.params)}</Alert>}
          {run.result_withheld ? (
            <p className="text-muted-foreground">{t('run.result_withheld')}</p>
          ) : result && (!ownView || result.message || result.download || result.artifact || result.visit || result.open) ? (
            <Card className="p-5"><ResultPanel result={ownView ? { ...result, view: null } : result} /></Card>
          ) : null}
          {reviewing && (
            <ImportReview key={run.id} run={run} resource={resource} />
          )}
        </div>
      )}
    </>
  )
}
