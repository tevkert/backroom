import { AlertTriangle, Check, Hourglass, Loader2, X } from 'lucide-react'
import { type ReactNode, useEffect, useRef, useState } from 'react'
import { WRITTEN } from '../api/client'
import type { Approval, Manifest, ResourceSchema } from '../api/types'
import { t } from '../i18n'
import { slotFiles, uploadSlots } from '../lib/actionFiles'
import { announce } from '../lib/announce'
import { decisionOf, describe, fieldOf, inputLabel, NO_NAMES, outcome, relatedTitle, runPath, runQuestion, shownStatus, statusLabel, targetContext, targetsLabel, targetTitle } from '../lib/approvals'
import { type Choice, decide, readRequest, type Request, settled, uncheck } from '../lib/assistant'
import { actionLabel, humanLabel, roleLabel } from '../lib/utils'
import { Link } from '../router'
import { useConfirm } from './feedback'
import { Alert, Badge, Button } from './ui'
import { inWords, MaskedValue } from './Value'

/** How many lines of what a request does its card shows; the request's own page has the rest. */
const LINES = 3

/** What approving would do, as label and value: planned changes first, then what was asked for. */
function planned(approval: Approval, resource?: ResourceSchema): [string, ReactNode][] {
  const preview = approval.diff_preview
  const fieldTitle = (name: string) => fieldOf(resource, name)?.title ?? humanLabel(name)
  if (preview?.import) return [[t('approval.import_file'), preview.import.file.name], [t('approval.import_would_write'), preview.import.would_write]]
  const relations = Object.entries(preview?.relations ?? {})
  if (relations.length) {
    return relations.flatMap(([rel, entry]): [string, ReactNode][] => {
      const sides = entry.redacted ? [] : (['attach', 'detach'] as const).filter((side) => entry[side]?.length)
      if (!sides.length) return [[fieldTitle(rel), t('approval.hidden_related')]]
      return sides.map((side) => [actionLabel(`@${side}.${rel}`), entry[side]!.map((key) => relatedTitle(key)).join(', ')])
    })
  }
  const changes = preview?.changes ?? []
  const rows = changes.flatMap((change, index) => Object.entries(change.fields).map(([name, { before, after }]): [string, ReactNode] => [
    changes.length > 1 ? `${targetTitle(approval, resource, change.id, index, changes.length)}: ${fieldTitle(name)}` : fieldTitle(name),
    // Each has its own room: a long old value never pushes the new one out of sight.
    <span className="flex items-baseline gap-1">
      <span data-before className="max-w-2/5 shrink-0 truncate text-muted-foreground"><span className="sr-only">{t('approval.value_before')} </span><span className="line-through decoration-muted-foreground/40"><MaskedValue inert value={before} schema={inWords(before, fieldOf(resource, name))} /></span></span>
      <span aria-hidden="true">→</span>
      <span data-after className="line-clamp-2 min-w-0 flex-1 break-words font-medium"><span className="sr-only"> {t('approval.value_after')} </span><MaskedValue inert value={after} schema={inWords(after, fieldOf(resource, name))} /></span>
    </span>,
  ]))
  const changed = new Set(changes.flatMap((change) => Object.keys(change.fields)))
  const input = approval.input && typeof approval.input === 'object' ? Object.entries(approval.input) : []
  const slots = uploadSlots(resource?.actions.find((action) => action.name === approval.action_name)?.input_schema)
  return [...rows, ...input.filter(([name]) => !changed.has(name)).map(([name, value]): [string, ReactNode] => [inputLabel(resource, approval, name), slotFiles(slots, name, value)?.map((file) => file.name).join(', ') ?? <span className="line-clamp-2"><MaskedValue inert value={value} schema={inWords(value)} /></span>])]
}

/** How the request ended, in a few words, and why when that isn't plain. A decision of someone else names them. */
function ended({ approval, actors = NO_NAMES }: Request & { approval: Approval }, me: string, resource?: ResourceSchema): [string, string?] {
  const status = shownStatus(approval)
  const words = () => outcome(approval, actors, resource)
  if (status === 'stale') return [statusLabel(status), words()]
  if (status === 'expired' || status === 'withdrawn') return [statusLabel(status)]
  if (status === 'failed' || approval.decision_kind === 'refused' || (approval.decided_by_id && approval.decided_by_id !== me)) return [words()]
  if (status === 'executed') return [approval.confirm_by_id ? t('assistant.request_confirmed') : t('assistant.request_ran')]
  if (status === 'approved') return [t('approval.outcome.queued')]
  if (status === 'rejected') return [approval.confirm_by_id ? t('assistant.request_declined') : t('approval.outcome.rejected')]
  return [statusLabel(status)]
}

