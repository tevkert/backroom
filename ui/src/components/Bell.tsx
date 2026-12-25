import { Bell as BellIcon, ChevronDown } from 'lucide-react'
import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { api } from '../api/client'
import type { ActorNames, Notice } from '../api/types'
import { startWrite, useData, writeCurrent } from '../lib/data'
import { notificationsKey, notificationsUrl } from '../lib/keys'
import { cn, relativeTime } from '../lib/utils'
import { navigate } from '../router'
import { ActorChip } from './ActorChip'
import { useToast } from './feedback'
import { HeaderCount } from './RunIndicator'
import { Button, Pending, Skeleton } from './ui'
import { serverClauses, t } from '../i18n'

type NoticePage = { data: Notice[]; has_more: boolean; actors?: ActorNames }

const dots: Record<string, string> = { positive: 'bg-positive', warning: 'bg-warning', critical: 'bg-critical', info: 'bg-info', neutral: 'bg-muted-foreground' }

/** Where a notice leads: its in-app link, its run, its approval, or a page; only an external page opens a new tab. */
function follow(notice: Notice) {
  const link = notice.link
  if (link?.spa) return navigate(link.spa)
  if (notice.run_id) return navigate(`/runs/${encodeURIComponent(notice.run_id)}`)
  if (notice.approval_id) return navigate(`/approvals/${encodeURIComponent(notice.approval_id)}`)
  if (link?.external) window.open(link.href, '_blank', 'noopener')
  else if (link?.href) window.location.assign(link.href)
}

/** One page of notices (20, newest first); the last page offers "Older". */
function NoticeList({ before, last, onOpen, onOlder }: { before: string | null; last: boolean; onOpen: (notice: Notice) => void; onOlder: (id: string) => void }) {
  const page = useData<NoticePage>(notificationsKey(before), notificationsUrl(before))
  if (!page.data) {
    return (
      <Pending state={page.pending} aria-hidden>
        {Array.from({ length: before ? 2 : 5 }, (_, index) => (
          <div key={index} className="h-16 space-y-2 px-3 py-2.5"><Skeleton className="h-4 w-2/3" /><Skeleton className="h-3 w-1/2" /></div>
        ))}
      </Pending>
    )
  }
  const notices = page.data.data
  const actors = page.data.actors
  if (!notices.length && !before) return <p className="px-3 py-6 text-center text-sm text-muted-foreground">{t('notice.nothing_yet')}</p>
  return (
    <>
      {notices.map((notice) => (
        <button
          key={notice.id}
          type="button"
          data-notice={notice.id}
          onClick={() => onOpen(notice)}
          className="flex min-h-16 w-full items-start gap-2.5 px-3 py-2.5 text-left hover:bg-muted/60"
        >
          <span className={cn('mt-1.5 size-2 shrink-0 rounded-full', notice.read ? 'bg-transparent' : dots[notice.tone] ?? dots.info)} />
          <span className="min-w-0 flex-1">
            {/* A title like "Delete permanently on Orders is waiting for approval" wraps to a second line rather than losing its point. */}
            <span className={cn('line-clamp-2 block text-sm break-words', !notice.read && 'font-medium')}>{serverClauses(notice.title, notice.title_i18n)}</span>
            {/* The body reads whole on up to two lines of its own; the line below keeps who and
                when, and the link's name, never cut. */}
            {!notice.run_id && !notice.approval_id && notice.link?.spa !== '/approvals' && notice.body && (
              <span data-notice-body className="mt-0.5 line-clamp-2 text-xs/4 text-muted-foreground">{serverClauses(notice.body, notice.body_i18n)}</span>
            )}
            <span className="mt-0.5 flex h-5 min-w-0 items-center gap-1.5 text-xs whitespace-nowrap text-muted-foreground">
              {notice.sender && <ActorChip id={notice.sender.id} kind={notice.sender.kind} names={actors} className="min-w-0 shrink" />}
              <span className="shrink-0">
                {relativeTime(notice.created_at)}
                {notice.run_id ? ` · ${t('run.view_run')}` : notice.approval_id ? ` · ${t('approval.view_request')}` : notice.link?.spa === '/approvals' ? ` · ${t('approval.view_waiting')}` : ''}
              </span>
            </span>
          </span>
        </button>
      ))}
      {last && page.data.has_more && notices.length > 0 && (
        <div className="p-2 text-center">
          <Button size="sm" variant="ghost" onClick={() => onOlder(notices[notices.length - 1].id)}>{t('notice.older')}</Button>
        </div>
      )}
    </>
  )
}

/**
 * How many notices in `box` are cut off or out of sight below its bottom edge, kept current as it
 * scrolls, resizes and as pages of notices arrive.
 */
