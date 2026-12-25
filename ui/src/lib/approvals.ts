import { ApiError, api, ExactInteger } from '../api/client'
import type { ActorNames, Approval, JsonSchema, Manifest, Num, RelationKey, ResourceSchema } from '../api/types'
import { nameOf } from '../components/ActorChip'
import { REDACTED } from '../components/Value'
import { serverText, t } from '../i18n'
import { labelOf, nounOf, requestedAction } from '../i18n/manifest'
import { currentGeneration, currentSession, onGeneration } from './data'
import { moneyText } from './money'
import { resourceOrPage } from './pageOwner'
import { approvalReasonTitle } from './runs'
import { display, formatCurrency, humanize, humanLabel, optionLabel, orList, roleLabel } from './utils'

// What an approval request says and how it is decided, for the Approvals page and the assistant's card.

export const NO_NAMES: ActorNames = { human: {}, agent: {}, service: {} }
export const merge = (a: ActorNames, b?: ActorNames): ActorNames =>
  b ? { human: { ...a.human, ...b.human }, agent: { ...a.agent, ...b.agent }, service: { ...a.service, ...b.service } } : a

export type OneReply = { data: Approval; actors?: ActorNames }

/** Whether a stored-pending request is past its deadline. */
export const overdue = (approval: Approval) => approval.status === 'pending' && new Date(approval.expires_at).getTime() <= Date.now()
export const shownStatus = (approval: Approval) => (overdue(approval) ? 'expired' : approval.status)

/** An approval status in words. */
export function statusLabel(status: string): string {
  const labels: Record<string, () => string> = {
    pending: () => t('approval.status.pending'), approved: () => t('approval.status.approved'), executed: () => t('approval.status.executed'),
    rejected: () => t('approval.status.rejected'), failed: () => t('approval.status.failed'), stale: () => t('approval.status.stale'),
    expired: () => t('approval.status.expired'), refused: () => t('approval.status.refused'),
    withdrawn: () => t('approval.status.withdrawn'),
  }
  return labels[status]?.() ?? humanize(status)
}

/**
 * The action's label and description, and its resource. The manifest lists only the actions this
 * viewer may run, so the request brings its own.
 */
export function describe(manifest: Manifest, approval: Approval) {
  const resource = resourceOrPage(manifest, approval.resource_slug)
  const declared = declaredAction(resource, approval)
  const asked = requestedAction(approval, resource)
  return { resource, action: declared?.label ?? asked.label, description: declared?.description || asked.description }
}

const declaredAction = (resource: ResourceSchema | undefined, approval: Approval) => resource?.actions.find((action) => action.name === approval.action_name)

/** What the action calls its input `name`. */
export const inputLabel = (resource: ResourceSchema | undefined, approval: Approval, name: string): string =>
  (declaredAction(resource, approval)?.input_schema?.properties as Record<string, JsonSchema> | undefined)?.[name]?.title ?? humanLabel(name)

export function fieldOf(resource: ResourceSchema | undefined, name: string) {
  return resource?.fields.find((field) => field['x-admin']?.name === name)
}

/** `title`, when it is one to show: a masked title names nothing. */
const usableTitle = (title: unknown): string | null => (typeof title === 'string' && title && title !== REDACTED ? title : null)
const titleIn = (resource: ResourceSchema | undefined, target: Record<string, unknown> | undefined) => (resource?.title_field && target ? usableTitle(target[resource.title_field]) : null)
/** A related record's title in the request, or its key. */
export const relatedTitle = (key: RelationKey): string => usableTitle(key.title) ?? `#${display(key.id)}`

/**
 * A target's title in the request's snapshot, or its key. One whose key this viewer may not read is
 * told apart by its place among the `of` shown.
 */
