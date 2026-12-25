import { KeyRound, Plus } from 'lucide-react'
import { type FormEvent, useEffect, useState } from 'react'
import { api } from '../api/client'
import type { AccessMode, ActorNames, Manifest, TokenRecord } from '../api/types'
import { useConfirm, useToast } from '../components/feedback'
import { ActorChip, nameOf } from '../components/ActorChip'
import { newKey, type Reveal, useSecret } from '../components/SecretReveal'
import { PageHeader } from '../components/Shell'
import { Alert, Badge, Button, Card, Checkbox, Dialog, EmptyState, Input, ListError, Select, Skeleton, StaleStatus } from '../components/ui'
import { cacheIdentity, gate, rememberRowCount, rowCount, startWrite, useData, writeLanded } from '../lib/data'
import { tokensKey } from '../lib/keys'
import { formatDateTime, mintsTokens, relativeTime, roleLabel } from '../lib/utils'
import { t } from '../i18n'

type Token = TokenRecord

const MODES: AccessMode[] = ['read_only', 'standard', 'full']
const blank = { name: '', actor_id: 'agent:', actor_kind: 'agent', roles: [] as string[], access_mode: 'full' as AccessMode, delegated: false, label: '' }
type Form = typeof blank

/** A token's mode (an older server sends only `read_only`). */
const modeOf = (token: Token): AccessMode => token.access_mode ?? (token.read_only ? 'read_only' : 'full')
const weaker = (a: AccessMode, b: AccessMode) => MODES.indexOf(a) <= MODES.indexOf(b)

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

/** Whether the server refuses it for what is stored: its mode says nothing then. */
const refused = (token: Token) => token.mode_invalid || token.claims_invalid

function status(token: Token): { tone: 'positive' | 'critical' | 'neutral' | 'warning'; label: string; title?: string } {
  if (token.revoked_at) return { tone: 'critical', label: token.managed ? t('token.status_off') : t('token.status_revoked') }
  if (token.expires_at && new Date(token.expires_at).getTime() < Date.now()) return { tone: 'neutral', label: t('token.status_expired') }
  if (refused(token)) return { tone: 'critical', label: t('token.status_refused'), title: t('token.refused_help') }
  // A guardrail froze it until a person clears it (an older server sends no `tripped`).
  if (token.tripped) {
    const { reason, at } = token.tripped
    return { tone: 'warning', label: t('token.status_tripped'), title: t('token.tripped_help', { reason, when: relativeTime(at) }) }
  }
  return { tone: 'positive', label: t('token.status_active') }
}

/** The route preload's gate: the token list. */
export function preloadTokens(navigationId: number) {
  return gate(tokensKey(), '/tokens', navigationId)
}

/** A token's name; the panel's assistant has one in the viewer's language. */
const nameOfToken = (token: Token) => (token.managed ? t('assistant.title') : token.name)

