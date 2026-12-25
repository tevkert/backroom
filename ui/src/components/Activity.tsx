import { History } from 'lucide-react'
import { useEffect, useState } from 'react'
import { knownRowCount, rememberRowCount, rowCount, staleLook, useData } from '../lib/data'
import { auditKey } from '../lib/keys'
import type { ActorNames, AuditRow, Page, ResourceSchema } from '../api/types'
import { changedKeys, outcomeBadge, surfaceLabel } from '../lib/audit'
import { ActorAvatar, BotLabel, kindOf, nameOf } from './ActorChip'
import { localDay } from '../lib/listState'
import { actionLabel, display, formatDateTime, humanize } from '../lib/utils'
import { MaskedValue } from './Value'
import { Badge, Button, Card, EmptyPlaceholder, EmptyState, ListError, Pending, Skeleton, StaleStatus } from './ui'
import { ListProgress } from './ListProgress'
import { useTabSettled } from './TabPanel'
import { activeLocale, appText, t, type Params } from '../i18n'

const PER_PAGE = 20
/**
 * Placeholder rows for an Activity tab never seen before: a record's trail is most often empty or
 * short, so the placeholder is about as tall as the compact empty state (a page-sized one would
 * collapse by hundreds of pixels into "No activity yet").
 */
const COLD_ROWS = 3

const pad = (value: number) => String(value).padStart(2, '0')


/** The changed keys a sentence names: read-only fields (such as `updated_at`) change on their own. */
function named(row: AuditRow, resource?: ResourceSchema): string[] {
  const automatic = (key: string) => resource?.fields.find((field) => field['x-admin']?.name === key)?.['x-admin']?.read_only === true
  return changedKeys(row.before, row.after).filter((key) => !automatic(key))
}


/**
 * [`sentence`] split around the record it names, so the caller can link exactly that part:
 * `[before, subject, after]`, or `[text]` when it names none.
 */
export function sentenceParts(row: AuditRow, resource?: ResourceSchema, options: { names?: ActorNames; target?: string | null } = {}): string[] {
  const target = options.target
  if (!target) return [sentence(row, resource, options)]
  // A marker that occurs nowhere else in the sentence (names can hold any character).
  let marker = '\u{E000}'
  while (sentence(row, resource, { ...options, target: '' }).includes(marker)) marker += '\u{E000}'
  const parts = sentence(row, resource, { ...options, target: marker }).split(marker)
  return parts.length === 2 ? [parts[0], target, parts[1]] : [parts.join(target)]
}

/**
 * The record an audit row is about, as the audit page names it: its title when one was kept,
 * else "Article #7"; `null` when the row isn't about one record.
 */
export function subjectLabel(row: AuditRow, resource?: ResourceSchema): string | null {
  if (row.subject_title) return row.subject_title
  // Rows from before subjects existed name their record in `record_id`.
  const id = row.subject_id ?? (row.event.startsWith('resource.') ? row.record_id : null)
  if (!id) return null
  return t('audit.subject', { label: resource ? { app: resource.label } : humanize(row.resource_slug ?? 'record'), id })
}

/** `key`, or its `_on` form naming the record when there is a `target` (whole sentences, never glued). */
const say = (key: string, params: Params & { target?: string | null }) => t(params.target ? `${key}_on` : key, params)

/**
 * A visible `relation.*` row, such as "Ada attached Mugs, Cups to Tags": the titles the
 * reader may see, else the keys (`after.ids` / `after.titles`, already projected for this reader).
 */
function relationSentence(row: AuditRow, actor: string, relation: string, target: string | null | undefined): string {
  const attached = row.event === 'relation.attached'
  if (row.outcome === 'denied') return say(attached ? 'audit.refused_attach' : 'audit.refused_detach', { actor, relation, target })
  const after = row.after as { ids?: unknown; titles?: Record<string, unknown> }
  const ids = Array.isArray(after.ids) ? after.ids : []
  const names = ids.slice(0, 5).map((id) => display(after.titles?.[display(id)] ?? id)).join(', ')
  const items = ids.length ? (ids.length > 5 ? t('audit.items_more', { items: names, count: ids.length - 5 }) : names) : t('audit.items')
  return say(attached ? 'audit.attached' : 'audit.detached', { actor, items, relation, target })
}

/**
 * One audit event as a sentence, such as "Ada changed Title, Body". `target` names the record
 * (the audit page passes its title, or `null` when the row names none: "an article"); without it
 * the sentence says "this article" (Activity).
 */
