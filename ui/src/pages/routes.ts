// The route preloads and requests of the screens loaded on demand (`lazy.tsx`): in the entry, so a
// navigation starts a screen's data and its code together, and importing these never pulls the
// screen itself into the entry.
import { query } from '../api/client'
import { gate } from '../lib/data'
import { approvalsKey, auditKey } from '../lib/keys'
import { gateWith } from '../lib/split'
import { approvals, audit } from './lazy'

/** The inbox's two lists. */
export type InboxView = 'waiting' | 'history'

const APPROVALS_PER_PAGE = 25

/** The inbox's request (shared by the route preload and the page, so they share one request). */
export function approvalsRequest(view: InboxView, status: string | null, page: number) {
  const apiQuery = query({ view, status: status ?? undefined, page, per_page: APPROVALS_PER_PAGE })
  return { key: approvalsKey(apiQuery), url: `/approvals${apiQuery}` }
}

/** The route preload's gate: the inbox's first page, and the screen's code. */
export function preloadApprovals(search: string, navigationId: number) {
  const params = new URLSearchParams(search)
  const view: InboxView = params.get('view') === 'history' ? 'history' : 'waiting'
  const { key, url } = approvalsRequest(view, view === 'history' ? params.get('status') : null, 1)
  return gateWith(gate(key, url, navigationId), approvals)
}

const AUDIT_PER_PAGE = 50

/** The audit log's query string for `params` (empty values left out). */
export function auditSearch(params: URLSearchParams): string {
  const out = new URLSearchParams()
  for (const [key, value] of params) if (value) out.set(key, value)
  const text = out.toString().replace(/%2C/gi, ',')
  return text ? `?${text}` : ''
}

/** The audit log's request for the URL query `search` (shared by the route preload and the page). */
export function auditRequest(urlSearch: string) {
  const withSize = new URLSearchParams(urlSearch)
  withSize.set('per_page', String(AUDIT_PER_PAGE))
  const apiQuery = auditSearch(withSize)
  return { key: auditKey(apiQuery), url: `/audit${apiQuery}` }
}

/** The route preload's gate: the audit page the URL asks for, and the screen's code. */
export function preloadAudit(urlSearch: string, navigationId: number) {
  const { key, url } = auditRequest(urlSearch)
  return gateWith(gate(key, url, navigationId), audit)
}