export function targetTitle(approval: Approval, resource: ResourceSchema | undefined, id: unknown, index = 0, of = 1): string {
  if (id === undefined || id === null || id === REDACTED) return t('approval.target_nth', { label: resource ? labelOf(resource) : t('approval.record'), number: index + 1, count: of })
  // The snapshot holds a number where the request holds its text.
  const target = approval.diff_preview?.targets?.find((row) => display(row[resource?.id_field ?? 'id']) === display(id))
  return titleIn(resource, target) ?? `#${display(id)}`
}

/**
 * "Agents with guardrails" for one target (its title for this viewer), "3 articles" for several.
 * The count is `target_count`: the ids shown may be only the first ones, or only those this viewer sees.
 */
export function targetsLabel(resource: ResourceSchema | undefined, approval: Approval): string {
  const ids = approval.target_ids
  const count = approval.target_count ?? ids.length
  if (count === 1) {
    const title = titleIn(resource, approval.diff_preview?.targets?.[0])
    if (title) return title
    return ids.length === 1 ? t('audit.subject', { label: resource ? labelOf(resource) : t('approval.record'), id: ids[0] }) : resource?.label ?? t('approval.record')
  }
  if (count === 0) return resource?.plural_label ?? approval.resource_slug
  return resource ? t('action.counted', { count, things: nounOf(resource, true) }) : t('approval.records', { count })
}

export const runPath = (id: string) => `/runs/${encodeURIComponent(id)}`

/** What happened to a decided request, in words. */
export function outcome(approval: Approval, names: ActorNames, resource?: ResourceSchema): string {
  const decider = approval.decided_by_id ? nameOf(names, 'human', approval.decided_by_id) : null
  const kind = approval.decision_kind ?? (overdue(approval) ? 'expired' : null)
  const reason = approval.decision_reason ? serverText(approval.decision_reason, approval.decision_reason_i18n?.key, approval.decision_reason_i18n?.params) : null
  // Approved, and its run queued (the run sidecar follows it).
  if (approval.status === 'approved') return decider ? t('approval.outcome.queued_by', { decider }) : t('approval.outcome.queued')
  switch (kind ?? approval.status) {
    case 'approved':
    case 'executed':
      return decider ? t('approval.outcome.ran_by', { decider }) : t('approval.outcome.ran')
    case 'rejected':
      if (decider) return reason ? t('approval.outcome.rejected_by_reason', { decider, reason }) : t('approval.outcome.rejected_by', { decider })
      return reason ? t('approval.outcome.rejected_reason', { reason }) : t('approval.outcome.rejected')
    case 'refused':
      return decider ? t('approval.outcome.refused_by', { decider }) : t('approval.outcome.refused')
    case 'stale':
      // A target that changed reads as a sentence; anything else (the action, its limits, an
      // import's settings) by its title.
      if (approval.decision_reason && approval.decision_reason !== 'target_modified') return t('approval.outcome.stale_reason', { reason: approvalReasonTitle(approval.decision_reason) })
      return t('approval.outcome.stale', { label: resource ? labelOf(resource, true) : t('approval.record_lower') })
    case 'expired':
      return t('approval.outcome.expired')
    case 'withdrawn':
      return t('approval.outcome.withdrawn')
    case 'failed':
      return reason ? t('approval.outcome.failed_reason', { reason }) : t('approval.outcome.failed')
    default:
      return statusLabel(approval.status)
  }
}

/** The server's reason a viewer can't decide, worded by its code; its English when the code is new. */
export function decisionReason(approval: Approval): string | null {
  const decision = approval.decision
  if (!decision.reason) return null
  switch (decision.reason_code) {
    case 'expired': return t('approval.cant.expired')
    case 'not_human': return t('approval.cant.not_human')
    case 'read_only': return t('approval.cant.read_only')
    case 'role': return t('approval.cant.role', { roles: orList(approval.approver_roles.map(roleLabel)) })
    case 'self': return t('approval.cant.self')
    case 'sight': return t('approval.cant.sight')
    case 'impersonating': return t('approval.cant.impersonating')
    case 'not_owner': return t('approval.cant.not_owner')
    case 'session': return t('approval.cant.session')
    default: return serverText(decision.reason)
  }
}

