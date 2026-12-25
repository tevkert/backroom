import { ListChecks } from 'lucide-react'
import { useEffect } from 'react'
import { query } from '../api/client'
import type { Manifest, RunView } from '../api/types'
import { ActorChip } from '../components/ActorChip'
import { Pager } from '../components/Pager'
import { PageHeader } from '../components/Shell'
import { Badge, Card, EmptyState, ListError, Skeleton, StaleStatus, Tabs } from '../components/ui'
import { gate, rememberRowCount, rowCount, staleLook, useData } from '../lib/data'
import { ListProgress } from '../components/ListProgress'
import { runsKey, runsUrl } from '../lib/keys'
import { usePoll } from '../lib/poll'
import { isLive, progressWords, runStatusLabel, runTone, watchRun } from '../lib/runs'
import { formatDateTime, humanize, relativeTime } from '../lib/utils'
import { Link, navigate, useQuery } from '../router'
import type { RunPage } from '../api/types'
import { appText, t } from '../i18n'
import { resourceOrPage } from '../lib/pageOwner'

/** The runs list request for a URL query: scope, status and page, exactly as the URL says them. */
export function runsRequest(search: string) {
  const params = new URLSearchParams(search)
  const page = Number(params.get('page'))
  const apiQuery = query({ scope: params.get('scope') === 'visible' ? 'visible' : undefined, status: params.get('status'), page: page > 1 ? page : undefined })
  return { key: runsKey(apiQuery), url: runsUrl(apiQuery), apiQuery }
}

/** The route preload's gate: the runs list. */
export function preloadRuns(search: string, navigationId: number) {
  const { key, url } = runsRequest(search)
  return gate(key, url, navigationId)
}

/** A run's progress as a thin bar (a transform, so a live update moves nothing) and its counts. */
export function ProgressBar({ run, className }: { run: Pick<RunView, 'progress' | 'status'>; className?: string }) {
  const { total, done, failed, skipped } = run.progress
  const indeterminate = total === null && isLive(run.status)
  const fraction = total ? Math.min(1, (done + failed + skipped) / total) : isLive(run.status) ? 0 : 1
  return (
    <div role="progressbar" aria-label={t('run.progress')} aria-valuemin={0} aria-valuemax={total ?? undefined} aria-valuenow={total ? done + failed + skipped : undefined} className={`overflow-hidden rounded-full bg-muted ${className ?? 'h-1.5'}`}>
      <div className={`h-full w-full origin-left bg-brand transition-transform ${indeterminate ? 'animate-pulse opacity-60' : ''}`} style={{ transform: `scaleX(${indeterminate ? 0.35 : fraction})` }} />
    </div>
  )
}

const statusTabs = () => [{ value: '', label: t('list.all') }, { value: 'active', label: t('run.tab_active') }, { value: 'done', label: t('run.tab_done') }]

