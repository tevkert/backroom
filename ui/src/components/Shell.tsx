import { Check, ChevronDown, ChevronRight, ChevronsUpDown, ExternalLink, Globe, Languages, LayoutDashboard, LogOut, Menu, Monitor, Moon, Search, Sun, X } from 'lucide-react'
import { type ComponentProps, type ComponentType, type ReactNode, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { forgetAll, refresh as refreshKey, useData } from '../lib/data'
import { bootstrap, forgetSchema, identityHeaders, reloadPage, resetIdentity, sameOriginPath, stopAllImpersonation, tokenMismatch, wayBack, WRITTEN, xsrfToken } from '../api/client'
import type { Inbox, Manifest, NavBadge, NavItem } from '../api/types'
import { cn, humanize, shortcutLabel } from '../lib/utils'
import { type NavEntry, type NavGroup, navModel } from '../lib/nav'
import { contains, landmarkOf, scope, target } from '../lib/landmarks'
import { useTheme } from '../lib/theme'
import { Link, navigate } from '../router'
import { inboxKey } from '../lib/keys'
import { paused } from '../lib/poll'
import { setRunToaster } from '../lib/runs'
import { Assistant } from './Assistant'
import { Bell as NoticeBell } from './Bell'
import { RunIndicator } from './RunIndicator'
import { ActorAvatar, actorTitle, kindOf } from './ActorChip'
import { CommandPalette } from './CommandPalette'
import { ImpersonationBanner, useReadOnlyToast } from './Impersonation'
import { ShellBanner } from './ShellBanner'
import { useToast } from './feedback'
import { Badge, badgeToneClass, DropdownMenu, type MenuItem, modalOpen, useModal } from './ui'
import { useProgressVisible } from '../lib/pending'
import { appText, t, useLocale } from '../i18n'
import { setPanelZone } from './charts/format'

const BADGES_KEY = ['badges', ''] as const
const NO_BADGES: Record<string, NavBadge> = {}

/** Dispatched on `window` when approvals change other than by this tab's own write (`WRITTEN`): a request an agent made, an expiry, a decision whose reply failed. One that succeeded is a write, and its outcome goes through `onOutcome`. */
export const APPROVALS_CHANGED = 'backroom:approvals-changed'

/** Whether a nav link opens in a new tab. */
export function opensInNewTab(item: NavItem): boolean {
  return item.new_tab
}

/** A sidebar entry (from the nav model). */
function NavLink({ entry, onNavigate }: { entry: NavEntry; onNavigate: () => void }) {
  const { item, icon: Icon, label, active, badge } = entry
  // A plain anchor takes `href`, an in-app link `to`: each gets only its own.
  const Anchor = (item ? 'a' : Link) as ComponentType<ComponentProps<'a'> & { to?: string }>
  const newTab = item ? opensInNewTab(item) : false
  return (
    <Anchor
      {...(item ? { href: item.href, ...(newTab && { target: '_blank', rel: 'noopener noreferrer' }) } : { to: entry.to ?? '' })}
      {...target(landmarkOf(entry.key))}
      onClick={onNavigate}
      aria-current={active ? 'page' : undefined}
      className={cn(
        'group flex items-center gap-2.5 rounded-md px-2.5 py-1.5 text-sm font-medium text-muted-foreground transition-colors hover:bg-muted hover:text-foreground',
        active && 'bg-surface text-foreground shadow-xs ring-1 ring-border',
      )}
    >
      <Icon className={cn('size-4 shrink-0', active ? 'text-brand' : 'text-muted-foreground/80 group-hover:text-foreground')} />
      <span className="truncate">{label}</span>
      {newTab && <ExternalLink aria-label={t('shell.opens_in_new_tab')} className="ml-auto size-3.5 shrink-0 text-muted-foreground/60" />}
      {badge ? (
        <span
          aria-label={badge.label}
          data-tone={badge.tone}
          className={cn('ml-auto inline-block min-w-[3ch] rounded-full px-1.5 text-center text-[11px] font-semibold tabular-nums', badgeToneClass(badge.tone))}
        >
          {badge.text}
        </span>
      ) : null}
    </Anchor>
  )
}

/**
 * The brand block (logo or initial, brand, environment badge). With more than one panel
 * the person may enter, it opens a menu of them; another panel is a plain link (a full page load).
 */
export function PanelBrand({ brand, placement = 'sidebar' }: { brand: string; placement?: 'sidebar' | 'top' }) {
  const top = placement === 'top'
  const block = (
    <>
      {bootstrap.logo ? (
        <img src={bootstrap.logo} alt="" className="size-6 shrink-0 rounded-md" />
      ) : (
        <div aria-hidden="true" className="flex size-6 shrink-0 items-center justify-center rounded-md bg-brand text-xs font-bold text-brand-foreground">
          {appText(brand).charAt(0).toUpperCase()}
        </div>
      )}
      {/* With an environment the name and its badge stack as two tight lines, centred as one block
          in the bar's height with room above and below. */}
      <span data-brand-text className="flex min-w-0 flex-col items-start justify-center text-left">
        <span className="block max-w-full truncate text-sm leading-tight font-semibold tracking-tight">{appText(brand)}</span>
        {bootstrap.environment && (
          <Badge data-environment tone={bootstrap.environment.warning ? 'warning' : 'neutral'} className="mt-0.5 px-1.5 py-0 text-[10px] leading-3.5">{appText(bootstrap.environment.label)}</Badge>
        )}
      </span>
    </>
  )
  const panels = bootstrap.panels ?? []
  if (panels.length < 2) return <div className="flex min-w-0 items-center gap-2.5">{block}</div>
  return (
    <DropdownMenu
      label={t('shell.switch_panel')}
      align="start"
      // In the top bar it takes its content's width (truncating only below `lg`, where room is short);
      // a negative margin there would take its own width off that and cut the name short.
      className={top ? 'min-w-0 max-w-full lg:w-max lg:max-w-64 lg:flex-none' : 'block min-w-0 flex-1'}
      trigger={
        <button type="button" data-panel-switcher title={t('shell.switch_panel')} className={cn('flex min-w-0 items-center rounded-md px-1.5 py-1 hover:bg-muted', top ? 'max-w-full gap-2' : '-mx-1.5 w-full gap-2.5')}>
          {block}
          {/* On a phone's top bar the brand needs the room; the button still opens the menu. */}
          <ChevronsUpDown className={cn('ml-auto size-4 shrink-0 text-muted-foreground', top && 'max-sm:hidden')} />
        </button>
      }
      items={panels.map((panel) =>
        panel.current
          ? { label: panel.name, icon: <Check aria-label={t('shell.current_panel')} />, onSelect: () => {} }
          : { label: panel.name, icon: <LayoutDashboard />, href: panel.webPath },
      )}
    />
  )
}

/** A sidebar group: it carries its group's landmark and its entries' keys. */
function Section({ group, children }: { group: NavGroup; children: ReactNode }) {
  return (
    <div className="space-y-0.5" {...target(landmarkOf(group.key))} {...contains(group.entries.map((entry) => landmarkOf(entry.key)))}>
      <p className="px-2.5 pt-4 pb-1 text-[11px] font-semibold tracking-wider text-muted-foreground uppercase">{group.title}</p>
      {children}
    </div>
  )
}

/**
 * Posts to the app's sign-out route; `false` when it didn't sign the user out. While viewing as
 * someone, it stops that first, so the row never outlives the sign-in. A panel
 * whose admins view others ends every view of the session (`all`), viewing or not; a view from
 * another panel ends here with `all` too (which reaches the panel it came from), and if the
 * sign-out then fails, goes back there.
 */
/**
 * Signs out: `true` once the session ended, `'expired'` when the page's CSRF token is stale (only a
 * reload can send a sign-out the session accepts), else `false`.
 */
async function signOut(actor: Manifest['actor']): Promise<boolean | 'expired'> {
  if (!bootstrap.logoutUrl) return false
  const token = xsrfToken()
  const headers = { ...identityHeaders(), ...(token ? { 'X-XSRF-TOKEN': token } : {}) }
  const from = actor.impersonation?.from
  const impersonating = Boolean(actor.impersonated_by)
  let back: string | null = null
  // Its failure doesn't keep the user signed in: the sign-out ends the row on its next read. The
  // identity it returns (`''` after a `409`: the view already ended elsewhere) is what other tabs
  // learn when the sign-out then fails.
  // From a view of this panel, `all` also ends the session's views on the panel it came from.
  const stopped = from
    ? await fetch(`${bootstrap.apiBase}/impersonation`, {
        method: 'DELETE',
        credentials: 'same-origin',
        headers: { Accept: 'application/json', 'Content-Type': 'application/json', ...headers },
        body: JSON.stringify({ all: true }),
      }).then(
        async (reply) => {
          // A view that already ended still goes back the way it came if the sign-out fails.
          if (!reply.ok) {
            if (reply.status !== 409) return null
            // Only when the server matched this screen to that view (`error.return`); a `409` for
            // someone else signed in here never sends them to this view's source panel.
            back = wayBack(await reply.json().catch(() => null)) ?? null
            return ''
          }
          try {
            const body = JSON.parse(await reply.text())
            if (from) back = sameOriginPath(body.return) ?? sameOriginPath(from.url)
            return String(body.identity ?? '')
          } catch {
            return ''
          }
        },
        () => null,
      )
    : impersonating || actor.can_impersonate
      ? await stopAllImpersonation()
      : null
  try {
    const response = await fetch(bootstrap.logoutUrl, {
      method: 'POST',
      credentials: 'same-origin',
      redirect: 'manual',
      headers,
    })
    const succeeded = response.ok || response.type === 'opaqueredirect' || (response.status >= 300 && response.status < 400)
    if (succeeded) {
      // Nothing read under this session outlives it: cached pages, counts, and badges go, and
      // requests still running are dropped when they land.
      forgetAll()
      forgetSchema()
    }
    if (succeeded) window.location.href = bootstrap.webPath === '/' ? '/' : bootstrap.webPath
    // The view as someone ended but the sign-out didn't: this screen is no longer the session's.
    else if (back) resetIdentity(undefined, back)
    else if (stopped !== null) resetIdentity(stopped || undefined)
    return succeeded || (tokenMismatch(response) ? 'expired' : false)
  } catch {
    if (back) resetIdentity(undefined, back)
    else if (stopped !== null) resetIdentity(stopped || undefined)
    return false
  }
}

/**
 * Sets the viewer's language (`null` is the browser's) and reloads; `false` when the
 * server refused, `'expired'` when the page's CSRF token is stale.
 */
async function chooseLocale(locale: string | null): Promise<boolean | 'expired'> {
  const token = xsrfToken()
  try {
    const response = await fetch(`${bootstrap.apiBase}/locale`, {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json', ...identityHeaders(), ...(token ? { 'X-XSRF-TOKEN': token } : {}) },
      body: JSON.stringify({ locale }),
    })
    if (response.status === 409) {
      // This page's identity no longer holds; it starts over as the current one, or goes back
      // the way an ended view of this panel came.
      const payload = await response.json().catch(() => null)
      resetIdentity(undefined, wayBack(payload))
      return true
    }
    if (!response.ok) return tokenMismatch(response) ? 'expired' : false
  } catch {
    return false
  }
  reloadPage()
  return true
}

/** The one global progress bar: a fixed 2 px overlay, after `PROGRESS_MS`, for at least `PROGRESS_MIN_MS`. */
export function ProgressBar() {
  const visible = useProgressVisible()
  return visible ? <div className="progress-bar" role="progressbar" aria-label={t('shell.loading_page')} data-progress /> : null
}

type Trail = { label: string; to?: string }[]

/**
 * The frame around every page. `path` and `search` are the pending location (what the URL already
 * says), so the active link and the header's breadcrumbs follow a click at once. `pageCrumbs` is
 * the trail of the page on screen: the top bar draws its trail inside `<main>`, above the page, and
 * a trail that followed the URL there would appear or vanish (and move the old page) before the
 * new page paints. `wide` gives dashboards of 5–6 columns room. `place` is the resource and record on
 * screen, which the assistant is told.
 */
export function Shell({ manifest, path, search = '', crumbs, pageCrumbs = crumbs, wide = false, place, children }: { manifest: Manifest; path: string; search?: string; crumbs: Trail; pageCrumbs?: Trail; wide?: boolean; place?: ComponentProps<typeof Assistant>['place']; children: ReactNode }) {
  const [open, setOpen] = useState(false)
  const [palette, setPalette] = useState(false)
  // Navigation badges: one cache key (`/badges`); a refresh drops any older reply still in flight,
  // so the newest answer wins, and every write in this tab refetches it.
  // A panel whose only badges are pages' loads them too.
  const badged = manifest.resources.some((resource) => resource.badge) || (manifest.pages ?? []).some((page) => page.badge)
  const badgeData = useData<{ data: Record<string, NavBadge>; pages?: Record<string, NavBadge> }>(badged ? BADGES_KEY : null, badged ? '/badges' : null)
  const badges = badgeData.data?.data ?? NO_BADGES
  const pageBadges = badgeData.data?.pages ?? NO_BADGES
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
        event.preventDefault()
        // Never over an open dialog or the mobile menu: the palette would stack on a modal surface.
        setPalette((shown) => (shown ? false : !modalOpen()))
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])
  const [theme, setTheme] = useTheme()
  const toast = useToast()
  const leave = async () => {
    const out = await signOut(manifest.actor)
    if (out === 'expired') toast({ tone: 'critical', title: t('shell.sign_out_failed'), description: t('shell.page_expired') })
    else if (!out) toast({ tone: 'critical', title: t('shell.sign_out_failed'), description: t('shell.sign_out_failed_help') })
  }
  const { locale, locales } = useLocale()
  const switchTo = async (next: string | null) => {
    const chosen = await chooseLocale(next)
    if (chosen === 'expired') toast({ tone: 'critical', title: t('shell.language_failed'), description: t('shell.page_expired') })
    else if (!chosen) toast({ tone: 'critical', title: t('shell.language_failed') })
  }
  const systemDark = () => Boolean(window.matchMedia?.('(prefers-color-scheme: dark)').matches)
  // System → the opposite of the OS → the same as the OS → System: every click from System changes the look.
  const toggleTheme = () => {
    const [unlike, like] = systemDark() ? (['light', 'dark'] as const) : (['dark', 'light'] as const)
    setTheme(theme === 'system' ? unlike : theme === unlike ? like : 'system')
  }
  const themeLabel = theme === 'system' ? t(systemDark() ? 'shell.theme_system_dark' : 'shell.theme_system_light') : t(theme === 'dark' ? 'shell.theme_dark' : 'shell.theme_light')

  // The header's counts: one `/inbox` read feeds the approvals badge and the run
  // indicator, refreshed after a decision or a new request, when the tab comes back into view, and
  // by one timer a minute (idle while the tab is hidden or offline) — never per navigation.
  const counts = useData<Inbox>(inboxKey(), '/inbox').data
  const waiting = counts?.approvals_waiting ?? 0
  // Approvals shows where approvals can happen, or once the viewer has one to see.
  const showApprovals = manifest.panel.has_approvals !== false || counts?.has_approvals === true
  useEffect(() => {
    const refresh = () => void refreshKey(inboxKey(), '/inbox')
    const onVisible = () => document.visibilityState === 'visible' && refresh()
    window.addEventListener(APPROVALS_CHANGED, refresh)
    window.addEventListener(WRITTEN, refresh)
    document.addEventListener('visibilitychange', onVisible)
    const timer = setInterval(() => paused() || refresh(), 60_000)
    return () => {
      window.removeEventListener(APPROVALS_CHANGED, refresh)
      window.removeEventListener(WRITTEN, refresh)
      document.removeEventListener('visibilitychange', onVisible)
      clearInterval(timer)
    }
  }, [])
  // A finished run this tab watches announces itself here (`lib/runs.ts`).
  useEffect(() => {
    setRunToaster(toast, (id) => navigate(`/runs/${encodeURIComponent(id)}`))
    return () => setRunToaster(null)
  }, [toast])

  // The badges refresh on the approvals count's triggers (never per navigation), except a write in
  // this tab: `afterWrite` already refetched them.
  useEffect(() => {
    if (!badged) return
    const refresh = () => void refreshKey(BADGES_KEY, '/badges')
    const onVisible = () => document.visibilityState === 'visible' && refresh()
    window.addEventListener(APPROVALS_CHANGED, refresh)
    document.addEventListener('visibilitychange', onVisible)
    const timer = setInterval(() => paused() || refresh(), 60_000)
    return () => {
      window.removeEventListener(APPROVALS_CHANGED, refresh)
      document.removeEventListener('visibilitychange', onVisible)
      clearInterval(timer)
    }
  }, [badged])

  // The charts' clock, set before any chart below renders.
  setPanelZone(manifest.panel.timezone)
  const pageTitle = crumbs.at(-1)?.label
  useEffect(() => {
    const brand = appText(manifest.panel.brand)
    const base = pageTitle ? `${pageTitle} · ${brand}` : brand
    document.title = waiting > 0 ? `(${waiting}) ${base}` : base
  }, [pageTitle, waiting, manifest.panel.brand])

  const close = () => setOpen(false)
  const drawerId = useId()
  const drawerPanel = useRef<HTMLDivElement>(null)
  useModal(drawerPanel, open, close)
  // The drawer exists below `lg` only: a window widened past it closes the drawer (and its inert app).
  useEffect(() => {
    if (!open || !window.matchMedia) return
    const wide = window.matchMedia('(min-width: 64rem)')
    const onChange = () => wide.matches && setOpen(false)
    onChange()
    wide.addEventListener?.('change', onChange)
    return () => wide.removeEventListener?.('change', onChange)
  }, [open])
  // The server sends `navigation` only for a top bar.
  const topBar = Boolean(manifest.panel.navigation)
  // The sticky top-stack's height, for what sticks below it (a list's header row).
  const stack = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const element = stack.current
    if (!element) return
    const root = document.documentElement
    const write = (entries?: ResizeObserverEntry[]) => {
      const height = entries?.[0]?.borderBoxSize?.[0]?.blockSize ?? element.getBoundingClientRect().height
      root.style.setProperty('--shell-top', `${height}px`)
    }
    write()
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver((entries) => write(entries))
    observer?.observe(element)
    return () => {
      observer?.disconnect()
      root.style.removeProperty('--shell-top')
    }
    // Each layout has its own stack element: a revalidated manifest may switch between them.
  }, [topBar])
  const actor = manifest.actor
  const actorName = actor.display_name ?? actor.id
  useReadOnlyToast(actor)
  const ThemeIcon = theme === 'dark' ? Moon : theme === 'light' ? Sun : Monitor
  const shortcut = shortcutLabel('K')
  // One model for the sidebar and the top bar.
  const model = navModel(manifest, { path, search, badges, pageBadges, waiting, showApprovals })
  if (__BACKROOM_TEST__) (window as unknown as { __backroomNav?: () => typeof model }).__backroomNav = () => model
  const section = (group: NavGroup) => (
    <Section key={group.key} group={group}>
      {group.entries.map((entry) => <NavLink key={entry.key} entry={entry} onNavigate={close} />)}
    </Section>
  )

  const roles = actor.roles.map((role) => appText(humanize(role))).join(', ') || t('shell.no_roles')
  const tenantLine = manifest.tenancy?.bound ? (manifest.tenancy.tenant === null ? t('shell.no_tenant') : t('shell.tenant', { tenant: manifest.tenancy.tenant })) : null
  // One list for the sidebar's account menu and the top bar's.
  const accountItems: (MenuItem | 'separator')[] = [
    { label: t('shell.light_theme'), icon: <Sun />, onSelect: () => setTheme('light') },
    { label: t('shell.dark_theme'), icon: <Moon />, onSelect: () => setTheme('dark') },
    { label: t('shell.system_theme'), icon: <Monitor />, onSelect: () => setTheme('system') },
    // The language menu, when a language besides English is registered.
    ...(locales.length > 1
      ? [
          'separator' as const,
          ...locales.map((option) => ({ label: option.name, icon: option.locale === locale ? <Check /> : <Languages />, onSelect: () => void switchTo(option.locale) })),
          { label: t('shell.browser_language'), icon: <Globe />, onSelect: () => void switchTo(null) },
        ]
      : []),
    ...(bootstrap.logoutUrl ? ['separator' as const, { label: t('shell.sign_out'), icon: <LogOut />, onSelect: leave }] : []),
  ]

  const sidebar = (
    <div className="flex h-full flex-col">
      {/* The drawer's close button sits at the right of this row below `lg`: keep it clear. As tall
          as the header beside it (at least), so the sidebar and the page share one top band, and
          the brand with its environment badge never touches the edge. */}
      <div data-brand-row className="flex min-h-14 items-center gap-2.5 py-1.5 pr-11 pl-4 lg:pr-4">
        <PanelBrand brand={manifest.panel.brand} />
      </div>
      <nav className="flex-1 overflow-y-auto px-3 pb-3">
        <div className="space-y-0.5 pt-1">
          {model.head.map((entry) => <NavLink key={entry.key} entry={entry} onNavigate={close} />)}
        </div>
        {model.groups.map(section)}
        {model.governance && section(model.governance)}
      </nav>
      <div className="border-t p-3">
        <DropdownMenu
          label={t('shell.account')}
          align="start"
          up
          className="block w-full"
          trigger={
            <button type="button" className="flex w-full items-center gap-2.5 rounded-lg p-1.5 text-left hover:bg-muted">
              <ActorAvatar id={actor.id} name={actorName} kind={kindOf(actor.kind)} />
              <span className="min-w-0 flex-1" title={actorTitle(actor.id, actor.kind)}>
                <span className="block truncate text-sm font-medium">{actorName}</span>
                <span className="block truncate text-xs text-muted-foreground">{roles}</span>
                {tenantLine && <span className="block truncate text-xs text-muted-foreground">{tenantLine}</span>}
              </span>
              <ChevronsUpDown className="size-4 text-muted-foreground" />
            </button>
          }
          items={accountItems}
        />
      </div>
    </div>
  )

  // The mobile menu is a modal dialog at the end of <body>: focus moves into it and stays there,
  // Escape closes it, the app behind it is inert, and focus returns to its button.
  const drawer = open && createPortal(
    <div ref={drawerPanel} id={drawerId} role="dialog" aria-modal="true" aria-label={t('shell.navigation')} tabIndex={-1} className="fixed inset-0 z-50 outline-none lg:hidden">
      <div className="absolute inset-0 bg-black/50 animate-[fade-in_120ms_ease-out]" onClick={close} />
      <aside className="relative h-full w-72 max-w-[85vw] border-r bg-sidebar shadow-xl">
        <button type="button" aria-label={t('shell.close_menu')} onClick={close} className="absolute top-3.5 right-2.5 rounded-md p-1 text-muted-foreground hover:bg-muted hover:text-foreground"><X className="size-5" /></button>
        {sidebar}
      </aside>
    </div>,
    document.body,
  )
  const drawerButton = (
    <button type="button" aria-label={t('shell.open_menu')} aria-expanded={open} aria-controls={open ? drawerId : undefined} onClick={() => setOpen(true)} className="-ml-1 rounded-md p-1.5 text-muted-foreground hover:bg-muted lg:hidden">
      <Menu className="size-5" />
    </button>
  )
  const controls = (
    <>
      {/* A shell element's own control goes here (`host.headerSlot()`), never over the page. React
          renders it empty and leaves what an element appends alone. */}
      <span data-backroom-header-slot="" className="contents" />
      {/* Named by its text (visible from `sm`, an icon button on phones); the shortcut is decoration
          (the palette lists it), written the way this platform writes it. */}
      <button
        type="button"
        {...target('search')}
        data-search
        onClick={() => setPalette(true)}
        className="inline-flex size-8 shrink-0 items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground sm:w-auto sm:justify-start sm:gap-2 sm:border sm:bg-surface sm:px-2.5 sm:text-sm"
      >
        <Search aria-hidden="true" className="size-4" /><span className="max-sm:sr-only">{t('shell.search_ellipsis')}</span><kbd aria-hidden="true" className="ml-3 hidden rounded border px-1 font-mono text-[11px] whitespace-nowrap sm:inline">{shortcut}</kbd>
      </button>
      {actor.read_only && <Badge tone="info">{t('shell.read_only')}</Badge>}
      {manifest.assistant && <Assistant limits={manifest.assistant} manifest={manifest} place={place ?? {}} />}
      <RunIndicator count={counts?.runs_active ?? 0} />
      <NoticeBell unread={counts?.notifications_unread ?? 0} />
      {/* On a phone the theme is in the menu's account list: the header keeps room for the brand. */}
      <button type="button" aria-label={t('shell.toggle_theme')} title={t('shell.theme_title', { theme: themeLabel })} onClick={toggleTheme} className="rounded-md p-1.5 text-muted-foreground hover:bg-muted hover:text-foreground max-sm:hidden">
        <ThemeIcon className="size-4" />
      </button>
    </>
  )
  const skipLink = <a href="#main" className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-[60] focus:rounded-md focus:bg-surface focus:px-3 focus:py-1.5 focus:text-sm focus:ring-2 focus:ring-ring">{t('shell.skip_to_content')}</a>
  const mainClass = cn('mx-auto w-full flex-1 px-4 py-6 outline-none sm:px-6', wide ? 'max-w-[96rem]' : 'max-w-7xl')
  const palettePortal = palette && <CommandPalette manifest={manifest} approvals={showApprovals} onClose={() => setPalette(false)} />

  if (topBar) {
    return (
      <div className="flex min-h-screen flex-col">
        <ProgressBar />
        {skipLink}
        <div ref={stack} data-shell-top className="sticky top-0 z-40">
          {actor.impersonated_by && <ImpersonationBanner actor={actor} />}
          <header className="flex h-14 items-center gap-3 border-b bg-sidebar px-4 sm:px-6">
            <div data-top-left className="flex max-w-64 min-w-0 items-center gap-1.5 sm:gap-2 lg:shrink-0">
              {drawerButton}
              <PanelBrand brand={manifest.panel.brand} placement="top" />
            </div>
            <nav aria-label={t('shell.navigation')} className="hidden min-w-0 flex-1 flex-nowrap items-center gap-0.5 overflow-x-auto py-1 [scrollbar-width:thin] lg:flex">
              {[...model.head, ...model.groups, ...(model.governance ? [model.governance] : [])].map((part) =>
                'entries' in part
                  ? part.entries.length === 1
                    ? <TopLink key={part.key} entry={part.entries[0]} />
                    : <TopGroup key={part.key} group={part} />
                  : <TopLink key={part.key} entry={part} />,
              )}
            </nav>
            <div className="ml-auto flex shrink-0 items-center gap-1 sm:gap-2">
              {controls}
              <DropdownMenu
                label={t('shell.account')}
                className="hidden lg:block"
                header={
                  <div data-account-header>
                    <p className="truncate font-medium">{actorName}</p>
                    <p className="truncate text-xs text-muted-foreground">{roles}</p>
                    {tenantLine && <p className="truncate text-xs text-muted-foreground">{tenantLine}</p>}
                  </div>
                }
                trigger={
                  // The avatar's own tooltip gives way to the button's (name, roles, tenant).
                  <button type="button" title={[actorName, roles, tenantLine].filter(Boolean).join('\n')} className="flex rounded-full p-0.5 hover:bg-muted [&_*]:pointer-events-none">
                    <span aria-hidden="true" className="contents"><ActorAvatar id={actor.id} name={actorName} kind={kindOf(actor.kind)} /></span>
                    <span className="sr-only">{actorName}</span>
                  </button>
                }
                items={accountItems}
              />
            </div>
          </header>
        </div>
        {drawer}
        <main id="main" tabIndex={-1} data-wide={wide || undefined} className={mainClass} {...scope('main')}>
          {manifest.panel.has_banner && <ShellBanner />}
          {/* One crumb would only repeat the page's title right below it. */}
          {pageCrumbs.length > 1 && <Breadcrumbs crumbs={pageCrumbs} className="mb-4" />}
          {children}
        </main>
        {palettePortal}
      </div>
    )
  }

  return (
    <div className="flex min-h-screen">
      <ProgressBar />
      {skipLink}
      <aside className="sticky top-0 hidden h-screen w-64 shrink-0 border-r bg-sidebar lg:block">{sidebar}</aside>
      {drawer}
      <div className="flex min-w-0 flex-1 flex-col">
        <div ref={stack} data-shell-top className="sticky top-0 z-40">
          {actor.impersonated_by && <ImpersonationBanner actor={actor} />}
          <header data-page-header className="flex h-14 items-center gap-3 border-b bg-background/80 px-4 backdrop-blur sm:px-6">
            {drawerButton}
            <Breadcrumbs crumbs={crumbs} />
            <div className="ml-auto flex shrink-0 items-center gap-1 sm:gap-2">{controls}</div>
          </header>
        </div>
        <main id="main" tabIndex={-1} data-wide={wide || undefined} className={mainClass} {...scope('main')}>
          {manifest.panel.has_banner && <ShellBanner />}
          {children}
        </main>
      </div>
      {palettePortal}
    </div>
  )
}

