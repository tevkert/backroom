import { useSyncExternalStore } from 'react'

/** The resolved theme, from the root's `dark` class (`lib/theme.ts`). */
export type ResolvedTheme = 'light' | 'dark'

const resolved = (): ResolvedTheme => (window.document.documentElement.classList.contains('dark') ? 'dark' : 'light')

/**
 * One observer of the root's class for every subscriber: a list of display cells mounts an element
 * per row, and each would otherwise watch `<html>` on its own. The first subscriber starts it, the
 * last one to leave stops it.
 */
const listeners = new Set<() => void>()
let observer: MutationObserver | null = null

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  if (!observer) {
    observer = new MutationObserver(() => {
      for (const notify of [...listeners]) notify()
    })
    observer.observe(window.document.documentElement, { attributes: true, attributeFilter: ['class'] })
  }
  return () => {
    listeners.delete(listener)
    if (!listeners.size) {
      observer?.disconnect()
      observer = null
    }
  }
}

/** How many theme observers are live (0 or 1), for the tests' allocation counts. */
export const themeObservers = (): number => (observer ? 1 : 0)

/** The resolved theme, re-rendering when it changes. */
export function useResolvedTheme(): ResolvedTheme {
  return useSyncExternalStore(subscribe, resolved)
}
