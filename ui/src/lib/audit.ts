import { t } from '../i18n'
/** `UI`, `API`, `MCP`, `CLI`, `System`: how the audit names the surface a call came through. */
export function surfaceLabel(surface: string): string {
  const known = ['web', 'api', 'mcp', 'cli', 'system', 'app']
  return known.includes(surface) ? t(`audit.surface.${surface}`) : surface.toUpperCase()
}

/** Whether `actor` reads the audit log: the manifest says (under tenancy, exempt admins
 * only); an older manifest means human administrators (never agents or services). */
export function readsAudit(actor: { is_admin: boolean; kind: string; can_read_audit?: boolean }): boolean {
  return actor.can_read_audit ?? (actor.is_admin && actor.kind === 'human')
}

/** How an audit row's outcome reads next to its sentence, or `null` when it was fine (`ok`). */
export function outcomeBadge(outcome: string): { label: string; tone: 'critical' | 'info' | 'warning' | 'neutral' } | null {
  switch (outcome) {
    case 'denied':
      return { label: t('audit.outcome.refused'), tone: 'neutral' }
    case 'error':
      return { label: t('audit.outcome.failed'), tone: 'critical' }
    case 'pending_approval':
      return { label: t('audit.outcome.pending'), tone: 'info' }
    case 'expired':
      return { label: t('audit.outcome.expired'), tone: 'warning' }
    default:
      return null
  }
}

/** The keys whose values differ between two audit snapshots. */
export function changedKeys(before: unknown, after: unknown): string[] {
  const a = (before && typeof before === 'object' ? before : {}) as Record<string, unknown>
  const b = (after && typeof after === 'object' ? after : {}) as Record<string, unknown>
  return [...new Set([...Object.keys(a), ...Object.keys(b)])].filter((key) => JSON.stringify(a[key]) !== JSON.stringify(b[key]))
}