export function Tokens({ manifest }: { manifest: Manifest }) {
  const list = useData<{ data: Token[]; actors?: ActorNames }>(tokensKey(), '/tokens')
  const tokens = list.data?.data ?? null
  const names = list.data?.actors
  const error = list.error?.message ?? null
  useEffect(() => {
    if (list.data) rememberRowCount(tokensKey(), list.data.data.length)
  }, [list.data])
  const [creating, setCreating] = useState(false)
  // A person who isn't a token admin mints only their own agents' tokens, under the caps.
  const personal = manifest.actor.can_manage_tokens ? null : manifest.actor.personal_tokens ?? null
  // Someone who only connects apps sees and revokes those connections, and mints nothing.
  const mints = mintsTokens(manifest.actor)
  // Nor does someone whose only agent is the panel's assistant.
  const assisted = !mints && !manifest.actor.oauth && !manifest.actor.has_oauth_tokens
  const start = (): Form => (personal ? { ...blank, delegated: true, access_mode: weaker(personal.max_mode, 'standard') ? personal.max_mode : 'standard' } : blank)
  const [form, setForm] = useState(start)
  // One key per opening of the form: a retried personal mint replays instead of minting twice.
  const [mintKey, setMintKey] = useState(newKey)
  const modes = personal ? MODES.filter((mode) => weaker(mode, personal.max_mode)) : form.delegated ? MODES : MODES.filter((mode) => mode === 'read_only' || mode === 'full')
  // A bot that acts for nobody holds no admin role, so none is offered (or kept) for one.
  const botRoles = manifest.actor.bot_roles ?? []
  const grantable = personal ? personal.roles : form.delegated ? manifest.actor.roles : botRoles
  const delegate = (on: boolean) =>
    setForm({ ...form, delegated: on, roles: on ? form.roles : form.roles.filter((role) => botRoles.includes(role)), access_mode: on ? 'standard' : form.access_mode === 'read_only' ? 'read_only' : 'full' })
  const request = () => {
    const common = { name: form.name, roles: form.roles }
    const label = form.label.trim() ? { label: form.label.trim() } : {}
    if (personal) return { ...common, ...label, access_mode: form.access_mode, idempotency_key: mintKey }
    if (form.delegated) return { ...common, ...label, actor_kind: 'agent', access_mode: form.access_mode, on_behalf_of: manifest.actor.id }
    return { ...common, actor_id: form.actor_id, actor_kind: form.actor_kind, read_only: form.access_mode === 'read_only' }
  }
  const [formError, setFormError] = useState<string | null>(null)
  const [minting, setMinting] = useState(false)
  const confirm = useConfirm()
  const toast = useToast()

  const load = () => void list.reload()

  const reset = () => {
    setCreating(false)
    setForm(start())
    setMintKey(newKey())
    setFormError(null)
  }
  // The minted token is a secret: the transient slot shows it once, and closing asks
  // until it was copied.
  const unseen = (name: string) => toast({ tone: 'warning', title: t('token.created_title'), description: t('token.created_unseen', { name }) })
  const secret = useSecret(reset, (copied) => {
    reset()
    if (!copied) unseen(form.name)
  })
  const close = () => {
    if (!minting) secret.close()
  }

  const mint = async (event: FormEvent) => {
    event.preventDefault()
    if (minting) return
    setFormError(null)
    setMinting(true)
    const ticket = startWrite('tokens:mint')
    const identity = cacheIdentity()
    // A reply that lands after a sign-out shows and reloads nothing.
    const landed = () => writeLanded(ticket, [])
    try {
      const response = await api.post<{ data: unknown; reveal?: Reveal | null }>('/tokens', request())
      if (!landed()) return
      // The panel changed meanwhile, so the secret isn't shown. The token exists all the same:
      // the form must not look unsent.
      if (!secret.hold(ticket, identity, response.reveal)) {
        reset()
        unseen(form.name)
      }
      load()
    } catch (reason) {
      if (landed()) setFormError((reason as Error).message)
    } finally {
      setMinting(false)
    }
  }

  const revoke = async (token: Token) => {
    const { confirmed } = await confirm({
      title: token.managed ? t('token.turn_off_title', { owner: nameOf(names, 'human', token.on_behalf_of ?? '') }) : t('token.revoke_title', { name: token.name }),
      description: token.managed ? t('token.turn_off_description') : t('token.revoke_description', { actor: token.actor_id }),
      confirmLabel: token.managed ? t('token.turn_off') : t('token.revoke'),
      destructive: true,
    })
    if (!confirmed) return
    try {
      await api.delete(`/tokens/${token.id}`)
      toast({ tone: 'positive', title: token.managed ? t('token.turned_off_toast') : t('token.revoked_toast') })
    } catch (reason) {
      toast({ tone: 'critical', title: t('token.revoke_failed'), description: (reason as Error).message })
    }
    load()
  }

  /** Turns someone's assistant on again. */
  const restore = async (token: Token) => {
    try {
      await api.post(`/tokens/${token.id}/restore`, {})
      toast({ tone: 'positive', title: t('token.turned_on_toast') })
    } catch (reason) {
      toast({ tone: 'critical', title: t('token.turn_on_failed'), description: (reason as Error).message })
    }
    load()
  }

  const clearTrip = async (token: Token) => {
    const base = t('token.clear_trip_description', { mode: modeLabel(token.access_mode) })
    const detail = token.tripped ? t('token.tripped_help', { reason: token.tripped.reason, when: relativeTime(token.tripped.at) }) : ''
    const { confirmed } = await confirm({
      title: t('token.clear_trip_title', { name: nameOfToken(token) }),
      description: detail ? `${detail} ${base}` : base,
      confirmLabel: t('token.clear_trip'),
    })
    if (!confirmed) return
    try {
      await api.post(`/tokens/${token.id}/clear-trip`, {})
      toast({ tone: 'positive', title: t('token.trip_cleared_toast') })
    } catch (reason) {
      toast({ tone: 'critical', title: t('token.clear_trip_failed'), description: (reason as Error).message })
    }
    load()
  }

  return (
    <>
      <PageHeader
        title={t('token.title')}
        description={assisted ? t('token.managed_help') : !mints ? t('token.oauth_description') : personal ? t('token.personal_description') : t('token.description')}
        actions={mints ? <Button onClick={() => setCreating(true)}><Plus />{t('token.new')}</Button> : undefined}
      />
      <Card className="relative overflow-hidden">
        {error && <ListError message={error} overlay={Boolean(tokens?.length)} />}
        <StaleStatus stale={list.stale} />
        <div className="overflow-x-auto">
          {/* Fixed column shares: the placeholder rows and the real rows lay out the same columns. The
              row action gets a fixed width, so "Revoke" (or a longer translation) keeps the card's
              inner padding at any table width. */}
          <table className="w-full min-w-[52rem] table-fixed text-sm">
            <colgroup>
              {[21, 21, 12, 14, 10, 10].map((percent, index) => <col key={index} style={{ width: `${percent}%` }} />)}
              <col style={{ width: '7rem' }} />
            </colgroup>
            <thead>
              <tr className="border-b bg-table-head">
                {[t('token.column_name'), t('token.column_actor'), t('token.column_roles'), t('token.column_status'), t('token.column_prefix'), t('token.column_last_used'), null].map((column, index) => (
                  <th key={index} className="h-10 truncate px-3 text-left text-xs font-medium text-muted-foreground first:pl-4 last:pr-4">{column ?? <span className="sr-only">{t('list.row_actions')}</span>}</th>
                ))}
              </tr>
            </thead>
            {!tokens && !error && (
              <tbody data-pending={list.pending} aria-hidden>
                {Array.from({ length: rowCount(tokensKey(), 3) }, (_, index) => <tr key={index} className="h-14"><td colSpan={7} className="px-4"><Skeleton className="h-4 w-full" /></td></tr>)}
              </tbody>
            )}
            <tbody key={list.dataKey ?? 'none'} data-swap className="divide-y" data-stale={list.stale || undefined} aria-busy={list.stale || undefined}>
              {tokens?.map((token) => {
                const state = status(token)
                return (
                  <tr key={token.id} className="h-14 hover:bg-muted/40">
                    <td className="truncate px-3 py-2.5 pl-4">
                      <p className="truncate font-medium" title={token.managed ? t('token.managed_help') : token.name}>{nameOfToken(token)}</p>
                      {/* The cell truncates the name; its creation line wraps instead, so "by system" is never cut. */}
                      <p className="text-xs whitespace-normal text-muted-foreground" title={formatDateTime(token.created_at)}>
                        {t('token.created', { when: relativeTime(token.created_at) })}{' '}
                        {token.created_by_id && (names?.human[token.created_by_id] ? <span title={t('token.creator_human', { id: token.created_by_id })}>{t('token.by', { name: names.human[token.created_by_id] })}</span> : <span title={t('token.minted_by_system')}>{t('token.by', { name: token.created_by_id })}</span>)}
                      </p>
                    </td>
                    <td className="truncate px-3 py-2.5">
                      <ActorChip id={token.actor_id} kind={token.actor_kind} names={names} className="max-w-full" />
                      {token.on_behalf_of && <p className="truncate text-xs text-muted-foreground" title={token.on_behalf_of}>{t('token.for', { name: nameOf(names, 'human', token.on_behalf_of) })}</p>}
                      {token.oauth_client_id && (
                        <p className="truncate text-xs text-muted-foreground" title={token.oauth_client_id}>
                          {t('token.connected_through', { client: token.oauth_client_name ?? t('token.removed_app') })}
                          {token.oauth_resource && ` · ${token.oauth_resource === 'mcp' ? t('oauth.reaches_mcp') : t('oauth.reaches_api')}`}
                        </p>
                      )}
                    </td>
                    <td className="px-3 py-2.5">
                      <span className="flex flex-wrap gap-1">
                        {token.roles.map((role) => <Badge key={role}>{roleLabel(role)}</Badge>)}
                        {!refused(token) && modeOf(token) === 'read_only' && <Badge tone="info">{t('token.read_only_badge')}</Badge>}
                        {!refused(token) && modeOf(token) === 'standard' && <Badge tone="warning" title={modeHelp(modeOf(token))}>{modeLabel(modeOf(token))}</Badge>}
                      </span>
                    </td>
                    <td className="px-3 py-2.5">
                      <Badge tone={state.tone} dot title={state.title}>{state.label}</Badge>
                      {state.title && <p className="mt-1 text-xs leading-snug whitespace-normal text-muted-foreground">{state.title}</p>}
                    </td>
                    <td className="px-3 py-2.5"><code className="font-mono text-xs text-muted-foreground">{token.token_prefix}…</code></td>
                    <td className="px-3 py-2.5 whitespace-nowrap text-muted-foreground">{token.last_used_at ? <span title={formatDateTime(token.last_used_at)}>{relativeTime(token.last_used_at)}</span> : t('token.never')}</td>
                    <td className="py-2.5 pr-4 pl-2 text-right">
                      <span className="flex flex-col items-end gap-1">
                        {!token.revoked_at && token.can_clear_trip && <Button size="sm" variant="ghost" onClick={() => clearTrip(token)}>{t('token.clear_trip')}</Button>}
                        {/* Everyone's assistant is an administrator's to turn off and on. */}
                        {token.managed && token.revoked_at && manifest.actor.can_manage_tokens && <Button size="sm" variant="ghost" onClick={() => restore(token)}>{t('token.turn_on')}</Button>}
                        {!token.revoked_at && (!token.managed || manifest.actor.can_manage_tokens) && <Button size="sm" variant="ghost" className="text-critical hover:bg-critical-soft hover:text-critical" onClick={() => revoke(token)}>{token.managed ? t('token.turn_off') : t('token.revoke')}</Button>}
                      </span>
                    </td>
                  </tr>
                )
              })}
            </tbody>
          </table>
          {tokens?.length === 0 && (
            <EmptyState
              icon={<KeyRound />}
              title={mints || assisted ? t('token.none') : t('token.no_connections')}
              description={mints ? t('token.none_help') : assisted ? undefined : t('token.no_connections_help')}
              action={mints ? <Button size="sm" onClick={() => setCreating(true)}><Plus />{t('token.new')}</Button> : undefined}
            />
          )}
        </div>
      </Card>

      <Dialog
        open={creating}
        onClose={close}
        title={secret.panel ? t('token.created_title') : t('token.new')}
        description={secret.panel ? t('token.created_help') : personal ? t('token.personal_new_help', { count: Math.max(1, Math.floor(personal.max_ttl_seconds / 86_400)) }) : t('token.new_help')}
        footer={secret.panel ? <Button onClick={close}>{t('action.done')}</Button> : undefined}
      >
        {secret.panel ?? (
          <form onSubmit={mint} className="space-y-4">
            {formError && <Alert tone="critical">{formError}</Alert>}
            <label className="block space-y-1.5">
              <span className="text-sm font-medium">{t('token.column_name')}</span>
              <Input required placeholder={t('token.name_placeholder')} value={form.name} onChange={(event) => setForm({ ...form, name: event.target.value })} />
            </label>
            {!personal && (
              <label className="flex items-start gap-2 text-sm">
                <Checkbox className="mt-0.5" checked={form.delegated} onChange={(event) => delegate(event.target.checked)} />
                <span>
                  <span className="font-medium">{t('token.acts_for_me')}</span>
                  <span className="block text-muted-foreground">{t('token.acts_for_me_help')}</span>
                </span>
              </label>
            )}
            {form.delegated ? (
              <label className="block space-y-1.5">
                <span className="text-sm font-medium">{t('token.label')}</span>
                <Input placeholder={t('token.label_placeholder')} value={form.label} onChange={(event) => setForm({ ...form, label: event.target.value })} />
              </label>
            ) : (
            <div className="grid gap-4 sm:grid-cols-[1fr_9rem]">
              <label className="block space-y-1.5">
                <span className="text-sm font-medium">{t('token.actor_id')}</span>
                <Input required placeholder={t('token.actor_placeholder')} value={form.actor_id} onChange={(event) => setForm({ ...form, actor_id: event.target.value })} />
              </label>
              <label className="block space-y-1.5">
                <span className="text-sm font-medium">{t('token.kind')}</span>
                <Select value={form.actor_kind} onChange={(event) => setForm({ ...form, actor_kind: event.target.value })}>
                  <option value="agent">{t('audit.filter.agent')}</option>
                  <option value="service">{t('audit.filter.service')}</option>
                </Select>
              </label>
            </div>
            )}
            <fieldset className="space-y-2">
              <legend className="text-sm font-medium">{t('token.column_roles')}</legend>
              <div className="flex flex-wrap gap-2">
                {grantable.map((role) => (
                  <label key={role} className="flex items-center gap-2 rounded-md border px-2.5 py-1.5 text-sm has-checked:border-brand has-checked:bg-brand-soft">
                    <Checkbox
                      checked={form.roles.includes(role)}
                      onChange={(event) => setForm({ ...form, roles: event.target.checked ? [...form.roles, role] : form.roles.filter((held) => held !== role) })}
                    />
                    {roleLabel(role)}
                  </label>
                ))}
                {!form.delegated && grantable.length === 0 && <p className="text-sm text-muted-foreground">{t('token.no_bot_roles')}</p>}
              </div>
            </fieldset>
            <label className="block space-y-1.5">
              <span className="text-sm font-medium">{t('token.mode')}</span>
              <Select value={form.access_mode} onChange={(event) => setForm({ ...form, access_mode: event.target.value as AccessMode })}>
                {modes.map((mode) => <option key={mode} value={mode}>{modeLabel(mode)}</option>)}
              </Select>
              <span className="block text-xs text-muted-foreground">{modeHelp(form.access_mode)}</span>
            </label>
            <div className="flex justify-end gap-2 border-t pt-4">
              <Button variant="outline" disabled={minting} onClick={close}>{t('shell.cancel')}</Button>
              <Button type="submit" disabled={minting}>{minting ? t('token.creating') : t('token.create')}</Button>
            </div>
          </form>
        )}
      </Dialog>
    </>
  )
}
