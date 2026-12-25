import { ApiError, exactJson } from '../api/client'
import type { ResourceSchema } from '../api/types'
import { newKey } from '../components/SecretReveal'
import { currentSession } from './data'

/**
 * The idempotency key of one create: sending the same submission again (the same values, in the
 * same form scope, in the same session) after an answer that left its outcome
 * unknown (no reply, a timeout, a server error) reuses the key, so the server answers the record
 * the first attempt created instead of creating another. Any other submission, a definitive answer
 * (a success, `saved_without_data` included, or a `4xx` refusal) or another scope or session
 * starts a new key: a refusal is never sent again under a fresh key by itself.
 */
export class CreateIntent {
  private held: { body: string; scope: string; session: number; key: string } | null = null

  /** The `Idempotency-Key` header for sending `values` in `scope`; none when `resource` takes no key. */
  headers(resource: Pick<ResourceSchema, 'create_idempotency'>, values: unknown, scope: string): Record<string, string> {
    if (!resource.create_idempotency) return {}
    const body = exactJson(values)
    const session = currentSession()
    const held = this.held
    if (!held || held.body !== body || held.scope !== scope || held.session !== session) {
      this.held = { body, scope, session, key: newKey() }
    }
    return { 'Idempotency-Key': this.held!.key }
  }

  /** Records how the send ended: `reason` is its failure (none: it succeeded). */
  settle(reason?: unknown): void {
    const unknown = reason !== undefined && !(reason instanceof ApiError && reason.status >= 400 && reason.status < 500)
    if (!unknown) this.held = null
  }
}
