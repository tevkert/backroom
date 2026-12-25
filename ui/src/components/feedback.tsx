import { AlertTriangle, CheckCircle2, Info, X, XCircle } from 'lucide-react'
import { createContext, type ReactNode, useCallback, useContext, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { onGeneration } from '../lib/data'
import { cn, tooLong, type Tone } from '../lib/utils'
import { Button, Dialog, Textarea } from './ui'
import { t } from '../i18n'

interface Toast {
  id: number
  tone: Tone
  title: string
  description?: string
  /** A follow-up, such as "Open record". */
  action?: { label: string; onSelect: () => void }
  /** Gone as soon as the URL changes: an Undo that steps back through history means nothing after. */
  untilNavigation?: boolean
}

type Notify = (toast: Omit<Toast, 'id'>) => void

const ToastContext = createContext<Notify>(() => {})

export function useToast(): Notify {
  return useContext(ToastContext)
}

/** The mounted provider's `notify`, for code outside React (`host.toast`). */
let outside: Notify | null = null

/** Shows `toast` through the mounted `ToastProvider` (nothing without one). */
export function toastOutside(toast: Omit<Toast, 'id'>) {
  outside?.(toast)
}

const toastIcons = { neutral: Info, info: Info, positive: CheckCircle2, warning: AlertTriangle, critical: XCircle }
const toastTones: Record<Tone, string> = {
  neutral: 'text-muted-foreground',
  info: 'text-info',
  positive: 'text-positive',
  warning: 'text-warning',
  critical: 'text-critical',
}

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<Toast[]>([])
  // Each toast's measured height: the ones above the newest are lifted by transforms, so a toast
  // arriving or leaving moves no layout box (no layout shift from live updates).
  const [heights, setHeights] = useState<Record<number, number>>({})
  const measure = (id: number, node: HTMLElement | null) => {
    const height = node?.offsetHeight
    if (height !== undefined && heights[id] !== height) setHeights((known) => ({ ...known, [id]: height }))
  }
  const next = useRef(0)
  // Each toast's timer and the time it has left: pointing at the toasts or focusing one pauses
  // them all (an action like Undo stays until the person is done with it).
  const timers = useRef(new Map<number, { timer: ReturnType<typeof setTimeout> | null; left: number; started: number }>())
  const paused = useRef(false)
  const dismiss = useCallback((id: number) => {
    const entry = timers.current.get(id)
    if (entry?.timer) clearTimeout(entry.timer)
    timers.current.delete(id)
    setToasts((current) => current.filter((toast) => toast.id !== id))
    setHeights(({ [id]: _gone, ...rest }) => rest)
  }, [])
  const start = useCallback((id: number) => {
    const entry = timers.current.get(id)
    if (!entry || entry.timer) return
    entry.started = Date.now()
    entry.timer = setTimeout(() => dismiss(id), entry.left)
  }, [dismiss])
  const notify = useCallback<Notify>(
    (toast) => {
      const id = ++next.current
      setToasts((current) => [...current.slice(-3), { ...toast, id }])
      timers.current.set(id, { timer: null, left: toast.tone === 'critical' ? 8000 : 4500, started: 0 })
      if (!paused.current) start(id)
    },
    [start],
  )
  const pause = () => {
    paused.current = true
    for (const entry of timers.current.values()) {
      if (!entry.timer) continue
      clearTimeout(entry.timer)
      entry.timer = null
      entry.left = Math.max(1000, entry.left - (Date.now() - entry.started))
    }
  }
  const resume = () => {
    paused.current = false
    for (const id of timers.current.keys()) start(id)
  }
  const shown = useRef(toasts)
  shown.current = toasts
  useEffect(() => {
    const moved = () => {
      for (const toast of shown.current) if (toast.untilNavigation) dismiss(toast.id)
    }
    // The router's event for every accepted navigation, Back and Forward included.
    window.addEventListener('backroom:pending-location', moved)
    return () => window.removeEventListener('backroom:pending-location', moved)
  }, [dismiss])
  useLayoutEffect(() => {
    outside = notify
    return () => {
      if (outside === notify) outside = null
    }
  }, [notify])
  return (
    <ToastContext.Provider value={notify}>
      {children}
      {createPortal(<div
        aria-live="polite"
        className="pointer-events-none fixed top-14 right-0 z-[60] w-full max-w-sm p-3 sm:p-4"
        onPointerEnter={pause}
        onPointerLeave={(event) => !event.currentTarget.contains(document.activeElement) && resume()}
        onFocus={pause}
        onBlur={(event) => !event.currentTarget.contains(event.relatedTarget as Node | null) && resume()}
      >
        {toasts.map((toast, index) => {
          const Icon = toastIcons[toast.tone]
          const lift = toasts.slice(index + 1).reduce((sum, below) => sum + (heights[below.id] ?? 0) + 8, 0)
          return (
            <div key={toast.id} ref={(node) => measure(toast.id, node)} className="absolute top-3 right-3 left-3 transition-transform duration-150 sm:top-4 sm:right-4 sm:left-4" style={{ transform: `translateY(${lift}px)` }}>
            {/* A failure interrupts (an alert); anything else waits its turn (a status). */}
            <div role={toast.tone === 'critical' ? 'alert' : 'status'} className="pointer-events-auto flex gap-3 rounded-xl border bg-surface p-3.5 shadow-lg animate-[toast-in_160ms_ease-out]">
              <Icon aria-hidden="true" className={cn('mt-0.5 size-4 shrink-0', toastTones[toast.tone])} />
              <div className="min-w-0 flex-1">
                <p className="text-sm font-medium">{toast.title}</p>
                {toast.description && <p className="mt-0.5 text-sm break-words text-muted-foreground">{toast.description}</p>}
                {toast.action && (
                  <button
                    type="button"
                    onClick={() => {
                      toast.action?.onSelect()
                      dismiss(toast.id)
                    }}
                    className="mt-1 text-sm font-medium text-brand hover:underline"
                  >
                    {toast.action.label}
                  </button>
                )}
              </div>
              <button type="button" aria-label={t('shell.dismiss')} onClick={() => dismiss(toast.id)} className="text-muted-foreground hover:text-foreground">
                <X className="size-4" />
              </button>
            </div>
            </div>
          )
        })}
      </div>, document.body)}
    </ToastContext.Provider>
  )
}

