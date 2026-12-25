import type { RunStatus, RunView } from '../api/types'
import { afterPageWrite, afterWrite, load, onGeneration, peek, startWrite, type WriteTicket, writeCurrent } from './data'
import { runKey, runUrl } from './keys'
import { activeLocale, appText, t } from '../i18n'
import { humanize, type Tone } from './utils'

// Completion tracking: one watcher per run this tab queued or saw active. It polls the
// run through the cache's poll path and, at the first terminal status, raises one toast and
// refreshes the run's resource once (`afterWrite`). A sign-out, a denial or an identity change
// clears every watcher; a reply from before one is dropped (its write ticket is no longer current).

/** How often a watcher reads its run. */
export const WATCH_MS = 2000

/** Whether a run is still to finish. */
export const isLive = (status: RunStatus | string | undefined) => status === 'queued' || status === 'running'

interface Watcher {
  ticket: WriteTicket
  /** The pages the run was started from, whose items refresh when it ends. */
  pages: Set<string>
  timer?: ReturnType<typeof setTimeout>
}

/** What the shell shows when a run finishes: a toast with a "View run" follow-up. */
export type RunToaster = (toast: { tone: Tone; title: string; description?: string; action: { label: string; onSelect: () => void } }) => void

const watchers = new Map<string, Watcher>()
let toaster: RunToaster | null = null
let opener: (id: string) => void = () => undefined

/** The shell registers how a finished run is announced and opened. */
export function setRunToaster(toast: RunToaster | null, open: (id: string) => void = () => undefined) {
  toaster = toast
  opener = open
}

/** A run's counts in words: "12 of 40 · 1 failed · 2 skipped". */
export function progressWords(run: Pick<RunView, 'progress'>): string {
  const { total, done, failed, skipped } = run.progress
  return [
    total === null ? t('run.progress_done', { count: done }) : t('run.progress_of', { count: done, total }),
    failed ? t('run.progress_failed', { count: failed }) : '',
    skipped ? t('run.progress_skipped', { count: skipped }) : '',
  ].filter(Boolean).join(' · ')
}

const RUN_STATUSES = ['queued', 'running', 'succeeded', 'failed', 'cancelled', 'denied', 'stale']
/** A run status in words ("Succeeded"). */
export const runStatusLabel = (status: string): string => (RUN_STATUSES.includes(status) ? t(`run.status.${status}`) : humanize(status))

/** A run error's title: the kernel's codes in words, an app's own code humanized. */
export function runErrorTitle(code: string): string {
  const titles: Record<string, () => string> = {
    forbidden: () => t('run.code.forbidden'), not_found: () => t('run.code.not_found'), validation_failed: () => t('run.code.validation_failed'),
    stale: () => t('run.code.stale'), cancelled: () => t('run.code.cancelled'), timed_out: () => t('run.code.timed_out'),
    panicked: () => t('run.code.panicked'), not_started: () => t('run.code.not_started'), worker_lost: () => t('run.code.worker_lost'),
    too_many_errors: () => t('run.code.too_many_errors'), too_many_denials: () => t('run.code.too_many_denials'),
    needs_approval: () => t('run.code.needs_approval'), outcome_unknown: () => t('run.code.outcome_unknown'),
    contract_changed: () => t('run.code.contract_changed'), contract_missing: () => t('run.code.contract_missing'), limits_changed: () => t('run.code.limits_changed'),
  }
  return titles[code]?.() ?? appText(humanize(code))
}

/** Why a stale approval didn't run, as a title: the codes it shares with runs titled alike. */
export function approvalReasonTitle(code: string): string {
  if (code === 'approval_required') return t('run.code.needs_approval')
  if (code === 'stale') return t('approval.reason.settings_changed')
  return runErrorTitle(code)
}

/** The tone of a run's status. */
export function runTone(run: Pick<RunView, 'status' | 'progress'>): Tone {
  if (run.status === 'succeeded') return run.progress.failed || run.progress.skipped ? 'warning' : 'positive'
  if (run.status === 'cancelled') return 'neutral'
  return isLive(run.status) ? 'info' : 'critical'
}

/**
 * Watches run `id` until it ends (once per run), started from `page` if any. A second call only
 * adds its page: the Runs screen may start watching before the action's receipt names the page.
 */
export function watchRun(id: string, page?: string) {
  const existing = watchers.get(id)
  if (existing) {
    if (page) existing.pages.add(page)
    return
  }
  const watcher: Watcher = { ticket: startWrite(`run:${id}`), pages: new Set(page ? [page] : []) }
  watchers.set(id, watcher)
  later(id, watcher)
}

function later(id: string, watcher: Watcher) {
  watcher.timer = setTimeout(() => void check(id, watcher), WATCH_MS)
}

async function check(id: string, watcher: Watcher) {
  const key = runKey(id)
  // A sign-out, denial, identity change or a revocation of the run (its page's poll saw a 404)
  // since it started: let go, without another request.
  const gone = () => !writeCurrent(watcher.ticket, [key])
  if (gone()) return void watchers.delete(id)
  // Shares a request already in flight for the run (its page's poll).
  await load(key, runUrl(id), { poll: true })
  if (watchers.get(id) !== watcher) return
  if (gone()) return void watchers.delete(id)
  const run = peek<{ data: RunView }>(key)?.data
  if (!run || isLive(run.status)) return later(id, watcher)
  watchers.delete(id)
  toaster?.({
    tone: runTone(run),
    title: t('run.toast_ended', { action: { app: run.action_label }, status: runStatusLabel(run.status).toLocaleLowerCase(activeLocale()) }),
    description: progressWords(run),
    action: { label: t('run.view_run'), onSelect: () => opener(id) },
  })
  afterWrite(run.resource)
  for (const page of watcher.pages) afterPageWrite(page)
}

onGeneration(() => {
  for (const watcher of watchers.values()) clearTimeout(watcher.timer)
  watchers.clear()
})

if (__BACKROOM_TEST__ && typeof window !== 'undefined') {
  ;(window as unknown as { __backroomRuns?: object }).__backroomRuns = { watch: watchRun, watching: () => [...watchers.keys()] }
}