function useBelow(box: RefObject<HTMLElement | null>, active: boolean): number {
  const [below, setBelow] = useState(0)
  useLayoutEffect(() => {
    const element = box.current
    if (!active || !element) return
    const measure = () => {
      const bottom = element.getBoundingClientRect().bottom
      const count = [...element.querySelectorAll('[data-notice]')].filter((notice) => notice.getBoundingClientRect().bottom > bottom + 1).length
      setBelow(count)
    }
    measure()
    element.addEventListener('scroll', measure, { passive: true })
    const changed = new MutationObserver(measure)
    changed.observe(element, { childList: true, subtree: true })
    const resized = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure)
    resized?.observe(element)
    return () => {
      element.removeEventListener('scroll', measure)
      changed.disconnect()
      resized?.disconnect()
    }
  }, [box, active])
  return below
}

/**
 * The header's bell: a fixed slot from the first frame with an absolutely positioned
 * unread count (from `/inbox`), and a popover of the newest notices. Opening a notice marks it
 * read and follows its link; marking read is its own write (`client.ts` re-reads only the inbox,
 * the notices and that run, never `afterWrite`).
 */
export function Bell({ unread }: { unread: number }) {
  const [open, setOpen] = useState(false)
  const [befores, setBefores] = useState<(string | null)[]>([null])
  const root = useRef<HTMLSpanElement>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const toast = useToast()
  const list = useRef<HTMLDivElement>(null)
  const below = useBelow(list, open)
  // One step down the list: most of a screenful, keeping the last notice in view as context.
  const more = () => {
    const element = list.current
    if (!element) return
    const reduce = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches
    element.scrollBy?.({ top: element.clientHeight * 0.75, behavior: reduce ? 'auto' : 'smooth' })
  }

  useEffect(() => {
    if (!open) return setBefores([null])
    const onClick = (event: MouseEvent) => !root.current?.contains(event.target as Node) && setOpen(false)
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return
      // Focus inside the popover goes back to the bell, never to the page.
      if (root.current?.contains(document.activeElement)) trigger.current?.focus()
      setOpen(false)
    }
    document.addEventListener('mousedown', onClick)
    document.addEventListener('keydown', onKey)
    return () => {
      document.removeEventListener('mousedown', onClick)
      document.removeEventListener('keydown', onKey)
    }
  }, [open])

  const write = (path: string, scope: string, keepalive?: boolean) => {
    const ticket = startWrite(scope)
    api.post(path, undefined, keepalive).catch((reason: Error) => {
      if (writeCurrent(ticket, [])) toast({ tone: 'warning', title: t('notice.mark_read_failed'), description: reason.message })
    })
  }
  const openNotice = (notice: Notice) => {
    // `keepalive`: a link off the app leaves the page at once (`location.assign`); the mark-read still lands.
    if (!notice.read) write(`/notifications/${encodeURIComponent(notice.id)}/read`, `notification:${notice.id}`, true)
    setOpen(false)
    follow(notice)
  }

  const label = unread > 0 ? t('notice.unread_label', { count: unread }) : t('notice.notifications')
  return (
    <span ref={root} data-header-slot="bell" className="relative inline-flex size-8 shrink-0">
      <button
        ref={trigger}
        type="button"
        aria-label={label}
        title={label}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="inline-flex size-8 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground"
      >
        <BellIcon className="size-4" />
        <HeaderCount count={unread} />
      </button>
      {open && (
        <section aria-label={t('notice.notifications')} className="absolute top-full right-0 z-50 mt-1 w-80 max-w-[calc(100vw-2rem)] overflow-hidden rounded-lg border bg-surface shadow-lg">
          <div className="flex h-10 items-center justify-between border-b px-3">
            <span className="text-sm font-semibold">{t('notice.notifications')}</span>
            <Button size="sm" variant="ghost" disabled={unread === 0} onClick={() => write('/notifications/read-all', 'notifications:read-all')}>{t('notice.mark_all_read')}</Button>
          </div>
          {/* While notices go on below the edge, the last one in view fades out and the footer
              says how many more there are, so a cut-off notice never looks like the end. */}
          <div ref={list} data-notices data-fade-end={below > 0 || undefined} className="notice-scroll h-80 divide-y overflow-y-auto">
            {befores.map((before, index) => (
              <NoticeList key={before ?? ''} before={before} last={index === befores.length - 1} onOpen={openNotice} onOlder={(id) => setBefores([...befores, id])} />
            ))}
          </div>
          <div className="flex h-9 items-center justify-center border-t">
            <button
              type="button"
              data-notices-more
              tabIndex={below > 0 ? undefined : -1}
              aria-hidden={below > 0 ? undefined : true}
              onClick={more}
              className={cn('inline-flex items-center gap-1 rounded px-2 py-0.5 text-xs font-medium text-muted-foreground hover:bg-muted hover:text-foreground', below === 0 && 'invisible')}
            >
              <ChevronDown aria-hidden className="size-3.5" />
              {t('notice.more_below', { count: below })}
            </button>
          </div>
        </section>
      )}
    </span>
  )
}