/** Whether this viewer may decide the request now, or why not. */
export const decisionOf = (approval: Approval): { can_decide: boolean; reason: string | null } =>
  overdue(approval) ? { can_decide: false, reason: t('approval.cant.expired') } : { can_decide: approval.decision.can_decide, reason: decisionReason(approval) }

export interface TargetFact {
  name: string
  label: string
  value: unknown
  schema: JsonSchema
}

const SKIP_CONTEXT_KINDS = new Set(['file', 'json', 'markdown', 'long_text', 'secret'])
const SKIP_CONTEXT_NAMES = new Set(['created_at', 'updated_at', 'deleted_at'])

/**
 * High-signal facts from a single target's snapshot (money, email, then list columns), skipping
 * keys, the title already in the heading, raw foreign keys, redacted values and fields already
 * shown in the planned changes or input.
 */
export function targetContext(approval: Approval, resource?: ResourceSchema): TargetFact[] {
  const targets = approval.diff_preview?.targets ?? []
  const count = approval.target_count ?? targets.length
  if (count !== 1 || targets.length !== 1 || !resource) return []
  const target = targets[0]
  const skip = new Set<string>([resource.id_field])
  if (resource.title_field) skip.add(resource.title_field)
  for (const change of approval.diff_preview?.changes ?? []) {
    for (const key of Object.keys(change.fields)) skip.add(key)
  }
  if (approval.input && typeof approval.input === 'object') {
    for (const key of Object.keys(approval.input)) skip.add(key)
  }

  const buckets: [TargetFact[], TargetFact[], TargetFact[]] = [[], [], []]
  for (const field of resource.fields) {
    const admin = field['x-admin']
    const name = admin?.name
    if (!name || skip.has(name) || SKIP_CONTEXT_NAMES.has(name)) continue
    if (admin?.relation || admin?.relation_kind || admin?.via || admin?.aggregate || admin?.inline) continue
    if (admin?.kind && SKIP_CONTEXT_KINDS.has(admin.kind)) continue
    const value = target[name]
    if (value === undefined || value === null || value === '' || value === REDACTED) continue
    if (typeof value === 'object' && !(value instanceof ExactInteger)) continue

    const fact: TargetFact = { name, label: field.title ?? humanLabel(name), value, schema: field }
    if (admin?.display?.type === 'currency') buckets[0].push(fact)
    else if (admin?.display?.type === 'email' || field.format === 'email') buckets[1].push(fact)
    else if (admin?.show_in_list) buckets[2].push(fact)
  }

  const primary = [...buckets[0], ...buckets[1]]
  return (primary.length >= 2 ? primary : [...primary, ...buckets[2]]).slice(0, 3)
}

/** Plain text for a target fact, for confirmation dialogs. */
function factText(fact: TargetFact): string | null {
  const { value, schema } = fact
  const disp = schema['x-admin']?.display
  if (disp?.type === 'currency') {
    if (disp.minor_units) return moneyText(value as Num, disp.code)
    return formatCurrency(value, disp.code)
  }
  if (schema.oneOf?.some((branch) => branch.const !== undefined && branch.const !== null && branch.title)) {
    return optionLabel(schema, value)
  }
  if (typeof value === 'boolean') return null
  if (value instanceof ExactInteger) return value.digits
  if (typeof value === 'string' || typeof value === 'number') return display(value)
  return null
}

/** Concise plain-text summary of a single target's key facts (`€115.80, pia@example.net`). */
export function targetSummaryText(approval: Approval, resource?: ResourceSchema): string {
  return targetContext(approval, resource)
    .slice(0, 2)
    .map(factText)
    .filter((text): text is string => Boolean(text))
    .join(', ')
}

