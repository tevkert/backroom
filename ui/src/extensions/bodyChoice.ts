// Whether an extension element or backroom's own UI draws a body: a form element's group, or a
// screen. The element starts pending (mounted but hidden), becomes the body when it calls `ready()`
// in time, and gives way for good on the deadline, a failed module, a throw, `decline()` or the
// person's switch. A late definition never takes back a body the standard UI already drew.
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import { declaration, isBroken, requestTags, subscribe, useDefined } from './registry'
import { usePendingFlag } from '../lib/pending'

export type BodyState = 'pending' | 'custom' | 'native'

/** Why the standard UI took over: the person chose it, or the element failed in one of these ways. */
export type NativeCause = 'switch' | 'deadline' | 'decline' | 'broken'

/** How long an element waits to become the body. */
export const readyWait = (): number => (__BACKROOM_TEST__ ? ((window as unknown as { __backroomFormReadyMs?: number }).__backroomFormReadyMs ?? 3000) : 3000)

export interface BodyChoiceOptions {
  /** Where it starts: `native` when the choice was already made for this mount. */
  start: 'pending' | 'native'
  /** The console's notice when it gives way, before the reason (`the form element \`x\` of \`Pricing\` gave way to the standard fields`). */
  notice: string
  /** Load the tag's module (default): a body that isn't shown yet asks for nothing. */
  load?: boolean
  /** Runs once, before the state turns native. */
  onNative?: (cause: NativeCause) => void
  /** Runs once, before the state turns custom. */
  onCustom?: () => void
}

export interface BodyChoice {
  state: BodyState
  /** The state as of the latest call, ahead of the render that shows it. */
  now: () => BodyState
  /** Whether the element's mount still counts: false once it gave way or unmounted. */
  alive: () => boolean
  /** The tag is defined and the element can mount. */
  live: boolean
  broken: boolean
  /** Whether the element is mounted: live (or mounted before it broke), and not yet given way. */
  attached: boolean
  /** The pending body's skeleton is due. */
  placeholder: boolean
  /** The element's `ready()` and `decline()`: the same functions for the whole mount. */
  ready: () => void
  decline: (reason?: string) => void
  /** Gives way to the standard UI; `''` logs nothing (the person chose it). */
  toNative: (why: string, cause: NativeCause) => void
}

/** The body choice for one mount of an element. Remount (a new `key`) to start again. */
export function useBodyChoice(tag: string, options: BodyChoiceOptions): BodyChoice {
  const [state, setState] = useState<BodyState>(options.start)
  const current = useRef<BodyState>(state)
  const alive = useRef(true)
  const latest = useRef(options)
  latest.current = options
  const live = useDefined(tag)
  const [since] = useState(() => performance.now())
  const placeholder = usePendingFlag(state === 'pending', since) === 'shown'

  const stable = useRef<Pick<BodyChoice, 'now' | 'alive' | 'ready' | 'decline' | 'toNative'>>(null)
  // The deadline counts from the mount, not from when the element finished connecting: a slow
  // connection spends the wait, and a `ready()` after it is too late.
  const wait = useRef({ ms: 0, until: 0 })
  if (!stable.current) {
    const ms = readyWait()
    wait.current = { ms, until: since + ms }
    const late = () => toNative(`not ready after ${ms} ms`, 'deadline')
    const toNative = (why: string, cause: NativeCause) => {
      if (current.current === 'native') return
      if (why) console.warn(`backroom: ${latest.current.notice}: ${why}`)
      latest.current.onNative?.(cause)
      current.current = 'native'
      alive.current = false
      setState('native')
    }
    stable.current = {
      now: () => current.current,
      alive: () => alive.current,
      ready: () => {
        if (!alive.current || current.current !== 'pending') return
        if (performance.now() > wait.current.until) return late()
        latest.current.onCustom?.()
        current.current = 'custom'
        setState('custom')
      },
      decline: (reason?: string) => {
        if (!alive.current) return
        toNative(`declined${reason ? ` (${reason})` : ''}`, 'decline')
      },
      toNative,
    }
  }
  const { toNative } = stable.current

  // The module loads with the body; a tag that can't load or broke gives way at once.
  const load = options.load !== false
  useEffect(() => {
    if (load) requestTags([tag])
  }, [tag, load])
  // Its own subscription: a module that fails to load leaves the tag undefined, so `live` doesn't move.
  const broken = useSyncExternalStore(subscribe, () => !declaration(tag) || isBroken(tag))
  useLayoutEffect(() => {
    if (broken && current.current !== 'native') toNative(declaration(tag) ? 'the element failed' : 'the element isn\'t declared', 'broken')
  })
  useEffect(() => {
    if (state !== 'pending') return
    const { ms, until } = wait.current
    const timer = setTimeout(() => current.current === 'pending' && toNative(`not ready after ${ms} ms`, 'deadline'), Math.max(0, until - performance.now()))
    return () => clearTimeout(timer)
  }, [state])
  // The mount ends: its `ready` and `decline` stop counting. Armed in the body too: a development
  // double mount runs the cleanup once before the real mount. Not once the standard UI took over:
  // an element that declined while it connected stays retired. A layout cleanup, run before the
  // element's own (it is a child): an element called as it is detached finds itself retired.
  useLayoutEffect(() => {
    if (current.current !== 'native') alive.current = true
    return () => {
      alive.current = false
    }
  }, [])

  // A tag that breaks stops being live at once; the element it mounted stays until the body is
  // native, so it is retired, and focus in it noted, before it is detached.
  const mounted = useRef(false)
  if (live) mounted.current = true
  return { state, live, broken, placeholder, attached: (live || mounted.current) && state !== 'native', ...stable.current }
}