export function sentence(row: AuditRow, resource?: ResourceSchema, options: { names?: ActorNames; target?: string | null } = {}): string {
  const label = resource ? { app: resource.label, lower: true } : t('audit.record')
  const declared = resource?.actions.find((candidate) => candidate.name === row.action_name)?.label
  const action = declared ? appText(declared) : actionLabel(row.action_name ?? 'action')
  const field = (name: string) => appText(resource?.fields.find((candidate) => candidate['x-admin']?.name === name)?.title ?? humanize(name))
  const { names, target } = options
  // A change made while viewing as someone reads "Lena acting as Mia …".
  const actor = row.impersonator_id
    ? t('audit.impersonation.acting', { admin: nameOf(names, 'human', row.impersonator_id), person: nameOf(names, row.actor_kind, row.actor_id) })
    : nameOf(names, row.actor_kind, row.actor_id)
  // A requester without a recorded kind (older rows) is shown by id, never looked up as a person.
  const requester = row.requested_by_id ? (row.requested_by_kind ? nameOf(names, row.requested_by_kind, row.requested_by_id) : row.requested_by_id) : t('audit.someone')
  const approver = row.approved_by_id ? nameOf(names, 'human', row.approved_by_id) : actor
  // English writes "a"/"an" by the label's sound; a translation may give both keys one text.
  const some = t(/^[aeiou]/i.test(resource?.label ?? 'record') ? 'audit.an' : 'audit.a', { label })
  const it = target === undefined ? t('audit.this', { label }) : target ?? some
  const denied = row.outcome === 'denied'
  const failed = row.outcome === 'error'
  const after = (row.after && typeof row.after === 'object' ? row.after : {}) as Record<string, unknown>
  switch (row.event) {
    // The impersonation lifecycle; `after.target` names the person viewed as.
    case 'impersonation.started':
    case 'impersonation.stopped':
    case 'impersonation.ended': {
      const person = typeof after.target === 'string' ? nameOf(names, 'human', after.target) : t('audit.someone')
      // A view of another panel names it (`cross_*`, on the admin's panel); the panel
      // viewed names where the admin came from (`from_*`). Names were snapshotted when written.
      const [kind, panel] =
        typeof after.panel_name === 'string' ? ['cross_', after.panel_name] : typeof after.from_panel_name === 'string' ? ['from_', after.from_panel_name] : ['', '']
      const phrase = (event: string) => `audit.impersonation.${kind}${event}`
      if (row.event === 'impersonation.started') return t(phrase('started'), { actor, person, panel })
      if (row.event === 'impersonation.stopped') return t(phrase('stopped'), { actor, person, panel, count: typeof after.minutes === 'number' ? after.minutes : 0 })
      const reason = typeof after.reason === 'string' ? after.reason : ''
      return t(phrase('ended'), { actor, person, panel, reason: reason ? t(`audit.impersonation.reason.${reason}`) : '' })
    }
    case 'resource.created':
      return denied ? t('audit.refused_create', { actor, some }) : t('audit.created', { actor, it })
    case 'resource.updated': {
      if (denied) return t('audit.refused_change', { actor, it })
      const keys = named(row, resource)
      return keys.length ? say('audit.changed', { actor, fields: keys.map(field).join(', '), target }) : t('audit.saved', { actor, it })
    }
    case 'resource.reordered':
      return t(denied ? 'audit.refused_reorder' : 'audit.reordered', { actor, it })
    case 'resource.deleted':
      if (denied) return t('audit.refused_delete', { actor, it })
      return row.after ? t('audit.trashed', { actor, it }) : t('audit.deleted', { actor, it })
    case 'resource.restored':
      return denied ? t('audit.refused_restore', { actor, it }) : t('audit.restored', { actor, it })
    case 'resource.force_deleted':
      return denied ? t('audit.refused_force_delete', { actor, it }) : t('audit.force_deleted', { actor, it })
    case 'action.requested':
      return say('audit.refused_run', { actor, action, target })
    case 'action.executed':
      return say(denied ? 'audit.refused_run' : failed ? 'audit.run_failed' : 'audit.ran', { actor, action, target })
    case 'approval.requested':
      return say('audit.asked', { actor, action, target })
    case 'approval.executed':
      return say(failed ? 'audit.approved_failed' : 'audit.approved', { approver, action, requester, target })
    case 'approval.denied':
      return say('audit.refused_approve', { actor, action, target })
    case 'approval.rejected': {
      const reason = row.after && typeof row.after === 'object' ? (row.after as Record<string, unknown>).reason : undefined
      return typeof reason === 'string' && reason ? say('audit.rejected_reason', { actor, action, reason, target }) : say('audit.rejected', { actor, action, target })
    }
    case 'approval.withdrawn':
      return say(denied ? 'audit.refused_withdraw' : 'audit.withdrawn', { actor, action, target })
    case 'approval.expired':
      return row.requested_by_id ? say('audit.expired_request', { requester, action, target }) : say('audit.expired', { action, target })
    case 'resource.exported': {
      const plural = resource ? { app: resource.plural_label, lower: true } : humanize(row.resource_slug ?? 'records').toLowerCase()
      return typeof after.rows === 'number' ? t('audit.exported_rows', { actor, plural, count: after.rows }) : t('audit.exported', { actor, plural })
    }
    case 'token.minted':
    case 'token.revoked': {
      const name = display(row.subject_title ?? after.name ?? row.record_id)
      const owner = typeof after.actor_id === 'string' ? after.actor_id : null
      const minted = row.event === 'token.minted'
      return owner ? t(minted ? 'audit.token_minted_for' : 'audit.token_revoked_of', { actor, name, owner }) : t(minted ? 'audit.token_minted' : 'audit.token_revoked', { actor, name })
    }
    // The panel's assistant: brought to its configuration, or turned on again.
    case 'token.updated':
    case 'token.restored':
      return t(row.event === 'token.updated' ? 'audit.token_updated' : 'audit.token_restored', { actor, name: display(row.subject_title ?? after.name ?? row.record_id), owner: String(after.actor_id ?? '') })
    case 'approval.stale':
      return say('audit.stale', { action, target })
    // The approval itself (the run it queued writes its own rows).
    case 'approval.approved':
      return denied ? say('audit.refused_approve', { actor, action, target }) : say('audit.approved', { approver, action, requester, target })
    case 'action.queued':
      return say('audit.queued', { actor, action, target })
    case 'run.cancelled':
      return say(denied ? 'audit.refused_cancel' : 'audit.cancelled', { actor, action, target })
    case 'file.uploaded': {
      if (denied) return t('audit.refused_upload', { actor })
      return typeof after.field === 'string' ? t('audit.uploaded_to', { actor, field: field(after.field) }) : t('audit.uploaded', { actor })
    }
    case 'file.downloaded':
      return t('audit.downloaded', { actor })
    case 'notification.sent':
      return t(denied ? 'audit.refused_notify' : 'audit.notified', { actor })
    case 'relation.attached':
    case 'relation.detached':
      // A relation event the reader can see nothing of (the server's placeholder text).
      if (typeof after.redacted === 'string') return say('audit.redacted', { actor, text: t('audit.hidden_items'), target })
      return relationSentence(row, actor, typeof after.relation === 'string' ? field(after.relation) : t('audit.related_items'), target)
    default:
      return t(denied ? 'audit.refused_event' : 'audit.event', { actor, event: row.event })
  }
}


