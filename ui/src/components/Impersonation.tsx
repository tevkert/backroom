// Viewing the panel as someone else — the banner, Stop, and "View as …".
import { Eye } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { ApiError, bootstrap, READ_ONLY_REFUSED, reloadPage, startCrossImpersonation, startImpersonation, stopImpersonation } from '../api/client'
import type { Manifest, ResourceSchema, ViewAsIn } from '../api/types'
import { appText, t } from '../i18n'
import { useConfirm, useToast } from './feedback'
import { Button } from './ui'

/** Whole minutes until `expiresAt` (never below zero). */
function minutesLeft(expiresAt: string, now: number): number {
  return Math.max(0, Math.ceil((Date.parse(expiresAt) - now) / 60_000))
}

/**
 * The banner above the header while the actor is someone viewed as (`actor.impersonated_by`). It is
 * part of the shell's first paint and has a fixed height, so it never moves the page. A
 * view from another panel names this one ("Viewing Customer portal as Sam"); on a narrow screen the
 * panel's name goes first, then "read-only", so the line never overflows.
 */
export function ImpersonationBanner({ actor }: { actor: Manifest['actor'] }) {
  const live = actor.impersonation
  const [now, setNow] = useState(() => Date.now())
  const [stopping, setStopping] = useState(false)
  const toast = useToast()
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 60_000)
    return () => clearInterval(timer)
  }, [])
  const name = actor.display_name ?? actor.id
  // The minutes box fits the longest form the active catalog has, so a new plural form at a
  // minute boundary never wraps or moves the text beside it.
  const minutesWidth = Math.max(...[0, 1, 2, 5, 21, 59, 100, 999].map((count) => t('impersonation.ui.minutes_left', { count }).length))
  const stop = async () => {
    setStopping(true)
    try {
      await stopImpersonation(live?.from)
    } catch (error) {
      // A `409` already started the reset and reload (`request`).
      if (error instanceof ApiError && error.sent.code === 'identity_changed') return
      setStopping(false)
      toast({ tone: 'critical', title: t('impersonation.ui.stop_failed'), description: error instanceof Error ? error.message : undefined })
    }
  }
  return (
    <div data-impersonation role="region" aria-label={t('impersonation.ui.banner', { name })} className="flex min-h-9 shrink-0 flex-wrap items-center gap-x-2 gap-y-1 border-b border-warning/30 bg-warning-soft px-4 py-1.5 text-sm sm:h-9 sm:flex-nowrap sm:gap-3 sm:px-6 sm:py-0">
      <div className="flex min-w-0 flex-1 items-center gap-2 max-sm:basis-full">
        <Eye className="size-4 shrink-0 text-warning" />
        {/* The name truncates; on narrow screens the identity keeps its own line above minutes and stop. */}
        <span className="flex min-w-0 items-center gap-1.5 overflow-hidden whitespace-nowrap">
          {live?.from ? (
            <>
              <span data-banner-cross className="min-w-0 truncate font-medium max-sm:hidden">{t('impersonation.ui.banner_cross', { panel: appText(bootstrap.brand), name })}</span>
              <span className="min-w-0 truncate font-medium sm:hidden">{t('impersonation.ui.banner', { name })}</span>
            </>
          ) : (
            <span className="min-w-0 truncate font-medium">{t('impersonation.ui.banner', { name })}</span>
          )}
          {live?.read_only && <span data-banner-read-only className={`shrink-0 text-muted-foreground max-sm:text-xs${live.from ? ' max-[359px]:hidden' : ''}`}>· {t('impersonation.ui.read_only')}</span>}
        </span>
      </div>
      <div className="flex shrink-0 items-center gap-2 max-sm:w-full max-sm:pl-6 sm:gap-3">
        {live && <span data-minutes-left style={{ width: `${minutesWidth + 1}ch` }} className="shrink-0 text-right text-xs whitespace-nowrap text-muted-foreground tabular-nums max-sm:ml-auto max-sm:!w-auto">{t('impersonation.ui.minutes_left', { count: minutesLeft(live.expires_at, now) })}</span>}
        <Button size="sm" variant="outline" className="h-7 shrink-0" disabled={stopping} onClick={() => void stop()}>{t('impersonation.ui.stop')}</Button>
      </div>
    </div>
  )
}

/** A toast when a change is refused because viewing as someone is read-only. */
export function useReadOnlyToast(actor: Manifest['actor']) {
  const toast = useToast()
  const name = actor.display_name ?? actor.id
  useEffect(() => {
    if (!actor.impersonated_by) return
    const refused = () => toast({ tone: 'warning', title: t('impersonation.ui.read_only_toast', { name }) })
    window.addEventListener(READ_ONLY_REFUSED, refused)
    return () => window.removeEventListener(READ_ONLY_REFUSED, refused)
  }, [actor.impersonated_by, name, toast])
}

/**
 * "View as …" on the user resource (`resource.view_as`): confirms, starts, and reloads to the home
 * page as that person. `null` on every other resource.
 */
export function useViewAs(resource: ResourceSchema): ((recordId: string, name: string) => Promise<void>) | null {
  const confirm = useConfirm()
  const toast = useToast()
  const viewAs = resource.view_as
  const start = useCallback(
    async (recordId: string, name: string) => {
      const { confirmed } = await confirm({
        title: t('impersonation.ui.confirm_title', { name }),
        description: t(viewAs?.read_only === false ? 'impersonation.ui.confirm_writes' : 'impersonation.ui.confirm_read_only'),
        confirmLabel: t('impersonation.ui.confirm'),
      })
      if (!confirmed) return
      try {
        await startImpersonation(recordId)
      } catch (error) {
        if (error instanceof ApiError && error.sent.code === 'identity_changed') return
        toast({ tone: 'critical', title: t('impersonation.ui.start_failed'), description: error instanceof Error ? error.message : undefined })
      }
    },
    [confirm, toast, viewAs?.read_only],
  )
  return viewAs ? start : null
}

/**
 * "View as in {panel}" on the user resource's record (`view_as_in`): confirms (always
 * read-only, with the view's minutes), starts the view, and opens that panel.
 */
export function useViewAsIn(): (recordId: string, name: string, entry: ViewAsIn) => Promise<void> {
  const confirm = useConfirm()
  const toast = useToast()
  return useCallback(
    async (recordId: string, name: string, entry: ViewAsIn) => {
      const { confirmed } = await confirm({
        title: t('impersonation.ui.confirm_cross', { panel: appText(entry.name), name }),
        description: t('impersonation.ui.confirm_cross_note', { minutes: entry.minutes }),
        confirmLabel: t('impersonation.ui.confirm'),
      })
      if (!confirmed) return
      try {
        await startCrossImpersonation(recordId, entry.panel)
      } catch (error) {
        if (error instanceof ApiError && error.sent.code === 'identity_changed') return
        if (error instanceof ApiError && error.sent.key === 'impersonation.already') {
          toast({
            tone: 'warning',
            title: t('impersonation.ui.already_elsewhere', { panel: appText(entry.name) }),
            action: { label: t('impersonation.ui.open'), onSelect: () => reloadPage(entry.url) },
          })
          return
        }
        toast({ tone: 'critical', title: t('impersonation.ui.start_failed'), description: error instanceof Error ? error.message : undefined })
      }
    },
    [confirm, toast],
  )
}
