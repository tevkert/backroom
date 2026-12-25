// How filter changes land in the browser's history. A session is one filter field edited in one
// open surface (a pill's or chip's panel, or the "+ Filter" menu): its first change pushes an entry
// and the rest replace it, so Back undoes "the filter I just set" rather than each checkbox. A
// change that brings the URL back to where the session started steps back instead of pushing a copy
// of the entry before it. Removing a chip, switching its operator, a toggle, Clear and Shift+F are
// one entry each.
import { useRef } from 'react'
import { navigate } from '../router'
import { type Condition, listSearch, parseListState } from './listState'
import { replaceField } from './filters'

interface Session {
  field: string
  /** The URL's query when the session started. */
  start: string
  /** Whether the session has its own history entry yet. */
  pushed: boolean
}

export interface FilterHistory {
  /** The conditions as last written (ahead of the committed URL while a write is on its way). */
  conditions: () => Condition[]
  /** Starts a session for `field` (its panel opened, or the menu entered it). */
  begin: (field: string) => void
  /** Ends the open session: closing writes nothing. */
  end: () => void
  /** `field`'s conditions changed inside a session (one is started for a new field). */
  change: (field: string, next: Condition[]) => void
  /** A change that is its own history entry: every condition, as given. */
  discrete: (next: Condition[]) => void
}

/** `query` as the list writes it, so two spellings of one state compare equal. */
const normalized = (query: string, named: ReadonlySet<string>) => listSearch({ ...parseListState(query, named) })

/**
 * The filter history of the list at `base`, whose committed query is `query`. Writes read the
 * state they change from `latest`, set synchronously as each write goes out: a step back lands a
 * moment later (`popstate`), and a click in between must not read the URL from before it. A write
 * asked for while a step back is on its way waits for it. `keep` adds what the list's own query
 * leaves out to each written address (the Explore tab's pickers, while it is open).
 */
export function useFilterHistory(base: string, query: string, named: ReadonlySet<string>, keep?: (search: string) => string): FilterHistory {
  const latest = useRef(normalized(query, named))
  const seen = useRef(query)
  if (seen.current !== query) {
    seen.current = query
    latest.current = normalized(query, named)
  }
  // The list and its named filters as of this render, for writes made from older closures.
  const place = useRef({ base, named, keep })
  place.current = { base, named, keep }
  const session = useRef<Session | null>(null)
  const backing = useRef(false)
  const queued = useRef<(() => void) | null>(null)

  const api = useRef<FilterHistory | null>(null)
  if (!api.current) {
    const state = () => parseListState(latest.current, place.current.named)
    const write = (search: string, replace: boolean) => {
      latest.current = search
      navigate(place.current.base + (place.current.keep?.(search) ?? search), { replace })
    }
    const back = (to: string) => {
      latest.current = to
      backing.current = true
      const landed = () => {
        window.removeEventListener('popstate', landed)
        clearTimeout(timer)
        backing.current = false
        const next = queued.current
        queued.current = null
        next?.()
      }
      window.addEventListener('popstate', landed)
      // A browser that never reports the step (none should) doesn't hold writes back for long.
      const timer = setTimeout(landed, 1000)
      window.history.back()
    }
    const searchWith = (conditions: Condition[]) => listSearch({ ...state(), page: 1, conditions })
    const self: FilterHistory = {
      conditions: () => state().conditions,
      begin: (field) => {
        session.current = { field, start: latest.current, pushed: false }
      },
      end: () => {
        session.current = null
      },
      change: (field, next) => {
        if (backing.current) {
          queued.current = () => self.change(field, next)
          return
        }
        const current = latest.current
        const search = searchWith(replaceField(state().conditions, field, next))
        if (search === current) return
        let open = session.current
        if (!open || open.field !== field) open = session.current = { field, start: current, pushed: false }
        if (open.pushed && search === open.start) {
          // Back where the session started: its entry goes, rather than a second copy of the start.
          open.pushed = false
          back(search)
          return
        }
        write(search, open.pushed)
        open.pushed = true
      },
      discrete: (next) => {
        if (backing.current) {
          queued.current = () => self.discrete(next)
          return
        }
        session.current = null
        const search = searchWith(next)
        if (search !== latest.current) write(search, false)
      },
    }
    api.current = self
  }
  return api.current
}
