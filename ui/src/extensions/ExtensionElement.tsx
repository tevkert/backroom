import { type ReactNode, type RefObject, useLayoutEffect, useMemo, useRef } from 'react'
import { flushSync } from 'react-dom'
import { createRoot } from 'react-dom/client'
import { onIdentityReset } from '../lib/data'
import { panelId } from '../api/client'
import { activeLocale } from '../i18n'
import { themeObservers, useResolvedTheme } from './context'
import { counts } from './counts'
import { DISPLAY_MARK, ELEMENT_MARK, focusInto } from './focus'
import type { CommonContext, Seam, SeamEvents, SeamProps } from './abi'
import { createHost, extendHost, type FieldUpload } from './host'
import { markBroken, subscriptions, useDefined } from './registry'

/** The scope a seam gives its element's host. */
export interface SeamScope {
  /** The calling element's page, for `runAction`'s refresh. */
  page?: string | null
  /** A file field's element (the `FileInput` it replaces) gets `host.upload`. */
  field?: FieldUpload
}

/** What every seam's mount takes besides its typed properties. */
interface MountProps {
  tag: string
  /** Shown while the tag is undefined or broken; `null` shows nothing. */
  fallback: ReactNode | null
  /** Called with the element right after it connects, and with `null` right before it is removed. */
  onElement?: (element: HTMLElement | null) => void
  /** The container's classes, so the element fills its slot. */
  className?: string
  /** The host's scope; `false` gives the element no `host` property. */
  scope?: SeamScope | false
  /** Asked when the element connects; `true` moves focus into it (the fallback it replaced had focus). */
  refocus?: () => boolean
  /**
   * Called when the first mount fails, before the element is detached: whatever the element was
   * given stops counting before its `disconnectedCallback` can use it.
   */
  onFailed?: () => void
  /**
   * A display element: a value, never a control. It gets its own mark (focus code reads the
   * control mark as a control), an inline container, and its value cleared once it is detached.
   */
  display?: boolean
}

/**
 * A seam's mount, typed by ABI 1: `props` are assigned as JS properties before the element connects
 * and again when they change (`Object.is`); `context` is the seam's part of the element's `context`
 * (primitives only), assigned last as `{ panel, ...context, locale, theme }`; `events` are listeners
 * by name (the latest handler runs). `seam: 'test'` is the jsdom tests' untyped mount.
 */
export type ExtensionElementProps<S extends Seam | 'test' = Seam | 'test'> = MountProps &
  (S extends Seam
    ? {
        seam: S
        props: Omit<SeamProps[S], 'context' | 'host'>
        context: Omit<SeamProps[S]['context'], keyof CommonContext>
        events?: { [E in keyof SeamEvents[S]]?: (event: SeamEvents[S][E]) => void }
      }
    : { seam: 'test'; props: Record<string, unknown>; context: Record<string, string | null>; events?: Record<string, (event: Event) => void> })

/** The mount's own view of its properties, whatever the seam. */
export type Loose = MountProps & { props: object; context: object; events?: Record<string, ((event: never) => void) | undefined> }

/**
 * The one mount of an extension element. While the tag is undefined or broken it renders
 * `fallback`; once live, an empty container that the element is appended to after its properties,
 * listeners and host are set. A throwing constructor, `connectedCallback` or property setter marks
 * the tag broken for the document, and every mount of it falls back.
 */
export function ExtensionElement<S extends Seam | 'test'>(props: ExtensionElementProps<S>) {
  const live = useDefined(props.tag)
  if (!live) return <>{props.fallback}</>
  return <Mounted {...(props as Loose)} />
}

/**
 * Clears a detached display element's `value` and `label`, so one someone kept no longer holds a
 * value its reader may have lost access to. Its setters are third-party code: a throw is logged,
 * never fatal, and one that throws doesn't keep the other property from clearing.
 */
function clearDisplay(el: HTMLElement, tag: string) {
  for (const name of ['value', 'label']) {
    const cleared = guarded(() => {
      ;(el as unknown as Record<string, unknown>)[name] = null
    })
    if (cleared.failed) console.error(`backroom: element \`${tag}\` failed to clear its ${name}`, cleared.error)
  }
}

/**
 * Runs `work`, catching what it throws and the `error` events custom element reactions report to
 * `window` while it runs (a constructor's, a `connectedCallback`'s). Returns the first error, if any.
 */
function guarded(work: () => void): { failed: boolean; error?: unknown } {
  let failed = false
  let error: unknown
  const onError = (event: ErrorEvent) => {
    if (!failed) {
      failed = true
      error = event.error ?? event.message
    }
    event.preventDefault()
  }
  window.addEventListener('error', onError, true)
  try {
    work()
  } catch (thrown) {
    if (!failed) {
      failed = true
      error = thrown
    }
  } finally {
    window.removeEventListener('error', onError, true)
  }
  return { failed, error }
}

/**
 * Detaches an extension element through the DOM's own methods. An element is third-party code: an
 * instance field such as `this.remove = button` hides `Element.prototype.remove`, and calling it
 * would throw while React unmounts the page, taking the whole app down with it.
 */
