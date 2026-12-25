import { Check, Copy } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import { cacheIdentity, currentSession, onGeneration, type WriteTicket, writeCurrent } from '../lib/data'
import { useToast } from './feedback'
import { Alert, Button } from './ui'
import { appText, t } from '../i18n'

/** A secret as a reply delivers it, once. */
export interface Reveal {
  label: string
  value: string
  note?: string | null
}

// The transient slot: the one place a revealed secret lives, keyed by the write ticket that
// received it. Never the data cache, `sessionStorage`, the URL or a later GET; cleared on close,
// on unmount, and on any generation or identity change.
let slot: { id: number; reveal: Reveal } | null = null
const listeners = new Set<() => void>()
const emit = () => listeners.forEach((listener) => listener())

function drop(id: number) {
  if (slot?.id !== id) return
  slot = null
  emit()
}

onGeneration(() => {
  slot = null
  emit()
})

/** A random idempotency key (one per modal opening); works outside secure contexts too. */
export function newKey(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  return [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join('')
}

/**
 * A dialog's secret: `hold` takes a reply's `reveal` only while its write ticket is current and the
 * cache identity is the one it started under, and tells whether it did; `close` refuses (and asks) until it was copied or
 * "Close without copying" is confirmed; `panel` shows it. `onLost`: the panel moved on and took a
 * shown secret away, under the same person; `copied` says whether they have it.
 */
export function useSecret(onClose: () => void, onLost?: (copied: boolean) => void) {
  const [state, setState] = useState<{ id: number; session: number; copied: boolean; confirming: boolean } | null>(null)
  const reveal = useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => (state && slot?.id === state.id ? slot.reveal : null),
  )
  const id = state?.id
  useEffect(() => () => {
    if (id !== undefined) drop(id)
  }, [id])
  const lost = useRef(onLost)
  lost.current = onLost
  useEffect(() => {
    if (!state || reveal) return
    setState(null)
    if (state.session === currentSession()) lost.current?.(state.copied)
  }, [state, reveal])
  const toast = useToast()
  // A dialog that is gone takes no secret: its run's late reply would replace the one another
  // dialog shows in the shared slot.
  const mounted = useRef(true)
  useLayoutEffect(() => {
    mounted.current = true
    return () => void (mounted.current = false)
  }, [])
  const finish = () => {
    setState(null)
    if (state) drop(state.id)
    onClose()
  }
  const hold = (ticket: WriteTicket, identity: string, value: Reveal | null | undefined): boolean => {
    if (!value || !mounted.current || !writeCurrent(ticket, []) || cacheIdentity() !== identity) return false
    slot = { id: ticket.id, reveal: value }
    emit()
    setState({ id: ticket.id, session: currentSession(), copied: false, confirming: false })
    return true
  }
  const close = () => {
    if (reveal && state && !state.copied) setState({ ...state, confirming: true })
    else finish()
  }
  const copy = async () => {
    if (!reveal || !state) return
    try {
      await navigator.clipboard.writeText(reveal.value)
      // The panel may have taken the secret away meanwhile.
      setState((now) => (now?.id === state.id ? { ...now, copied: true, confirming: false } : now))
    } catch {
      toast({ tone: 'warning', title: t('action.copy_failed'), description: t('action.copy_failed_help') })
    }
  }
  const panel = reveal && state ? (
    <div data-secret className="space-y-2 text-left">
      <p className="text-sm font-medium">{appText(reveal.label)}</p>
      <div className="flex items-center gap-2 rounded-lg border bg-muted p-2">
        <code className="min-w-0 flex-1 px-1 font-mono text-sm break-all select-all">{reveal.value}</code>
        <Button size="sm" variant="outline" onClick={copy}>{state.copied ? <Check /> : <Copy />}{state.copied ? t('action.copied') : t('action.copy')}</Button>
      </div>
      {reveal.note && <p className="text-sm text-muted-foreground">{appText(reveal.note)}</p>}
      <p className="text-sm font-medium text-warning">{t('action.secret_once')}</p>
      {state.confirming && (
        <Alert tone="warning" title={t('action.secret_not_copied')}>
          {t('action.secret_not_copied_help')}
          <span className="mt-2 flex gap-2">
            <Button size="sm" variant="destructive" onClick={finish}>{t('action.secret_close_anyway')}</Button>
            <Button size="sm" variant="outline" onClick={() => setState({ ...state, confirming: false })}>{t('action.secret_keep_open')}</Button>
          </span>
        </Alert>
      )}
    </div>
  ) : null
  return { hold, close, panel }
}
