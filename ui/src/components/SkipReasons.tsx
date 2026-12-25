import type { SkipCount, SkippedTarget } from '../api/types'
import { serverText, t } from '../i18n'

/** The targets an action skipped, counted by reason in the order the reasons first appear. */
export function countSkips(rejected: readonly SkippedTarget[]): SkipCount[] {
  const counts = new Map<string | null, number>()
  for (const target of rejected) counts.set(target.reason, (counts.get(target.reason) ?? 0) + 1)
  return [...counts].map(([reason, count]) => ({ reason, count }))
}

/** "3 skipped: Not found, or not in your scope.": one line per reason (or a bare count without one). */
export function SkipReasons({ skips, className = 'text-muted-foreground' }: { skips: readonly SkipCount[]; className?: string }) {
  return (
    <>
      {skips.map((skip, index) => (
        <p key={index} className={className}>
          {skip.reason ? t('action.dry_skipped_because', { count: skip.count, reason: serverText(skip.reason) }) : t('action.dry_skipped', { count: skip.count })}
        </p>
      ))}
    </>
  )
}
