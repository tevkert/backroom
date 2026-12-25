import { type RefObject, useCallback, useEffect, useLayoutEffect, useState, useSyncExternalStore } from 'react'

/**
 * A typed search or filter value: `input` follows the box, `settled` follows it `ms` after the last
 * keystroke, and `reset` sets both at once (for Clear, or Enter): the pending timer is dropped with
 * it, so the value never settles twice.
 */
export function useTyped<T>(initial: T, ms = 150): [T, T, (value: T) => void, (value: T) => void] {
  const [input, setInput] = useState(initial)
  const [settled, setSettled] = useState(initial)
  useEffect(() => {
    if (input === settled) return
    const timer = setTimeout(() => setSettled(input), ms)
    return () => clearTimeout(timer)
  }, [input, settled, ms])
  const reset = useCallback((value: T) => {
    setInput(value)
    setSettled(value)
  }, [])
  return [input, settled, setInput, reset]
}

/**
 * Whether the media query `query` matches, kept current as the window changes, and right from the
 * first render (so a layout that depends on it never paints the other way first). Without
 * `matchMedia` (tests, old engines) it is `fallback`.
 */
export function useMedia(query: string, fallback = false): boolean {
  const subscribe = useCallback((changed: () => void) => {
    const list = typeof window !== 'undefined' ? window.matchMedia?.(query) : undefined
    list?.addEventListener?.('change', changed)
    return () => list?.removeEventListener?.('change', changed)
  }, [query])
  const read = () => (typeof window !== 'undefined' && window.matchMedia ? window.matchMedia(query).matches : fallback)
  return useSyncExternalStore(subscribe, read, () => fallback)
}

/** A page number that returns to 1 whenever `query` changes, without an extra request. */
export function usePage(query: string): [number, (page: number) => void] {
  const [paging, setPaging] = useState({ query, page: 1 })
  if (paging.query !== query) setPaging({ query, page: 1 })
  const page = paging.query === query ? paging.page : 1
  const setPage = useCallback((next: number) => setPaging({ query, page: next }), [query])
  return [page, setPage]
}

/**
 * Whether a sideways scroller has more content past its start and its end edge, for a fade or
 * shadow that says "there is more" (a clipped column or tab otherwise reads as a broken render).
 * `content` is what grows inside it (rows arriving widen it without resizing the scroller).
 */
export function useScrollEdges(box: RefObject<HTMLElement | null>, content?: RefObject<HTMLElement | null>): { start: boolean; end: boolean } {
  const [edges, setEdges] = useState({ start: false, end: false })
  useLayoutEffect(() => {
    const element = box.current
    if (!element) return
    const measure = () => {
      const start = element.scrollLeft > 1
      const end = element.scrollLeft + element.clientWidth < element.scrollWidth - 1
      setEdges((current) => (current.start === start && current.end === end ? current : { start, end }))
    }
    measure()
    element.addEventListener('scroll', measure, { passive: true })
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(measure)
    observer?.observe(element)
    if (content?.current) observer?.observe(content.current)
    return () => {
      element.removeEventListener('scroll', measure)
      observer?.disconnect()
    }
  }, [box, content])
  return edges
}

/**
 * While `bar` sticks to the bottom of the screen, `--backroom-bottom-inset` on the root holds its
 * height (plus its gap), so things fixed there (an extension's launcher) can sit above it instead of
 * covering its buttons. `shown` changes when the bar mounts or goes, and is `false` while there is none.
 */
export function useBottomInset(bar: RefObject<HTMLElement | null>, shown: unknown) {
  useLayoutEffect(() => {
    const element = bar.current
    if (!element || !shown) return
    const root = document.documentElement
    const write = () => root.style.setProperty('--backroom-bottom-inset', `${Math.ceil(element.getBoundingClientRect().height) + 8}px`)
    write()
    const observer = typeof ResizeObserver === 'undefined' ? null : new ResizeObserver(write)
    observer?.observe(element)
    return () => {
      observer?.disconnect()
      root.style.removeProperty('--backroom-bottom-inset')
    }
  }, [bar, shown])
}

const PHONE = '(max-width: 39.99rem)'

function subscribePhone(changed: () => void): () => void {
  const query = typeof window.matchMedia === 'function' ? window.matchMedia(PHONE) : null
  query?.addEventListener?.('change', changed)
  return () => query?.removeEventListener?.('change', changed)
}

/** Whether the window is phone-sized (below `sm`): panels open as bottom sheets there. */
export function usePhone(): boolean {
  return useSyncExternalStore(subscribePhone, () => (typeof window.matchMedia === 'function' ? window.matchMedia(PHONE).matches : false), () => false)
}
