import { Clock } from 'lucide-react'
import { useEffect } from 'react'
import type { ActorNames, Approval, ResourceSchema } from '../api/types'
import { formatDateTime, relativeTime } from '../lib/utils'
import { appText, T, t } from '../i18n'
import { requestedAction } from '../i18n/manifest'
import { Link } from '../router'
import { ActorChip } from './ActorChip'

/**
 * The record's live approval requests, from the record's own `with=pending` response: one
 * fixed `h-9` line below the header with the newest request, and "+N more" for the rest. It never
 * fetches and never grows with the number of requests.
 */
export function PendingBanner({ resource, id, approvals, names, onExpire }: {
  resource: ResourceSchema
  id: string
  approvals: Approval[]
  names?: ActorNames
  /** A shown request reached its deadline: the record revalidates. */
  onExpire: () => void
}) {
  // Timers can't wait longer than 2^31 − 1 ms (about 24.8 days); a longer delay fires at once.
  useEffect(() => {
    const deadlines = approvals.map((approval) => new Date(approval.expires_at).getTime() - Date.now()).filter((delay) => delay > 0)
    if (!deadlines.length) return
    const timer = setTimeout(onExpire, Math.min(Math.min(...deadlines) + 50, 2_147_483_647))
    return () => clearTimeout(timer)
  }, [approvals, onExpire])

  const live = approvals
    .filter((approval) => new Date(approval.expires_at).getTime() > Date.now())
    .sort((a, b) => b.created_at.localeCompare(a.created_at))
  if (live.length === 0) return null
  const newest = live[0]
  const declared = resource.actions.find((candidate) => candidate.name === newest.action_name)?.label
  const action = declared ? appText(declared) : requestedAction(newest, resource).label
  const inbox = `/approvals?resource=${encodeURIComponent(resource.slug)}&record=${encodeURIComponent(id)}`
  return (
    <div role="status" data-pending-banner className="mb-4 flex h-9 flex-nowrap items-center gap-2 overflow-hidden rounded-lg border border-info/30 bg-info-soft px-3 text-sm whitespace-nowrap">
      <Clock className="size-4 shrink-0 text-info" />
      <span className="flex min-w-0 flex-1 items-center gap-1 truncate">
        <ActorChip id={newest.requested_by_id} kind={newest.requested_by_kind} names={names} className="max-w-[40%] shrink-0 align-middle" />
        <span className="truncate">
          {' '}<T k="approval.banner_asked" values={{ action: { app: action, lower: true }, when: <span title={formatDateTime(newest.created_at)}>{relativeTime(newest.created_at)}</span> }} />
        </span>
      </span>
      <Link to={`/approvals/${encodeURIComponent(newest.id)}`} className="shrink-0 font-medium text-info hover:underline">{t('approval.banner_review')}</Link>
      {live.length > 1 && <Link to={inbox} className="shrink-0 font-medium text-info hover:underline">{t('approval.banner_more', { count: live.length - 1 })}</Link>}
    </div>
  )
}
