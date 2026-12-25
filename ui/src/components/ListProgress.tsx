import { useEffect, useRef, useState } from 'react'
import { LIST_PROGRESS_MS, now, PROGRESS_MIN_MS } from '../lib/pending'

/**
 * A 2 px hairline along the top of a list's card while the user's change to it loads (a page, a
 * sort, a filter, a view). It takes no layout space, appears `LIST_PROGRESS_MS` after the request
 * started (never when the reply came first), and once shown stays `PROGRESS_MIN_MS` so it never
 * blinks. A background revalidation never shows it: that is what `active` leaves out.
 *
 * Its parent must be positioned (`relative`): the hairline is absolute at its top edge.
 */
export function ListProgress({ active, since }: { active: boolean; since: number | undefined }) {
  const [shown, setShown] = useState(false)
  const shownAt = useRef<number | null>(null)
  const running = active && since !== undefined
  useEffect(() => {
    if (running) {
      if (shown) return
      const timer = setTimeout(() => {
        shownAt.current = now()
        setShown(true)
      }, Math.max(0, since! + LIST_PROGRESS_MS - now()))
      return () => clearTimeout(timer)
    }
    if (!shown) return
    const timer = setTimeout(() => {
      shownAt.current = null
      setShown(false)
    }, Math.max(0, PROGRESS_MIN_MS - (now() - (shownAt.current ?? 0))))
    return () => clearTimeout(timer)
  }, [running, since, shown])
  return <div aria-hidden="true" data-list-progress={shown ? 'shown' : undefined} className="list-progress" />
}
