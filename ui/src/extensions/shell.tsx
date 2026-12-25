// The persistent shell elements, mounted once per signed-in screen outside the page.
import { useEffect, useMemo, useRef } from 'react'
import { bootstrap } from '../api/client'
import type { Manifest } from '../api/types'
import { cacheIdentity, onIdentityReset, onRevoked } from '../lib/data'
import type { View } from '../main'
import { useQuery } from '../router'
import { ExtensionElement } from './ExtensionElement'
import { ELEMENT_MARK } from './focus'
import './landmark'
import './headerSlot'

/** `value`, the same object while its JSON is the same. */
function useStable<T>(value: T): T {
  const json = JSON.stringify(value)
  // eslint-disable-next-line react-hooks/exhaustive-deps
  return useMemo(() => value, [json])
}

/**
 * The viewer's shell elements (`manifest.panel.shell_elements`), in `App`'s tree after the
 * extension modals, so inside `#root`: inert with the page while a dialog is open.
 */
export function ShellElements({ manifest, path, v: [view, resource = null, recordId = null, pageId = null] }: { manifest: Manifest; path: string; v: View }) {
  // Read when the manifest changes, so a remount and the new manifest's props land together.
  const identity = useMemo(() => `${bootstrap.panel}|${bootstrap.identity ?? ''}|${cacheIdentity()}`, [manifest])
  const query = useQuery()
  const { actor: who } = manifest
  // Each keeps its identity until a field changes (`ExtensionElement` sets a prop that isn't `Object.is`).
  const route = useStable({ path, query, view, resource, recordId, pageId })
  const actor = useStable({ id: who.id, name: who.display_name ?? who.id, kind: who.kind, roles: [...who.roles], impersonating: Boolean(who.impersonated_by) })
  // The server sends `navigation` only for a top bar.
  const context = { navStyle: manifest.panel.navigation ?? ('sidebar' as const) }
  const shell = useRef<HTMLDivElement>(null)

  // `backroom-revoked`, one per microtask checkpoint; none for revocations that come with an
  // identity reset (a manifest reload that drops an item): the remount covers them.
  // `pending` is `null` from a reset to the next task.
  useEffect(() => {
    let pending: string[] | null = []
    let timer: ReturnType<typeof setTimeout> | undefined
    const offReset = onIdentityReset(() => {
      // A later reset's own revocations run in its task, before this timer: no need to clear it.
      pending = null
      timer = setTimeout(() => (pending = []))
    })
    const offRevoked = onRevoked((revoked) => {
      if (!pending || pending.includes(revoked)) return
      if (!pending.length)
        queueMicrotask(() => {
          const identities = pending
          if (!identities?.length) return
          pending = []
          // Each seam's container holds its element (`ExtensionElement`); each gets its own copy.
          for (const el of shell.current?.querySelectorAll(`:scope>*>[${ELEMENT_MARK}]`) ?? []) el.dispatchEvent(new CustomEvent('backroom-revoked', { detail: { identities: [...identities] } }))
        })
      pending.push(revoked)
    })
    return () => {
      offReset()
      offRevoked()
      clearTimeout(timer)
      pending = null
    }
  }, [])

  // At most 4, as boot enforces.
  const tags = manifest.panel.shell_elements?.slice(0, 4) ?? []
  return tags.length > 0 && (
    <div ref={shell} data-backroom-shell="">
      {tags.map((tag) => (
        <ExtensionElement key={identity + tag} seam="shell" tag={tag} props={{ route, actor }} context={context} fallback={null} scope={{}} />
      ))}
    </div>
  )
}