function detach(el: HTMLElement | null, listeners: readonly [string, (event: Event) => void][] = []) {
  if (!el) return
  for (const [name, listener] of listeners) window.EventTarget.prototype.removeEventListener.call(el, name, listener)
  window.Element.prototype.remove.call(el)
}

export function Mounted({ tag, props: given, context: seam, events: typed, onElement, onFailed, className, scope = {}, refocus, display = false }: Loose) {
  const events = typed as Record<string, ((event: Event) => void) | undefined> | undefined
  const theme = useResolvedTheme()
  const locale = activeLocale()
  const key = JSON.stringify(seam)
  // `key` stands for `seam`: the seams pass a fresh object each render.
  const context = useMemo(() => ({ panel: panelId(), ...seam, locale, theme }), [key, locale, theme])
  const props: Record<string, unknown> = { ...given, context }
  const container = useRef<HTMLElement>(null)
  const element = useRef<HTMLElement | null>(null)
  const assigned = useRef<Record<string, unknown>>({})
  const latest = useRef({ props, events, onElement })
  latest.current = { props, events, onElement }
  // The first render's scope and event names: a seam keeps them for its mount.
  const initial = useRef({ scope, names: Object.keys(events ?? {}), refocus, onFailed })

  useLayoutEffect(() => {
    const box = container.current
    if (!box) return
    const { scope: seam, names, refocus: ask, onFailed: retire } = initial.current
    // Only a host uses the lifetime: an element without one (a display cell) costs no controller.
    const lifetime = seam === false ? null : new AbortController()
    if (__BACKROOM_TEST__ && lifetime) counts.lifetimes++
    let el: HTMLElement | null = null
    const listeners: [string, (event: Event) => void][] = []
    const outcome = guarded(() => {
      el = window.document.createElement(tag)
      const Defined = window.customElements.get(tag)
      // A throwing constructor leaves an `HTMLUnknownElement`.
      if (!Defined || !(el instanceof Defined)) throw new Error(`\`${tag}\` didn't construct`)
      // The DOM's own methods throughout: an element's fields may hide the prototype's (`detach`).
      window.Element.prototype.setAttribute.call(el, display ? DISPLAY_MARK : ELEMENT_MARK, '')
      const values = { ...latest.current.props }
      if (seam !== false && lifetime) values.host = createHost(lifetime.signal, { tag, page: seam.page ?? null, field: seam.field })
      for (const [name, value] of Object.entries(values)) (el as unknown as Record<string, unknown>)[name] = value
      assigned.current = values
      for (const name of names) {
        const listener = (event: Event) => latest.current.events?.[name]?.(event)
        window.EventTarget.prototype.addEventListener.call(el, name, listener)
        listeners.push([name, listener])
      }
      box.appendChild(el)
    })
    if (outcome.failed) {
      retire?.()
      lifetime?.abort()
      if (__BACKROOM_TEST__ && lifetime) counts.lifetimes--
      detach(el as HTMLElement | null, listeners)
      // A failed mount may have set the value already (a throw in a later setter or on connection).
      if (display && el) clearDisplay(el, tag)
      markBroken(tag, outcome.error)
      return
    }
    element.current = el
    if (__BACKROOM_TEST__) counts.mounts++
    latest.current.onElement?.(el)
    if (ask?.()) focusInto(el!)
    return () => {
      const current = element.current
      element.current = null
      if (__BACKROOM_TEST__) counts.mounts--
      latest.current.onElement?.(null)
      lifetime?.abort()
      if (__BACKROOM_TEST__ && lifetime) counts.lifetimes--
      detach(current, listeners)
      if (display && current) clearDisplay(current, tag)
    }
  }, [tag])

  // Changed properties, re-assigned on each render.
  useLayoutEffect(() => {
    const el = element.current
    if (!el) return
    const changed = Object.entries(props).filter(([name, value]) => !Object.is(assigned.current[name], value))
    if (!changed.length) return
    const outcome = guarded(() => {
      for (const [name, value] of changed) {
        ;(el as unknown as Record<string, unknown>)[name] = value
        assigned.current[name] = value
      }
    })
    if (outcome.failed) markBroken(tag, outcome.error)
  })

  if (display) return <span ref={container as RefObject<HTMLSpanElement>} data-backroom-display-slot="" className="inline-block max-w-full align-middle" />
  return <div ref={container as RefObject<HTMLDivElement>} data-backroom-seam="" className={className} />
}

// Test hooks, reachable from the jsdom tests only (dropped from the
// production build): `extendHost`, `onIdentityReset`, and an `ExtensionElement` rendered on its own.
if (__BACKROOM_TEST__ && typeof window !== 'undefined') {
  Object.assign(window, {
    __backroomExtensions: {
      extendHost,
      onIdentityReset,
      /** Allocation counts: hosts built (ever), live lifetimes, mounts, registry subscriptions and theme observers. */
      stats: () => ({ ...counts, subscriptions: subscriptions(), themeObservers: themeObservers() }),
      render(box: HTMLElement, props: ExtensionElementProps<'test'>) {
        const root = createRoot(box)
        const show = (next: ExtensionElementProps<'test'>) => flushSync(() => root.render(<ExtensionElement {...next} />))
        show(props)
        return { update: show, unmount: () => flushSync(() => root.unmount()) }
      },
    },
  })
}