/** The trail to this page; in the sidebar layout's header, or at the top of the top bar's `<main>`. */
function Breadcrumbs({ crumbs, className }: { crumbs: Trail; className?: string }) {
  return (
    <nav aria-label={t('shell.breadcrumb')} className={cn('flex min-w-0 items-center gap-1.5 text-sm', className)}>
      {crumbs.map((crumb, index) => (
        // The section crumb keeps its width (up to 10rem), so a crumb that appears or changes on
        // its right (record → Edit) moves no crumb's start: only the truncating ones narrow.
        // On a phone only the page itself fits: the crumbs before it step aside (the drawer and
        // the browser's Back lead there), so the page's name is never cut to a letter.
        <span key={index} className={cn('flex min-w-0 items-center gap-1.5', index === 0 && crumbs.length > 1 && 'max-w-40 shrink-0', index < crumbs.length - 1 && 'max-sm:hidden')}>
          {index > 0 && <ChevronRight className="size-3.5 shrink-0 text-muted-foreground/60 max-sm:hidden" />}
          {crumb.to && index < crumbs.length - 1 ? (
            <Link to={crumb.to} className="truncate text-muted-foreground hover:text-foreground">{crumb.label}</Link>
          ) : (
            <span className="truncate font-medium">{crumb.label}</span>
          )}
        </span>
      ))}
    </nav>
  )
}

