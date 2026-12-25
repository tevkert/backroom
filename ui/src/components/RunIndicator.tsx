import { Activity } from 'lucide-react'
import { Link } from '../router'
import { t } from '../i18n'

/** The count badge on a header control: absolutely positioned, so a count never moves anything. */
export function HeaderCount({ count, tone = 'bg-brand text-brand-foreground' }: { count: number; tone?: string }) {
  if (count <= 0) return null
  return (
    <span data-count className={`pointer-events-none absolute -top-0.5 -right-0.5 min-w-4 rounded-full px-1 text-center text-[10px] leading-4 font-semibold tabular-nums ${tone}`}>
      {count > 99 ? '99+' : count}
    </span>
  )
}

/**
 * The header's run indicator: a fixed slot from the first frame, the count of the
 * viewer's active runs (from `/inbox`), and a link to them. While runs are active the icon takes the
 * brand colour and the count; a soft ring breathes a few times when that starts and then rests, so an
 * always-visible header never spins for minutes.
 */
export function RunIndicator({ count }: { count: number }) {
  const active = count > 0
  const label = active ? t('run.active_count', { count }) : t('run.runs')
  return (
    <span data-header-slot="runs" className="relative inline-flex size-8 shrink-0">
      <Link
        to="/runs?status=active"
        aria-label={label}
        title={label}
        data-active={active || undefined}
        className="inline-flex size-8 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground data-[active]:text-brand"
      >
        {active && <span aria-hidden data-run-live className="run-live pointer-events-none absolute inset-1 rounded-full" />}
        <Activity className="size-4" />
        <HeaderCount count={count} />
      </Link>
    </span>
  )
}