interface ConfirmOptions {
  title: string
  description?: string
  confirmLabel?: string
  destructive?: boolean
  /** Ask for an optional reason; the promise resolves with it. `maxLength` counts characters. */
  reason?: { label: string; placeholder?: string; maxLength?: number }
}

type Confirm = (options: ConfirmOptions) => Promise<{ confirmed: boolean; reason: string }>

const ConfirmContext = createContext<Confirm>(async () => ({ confirmed: false, reason: '' }))

/** `const { confirmed, reason } = await confirm({ title })` — resolves `confirmed: false` on cancel. */
export function useConfirm(): Confirm {
  return useContext(ConfirmContext)
}

export function ConfirmProvider({ children }: { children: ReactNode }) {
  const [pending, setPending] = useState<(ConfirmOptions & { resolve: (value: { confirmed: boolean; reason: string }) => void }) | null>(null)
  const [reason, setReason] = useState('')
  const confirm = useCallback<Confirm>(
    (options) =>
      new Promise((resolve) => {
        setReason('')
        setPending({ ...options, resolve })
      }),
    [],
  )
  const long = Boolean(pending?.reason?.maxLength && tooLong(reason, pending.reason.maxLength))
  const asking = useRef(pending)
  asking.current = pending
  // The question names a record read under the rights that just changed, perhaps another person's.
  useEffect(() => onGeneration(() => {
    asking.current?.resolve({ confirmed: false, reason: '' })
    setPending(null)
    setReason('')
  }), [])
  const finish = (confirmed: boolean) => {
    pending?.resolve({ confirmed, reason: reason.trim() })
    setPending(null)
  }
  return (
    <ConfirmContext.Provider value={confirm}>
      {children}
      <Dialog
        open={pending !== null}
        onClose={() => finish(false)}
        size="sm"
        title={pending?.title ?? ''}
        description={pending?.description}
        footer={
          <>
            <Button variant="outline" onClick={() => finish(false)}>{t('shell.cancel')}</Button>
            {/* The Enter still held from the button that asked must not answer too. */}
            <Button variant={pending?.destructive ? 'destructive' : 'default'} disabled={long} data-autofocus onKeyDown={(event) => event.repeat && event.preventDefault()} onClick={() => finish(true)}>
              {pending?.confirmLabel ?? t('shell.confirm')}
            </Button>
          </>
        }
      >
        {pending?.reason && (
          <label className="block space-y-1.5">
            <span className="text-sm font-medium">{pending.reason.label}</span>
            <Textarea className="min-h-20" placeholder={pending.reason.placeholder} aria-invalid={long || undefined} value={reason} onChange={(event) => setReason(event.target.value)} />
            {long && <span role="alert" className="block text-xs text-critical">{t('approval.reason_too_long', { count: pending.reason.maxLength! })}</span>}
          </label>
        )}
      </Dialog>
    </ConfirmContext.Provider>
  )
}