/** A top-bar entry's classes; inset rings stay inside the scrolling row. */
const topItem = 'flex shrink-0 items-center gap-1.5 rounded-md px-2.5 py-1.5 text-sm font-medium whitespace-nowrap text-muted-foreground outline-none transition-colors hover:bg-muted hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset'
const topActive = 'bg-surface text-foreground shadow-xs ring-1 ring-border'

/** Dashboard, Approvals, or a group of one, as a link in the bar. */
function TopLink({ entry }: { entry: NavEntry }) {
  const { item, label, active, badge } = entry
  const Anchor = (item ? 'a' : Link) as ComponentType<ComponentProps<'a'> & { to?: string }>
  const newTab = item ? opensInNewTab(item) : false
  return (
    <Anchor
      {...(item ? { href: item.href, ...(newTab && { target: '_blank', rel: 'noopener noreferrer' }) } : { to: entry.to ?? '' })}
      aria-current={active ? 'page' : undefined}
      className={cn(topItem, active && topActive)}
      {...target(landmarkOf(entry.key))}
    >
      {label}
      {newTab && <ExternalLink aria-label={t('shell.opens_in_new_tab')} className="size-3.5 shrink-0 text-muted-foreground/60" />}
      {badge ? (
        <span aria-label={badge.label} data-tone={badge.tone} className={cn('inline-block min-w-[3ch] rounded-full px-1.5 text-center text-[11px] font-semibold tabular-nums', badgeToneClass(badge.tone))}>
          {badge.text}
        </span>
      ) : null}
    </Anchor>
  )
}

