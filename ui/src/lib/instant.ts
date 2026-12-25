import { useCallback, useRef, useState } from 'react'
import { ApiError, api } from '../api/client'
import type { ActionOutcome, ActionSchema } from '../api/types'
import { doneToast, openInApp, type RunEnd, sentToast } from '../components/ActionModal'
import { useToast } from '../components/feedback'
import { newKey } from '../components/SecretReveal'
import { t } from '../i18n'
import { navigate } from '../router'
import { afterWrite, currentGeneration, currentSession, refreshed, startWrite, writeLanded } from './data'
import { orSoon } from './pending'
import { watchRun } from './runs'
import { apiPath, spaPath } from '../api/paths'

/**
 * Whether a click on one record runs `action` at once, with no dialog: it says `instant`, and no
 * delegated owner has to confirm it first (that confirmation is the modal's).
 */
export function runsOnClick(action: ActionSchema): boolean {
  return Boolean(action.instant) && !action.confirmation
}

/** Whether `reply` has a link that nothing follows by itself: a page of the app outside the panel. */
function linkToFollow(reply: ActionOutcome): boolean {
  return Boolean(reply.open && !reply.visit && !reply.open.spa && !reply.open.external)
}

/** Whether `reply` needs more room than a toast. */
const shownInModal = (reply: ActionOutcome) => Boolean(reply.view || reply.artifact || reply.download || linkToFollow(reply))

/** Whether `reply` opens something: the modal, a record, a page or a link. */
const opens = (reply: ActionOutcome) => shownInModal(reply) || Boolean(reply.visit || reply.open)

/** The record a run's `action:key` is on. */
const keyOf = (id: string) => id.slice(id.indexOf(':') + 1)

/** A completed one-click run whose result needs more room than a toast: the modal shows it. */
export interface InstantResult {
  action: ActionSchema
  key: string
  outcome: ActionOutcome
}

/**
 * One-click runs of `slug`'s instant actions on single records. A run is busy until the page shows
 * what it left (the list or record read again), not only until its reply: in between, the row still
 * offers what it did before the run. A record takes one run at a time, so a second click on it does
 * nothing while other rows stay usable. Every click mints
 * its own idempotency key: a retried request replays the first one and never runs twice. With the
 * record's version, the run is refused (`409`) when the record moved since the page read it.
 */
export function useInstant(slug: string) {
  const toast = useToast()
  const [busy, setBusy] = useState<ReadonlySet<string>>(() => new Set())
  const running = useRef(new Set<string>())
  const [result, setResult] = useState<InstantResult | null>(null)
  const settle = (ids: string[], on: boolean) => {
    for (const id of ids) running.current[on ? 'add' : 'delete'](id)
    setBusy(new Set(running.current))
  }

  const run = useCallback(
    async (action: ActionSchema, key: string, version?: string | null) => {
      const id = `${action.name}:${key}`
      if ([...running.current].some((other) => keyOf(other) === key)) return
      settle([id], true)
      let fresh: Promise<void> | undefined
      // The reply's effects belong to the session it was sent under, and to the newest click.
      const ticket = startWrite(`instant:${slug}:${id}`)
      try {
        const reply = await api.post<ActionOutcome>(apiPath.action(slug, action.name), {
          target_ids: [key],
          input: {},
          idempotency_key: newKey(),
          ...(version ? { expected_versions: { [key]: version } } : {}),
        })
        if (!writeLanded(ticket, [])) return
        // A result told in a toast is told with the row it changed. One that opens something doesn't wait.
        if (reply.status === 'completed') {
          fresh = refreshed(slug, [key])
          if (!opens(reply)) await orSoon(fresh)
          if (ticket.generation < currentSession()) return
        }
        if (reply.run_id) {
          const run = reply.run_id
          watchRun(run)
          toast({ tone: 'info', title: t('action.queued_toast', { action: action.label }), action: { label: t('run.view_run'), onSelect: () => navigate(`/runs/${encodeURIComponent(run)}`) } })
        } else if (reply.status === 'pending_approval') {
          toast(sentToast(action, reply))
        } else if (reply.status !== 'completed') {
          toast({ tone: 'warning', title: t('action.already_handled', { status: reply.status }) })
        } else if (ticket.generation !== currentGeneration()) {
          // The panel moved on under the same person: they hear that it ran, and nothing more of it.
          toast(doneToast(action, reply, true))
        } else if (shownInModal(reply)) {
          const { reveal: _never, ...shown } = reply
          setResult({ action, key, outcome: shown })
        } else {
          toast(doneToast(action, reply))
          if (reply.visit) openInApp(spaPath.record(reply.visit.resource, reply.visit.id), slug)
          else if (reply.open?.spa) openInApp(reply.open.spa, slug)
          else if (reply.open?.external) window.open(reply.open.href, '_blank', 'noopener')
        }
      } catch (reason) {
        if (!writeLanded(ticket, [])) return
        // A read-only view-as session already says why, once, for every refused write.
        const readOnly = reason instanceof ApiError && reason.body.key === 'impersonation.read_only'
        if (!readOnly) toast({ tone: 'critical', title: t('action.failed'), description: reason instanceof Error ? reason.message : String(reason) })
        // What the click was offered on may be stale (a version, who may run it): read it again.
        afterWrite(slug)
        fresh = refreshed(slug, [key])
      } finally {
        await fresh
        settle([id], false)
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [slug, toast],
  )

  const holds = useRef(0)
  /**
   * Keeps `keys` busy, as a run of their own does, while a dialog's run is on them, whether or not
   * the dialog is still open. The function it returns takes how that run ended: after one that changed
   * them, they wait until the page shows it.
   */
  const hold = useCallback((keys: string[]) => {
    const ids = keys.map((key) => `@${++holds.current}:${key}`)
    settle(ids, true)
    return (end: RunEnd) => {
      const ran = end && 'outcome' in end && end.outcome.status === 'completed'
      void (ran ? refreshed(slug, keys) : Promise.resolve()).then(() => settle(ids, false))
    }
  }, [slug])

  return {
    hold,
    /** Whether `name` is running on `key`. */
    busy: useCallback((name: string, key: string) => busy.has(`${name}:${key}`), [busy]),
    /** Whether anything runs on `key`. */
    busyRow: useCallback((key: string) => [...busy].some((id) => keyOf(id) === key), [busy]),
    /** Whether anything runs at all. */
    any: busy.size > 0,
    /** Whether anything runs on `key` as of now (not of the last render), for a write that must wait. */
    running: useCallback((key: string) => [...running.current].some((id) => keyOf(id) === key), []),
    run,
    result,
    dismiss: useCallback(() => setResult(null), []),
  }
}