/** One row of a record's Activity: the time, the sentence, the surface, and an update's field changes. */
export function ActivityItem({ row, resource, names }: { row: AuditRow; resource?: ResourceSchema; names?: ActorNames }) {
  const time = new Date(row.created_at)
  const keys = (row.event === 'resource.updated' || row.event === 'resource.reordered') && row.outcome === 'ok' ? changedKeys(row.before, row.after) : []
  const before = (row.before ?? {}) as Record<string, unknown>
  const after = (row.after ?? {}) as Record<string, unknown>
  const schemaOf = (name: string) => resource?.fields.find((field) => field['x-admin']?.name === name)
  const outcome = outcomeBadge(row.outcome)
  return (
    <li className="flex gap-3 px-4 py-2.5 text-sm">
      <time dateTime={row.created_at} title={formatDateTime(row.created_at)} className="w-11 shrink-0 pt-0.5 text-xs text-muted-foreground tabular-nums">
        {pad(time.getHours())}:{pad(time.getMinutes())}
      </time>
      <div className="min-w-0 flex-1 space-y-1.5">
        <p className="flex flex-wrap items-center gap-1.5">
          <ActorAvatar id={row.actor_id} name={nameOf(names, row.actor_kind, row.actor_id)} kind={kindOf(row.actor_kind)} className="size-5 text-[10px]" />
          <span>{sentence(row, resource, { names })}</span>
          {kindOf(row.actor_kind) !== 'human' && <BotLabel />}
          {outcome && <Badge tone={outcome.tone}>{outcome.label}</Badge>}
          <Badge className="ml-auto font-mono">{surfaceLabel(row.surface)}</Badge>
        </p>
        {keys.length > 0 && (
          <dl className="grid gap-x-4 gap-y-1 rounded-md bg-muted/50 px-3 py-2 text-xs sm:grid-cols-[max-content_minmax(0,1fr)]">
            {keys.map((key) => (
              <div key={key} className="contents">
                <dt className="font-medium text-muted-foreground">{appText(schemaOf(key)?.title ?? humanize(key))}</dt>
                <dd className="flex min-w-0 flex-wrap items-center gap-1.5 break-words">
                  <MaskedValue audit value={before[key]} schema={schemaOf(key)} />
                  <span className="text-muted-foreground">→</span>
                  <MaskedValue audit value={after[key]} schema={schemaOf(key)} />
                </dd>
              </div>
            ))}
          </dl>
        )}
      </div>
    </li>
  )
}