/**
 * A request the assistant made, decided where it was made. What it would do, and whether this person
 * may decide it, are the panel's own answer about the request, never what the model wrote of it.
 */
export function AssistantRequest({ entry, manifest, onClose }: { entry: Request; manifest: Manifest; onClose: () => void }) {
  const { approval_id: id, approval, deciding } = entry
  const confirm = useConfirm()
  const card = useRef<HTMLDivElement>(null)
  const latest = useRef(entry)
  latest.current = entry
  /** Reads the request again, while it can still change. */
  const reread = useRef((_retry?: boolean) => {})
  const [, setClock] = useState(0)

  useEffect(() => {
    let reading: AbortController | null = null
    const read = (retry = false) => {
      if (settled(latest.current) || latest.current.deciding) return
      reading?.abort()
      reading = new AbortController()
      void readRequest(id, reading.signal, retry)
    }
    reread.current = read
    const onVisible = () => { if (document.visibilityState === 'visible') read() }
    read()
    // A write may have changed the records it names, and another tab may have decided it.
    const onWritten = () => read()
    window.addEventListener(WRITTEN, onWritten)
    document.addEventListener('visibilitychange', onVisible)
    return () => {
      reading?.abort()
      uncheck(id)
      window.removeEventListener(WRITTEN, onWritten)
      document.removeEventListener('visibilitychange', onVisible)
    }
  }, [id])

  const status = approval ? shownStatus(approval) : 'pending'
  const deadline = approval && status === 'pending' ? approval.expires_at : null
  useEffect(() => {
    if (!deadline) return
    let timer: ReturnType<typeof setTimeout>
    // A timer can't wait past 2^31 − 1 ms.
    const wait = () => {
      const left = new Date(deadline).getTime() - Date.now()
      timer = setTimeout(left < 2_147_483_000 ? () => { setClock((value) => value + 1); reread.current() } : wait, Math.min(Math.max(left, 0) + 50, 2_147_483_647))
    }
    wait()
    return () => clearTimeout(timer)
  }, [deadline])

  const { resource, action } = approval ? describe(manifest, approval) : {}
  const [result, why] = approval && status !== 'pending' ? ended({ ...entry, approval }, manifest.actor.id, resource) : []
  const decided = useRef<Choice | undefined>(undefined)
  useEffect(() => {
    const was = decided.current
    decided.current = deciding
    if (!was || deciding) return
    // It came on screen while the decision was on its way, too early to ask.
    if (!latest.current.check) reread.current()
    if (result) announce(result)
    // The pressed button is gone, or let go of the focus when it was disabled.
    if (document.activeElement === document.body) card.current?.focus()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [deciding])

  const open = status === 'pending' && !entry.missing
  const decision = approval && status === 'pending' ? decisionOf(approval) : null
  const personal = approval ? Boolean(approval.confirm_by_id) : entry.confirm
  const press = async (choice: Choice) => {
    if (choice === 'approve' && approval?.side_effect === 'destructive' && !(await confirm(runQuestion(approval, action!, resource))).confirmed) return
    void decide(id, choice)
  }
  const button = (choice: Choice, label: string, variant?: 'outline') => (
    <Button size="sm" variant={variant} disabled={Boolean(deciding) || entry.check !== 'ok'} onClick={() => void press(choice)}>
      {deciding === choice && <Loader2 aria-hidden="true" className="animate-spin" />}{label}
    </Button>
  )
  const lines = approval && status === 'pending' ? planned(approval, resource) : []
  const context = approval && status === 'pending' ? targetContext(approval, resource) : []
  const changed = status === 'pending' ? approval?.changed_since : null
  const good = status === 'executed' || status === 'approved'
  const Icon = open ? Hourglass : good ? Check : X
  const roles = approval?.approver_roles ?? entry.approver_roles
  const title = approval ? `${action} → ${targetsLabel(resource, approval)}` : entry.tool

  return (
    <div
      ref={card}
      role="group"
      aria-label={title}
      aria-busy={Boolean(deciding)}
      tabIndex={-1}
      data-request={id}
      className={`space-y-2 rounded-lg border p-3 text-sm outline-none focus-visible:ring-2 focus-visible:ring-ring ${open ? 'bg-warning-soft' : 'bg-surface'}`}
    >
      <div>
        <p className="flex items-start gap-2 font-medium">
          <Icon aria-hidden="true" className={`mt-0.5 size-4 shrink-0 ${open ? 'text-warning' : good ? 'text-positive' : 'text-muted-foreground'}`} />
          <span className="min-w-0 flex-1 break-words">{approval ? title : <code className="font-mono text-xs break-all">{title}</code>}</span>
          {status === 'pending' && approval?.side_effect === 'destructive' && <Badge tone="critical">{t('approval.cant_undo')}</Badge>}
        </p>
        <p data-request-status className="mt-1 text-xs text-muted-foreground">
          {result
            ?? (entry.missing ? t('approval.not_found') : null)
            ?? (decision && !decision.can_decide ? decision.reason : null)
            ?? (personal ? t('assistant.request_confirm') : [t('assistant.request_approval'), roles.length > 0 && t('assistant.request_by', { roles: roles.map(roleLabel).join(', ') })].filter(Boolean).join(' · '))}
        </p>
        {why && <p className="mt-0.5 text-xs text-muted-foreground">{why}</p>}
        {context.length > 0 && (
          <p data-request-target className="mt-1 flex flex-wrap items-baseline gap-x-3 gap-y-0.5 text-xs text-muted-foreground">
            {context.map(({ name, label, value, schema }) => (
              <span key={name} className="inline-flex min-w-0 max-w-full items-baseline gap-1">
                <span className="shrink-0">{label}:</span>
                <span className="truncate font-medium text-foreground"><MaskedValue inert value={value} schema={schema} /></span>
              </span>
            ))}
          </p>
        )}
      </div>
      {lines.length > 0 && (
        <dl data-request-plan className="space-y-0.5 text-xs">
          {lines.slice(0, LINES).map(([label, value], index) => (
            <div key={index} className="flex gap-2">
              <dt className="max-w-2/5 shrink-0 break-words text-muted-foreground">{label}</dt>
              <dd className="min-w-0 flex-1 break-words">{value}</dd>
            </div>
          ))}
          {lines.length > LINES && <div className="text-muted-foreground">{t('action.more_count', { count: lines.length - LINES })}</div>}
        </dl>
      )}
      {status === 'pending' && approval?.diff_preview?.changes_hidden && <p className="text-xs text-muted-foreground">{t('approval.changes_hidden')}</p>}
      {changed && changed.length > 0 && (
        <p data-changed-since className="flex items-start gap-1.5 text-xs text-warning">
          <AlertTriangle aria-hidden="true" className="mt-px size-3.5 shrink-0" />
          {approval?.target_count === 1 ? t('approval.changed', { fields: changed[0].fields.map((name) => fieldOf(resource, name)?.title ?? humanLabel(name)).join(', ') }) : t('approval.changed_several')}
        </p>
      )}
      {entry.problem && open && <Alert tone="critical" title={t('approval.decision_failed')}>{entry.problem}</Alert>}
      {open && entry.check === 'failed' && (
        <div data-check-failed className="flex items-center gap-2 text-xs text-critical">
          {!entry.problem && <span role="alert">{t('approval.check_failed')}</span>}
          <Button size="sm" variant="outline" className="text-foreground" onClick={() => { card.current?.focus(); reread.current(true) }}>{t('form.retry')}</Button>
        </div>
      )}
      <div className="flex flex-wrap items-center gap-2">
        {decision?.can_decide && (
          <>
            {button('approve', personal ? t('approval.confirm') : t('approval.approve'))}
            {button('reject', personal ? t('approval.decline') : t('approval.reject'), 'outline')}
          </>
        )}
        {approval?.run && <Link to={runPath(approval.run.id)} onClick={onClose} className="font-medium text-brand hover:underline">{t('run.view_run')}</Link>}
        {!entry.missing && <Link to={`/approvals/${encodeURIComponent(id)}`} onClick={onClose} className="font-medium text-brand hover:underline">{t('approval.view_request')}</Link>}
      </div>
    </div>
  )
}
