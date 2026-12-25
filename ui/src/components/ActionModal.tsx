import { Download, ExternalLink } from 'lucide-react'
import { useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { ApiError, api, withIdentity } from '../api/client'
import type { ActionOutcome, ActionSchema, DryRun, Placement, TargetQuery } from '../api/types'
import { objectFields, SchemaForm } from '../forms/SchemaForm'
import { hasFiles, inputKey, lostUpload, uploadSlots, withTokens } from '../lib/actionFiles'
import { afterPageWrite, afterWrite, cacheIdentity, currentGeneration, currentSession, refreshed, startWrite, writeCurrent, writeLanded } from '../lib/data'
import { useFailureFocus } from '../lib/failureFocus'
import { now, orSoon, usePendingFlag } from '../lib/pending'
import { watchRun } from '../lib/runs'
import { cn, display, durationText, formatCount, humanLabel, orList, roleLabel, tooLong, type Tone } from '../lib/utils'
import { labelOf, nounOf, pluralOf } from '../i18n/manifest'
import { navigate } from '../router'
import { ActionView } from './ActionView'
import { formatBytes } from './Value'
import { useToast } from './feedback'
import { newKey, useSecret } from './SecretReveal'
import { Alert, alertIcons, Button, Dialog, Pending, ReadOnlySession, Skeleton, Textarea } from './ui'
import { countSkips, SkipReasons } from './SkipReasons'
import { serverText, t } from '../i18n'
import { apiPath, parse, spaPath } from '../api/paths'

/** The server's limit counts characters; a UTF-16 length is never less, so it never refuses this. */
const REASON_MAX = 2_000


/** Whether the SPA offers `action` at `place` (by default everywhere its target allows). */
export function placedIn(action: ActionSchema, place: Placement, view?: string | null): boolean {
  const fallback: Placement[] = action.target === 'standalone' ? ['index'] : action.target === 'single' ? ['row', 'detail'] : ['bulk', 'row', 'detail']
  return (action.placement ?? fallback).includes(place) && (!action.views || action.views.includes(view ?? ''))
}

/**
 * Follows an action's in-app link (an `open` link or a `visit`). The action's own write
 * refetched `slug` (`afterWrite`); a link into another resource refreshes everything of that
 * resource the same way (its lists, counts, views and records), so the page it opens never starts
 * from data cached before the action ran.
 */
export function openInApp(path: string, slug: string) {
  const target = parse.resourceOf(path)
  if (target && target !== slug) afterWrite(target)
  navigate(path)
}

/** What a request sent for approval says: how long approvers have, and where it is. */
export function sentToast(action: ActionSchema, { approval_id: id, expires_at: expires }: ActionOutcome): Parameters<ReturnType<typeof useToast>>[0] {
  const seconds = expires ? Math.max(1, Math.round((new Date(expires).getTime() - Date.now()) / 1000)) : null
  return {
    tone: 'info',
    title: t('action.sent_toast', { action: action.label }),
    description: seconds ? t('action.approver_within', { duration: durationText(seconds, false) }) : t('action.approver_soon'),
    ...(id ? { action: { label: t('approval.view_request'), onSelect: () => navigate(`/approvals/${encodeURIComponent(id)}`) } } : {}),
  }
}

/** What a completed run says. `hidden`: the rest of its result isn't shown (the panel moved on since it was sent). */
export function doneToast(action: ActionSchema, result: ActionOutcome, hidden = false): Parameters<ReturnType<typeof useToast>>[0] {
  const skips = result.outcomes?.rejected.length ?? 0
  const rest = hidden && Boolean(result.reveal || result.view || result.artifact || result.download || (result.open && !result.open.spa))
  const description = [skips ? t('action.dry_skipped', { count: skips }) : '', rest ? t('action.rest_hidden') : ''].filter(Boolean).join('. ')
  return { tone: toneOf(result), title: result.message ? serverText(result.message) : t('action.done_toast', { action: action.label }), ...(description ? { description } : {}) }
}

const failure = (reason: unknown) => (reason instanceof ApiError ? reason : new ApiError(0, { code: 'network', message: String(reason) }))

/** What a dry run says the submit would do: counts, skips, planned changes, approval, queue. */
function DrySummary({ dry }: { dry: DryRun }) {
  const { matched, runnable, skipped = [], rejected = [] } = dry.targets
  return (
    <div className="space-y-1">
      <p className="font-medium">{t('action.dry_counts', { matched: formatCount(matched), runnable: formatCount(runnable) })}</p>
      <SkipReasons skips={rejected.length ? countSkips(rejected) : skipped} />
      {dry.changes?.slice(0, 5).map((change) => (
        <p key={change.id} className="truncate">
          <span className="text-muted-foreground">#{change.id} </span>
          {Object.entries(change.fields).map(([name, values]) => `${humanLabel(name)} ${display(values.before)} → ${display(values.after)}`).join(', ')}
        </p>
      ))}
      {dry.changes && dry.changes.length > 5 && <p className="text-muted-foreground">{t('action.more_count', { count: dry.changes.length - 5 })}</p>}
      {dry.changes_hidden > 0 && <p className="text-muted-foreground">{t('action.dry_hidden')}</p>}
      {dry.approval && <p className="text-muted-foreground">{t('action.needs_approval_from', { roles: orList(dry.approval.by.map(roleLabel)) })}</p>}
      {dry.queued && <p className="text-muted-foreground">{t('action.dry_queued')}</p>}
    </div>
  )
}

/**
 * Runs a resource action: what it applies to, what it changes, its question and input, and (for a
 * gated action) who must approve. A `refusal` explains why it can't run on this record instead.
 * On all matching rows (`targetQuery`) or for an action that previews its changes, a dry run
 * gives the exact count and changes before the submit runs. A run that has only something to say
 * closes with a toast. One with something to read or take (a `view`, a file, a link, skipped rows)
 * stays and says it there; a secret (`reveal`) shows only in `SecretReveal`.
 */
/**
 * An action that runs on its button, with no form or question: read-only, no
 * input, no confirm text, no approval, not queued, no secret and no preview. Its result still shows
 * in the modal.
 */
export function oneClick(action: ActionSchema): boolean {
  return (
    action.side_effect === 'read_only' &&
    objectFields(action.input_schema).length === 0 &&
    !action.confirm_text &&
    !action.approval &&
    !action.queued &&
    !action.reveals &&
    !action.preview
  )
}

/**
 * Whether a session that can't write refuses `action` before its form, as the server would: one
 * that writes; one the server never runs while viewing as someone (queued, sent for approval,
 * revealing a secret); and one with a file input, whose upload stores bytes.
 */
export function refusedWhileReadOnly(action: ActionSchema): boolean {
  return action.side_effect !== 'read_only' || action.queued !== null || action.approval !== null || action.reveals || uploadSlots(action.input_schema).size > 0
}

/** The result panel's background and icon colour, by the tone the action gave its result. */
const resultTones: Record<Tone, [panel: string, icon: string]> = {
  neutral: ['bg-muted', 'text-muted-foreground'],
  info: ['bg-info-soft', 'text-info'],
  positive: ['bg-positive-soft', 'text-positive'],
  warning: ['bg-warning-soft', 'text-warning'],
  critical: ['bg-critical-soft', 'text-critical'],
}

/** A completed result's tone: good news unless the action says otherwise. */
export function toneOf(outcome: Pick<ActionOutcome, 'tone'> | null): Tone {
  return outcome?.tone && Object.hasOwn(resultTones, outcome.tone) ? (outcome.tone as Tone) : 'positive'
}

/** How one run ended, for its caller: its outcome (without a secret) or its failure. */
export type RunEnd = { outcome: Omit<ActionOutcome, 'reveal'> } | { error: ApiError } | null

export function ActionModal({ slug, action, targetIds, targetQuery = null, titles = [], noun, refusal: refusalAtOpen, preset, page, autoRun = true, outcome: outcomeAtOpen, expectedVersions, onClose, onDone, onOutcome, onFailure, onRun, onInputUsed, tells, quiet }: {
  slug: string
  action: ActionSchema
  targetIds: string[]
  /** All rows matching this list query, instead of `targetIds`. */
  targetQuery?: TargetQuery | null
  /** The targets' titles, for the summary. */
  titles?: string[]
  noun: { label: string; plural_label: string; english?: { label: string; plural_label: string } }
  refusal?: string | null
  /** An inline form's values, which the modal's form starts from. */
  preset?: Record<string, unknown>
  /** The page it runs from, whose items refresh after it (and after a queued run ends). */
  page?: string
  /** `false` never runs a one-click action as the modal opens; it waits for a click. */
  autoRun?: boolean
  /** A run that already completed (an instant action's result too large for a toast): the modal shows it and never posts. */
  outcome?: ActionOutcome
  onClose: () => void
  /**
   * Each terminal reply (completed, queued, sent for approval, already handled), without
   * its `reveal`; never a failure.
   */
  onOutcome?: (outcome: Omit<ActionOutcome, 'reveal'>) => void
  /** After the action completed (its write already refetched what it touched, through `afterWrite`); never for a request sent for approval. */
  onDone?: () => void
  /**
   * The version each target was drawn with: the dry run and the run carry it, so a target that
   * changed since is refused (`409 stale_context`). One target of a non-builtin action only.
   */
  expectedVersions?: Record<string, string>
  /** Each failed dry run (`review`) or run, as the modal shows it; `null` once a later one succeeds. */
  onFailure?: (error: ApiError | null, phase: 'review' | 'run') => void
  /**
   * Called as each run starts; the function it returns hears how that run ended, even after the
   * modal closed or a newer run of the same action took over its effects (`null`: the
   * panel moved on since it started, by a sign-out, another identity or a denied read).
   */
  onRun?: () => (end: RunEnd) => void
  /** Called with the submitted input when a run actually sends its request (e.g. to sync an inline page form). */
  onInputUsed?: (input: Record<string, unknown>) => void
  /** The caller shows a failure itself when the modal has gone (it hears it from `onRun`). */
  tells?: boolean
  /** After the modal ended: whether its run's late reply stays silent (no toast either). */
  quiet?: () => boolean
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<ApiError | null>(null)
  const failed = useFailureFocus(error)
  // A run outlives its modal. Once the modal is gone, its reply still writes and reports, but
  // shows no secret, opens nothing and moves no page: the person has left that dialog.
  const shown = useRef(true)
  useLayoutEffect(() => {
    shown.current = true
    return () => void (shown.current = false)
  }, [])
  const [outcome, setOutcome] = useState<ActionOutcome | null>(outcomeAtOpen ?? null)
  // The result replaces the form (and the focused submit button): focus moves to the result.
  const result = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (outcome && result.current && !result.current.contains(document.activeElement)) result.current.focus()
  }, [outcome])
  // The refusal as the modal opened: a reload after running must not replace the result with it.
  // A session that can't write refuses here what the server would, before a form that could only fail.
  const readOnlySession = useContext(ReadOnlySession)
  const [refusal] = useState(() => refusalAtOpen ?? (readOnlySession && !outcomeAtOpen && refusedWhileReadOnly(action) ? t('impersonation.ui.read_only_action') : null))
  // A `reveals` action's request carries a key minted once per opening.
  const [idempotencyKey] = useState(() => (action.reveals ? newKey() : undefined))
  const secret = useSecret(onClose)
  const toast = useToast()
  const fields = objectFields(action.input_schema)
  const count = targetIds.length
  const things = targetQuery ? t('action.all_matching', { things: pluralOf(noun, true) }) : t('action.counted', { count, things: nounOf(noun, true) })
  const gated = Boolean(action.approval)
  // Why it's asked, for whoever approves: a box behind one quiet button, so an action with a note
  // of its own doesn't open with two.
  const [reason, setReason] = useState<string | null>(null)
  const longReason = reason !== null && tooLong(reason, REASON_MAX)
  const versioned = expectedVersions && targetIds.length === 1 && !action.builtin
  const selector = targetQuery ? { target_query: targetQuery } : { target_ids: targetIds, ...(versioned ? { expected_versions: expectedVersions } : {}) }
  // Each chosen file's token, uploaded just before the first request that needs it. A dry
  // run consumes none; the cache is dropped once a reply shows the tokens were used (or lost).
  const tokens = useRef(new Map<File, Promise<string>>())
  const [uploadingFiles, setUploadingFiles] = useState(false)
  const prepare = async (input: Record<string, unknown>) => {
    if (!hasFiles(input)) return input
    setUploadingFiles(true)
    try {
      return await withTokens(slug, action.name, input, tokens.current)
    } finally {
      setUploadingFiles(false)
    }
  }

  // The dry run: required for all matching rows and for a previewing action, on the exact
  // input the submit sends. Without input fields it starts as the modal opens.
  const needsDry = (Boolean(targetQuery) || Boolean(action.preview)) && !refusal && !outcomeAtOpen
  // `before` is the last review's answer, shown dimmed while the next one loads (the box keeps its height).
  const [dry, setDry] = useState<{ input: string; since: number; result?: DryRun; error?: ApiError; before?: { result?: DryRun; error?: ApiError } } | null>(null)
  const [dryDirty, setDryDirty] = useState(false)
  const dryState = usePendingFlag(Boolean(dry && !dry.result && !dry.error), dry?.since)
  const review = async (input: Record<string, unknown>) => {
    const ticket = startWrite(`dry-run:${slug}:${action.name}`)
    const key = inputKey(input)
    const since = now()
    setDryDirty(false)
    setDry((was) => ({ input: key, since, before: was?.result || was?.error ? { result: was.result, error: was.error } : was?.before }))
    try {
      const sent = await prepare(input)
      if (!shown.current || !writeCurrent(ticket, [])) return
      const result = await api.post<DryRun>(apiPath.action(slug, action.name, '/dry-run'), { ...selector, input: sent }, false, input)
      if (writeCurrent(ticket, [])) {
        setDry({ input: key, since, result })
        onFailure?.(null, 'review')
      }
    } catch (reason) {
      // A lost token uploads again on the next review or run.
      if (reason instanceof ApiError && lostUpload(reason)) tokens.current.clear()
      if (writeCurrent(ticket, [])) {
        setDry({ input: key, since, error: failure(reason) })
        onFailure?.(failure(reason), 'review')
      }
    }
  }
  useEffect(() => {
    if (needsDry && !fields.length) void review({})
    // Once, as the modal opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const run = async (input: Record<string, unknown>) => {
    setBusy(true)
    const report = onRun?.()
    let end: RunEnd = null
    // A previous failure stays on screen, dimmed, until this reply replaces it: clearing it now
    // would shrink the modal while it works and grow it back if the retry fails too.
    // The reply's effects (toasts, links, navigation, a secret) belong to the session it was sent
    // under: after a sign-out or a newer run, nothing of it shows. When only this person's rights or
    // the panel changed meanwhile, a toast says that it ran, so nobody runs it twice. The cache
    // takes the write by itself in both cases (`noteWrite`; a purge revokes its own targets there,
    // so they aren't part of this check).
    const ticket = startWrite(`action:${slug}:${action.name}`)
    const identity = cacheIdentity()
    const landed = () => writeLanded(ticket, [])
    const toastNow: typeof toast = (options) => (shown.current || !quiet?.() ? toast(options) : undefined)
    let sentRequest = false
    try {
      const sent = await prepare(input)
      // If the dialog was cancelled or closed while files were still uploading, abort before running the action.
      if (!shown.current || !landed()) return
      sentRequest = true
      onInputUsed?.(input)
      let result: ActionOutcome
      try {
        result = await api.post<ActionOutcome>(apiPath.action(slug, action.name), { ...selector, input: sent, ...(idempotencyKey ? { idempotency_key: idempotencyKey } : {}), ...(gated && reason?.trim() ? { reason: reason.trim() } : {}) }, false, input)
      } catch (reason) {
        if (reason instanceof ApiError && lostUpload(reason)) tokens.current.clear()
        throw reason
      }
      // The request took the tokens (a run, a queued run, an approval request, a replay).
      tokens.current.clear()
      // A secret is never handed on: only the transient slot below shows it.
      const { reveal, ...rest } = result
      end = { outcome: rest }
      if (!landed()) return
      setError(null)
      onFailure?.(null, 'run')
      onOutcome?.(rest)
      // A queued run (or a replay of one) closes the modal; its page and the completion watcher
      // take it from here (the resource refreshes when it finishes, `lib/runs.ts`).
      if (result.run_id) {
        const id = result.run_id
        watchRun(id, page)
        toastNow({ tone: 'info', title: t('action.queued_toast', { action: action.label }), action: { label: t('run.view_run'), onSelect: () => navigate(`/runs/${encodeURIComponent(id)}`) } })
        onDone?.()
        if (shown.current) onClose()
        return
      }
      if (result.status === 'pending_approval') {
        // The request's own write event refreshes the approvals count and the badges. Nothing ran,
        // so the page doesn't move on.
        toastNow(sentToast(action, result))
        if (shown.current) onClose()
        return
      }
      const skips = result.outcomes?.rejected.length ?? 0
      const moves = !reveal && Boolean(result.visit || result.open?.spa)
      // An action that ran as the modal opened has nowhere else to answer.
      const stays = result.status !== 'completed' || (!moves && Boolean(instant || reveal || result.view || result.artifact || result.download || result.open || skips))
      // A modal about to close on a toast stays busy until the rows behind it show what the run left,
      // so it never uncovers the old ones.
      // One already closed tells its result with the rows too. The caller hears at once.
      onDone?.()
      // A screen's move doesn't wait: its page reads itself again, and may end the move as it does.
      if (!stays && !moves && !tells) {
        await orSoon(refreshed(slug, targetIds))
        // A newer run of the action, on other rows, takes nothing from this one: only the session does.
        if (ticket.generation < currentSession()) return
      }
      // The panel moved on under the same person: they hear that it ran, and nothing more of it.
      if (ticket.generation !== currentGeneration()) {
        if (page && result.status === 'completed') afterPageWrite(page)
        toastNow(result.status === 'completed' ? doneToast(action, result, true) : { tone: 'warning', title: t('action.already_handled', { status: result.status }) })
        if (shown.current) onClose()
        return
      }
      if (stays) {
        // A secret goes to the transient slot only, never into this component's state.
        secret.hold(ticket, identity, reveal)
        setOutcome(rest)
      }
      if (result.status === 'completed') {
        if (page) afterPageWrite(page)
        if (!stays || !shown.current) toastNow(doneToast(action, result))
        // A shown secret keeps the modal open: no navigation away from it.
        if (result.visit && !reveal) {
          if (!shown.current) return
          onClose()
          openInApp(spaPath.record(result.visit.resource, result.visit.id), slug)
          return
        }
        if (result.download && shown.current) window.open(withIdentity(result.download.url), '_blank', 'noopener')
        if (result.open?.spa && !reveal) {
          if (!shown.current) return
          onClose()
          openInApp(result.open.spa, slug)
          return
        }
        if (result.open?.external && shown.current) window.open(result.open.href, '_blank', 'noopener')
      }
      if (!stays && shown.current) onClose()
    } catch (reason) {
      if (!sentRequest && !shown.current) return
      end = { error: failure(reason) }
      if (!landed()) return
      if (!shown.current && !tells) toastNow({ tone: 'critical', title: t('action.failed'), description: failure(reason).message })
      setError(failure(reason))
      onFailure?.(failure(reason), 'run')
    } finally {
      setBusy(false)
      // Only the generation decides what the caller hears: a newer run of the same action takes over
      // the modal's effects, not this run's result. A board that read again already ended the move.
      report?.(ticket.generation === currentGeneration() && cacheIdentity() === identity ? end : null)
    }
  }
  // With a dry run required, a submit whose input wasn't reviewed reviews it first.
  const reviewed = (input: Record<string, unknown>) => Boolean(dry?.result) && dry?.input === inputKey(input)
  const submit = (input: Record<string, unknown>) => (needsDry && !reviewed(input) ? review(input) : run(input))
  // A one-click action runs as the modal opens (once, though effects run twice in development).
  const instant = autoRun && !outcomeAtOpen && !refusal && !targetQuery && oneClick(action)
  const started = useRef(false)
  const [instantSince] = useState(() => now())
  const instantState = usePendingFlag(instant && busy && !outcome && !error, instantSince)
  useEffect(() => {
    if (!instant || started.current) return
    started.current = true
    void run({})
    // Once, as the modal opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // An action that suggests its input for one record: the form starts from those values (the
  // inline form's `preset` wins on the same key). A failed read shows why and an empty form.
  const prefills = Boolean(action.prefill) && !targetQuery && targetIds.length === 1 && !refusal && !instant && !outcomeAtOpen
  const [prefill, setPrefill] = useState<{ since: number; values?: Record<string, unknown>; error?: ApiError } | null>(() => (prefills ? { since: now() } : null))
  const prefillState = usePendingFlag(Boolean(prefill && !prefill.values && !prefill.error), prefill?.since)
  useEffect(() => {
    if (!prefills) return
    const since = prefill?.since ?? now()
    const url = apiPath.action(slug, action.name, `/prefill/${encodeURIComponent(targetIds[0])}`)
    api
      .get<{ data: Record<string, unknown> }>(url)
      .then((reply) => setPrefill({ since, values: reply.data }))
      .catch((reason: unknown) => setPrefill({ since, values: {}, error: failure(reason) }))
    // Once, as the modal opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
  const prefilled = prefill?.values
  const initial = useMemo(() => (prefilled ? { ...prefilled, ...preset } : preset), [prefilled, preset])

  const runLabel = gated ? t('action.request_approval') : action.confirm_button ?? (fields.length ? t('action.run', { action: { app: action.label, lower: true } }) : action.label)
  const tone = toneOf(outcome)
  const ToneIcon = alertIcons[tone]
  const submitLabel = needsDry && fields.length > 0 && (!dry?.result || dryDirty) ? t('action.review') : runLabel
  return (
    <Dialog
      open
      onClose={secret.close}
      title={action.label}
      description={action.description}
      size={action.sheet ? 'sheet' : undefined}
      footer={outcome || refusal || (instant && error) ? <Button onClick={secret.close}>{t('shell.close')}</Button> : undefined}
    >
      <div className="space-y-4">
        {refusal ? (
          <Alert tone="warning" title={t('action.cant', { action: { app: action.label, lower: true }, thing: labelOf(noun, true) })}>{refusal}</Alert>
        ) : (
          <>
            {(count > 0 || targetQuery) && (
              <div className="text-sm">
                <p className="font-medium">{t('action.applies_to', { things })}</p>
                {titles.length > 0 && !targetQuery && (
                  <ul className="mt-1 space-y-0.5 text-muted-foreground">
                    {titles.slice(0, 5).map((title, index) => <li key={index} className="truncate">· {title}</li>)}
                    {titles.length > 5 && <li>{t('action.more_count', { count: titles.length - 5 })}</li>}
                  </ul>
                )}
              </div>
            )}
            {action.side_effect === 'mutating' && <p className="text-sm text-muted-foreground">{count > 0 || targetQuery ? t('action.changes_things', { things }) : t('action.changes_data')}</p>}
            {action.side_effect === 'destructive' && <Alert tone="critical">{t('action.cant_undo')}</Alert>}
            {action.queued && !outcome && <p className="text-sm text-muted-foreground">{t('action.queued_note')}</p>}
            {action.confirm_text && !outcome && <p className="font-medium">{action.confirm_text}</p>}
            {action.approval && !outcome && (
              <Alert tone="info">
                {t('action.gated_note', { roles: orList(action.approval.by.map(roleLabel)), duration: durationText(action.approval.ttl_seconds) })}
              </Alert>
            )}
            {needsDry && !outcome && (
              <div data-dry-run className="min-h-24 rounded-lg border p-3 text-sm">
                {dry?.result ? (
                  <div className={cn(dryDirty && 'opacity-60')}>
                    <DrySummary dry={dry.result} />
                    {dryDirty && <p className="mt-1.5 text-xs text-muted-foreground">{t('action.review_note')}</p>}
                  </div>
                ) : dry?.error ? (
                  <p role="alert" className="text-critical">{dry.error.message}</p>
                ) : dry?.before ? (
                  // The previous review, dimmed and inert as a list's previous rows are, until this one lands.
                  <div data-stale="change" aria-busy inert>
                    {dry.before.result ? <DrySummary dry={dry.before.result} /> : <p className="text-critical">{dry.before.error?.message}</p>}
                  </div>
                ) : dry ? (
                  <Pending state={dryState} className="space-y-2">
                    <Skeleton className="h-4 w-1/2" />
                    <Skeleton className="h-4 w-2/3" />
                    <Skeleton className="h-4 w-1/3" />
                  </Pending>
                ) : (
                  <p className="text-muted-foreground">{t('action.review_note')}</p>
                )}
              </div>
            )}
          </>
        )}
        {outcome?.status === 'completed' && (
          <div ref={result} role={tone === 'critical' ? 'alert' : 'status'} data-tone={tone} tabIndex={-1} className={cn('flex flex-col items-center gap-2 rounded-lg px-4 py-6 text-center outline-none', resultTones[tone][0])}>
            <ToneIcon aria-hidden="true" className={cn('size-8', resultTones[tone][1])} />
            <p className="font-medium">{outcome.message ? serverText(outcome.message) : t('action.done')}</p>
            {outcome.outcomes && outcome.outcomes.rejected.length > 0 && <div data-skips className="text-sm"><SkipReasons skips={countSkips(outcome.outcomes.rejected)} /></div>}
            {outcome.download && (
              <a href={withIdentity(outcome.download.url)} target="_blank" rel="noopener noreferrer" className="inline-flex items-center gap-1.5 text-sm font-medium text-brand hover:underline">
                <Download className="size-4" />{outcome.artifact ? t('action.artifact', { name: outcome.artifact.name, size: formatBytes(outcome.artifact.size) }) : t('action.download', { name: outcome.download.name })}
              </a>
            )}
            {outcome.open && !outcome.open.spa && (
              <a
                href={outcome.open.href}
                {...(outcome.open.external ? { target: '_blank', rel: 'noopener noreferrer' } : {})}
                className="inline-flex items-center gap-1.5 text-sm font-medium text-brand hover:underline"
              >
                {outcome.open.external && <ExternalLink className="size-4" />}{t('action.open', { target: outcome.open.external ? new URL(outcome.open.href).host : outcome.open.href })}
              </a>
            )}
          </div>
        )}
        {outcome?.view && <ActionView view={outcome.view} />}
        {secret.panel}
        {outcome && outcome.status !== 'completed' && (
          <Alert tone="warning">{t('action.already_handled', { status: outcome.status })}</Alert>
        )}
        {uploadingFiles && <p role="status" className="text-sm text-muted-foreground">{t('form.files_uploading')}</p>}
        {error && (
          <div data-action-error aria-busy={busy || undefined} className={cn('transition-opacity', busy && 'opacity-60')}>
            <Alert ref={failed} tabIndex={-1} className="outline-none" tone="critical" title={t('action.failed')}>
              {error.message}
              {error.body.rejected && error.body.rejected.length > 0 && <SkipReasons skips={countSkips(error.body.rejected)} className="mt-1" />}
            </Alert>
          </div>
        )}
        {instant && busy && !outcome && (
          <Pending state={instantState} className="space-y-2">
            <Skeleton className="h-4 w-1/2" />
            <Skeleton className="h-4 w-2/3" />
          </Pending>
        )}
        {prefill?.error && !outcome && <Alert tone="warning" title={t('action.prefill_failed')}>{prefill.error.message}</Alert>}
        {!outcome && !refusal && !instant && prefills && !prefilled && (
          <Pending state={prefillState} className="space-y-2" data-prefill>
            <Skeleton className="h-8 w-full" />
            <Skeleton className="h-8 w-2/3" />
          </Pending>
        )}
        {gated && !outcome && !refusal && !instant && (reason === null ? (
          <Button size="sm" variant="ghost" onClick={() => setReason('')}>{t('approval.add_reason')}</Button>
        ) : (
          <label className="block space-y-1.5" data-request-reason>
            <span className="text-sm font-medium">{t('approval.reason_label')}</span>
            <Textarea autoFocus className="min-h-20" aria-invalid={longReason || undefined} placeholder={t('approval.reason_placeholder')} value={reason} onChange={(event) => setReason(event.target.value)} />
            {longReason && <span role="alert" className="block text-xs text-critical">{t('approval.reason_too_long', { count: REASON_MAX })}</span>}
          </label>
        ))}
        {!outcome && !refusal && !instant && (!prefills || prefilled) && (
          <SchemaForm
            initial={initial}
            fields={fields}
            resource={slug}
            action={action.name}
            submitLabel={submitLabel}
            busy={busy || uploadingFiles}
            blocked={longReason || (needsDry && !fields.length && !dry?.result)}
            single
            destructive={action.side_effect === 'destructive'}
            review={error?.body ?? dry?.error?.body}
            errors={error?.body.fields ?? dry?.error?.body.fields}
            onEdit={() => setDryDirty(true)}
            onSubmit={submit}
            onCancel={onClose}
          />
        )}
      </div>
    </Dialog>
  )
}