/** Badge tones from the most severe; no tone draws (and ranks) as warning. */
const SEVERITY = ['critical', 'warning', 'info', 'positive']
const severity = (tone: string | undefined) => {
  const rank = SEVERITY.indexOf(tone || 'warning')
  return rank < 0 ? SEVERITY.length : rank
}
const DOTS: Record<string, string> = { critical: 'bg-critical', warning: 'bg-warning', info: 'bg-info', positive: 'bg-positive' }

/** A group of two or more entries, as a menu; a dot in its most severe badge's tone. */
function TopGroup({ group }: { group: NavGroup }) {
  const active = group.entries.some((entry) => entry.active)
  const badged = group.entries.filter((entry) => entry.badge)
  const worst = badged.map((entry) => entry.badge?.tone).sort((a, b) => severity(a) - severity(b))[0]
  const tone = badged.length ? SEVERITY[severity(worst)] ?? 'neutral' : null
  return (
    <DropdownMenu
      label={group.title}
      align="start"
      className="shrink-0"
      trigger={
        <button type="button" data-active={active || undefined} className={cn(topItem, active && topActive)} {...target(landmarkOf(group.key))}>
          {group.title}
          {tone && <span aria-hidden="true" data-dot={tone} className={cn('size-2 shrink-0 rounded-full', DOTS[tone] ?? 'bg-muted-foreground')} />}
          {badged.length > 0 && <>{' '}<span className="sr-only">{t('shell.group_badges', { count: badged.length })}</span></>}
          <ChevronDown className="size-3.5 shrink-0 opacity-70" />
        </button>
      }
      items={group.entries.map((entry): MenuItem => {
        const Icon = entry.icon
        return {
          label: entry.label,
          icon: <Icon />,
          ...(entry.item ? { href: entry.item.href, newTab: opensInNewTab(entry.item) } : { spa: entry.to }),
          badge: entry.badge,
          active: entry.active,
          target: landmarkOf(entry.key),
        }
      })}
    />
  )
}

/** A page's title row; `compact` is the denser 20 px title that record pages and forms use. */
export function PageHeader({ title, description, actions, meta, compact }: { title: ReactNode; description?: ReactNode; actions?: ReactNode; meta?: ReactNode; compact?: boolean }) {
  return (
    <div className={compact ? 'mb-4 flex flex-wrap items-start justify-between gap-3' : 'mb-6 flex flex-wrap items-start justify-between gap-4'}>
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-2.5">
          <h1 className="text-xl/7 font-semibold tracking-tight">{title}</h1>
          {meta}
        </div>
        {description && <p className="mt-1 text-sm text-muted-foreground">{description}</p>}
      </div>
      {actions && <div className="flex flex-wrap items-center gap-2">{actions}</div>}
    </div>
  )
}
