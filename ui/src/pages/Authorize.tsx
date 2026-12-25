import { Laptop, ShieldAlert, ShieldCheck } from 'lucide-react'
import { type FormEvent, useEffect, useState } from 'react'
import { bootstrap, oauthAuthorize } from '../api/client'
import type { AccessMode, OAuthConsent } from '../api/types'
import { Alert, Badge, Button, Card, Input, Select, Spinner } from '../components/ui'
import { appText, serverText, t } from '../i18n'
import { Link } from '../router'

/** What `GET /oauth/authorize` describes. */
type Request = OAuthConsent

type State =
  | { kind: 'loading' }
  | { kind: 'leaving' }
  /** `400`: the app or its redirect isn't known here; nothing to go back to. */
  | { kind: 'invalid'; message: string }
  /** `403`: the person may not connect apps; Cancel goes back to the app (not a token mismatch's `403`). */
  | { kind: 'refused'; message: string; cancel: string | null }
  | { kind: 'ask'; request: Request }

const DAY = 86_400
// The longest connection name the server takes, in Unicode characters as it counts them.
const NAME_LIMIT = 100
const fitName = (name: string) => Array.from(name).slice(0, NAME_LIMIT).join('')
const EXPIRIES = [1, 7, 30, 90, 365].map((days) => days * DAY)

/** The server's error text in the active language (a `422`'s first field message), or a generic one. */
function messageOf(payload: any): string {
  const error = payload?.error
  if (typeof error?.message !== 'string') return t('oauth.failed')
  for (const [field, messages] of Object.entries((error.fields ?? {}) as Record<string, string[]>)) {
    const keyed = error.field_keys?.[field]?.[0]
    if (messages[0]) return serverText(messages[0], keyed?.key, keyed?.params)
  }
  return serverText(error.message, error.key, error.params)
}

/** Follows a redirect the server built (never one made from this page's own query). */
function leave(to: string) {
  window.location.assign(to)
}

function modeLabel(mode: AccessMode): string {
  const labels: Record<AccessMode, () => string> = {
    read_only: () => t('token.mode.read_only'), standard: () => t('token.mode.standard'), full: () => t('token.mode.full'),
  }
  return labels[mode]?.() ?? mode
}

function modeHelp(mode: AccessMode): string {
  const help: Record<AccessMode, () => string> = {
    read_only: () => t('token.mode_help.read_only'), standard: () => t('token.mode_help.standard'), full: () => t('token.mode_help.full'),
  }
  return help[mode]?.() ?? ''
}

function expiryLabel(seconds: number, max: number): string {
  if (seconds === max && !EXPIRIES.includes(seconds)) {
    // A maximum that isn't whole days shows in hours, so the label never understates it.
    if (seconds % 3600 !== 0) return t('oauth.expiry_max_minutes', { count: Math.floor(seconds / 60) })
    if (seconds % DAY !== 0) return t('oauth.expiry_max_hours', { count: seconds / 3600 })
    return t('oauth.expiry_max', { count: seconds / DAY })
  }
  return t('oauth.expiry_days', { count: Math.round(seconds / DAY) })
}

/** The consent page, on its own without the panel's chrome. */
export function Authorize({ onNotFound }: { onNotFound?: () => void } = {}) {
  const search = window.location.search
  const [state, setState] = useState<State>({ kind: 'loading' })
  const [mode, setMode] = useState<AccessMode>('read_only')
  const [ttl, setTtl] = useState(0)
  const [name, setName] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  /**
   * Applies an answer: a redirect to follow, a refusal, or the request to show. A token mismatch
   * (`expired`) is no refusal: its reload message shows inline, the choice kept.
   */
  const answer = (status: number, payload: any, expired = false): void => {
    if (status === 200 && typeof payload?.redirect === 'string') {
      setState({ kind: 'leaving' })
      return leave(payload.redirect)
    }
    if (status === 200 && payload?.client) {
      const request = payload as Request
      setMode(request.requested_mode)
      setTtl(request.default_ttl_seconds)
      // The built-in client can't prove which program asked, so it gets a neutral name in the
      // viewer's language, never a product's. Cut to what the server accepts, so a long
      // translation can't fail a submission that keeps the default.
      setName(fitName(request.client.kind === 'cli' ? t('oauth.cli') : request.client.name))
      return setState({ kind: 'ask', request })
    }
    if (status === 400) return setState({ kind: 'invalid', message: messageOf(payload) })
    if (status === 403 && !expired) return setState({ kind: 'refused', message: messageOf(payload), cancel: typeof payload?.cancel_redirect === 'string' ? payload.cancel_redirect : null })
    setError(messageOf(payload))
  }

  useEffect(() => {
    document.title = t('oauth.title', { brand: appText(bootstrap.brand) })
    oauthAuthorize('GET', search).then(
      ({ status, payload, expired }) => {
        if (status === 404 && onNotFound) return onNotFound()
        answer(status, payload, expired)
        if (status !== 200 && status !== 400 && (status !== 403 || expired)) setState({ kind: 'invalid', message: messageOf(payload) })
      },
      () => setState({ kind: 'invalid', message: t('oauth.failed') }),
    )
    // The query is the page's for its whole life.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const decide = async (decision: 'allow' | 'deny') => {
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      const body = decision === 'deny' ? { decision } : { decision, access_mode: mode, ttl_seconds: ttl, name: name.trim() || undefined }
      const { status, payload, expired } = await oauthAuthorize('POST', search, body)
      answer(status, payload, expired)
    } catch {
      setError(t('oauth.failed'))
    } finally {
      setBusy(false)
    }
  }

  const submit = (event: FormEvent) => {
    event.preventDefault()
    void decide('allow')
  }

  return (
    <main className="flex min-h-screen items-center justify-center bg-background p-4 sm:p-6">
      <Card className="w-full max-w-lg p-6">
        <div className="mb-5 flex items-center gap-3">
          {bootstrap.logo && <img src={bootstrap.logo} alt="" className="size-8 rounded-md object-contain" />}
          <span className="text-lg font-semibold">{appText(bootstrap.brand)}</span>
        </div>
        {(state.kind === 'loading' || state.kind === 'leaving') && (
          <div className="flex justify-center py-10" role="status" aria-label={state.kind === 'leaving' ? t('oauth.returning') : t('oauth.loading')}>
            <Spinner />
          </div>
        )}
        {state.kind === 'invalid' && (
          <div className="space-y-4">
            <h1 className="text-xl font-semibold">{t('oauth.invalid_title')}</h1>
            <Alert tone="critical">{state.message}</Alert>
          </div>
        )}
        {state.kind === 'refused' && (
          <div className="space-y-4">
            <h1 className="text-xl font-semibold">{t('oauth.refused_title')}</h1>
            <Alert tone="critical">{state.message}</Alert>
            {state.cancel && (
              <div className="flex justify-end">
                <Button variant="outline" onClick={() => leave(state.cancel!)}>{t('shell.cancel')}</Button>
              </div>
            )}
          </div>
        )}
        {state.kind === 'ask' && <Ask request={state.request} mode={mode} setMode={setMode} ttl={ttl} setTtl={setTtl} name={name} setName={setName} busy={busy} error={error} onSubmit={submit} onDeny={() => void decide('deny')} />}
      </Card>
    </main>
  )
}

