import { AlertTriangle, LogIn, SearchX } from 'lucide-react'
import type { ShellRoute } from './extensions/abi'
import { type ComponentType, StrictMode, useEffect, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { ApiError, bootstrap, forgetSchema, loadManifest, panelKey, reloadPage, resetIdentity, sessionHasEnded, SIGNED_OUT, watchIdentity, exactJson, ExactInteger } from './api/client'
import { apiPath, canonicalPath, ROUTES, spaPath } from './api/paths'
import { shortKey, useRecordTitle } from './lib/crumbs'
import { ErrorBoundary } from './components/ErrorBoundary'
import type { Manifest } from './api/types'
import { ConfirmProvider, ToastProvider } from './components/feedback'
import { Shell } from './components/Shell'
import { Alert, Button, Card, EmptyState, ReadOnlySession, Spinner } from './components/ui'
import { applyBranding } from './lib/brand'
import { initTheme } from './lib/theme'
import { readJson } from './api/exact'
import { display, dashboardTitle, hasTokensPage, homePath } from './lib/utils'
import { applyChartSlots } from './lib/brand'
import { revoke, setManifestReloader, setSession } from './lib/data'
import { FormDay, ResourcesContext } from './lib/resources'
import { PeekHost } from './components/RecordPeek'
import { ExtensionModals } from './extensions/ExtensionModals'
import { ShellElements } from './extensions/shell'
import { preloadApprovals, preloadAudit } from './pages/routes'
import { approvals, audit } from './pages/lazy'
import { Dashboard, preloadDashboard } from './pages/Dashboard'
import { pageIdentities, pageOf, PageView, preloadPage } from './pages/Page'
import { labelRem, preloadList, ResourceIndex } from './pages/ResourceIndex'
import { preloadRecord, ResourceDetail, ResourceForm } from './pages/ResourceRecord'
import { preloadTokens, Tokens } from './pages/Tokens'
import { Authorize } from './pages/Authorize'
import { preloadRuns, Runs } from './pages/Runs'
import { preloadRun, Run } from './pages/Run'
import { match, navigate, type Preload, preloadFirstScreen, setIntentPreloader, setPreloader, useLocation, usePendingLocation, usePendingQuery } from './router'
import { activeLocale, appText, formatters, loadCatalog, serverClauses, serverText, setCatalog, setLocales, t } from './i18n'
import { translateManifest } from './i18n/manifest'
import './app.css'
import { averageScope, formatValue } from './components/charts/format'
import { fitTabs } from './components/ViewTabs'
import { nextSort, plotData, sortRows } from './components/cards/table'
import { oneClick } from './components/ActionModal'
import { packBoard } from './components/Board'
import { linkMatch } from './lib/nav'
import { columnGrowth } from './lib/columns'
import { loadAllParts, part, splitComponent } from './lib/split'
import { chartWarmups } from './components/charts/LazyChart'
import { arrange, panelColumns, rowThreshold, spanClass } from './forms/Layout'
import { pageList } from './components/Pager'
import { Announcer } from './lib/announce'

/** The screens loaded on demand (`pages/lazy.tsx`). */
const Approvals = approvals.Component
const Audit = audit.Component

/** A crumb; `record` marks the one that names a record, labelled by its title once known. */
type Crumb = { label: string; to?: string; record?: true }

/** The route preloads: each starts its route's first requests and returns its gate. */
function preloads(manifest: Manifest, navigation = true): Preload {
  return (path, search, navigationId) => {
    if (path === '/') return preloadDashboard(manifest, search, navigationId)
    if (match('/approvals', path) || match('/approvals/:id', path)) return preloadApprovals(search, navigationId)
    if (match('/audit', path)) return preloadAudit(search, navigationId)
    if (match('/tokens', path) && hasTokensPage(manifest)) return preloadTokens(navigationId)
    if (match('/runs', path)) return preloadRuns(search, navigationId)
    let run: Record<string, string> | null
    if ((run = match('/runs/:id', path))) return preloadRun(run.id, navigationId)
    // A page's boards and sections.
    if ((run = match('/pages/:id', path))) return preloadPage(manifest, run.id, search, navigationId, { navigation })
    // A list's gate is its rows (the query builder, `fields=` and `count=false`, so the preload and
    // the page share one request); a record's is the record with `with=pending`. Home links carry
    // a query string (`?view=…`): the list request follows it.
    let params: Record<string, string> | null
    if ((params = match(ROUTES.list, path))) {
      const resource = manifest.resources.find((candidate) => candidate.slug === params!.slug)
      return resource ? preloadList(resource, search, manifest.actor.id, navigationId, { navigation }) : null
    }
    if ((params = match(ROUTES.record, path))) {
      const resource = manifest.resources.find((candidate) => candidate.slug === params!.slug)
      return resource ? preloadRecord(resource, params.id, navigationId, search, manifest.actor.id, { navigation }) : null
    }
    return null
  }
}

/** The hover-intent preloads: only the GET-only routes (a list, a record, a page). */
function intentPreloads(manifest: Manifest): Preload {
  // A hover is no navigation: it reads, but loads no screen's module.
  const all = preloads(manifest, false)
  return (path, search, navigationId) => (match('/pages/:id', path) || match(ROUTES.list, path) || match(ROUTES.record, path) ? all(path, search, navigationId) : null)
}

/** The identities the manifest's boards and sections hold: the dashboard's items, and each page's items and record sections. */
const heldIdentities = (manifest: Manifest | null) =>
  new Set([
    ...(manifest?.dashboard?.items ?? []).filter((item) => item.kind !== 'governance').map((item) => (item.id.startsWith('metric:') ? item.id : `item:${item.id}`)),
    ...(manifest ? pageIdentities(manifest) : []),
  ])

/** The first `/schema` load: started before the catalog settles, awaited with it. */
type Initial = { manifest: Manifest } | { error: ApiError | Error }

/** The error the sign-in screen shows once the session has ended. */
const sessionEndedError = () => new ApiError(401, { code: 'unauthenticated', message: t('shell.session_ended_message') })

function App({ initial }: { initial: Initial }) {
  const [manifest, setManifest] = useState<Manifest | null>('manifest' in initial ? initial.manifest : null)
  // A session that ended before the app mounted (the first screen's reads start earlier) shows the
  // sign-in screen from the first frame: no page mounts to ask for anything more.
  const [error, setError] = useState<ApiError | Error | null>(() => (sessionHasEnded() ? sessionEndedError() : 'error' in initial ? initial.error : null))
  const path = useLocation()
  const pendingPath = usePendingLocation()
  const pendingSearch = usePendingQuery()
  // The record the pending path shows (its view's slug and key), for its crumb's title.
  const shown = match(ROUTES.edit, pendingPath) ?? match(ROUTES.record, pendingPath)
  const recordTitle = useRecordTitle(shown?.slug, shown?.id)
  // And the record the page on screen shows, for the trail drawn inside the page (the top bar's).
  const onScreen = match(ROUTES.edit, path) ?? match(ROUTES.record, path)
  const onScreenTitle = useRecordTitle(onScreen?.slug, onScreen?.id)
  // With OAuth off, `/authorize` is the panel's not-found page.
  const [noConsent, setNoConsent] = useState(false)

  useEffect(() => {
    const signedOut = () => {
      // Nothing read under the ended session stays in this tab's storage.
      forgetSchema()
      setError(sessionEndedError())
    }
    window.addEventListener(SIGNED_OUT, signedOut)
    // An end announced between the first render and this listener.
    if (sessionHasEnded()) signedOut()
    return () => window.removeEventListener(SIGNED_OUT, signedOut)
  }, [])

  // A revocation revalidates the manifest through its ETag; an item it drops is revoked too.
  const current = useRef<Manifest | null>(null)
  current.current = manifest
  useEffect(() => {
    let reloading = false
    setManifestReloader(() => {
      if (reloading) return
      reloading = true
      loadManifest().then(
        (next) => {
          // `/schema` answers for whoever the session is now: another identity resets.
          if (bootstrap.identity && next.identity && next.identity !== bootstrap.identity) {
            resetIdentity()
            return
          }
          const kept = heldIdentities(next)
          const dropped = [...heldIdentities(current.current)].filter((identity) => !kept.has(identity))
          current.current = next
          // These revocations come from this revalidation: they don't ask for another one.
          for (const identity of dropped) revoke(identity, { revalidate: false })
          reloading = false
          setManifest(next)
        },
        () => {
          reloading = false
        },
      )
    })
    return () => setManifestReloader(null)
  }, [])

  useEffect(() => {
    setPreloader(manifest ? preloads(manifest) : null)
    setIntentPreloader(manifest ? intentPreloads(manifest) : null)
  }, [manifest])

  if (error) {
    const signedOut = error instanceof ApiError && error.status === 401
    const stale = error instanceof ApiError && error.body.code === 'page_expired'
    return (
      <main className="flex min-h-screen items-center justify-center p-6">
        <Card className="w-full max-w-md p-6">
          {signedOut ? (
            <EmptyState
              icon={<LogIn />}
              title={t('shell.session_ended')}
              description={t('shell.sign_in_again')}
              action={<Button onClick={() => window.location.reload()}>{t('shell.sign_in')}</Button>}
            />
          ) : stale ? (
            <EmptyState icon={<AlertTriangle />} title={error.message} action={<Button onClick={() => reloadPage()}>{t('shell.reload')}</Button>} />
          ) : (
            <Alert tone="critical" title={t('shell.load_failed')}>{error.message}</Alert>
          )}
        </Card>
      </main>
    )
  }
  // The consent page stands alone, without the panel's chrome or its manifest.
  if (path === '/authorize' && !noConsent) return <Authorize onNotFound={() => setNoConsent(true)} />
  if (!manifest) {
    return (
      <main className="flex min-h-screen items-center justify-center" role="status" aria-label={bootstrap.loadingLabel ?? t('shell.loading', { brand: appText(bootstrap.brand) })}>
        <Spinner />
      </main>
    )
  }

  // The page renders the committed location; the sidebar and breadcrumbs follow the URL at once.
  const { page, v, crumbs: shownTrail } = route(path, manifest)
  const pending = route(pendingPath, manifest)
  const crumbs = pending.crumbs.map((crumb) => (crumb.record && recordTitle ? { ...crumb, label: recordTitle } : crumb))
  const pageCrumbs = shownTrail.map((crumb) => (crumb.record && onScreenTitle ? { ...crumb, label: onScreenTitle } : crumb))
  const shownPage = match('/pages/:id', path)
  const wide = path === '/' ? (manifest.dashboard?.columns ?? 4) > 4 : (shownPage ? pageOf(manifest, shownPage.id)?.columns ?? 4 : 4) > 4
  return (
    <FormDay.Provider value={manifest.today}><ResourcesContext.Provider value={manifest.resources}>
      <ReadOnlySession.Provider value={Boolean(manifest.actor.impersonation?.read_only)}>
      {/* First: its layout effect hands host calls the manifest before any element connects. */}
      <ExtensionModals manifest={manifest} />
      <Shell manifest={manifest} path={pendingPath} search={pendingSearch} crumbs={crumbs} pageCrumbs={pageCrumbs} wide={wide} place={{ resource: v[1], record: v[2] }}>
        {page}
      </Shell>
      <PeekHost />
      {/* After ExtensionModals, inside #root (inert with the page under a dialog). */}
      <ShellElements manifest={manifest} path={path} v={v} />
      </ReadOnlySession.Provider>
    </ResourcesContext.Provider></FormDay.Provider>
  )
}

/** What a path shows, for the shell elements' `route`: `[view, resource, recordId, pageId]`. */
export type View = [view: ShellRoute['view'], resource?: string | null, recordId?: string | null, pageId?: string | null]

type Routed = { page: React.ReactNode; crumbs: Crumb[]; v: View }

function notFound(): Routed {
  return {
    page: (
      <Card>
        <EmptyState icon={<SearchX />} title={t('shell.not_found')} description={t('shell.not_found_help')} action={<Button variant="outline" onClick={() => navigate('/')}>{t('shell.go_to_dashboard')}</Button>} />
      </Card>
    ),
    crumbs: [{ label: t('shell.not_found_crumb') }],
    v: ['not_found'],
  }
}

/** The page and crumbs for `path`, and its view (one matching for both). */
function route(path: string, manifest: Manifest): Routed {
  const resource = (slug: string) => manifest.resources.find((candidate) => candidate.slug === slug)
  let params: Record<string, string> | null
  if (path === '/') return { page: <Dashboard manifest={manifest} />, crumbs: [{ label: dashboardTitle(manifest) }], v: ['dashboard'] }
  if (match('/approvals', path)) return { page: <Approvals manifest={manifest} />, crumbs: [{ label: t('shell.approvals') }], v: ['approvals'] }
  if (match('/approvals/:id', path)) return { page: <Approvals manifest={manifest} />, crumbs: [{ label: t('shell.approvals'), to: '/approvals' }, { label: t('shell.request') }], v: ['approvals'] }
  if (match('/audit', path)) return { page: <Audit manifest={manifest} />, crumbs: [{ label: t('shell.audit_log') }], v: ['audit'] }
  if (match('/tokens', path)) return hasTokensPage(manifest) ? { page: <Tokens manifest={manifest} />, crumbs: [{ label: t('shell.tokens') }], v: ['tokens'] } : notFound()
  if (match('/runs', path)) return { page: <Runs manifest={manifest} />, crumbs: [{ label: t('shell.runs') }], v: ['runs'] }
  if ((params = match('/runs/:id', path))) return { page: <Run key={params.id} manifest={manifest} id={params.id} />, crumbs: [{ label: t('shell.runs'), to: '/runs' }, { label: t('shell.run') }], v: ['run'] }
  // An id the manifest doesn't list is the not-found page.
  if ((params = match('/pages/:id', path))) {
    const found = pageOf(manifest, params.id)
    return found ? { page: <PageView key={found.id} manifest={manifest} page={found} />, crumbs: [{ label: appText(found.title) }], v: ['page', , , found.id] } : notFound()
  }
  if ((params = match(ROUTES.list, path))) {
    const found = resource(params.slug)
    if (!found) return notFound()
    return { page: <ResourceIndex key={found.slug} resource={found} resources={manifest.resources} actorId={manifest.actor.id} impersonating={Boolean(manifest.actor.impersonated_by)} readOnlySession={Boolean(manifest.actor.impersonation?.read_only)} />, crumbs: [{ label: appText(found.plural_label) }], v: ['list', found.slug] }
  }
  if ((params = match(ROUTES.create, path))) {
    const found = resource(params.slug)
    if (!found) return notFound()
    return {
      page: <ResourceForm key={`${found.slug}:new`} manifest={manifest} resource={found} id={null} />,
      crumbs: [{ label: appText(found.plural_label), to: homePath(found) }, { label: t('shell.new') }],
      v: ['create', found.slug],
    }
  }
  if ((params = match(ROUTES.edit, path))) {
    const found = resource(params.slug)
    if (!found) return notFound()
    return {
      page: <ResourceForm key={`${found.slug}:${params.id}:edit`} manifest={manifest} resource={found} id={params.id} />,
      crumbs: [
        { label: appText(found.plural_label), to: homePath(found) },
        { label: shortKey(params.id), to: spaPath.record(found.slug, params.id), record: true },
        { label: t('shell.edit') },
      ],
      v: ['edit', found.slug, params.id],
    }
  }
  if ((params = match(ROUTES.record, path))) {
    const found = resource(params.slug)
    if (!found) return notFound()
    return {
      page: <ResourceDetail key={`${found.slug}:${params.id}`} manifest={manifest} resource={found} id={params.id} readOnlySession={Boolean(manifest.actor.impersonation?.read_only)} />,
      crumbs: [{ label: appText(found.plural_label), to: homePath(found) }, { label: shortKey(params.id), record: true }],
      v: ['record', found.slug, params.id],
    }
  }
  return notFound()
}

// The cache identity starts with the session (a different session never reads this tab's cache).
setSession(bootstrap.session_key)
initTheme()
applyBranding(bootstrap)
applyChartSlots(bootstrap)
setLocales(bootstrap.locales)

/**
 * The first render waits for both `/schema` and the catalog (bounded at 1,500 ms), so
 * nothing paints in English first; until then the shell's text-free spinner shows.
 */
/** Set while the page reloads after `/schema` named another identity than the bootstrap. */
const IDENTITY_RETRY = panelKey('identity-retry')

/**
 * Whether `/schema` was built for the identity the page was rendered for. A mismatch
 * resets and reloads once (`false`); a second one in a row shows the error page instead of looping.
 */
function sameIdentity(manifest: Manifest): true | false | 'error' {
  const retried = (() => {
    try {
      return sessionStorage.getItem(IDENTITY_RETRY) === '1'
    } catch {
      return false
    }
  })()
  // `false` when storage refused: then a mismatch shows the error page at once (no loop).
  const remember = (on: boolean) => {
    try {
      if (on) sessionStorage.setItem(IDENTITY_RETRY, '1')
      else sessionStorage.removeItem(IDENTITY_RETRY)
      return true
    } catch {
      return false
    }
  }
  if (!bootstrap.identity || !manifest.identity || manifest.identity === bootstrap.identity) {
    remember(false)
    return true
  }
  if (retried) {
    remember(false)
    return 'error'
  }
  if (!remember(true)) return 'error'
  resetIdentity()
  return false
}

async function start() {
  watchIdentity()
  const english = loadManifest({ english: true })
  // Settled now, so a failed load isn't an unhandled rejection while the catalog loads.
  english.catch(() => undefined)
  setCatalog(await loadCatalog(bootstrap.catalogUrl))
  document.documentElement.lang = activeLocale()
  let first: Initial = await english.then(
    (manifest) => ({ manifest: translateManifest(manifest) }),
    // An error built before the catalog settled holds English: word it again in the active language.
    (error: ApiError | Error) => ({ error: error instanceof ApiError ? Object.assign(new ApiError(error.status, error.sent, error.payload), { deniedLive: error.deniedLive }) : error }),
  )
  if ('manifest' in first) {
    const same = sameIdentity(first.manifest)
    if (same === false) return
    if (same === 'error') first = { error: new Error(t('impersonation.ui.identity_mismatch')) }
    // The first screen's reads start now, before React renders: the page adopts them as it mounts.
    else preloadFirstScreen(preloads(first.manifest))
  }
  document.title = appText(bootstrap.brand)
  const root = createRoot(document.getElementById('root')!)
  // The jsdom tests unmount each app when they are done with it (the test build only).
  if (__BACKROOM_TEST__) (window as unknown as { __backroomUnmount?: () => void }).__backroomUnmount = () => root.unmount()
  // The jsdom tests call the i18n core directly (the test build only).
  if (__BACKROOM_TEST__) {
    // The test build is one file: its split parts load at once, so no screen waits on its code.
    await loadAllParts()
    const { clampTip, flipColumn, rightDomain } = await import('./components/charts/ChartView')
    Object.assign(window, { __backroomPresentation: { formatValue, sortRows, nextSort, plotData, oneClick, packBoard, pageList, columnGrowth, linkMatch, labelRem, flipColumn, panelColumns, spanClass, arrange, rowThreshold, clampTip, rightDomain, averageScope, fitTabs } })
  }
  if (__BACKROOM_TEST__) Object.assign(window, { __backroomPaths: { apiPath, spaPath, canonicalPath, navigate } })
  // The split parts' loader, and a way to render a split component in a fresh root under the
  // app's error boundary (the test build only).
  if (__BACKROOM_TEST__) {
    const render = (element: HTMLElement, Component: ComponentType<object>) => {
      const own = createRoot(element)
      own.render(
        <StrictMode>
          <ErrorBoundary>
            <Component />
          </ErrorBoundary>
        </StrictMode>,
      )
      return () => own.unmount()
    }
    Object.assign(window, { __backroomSplit: { part, splitComponent, render, chartWarmups } })
  }
  if (__BACKROOM_TEST__) Object.assign(window, { __backroomJson: { exactJson, ExactInteger, readJson, display } })
  if (__BACKROOM_TEST__) Object.assign(window, { __backroomI18n: { t, appText, serverText, serverClauses, setCatalog, activeLocale, formatters, translateManifest, loadCatalog } })
  root.render(
    <StrictMode>
      <ToastProvider>
        <ConfirmProvider>
          <Announcer />
          <ErrorBoundary>
            <App initial={first} />
          </ErrorBoundary>
        </ConfirmProvider>
      </ToastProvider>
    </StrictMode>,
  )
}
void start()