const ALREADY_IRREVERSIBLE = /(?:can['’]t|cannot)\s+be\s+undone|нельзя\s+отменить/i

/** The question before a request that can't be undone runs. */
export const runQuestion = (approval: Approval, action: string, resource?: ResourceSchema) => {
  const base = targetsLabel(resource, approval).replace(/\.+$/, '')
  const summary = targetSummaryText(approval, resource)
  const targets = summary ? `${base} (${summary})` : base
  const confirmText = declaredAction(resource, approval)?.confirm_text
  // When the action's own confirmation text already warns that it can't be undone, don't repeat it.
  const intro = t(confirmText && ALREADY_IRREVERSIBLE.test(confirmText) ? 'approval.run_target' : 'approval.run_description', { targets })
  return {
    title: t('approval.run_title', { action }),
    description: [intro, confirmText].filter(Boolean).join(' '),
    confirmLabel: approval.confirm_by_id ? t('approval.confirm') : t('approval.approve'),
    destructive: true,
  }
}

export interface Outcome {
  approval: Approval
  actors: ActorNames
}

/**
 * How the requests decided in this tab ended. A read from a replica that lags behind still says
 * pending; the decision's own reply is newer. Told to whoever shows a request: the Approvals page
 * and the assistant's conversation each keep a copy that no cache refresh reaches.
 */
const outcomes = new Map<string, Outcome>()
const outcomeListeners = new Set<(outcome: Outcome) => void>()
export const outcomeOf = (id: string) => outcomes.get(id)
export function onOutcome(listener: (outcome: Outcome) => void) {
  outcomeListeners.add(listener)
  return () => void outcomeListeners.delete(listener)
}
// What one person, or the same one under other rights, was told isn't the next one's to see.
onGeneration(() => outcomes.clear())

export interface Decided {
  /** The request as it is now; `null` when nobody could say. */
  after: Approval | null
  actors: ActorNames
  /** Why the request may still be waiting. */
  problem: string
  /** The decision's own request failed: no write event went out. */
  failed: boolean
}

/**
 * Sends a decision, reads what became of the request and tells `onOutcome` when it ended. `null` when
 * the session changed meanwhile: nothing more is asked in the next one's name.
 */
export async function sendDecision(id: string, choice: 'approve' | 'reject' | 'withdraw', reason?: string): Promise<Decided | null> {
  const path = `/approvals/${encodeURIComponent(id)}`
  const [session, generation] = [currentSession(), currentGeneration()]
  const usable = (reply: OneReply | null | undefined) => (reply?.data && typeof reply.data.status === 'string' ? reply : null)
  let failure: string | null = null
  let posted: OneReply | null = null
  try {
    posted = usable(await api.post<OneReply>(`${path}/${choice}`, choice === 'withdraw' ? {} : { reason }))
  } catch (error) {
    failure = error instanceof ApiError || error instanceof Error ? error.message : String(error)
  }
  if (session !== currentSession()) return null
  // A decision can commit an outcome and still answer with an error (stale is a 409): ask again,
  // and keep a successful answer if asking again fails.
  let fetched: OneReply | null = null
  try {
    fetched = usable(await api.get<OneReply>(path))
  } catch {
    fetched = null
  }
  if (session !== currentSession()) return null
  const behind = fetched?.data.status === 'pending' && posted && posted.data.status !== 'pending'
  const reply = behind ? posted : fetched ?? posted
  const after = reply?.data ?? null
  const actors = merge(merge(NO_NAMES, posted?.actors), fetched?.actors)
  if (after && after.status !== 'pending' && generation === currentGeneration()) {
    const ended = { approval: after, actors }
    outcomes.set(id, ended)
    for (const listener of [...outcomeListeners]) listener(ended)
  }
  return { after, actors, problem: failure ?? (reply ? t('approval.not_recorded') : t('approval.unconfirmed')), failed: failure !== null }
}