function Ask({ request, mode, setMode, ttl, setTtl, name, setName, busy, error, onSubmit, onDeny }: {
  request: Request
  mode: AccessMode
  setMode: (mode: AccessMode) => void
  ttl: number
  setTtl: (ttl: number) => void
  name: string
  setName: (name: string) => void
  busy: boolean
  error: string | null
  onSubmit: (event: FormEvent) => void
  onDeny: () => void
}) {
  const atLimit = request.active_count >= request.max_per_user
  const expiries = [...EXPIRIES.filter((seconds) => seconds <= request.max_ttl_seconds)]
  if (!expiries.includes(request.max_ttl_seconds)) expiries.push(request.max_ttl_seconds)
  return (
    <form onSubmit={onSubmit} className="space-y-5">
      <div className="space-y-2">
        <h1 className="text-xl font-semibold text-balance">
          {request.client.kind === 'cli' ? t('oauth.wants_cli', { brand: appText(request.brand) }) : t('oauth.wants', { client: request.client.name, brand: appText(request.brand) })}
        </h1>
        <div className="flex flex-wrap gap-2">
          {request.client.kind === 'registered' && <Badge tone="warning"><ShieldAlert className="size-3" aria-hidden="true" />{t('oauth.unverified')}</Badge>}
          {request.loopback && <Badge tone="info"><Laptop className="size-3" aria-hidden="true" />{t('oauth.on_this_computer')}</Badge>}
        </div>
        <p className="text-sm text-muted-foreground">
          {t('oauth.answers_to', { host: request.redirect_host })}{' '}
          {request.resource_kind === 'mcp' ? t('oauth.reaches_mcp_long') : t('oauth.reaches_api_long')}
        </p>
      </div>
      {atLimit && (
        <Alert tone="warning" title={t('oauth.limit_title')}>
          {t('oauth.limit', { count: request.max_per_user })}{' '}
          <Link to="/tokens" className="font-medium underline">{t('oauth.manage')}</Link>
        </Alert>
      )}
      {error && <Alert tone="critical">{error}</Alert>}
      <div className="space-y-1.5">
        <label htmlFor="oauth-mode" className="block text-sm font-medium">{t('token.mode')}</label>
        <Select id="oauth-mode" aria-describedby="oauth-mode-help" value={mode} onChange={(event) => setMode(event.target.value as AccessMode)}>
          {request.modes.map((option) => <option key={option} value={option}>{modeLabel(option)}</option>)}
        </Select>
        <p id="oauth-mode-help" className="text-xs text-muted-foreground">{modeHelp(mode)}</p>
      </div>
      <div className="space-y-1.5">
        <label htmlFor="oauth-expiry" className="block text-sm font-medium">{t('oauth.expiry')}</label>
        <Select id="oauth-expiry" value={String(ttl)} onChange={(event) => setTtl(Number(event.target.value))}>
          {expiries.map((seconds) => <option key={seconds} value={seconds}>{expiryLabel(seconds, request.max_ttl_seconds)}</option>)}
        </Select>
      </div>
      <div className="space-y-1.5">
        <label htmlFor="oauth-name" className="block text-sm font-medium">{t('oauth.name')}</label>
        <Input id="oauth-name" aria-describedby="oauth-name-help" maxLength={NAME_LIMIT} value={name} onChange={(event) => setName(event.target.value)} />
        <p id="oauth-name-help" className="text-xs text-muted-foreground">{t('oauth.name_help')}</p>
      </div>
      <div className="flex flex-col-reverse gap-2 border-t pt-4 sm:flex-row sm:justify-end">
        <Button type="button" variant="outline" disabled={busy} onClick={onDeny}>{t('oauth.deny')}</Button>
        <Button type="submit" disabled={busy || atLimit}><ShieldCheck aria-hidden="true" />{t('oauth.allow')}</Button>
      </div>
    </form>
  )
}