/** `/runs`: the viewer's runs (every visible run for human admins), newest first. */
export function Runs({ manifest }: { manifest: Manifest }) {
  const search = useQuery()
  const params = new URLSearchParams(search)
  const status = params.get('status') ?? ''
  const scope = params.get('scope') === 'visible' ? 'visible' : ''
  const page = Math.max(1, Number(params.get('page')) || 1)
  const { key, url } = runsRequest(search)
  const list = useData<RunPage>(key, url, { keepPrevious: true })
  const look = staleLook(list)
  const runs = list.data?.data ?? null
  const live = Boolean(runs?.some((run) => isLive(run.status)))
  usePoll(key, url, live ? 5 : null)
  const actor = manifest.actor
  useEffect(() => {
    if (!list.data || list.previous) return
    rememberRowCount(key, list.data.data.length, ['runs'])
    // Completion toasts for this viewer's own runs seen active (`lib/runs.ts`).
    for (const run of list.data.data) if (isLive(run.status) && run.requested_by === actor.id && run.requested_by_kind === actor.kind) watchRun(run.id)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [list.data])
  const go = (next: Record<string, string | number | undefined>) => navigate(`/runs${query({ scope: scope || undefined, status: status || undefined, ...next })}`)
  const plural = (slug: string) => resourceOrPage(manifest, slug)?.plural_label ?? humanize(slug)

  return (
    <>
      <PageHeader title={t('shell.runs')} description={t('run.page_description')} />
      <Card className="relative overflow-hidden">
        <div className="flex flex-wrap items-center gap-2 border-b p-3">
          <Tabs label={t('run.status')} value={status} onChange={(value) => go({ status: value || undefined })} options={statusTabs()} />
          {actor.is_admin && actor.kind === 'human' && (
            <Tabs label={t('run.whose')} value={scope} onChange={(value) => go({ scope: value || undefined })} options={[{ value: '', label: t('run.mine') }, { value: 'visible', label: t('run.everyone') }]} />
          )}
        </div>
        {list.error && <ListError message={list.error.message} overlay={Boolean(runs?.length)} />}
        <StaleStatus stale={list.stale} />
        <div className="relative overflow-x-auto">
          <ListProgress active={list.previous} since={list.since} />
          <table className="w-full min-w-[44rem] table-fixed text-sm">
            <colgroup>
              {[30, 14, 24, 18, 14].map((percent, index) => <col key={index} style={{ width: `${percent}%` }} />)}
            </colgroup>
            <thead>
              <tr className="border-b bg-table-head">
                {[t('run.column_action'), t('run.status'), t('run.progress'), t('run.requested_by'), t('run.queued')].map((column) => (
                  <th key={column} className="h-10 truncate px-3 text-left text-xs font-medium text-muted-foreground first:pl-4">{column}</th>
                ))}
              </tr>
            </thead>
            {!runs && !list.error && (
              <tbody data-pending={list.pending} aria-hidden>
                {Array.from({ length: rowCount(key, 8, ['runs']) }, (_, index) => <tr key={index} className="h-14"><td colSpan={5} className="px-4"><Skeleton className="h-4 w-full" /></td></tr>)}
              </tbody>
            )}
            <tbody key={list.dataKey ?? 'none'} data-swap className="divide-y" data-stale={look} aria-busy={list.stale || undefined} inert={list.previous || undefined}>
              {runs?.map((run) => (
                <tr key={run.id} className="h-14 hover:bg-muted/40">
                  <td className="truncate px-3 py-2 pl-4">
                    <Link to={`/runs/${encodeURIComponent(run.id)}`} className="block truncate font-medium hover:underline">{appText(run.action_label)}</Link>
                    <p className="truncate text-xs text-muted-foreground">
                      {plural(run.resource)}
                      {!((run.action === '@import' || run.action === '@import_check') && run.target_count === 0) && ` · ${t('run.targets', { count: run.target_count })}`}
                    </p>
                  </td>
                  <td className="px-3 py-2"><Badge tone={runTone(run)} dot>{runStatusLabel(run.status)}</Badge></td>
                  <td className="px-3 py-2">
                    <ProgressBar run={run} />
                    <p className="mt-1 truncate text-xs text-muted-foreground tabular-nums">{progressWords(run)}</p>
                  </td>
                  <td className="truncate px-3 py-2"><ActorChip id={run.requested_by} kind={run.requested_by_kind} names={list.data?.actors} /></td>
                  <td className="truncate px-3 py-2 text-muted-foreground" title={formatDateTime(run.queued_at)}>{relativeTime(run.queued_at)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {/* Kept while the next tab loads, dimmed and inert like rows. */}
          {runs?.length === 0 && (
            <div data-stale={look} inert={list.previous || undefined}>
              <EmptyState icon={<ListChecks />} title={t('run.none')} description={t('run.none_help')} />
            </div>
          )}
        </div>
        {/* Added with the rows, never moved by them: a pager laid out under the placeholder would shift when the
            real rows replace it (the CLS check's cold runs case). */}
        {runs && runs.length > 0 && (
          <div className="flex h-14 items-center justify-end border-t px-3">
            <Pager page={page} pages={null} hasNext={Boolean(list.data?.has_more) && !list.previous} loading={list.previous} onPage={(next) => go({ page: next > 1 ? next : undefined })} />
          </div>
        )}
      </Card>
    </>
  )
}
