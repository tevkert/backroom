import { createContext, type ReactNode, useContext, useLayoutEffect, useMemo, useRef, useState } from 'react'

/** The longest a tab panel keeps the previous panel's height while the new one loads. */
export const TAB_LOCK_MAX_MS = 1000

type Settle = { report: (settled: boolean) => void; leave: () => void }
const TabSettled = createContext<Settle | null>(null)

/**
 * A tab whose content loads tells its `TabPanel` when it has settled (its data, or its error, is
 * shown). A tab that never calls this is settled as soon as it renders.
 */
export function useTabSettled(settled: boolean) {
  const panel = useContext(TabSettled)
  useLayoutEffect(() => {
    panel?.report(settled)
  }, [panel, settled])
  useLayoutEffect(() => () => panel?.leave(), [panel])
}

/**
 * A record's tab panel. On a tab change it keeps the previous panel's height (`min-height`) until
 * the new panel has settled, or `TAB_LOCK_MAX_MS` at most. Without it the page would drop to the
 * new tab's placeholder and grow again when its content lands, two changes in height, and a page
 * scrolled down would jump as the shorter document clamps its scroll. With it there is one change,
 * when the content arrives.
 */
export function TabPanel({ tab, children }: { tab: string; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  const [shownTab, setShownTab] = useState(tab)
  const [lock, setLock] = useState<number | null>(null)
  // Whether the mounted tab reported that it is still loading.
  const waiting = useRef(false)
  if (shownTab !== tab) {
    setShownTab(tab)
    // The previous panel is still in the document while this render runs: its height is the lock.
    setLock(box.current?.offsetHeight || null)
  }
  const settle = useMemo<Settle>(() => ({
    report: (settled) => {
      waiting.current = !settled
      if (settled) setLock(null)
    },
    // A tab that leaves while loading is no longer waited for (the next tab reports for itself).
    leave: () => {
      waiting.current = false
    },
  }), [])
  // Runs after the new tab's own layout effects, so it knows whether that tab is still loading.
  useLayoutEffect(() => {
    if (lock === null) return
    if (!waiting.current) {
      setLock(null)
      return
    }
    const timer = setTimeout(() => setLock(null), TAB_LOCK_MAX_MS)
    return () => clearTimeout(timer)
  }, [lock, shownTab])
  return (
    <div ref={box} data-tab-panel style={lock !== null ? { minHeight: lock } : undefined}>
      <TabSettled.Provider value={settle}>{children}</TabSettled.Provider>
    </div>
  )
}