/** A record's audit trail, newest first, grouped by day (audit readers only). */
export function ActivityTab({ resource, id }: { resource: ResourceSchema; id: string }) {
  const [page, setPage] = useState(1)
  const search = `?${new URLSearchParams({ resource: resource.slug, record: id, page: String(page), per_page: String(PER_PAGE) })}`
  const dataKey = auditKey(search)
  // Its own row-count family: the audit page (50 to a page) reads `/audit` too, and never sizes it.
  const family = ['activity', resource.slug]
  const state = useData<Page<AuditRow> & { actors?: ActorNames }>(dataKey, `/audit${search}`, { keepPrevious: true })
  const result = state.data
  const frozen = state.previous
  const look = staleLook(state)
  const error = state.error?.message ?? null
  useTabSettled(Boolean(result || error))
  useEffect(() => {
    if (state.data && !frozen) rememberRowCount(dataKey, state.data.data.length, family)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state.data, frozen])

  if (!result) {
    // Known empty: the empty state's own box. Otherwise one-line rows as tall as the real ones.
    const empty = knownRowCount(dataKey) === 0
    return (
      <Card className="overflow-hidden">
        {error ? <ListError message={t('audit.activity_load_failed', { error })} /> : (
          <Pending state={state.pending} className="min-h-[140px]">
            {empty ? <EmptyPlaceholder compact /> : (
              <>
                <div aria-hidden className="flex h-[29px] items-center border-b bg-muted/40 px-4"><Skeleton className="h-3 w-16" /></div>
                <ul aria-hidden className="divide-y">
                  {Array.from({ length: Math.min(rowCount(dataKey, COLD_ROWS, family), PER_PAGE) }, (_, index) => (
                    <li key={index} data-activity-placeholder className="flex items-center gap-3 px-4 py-2.5">
                      <Skeleton className="h-3 w-11 shrink-0" />
                      <span className="flex h-[22px] min-w-0 flex-1 items-center gap-1.5"><Skeleton className="size-5 rounded-full" /><Skeleton className="h-4 flex-1" /></span>
                    </li>
                  ))}
                </ul>
              </>
            )}
          </Pending>
        )}
      </Card>
    )
  }
  // An empty first page stays, dimmed and inert, while another page loads.
  if (result.data.length === 0 && result.page === 1) {
    return (
      <Card className="relative overflow-hidden">
        <ListProgress active={frozen} since={state.since} />
        <div data-stale={look} inert={frozen || undefined}><EmptyState compact icon={<History />} title={t('audit.no_activity')} /></div>
      </Card>
    )
  }
  const days: { day: string; rows: AuditRow[] }[] = []
  for (const row of result.data) {
    const day = localDay(new Date(row.created_at))
    const last = days.at(-1)
    if (last?.day === day) last.rows.push(row)
    else days.push({ day, rows: [row] })
  }
  const today = localDay(new Date())
  // The footer is the shown page's: while the next page loads it keeps its buttons as they were
  // (inert), and a page with nothing older never grows one.
  const shownPage = result.page
  const older = result.total !== null ? shownPage * result.per_page < result.total : result.data.length >= PER_PAGE
  return (
    <Card className="relative overflow-hidden">
      <ListProgress active={frozen} since={state.since} />
      {error && <ListError message={error} overlay />}
      <StaleStatus stale={state.stale} />
      <div key={state.dataKey ?? 'none'} data-swap data-stale={look} aria-busy={state.stale || undefined} inert={frozen || undefined}>
        {days.map(({ day, rows }) => (
          <section key={day} aria-label={day}>
            <h2 className="flex h-[29px] items-center border-b bg-muted/40 px-4 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">
              {day === today ? t('time.today') : new Date(`${day}T00:00:00`).toLocaleDateString(activeLocale(), { dateStyle: 'medium' })}
            </h2>
            <ul className="divide-y">{rows.map((row) => <ActivityItem key={row.id} row={row} resource={resource} names={result.actors} />)}</ul>
          </section>
        ))}
      </div>
      {(shownPage > 1 || older) && (
        <div data-activity-footer className="flex justify-end gap-2 border-t px-4 py-2" inert={frozen || undefined}>
          <Button size="sm" variant="outline" disabled={shownPage <= 1} onClick={() => setPage(shownPage - 1)}>{t('audit.newer')}</Button>
          <Button size="sm" variant="outline" disabled={!older} onClick={() => setPage(shownPage + 1)}>{t('audit.older')}</Button>
        </div>
      )}
    </Card>
  )
}
