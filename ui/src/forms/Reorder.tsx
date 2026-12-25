import { GripVertical } from 'lucide-react'
import { type PointerEvent, type ReactNode, useEffect, useLayoutEffect, useRef } from 'react'
import { DropdownMenu } from '../components/ui'
import { announce, REORDER_HINT } from '../lib/announce'
import { t } from '../i18n'

/** Moves the item at `from` to `to` (a place in the list after the move); `how` says a menu chose the end. */
export type Move = (from: number, to: number, how?: 'top' | 'bottom') => void

export interface Reorder {
  /** Props for the item at `index`: its box, measured while a pointer drags. */
  item: (index: number) => { ref: (element: HTMLElement | null) => void; 'data-reorder-item': '' }
  /** The item's handle; `key` is the item's own, kept as it moves (focus follows it to its new place). */
  handle: (index: number, key: string) => ReactNode
  /**
   * Focuses a handle once the list has rendered again: the item `key`'s at `index` (a move that
   * failed puts it back), or, without `key`, whichever item is at `index` (the moved item left).
   */
  refocus: (index: number, key?: string) => void
}

/** The item's look while a pointer drags it, and the place it would land. */
export const REORDER_ITEM = 'data-[dragging]:opacity-50 data-[drop]:ring-2 data-[drop]:ring-ring'

interface Drag {
  from: number
  to: number
  x: number
  y: number
  on: boolean
  key: (event: KeyboardEvent) => void
}

/**
 * Moving items of a list by a handle: a pointer drag (no native drag and drop), Alt with ↑ or ↓ on the
 * handle, or the handle's menu (a single click, so dragging is never the only way). Each move is
 * announced, and focus stays on the moved item's handle.
 */
export function useReorder({ count, move, name, axis = 'y', bounds, say, busy, beyond }: {
  count: number
  move: Move
  name: (index: number) => string
  axis?: 'x' | 'y'
  /** The first and last index the item at `index` may move to (its run of a grouped list); the whole list by default. */
  bounds?: (index: number) => [number, number]
  /** What a move announces, in place of its place among `count`. */
  say?: (item: string, to: number, how?: 'top' | 'bottom') => string
  /** While true, every handle is disabled (a move is being saved). */
  busy?: boolean
  /**
   * Whether the list goes on past the items shown, before the first and after the last (a page of
   * a longer list): the run at that edge still moves to the top or the bottom from its edge.
   */
  beyond?: { before: boolean; after: boolean }
}): Reorder {
  const span = (index: number): [number, number] => bounds?.(index) ?? [0, count - 1]
  const boxes = useRef<(HTMLElement | null)[]>([])
  // By place and key: two items may share a key (a tag stored twice).
  const handles = useRef(new Map<string, HTMLElement>())
  const drag = useRef<Drag | null>(null)
  // The click a finished (or cancelled) drag ends with doesn't open the menu.
  const dragged = useRef(false)
  const refocus = useRef<{ index: number; key?: string } | null>(null)
  boxes.current.length = count
  // A drag the list outlives leaves no listener behind.
  useEffect(() => () => {
    if (drag.current) window.removeEventListener('keydown', drag.current.key)
    drag.current = null
  }, [])
  // Moving a keyed node can blur it: the moved item's handle takes focus back.
  useLayoutEffect(() => {
    const wanted = refocus.current
    if (wanted === null) return
    refocus.current = null
    if (wanted.key !== undefined) {
      handles.current.get(`${wanted.index}:${wanted.key}`)?.focus()
      return
    }
    for (const [place, element] of handles.current) {
      if (place.startsWith(`${wanted.index}:`)) return element.focus()
    }
  })
  // The run's ends, and whether the list goes on past them (the top or the bottom is elsewhere).
  const open = (index: number) => {
    const [first, last] = span(index)
    return { top: first === 0 && Boolean(beyond?.before), bottom: last === count - 1 && Boolean(beyond?.after) }
  }
  const go = (from: number, to: number, key: string, how?: 'top' | 'bottom') => {
    const [first, last] = span(from)
    // At its run's edge, an item still moves to the list's end when the list goes on past it.
    const further = to === from && how !== undefined && open(from)[how]
    if (busy || to < first || to > last || (to === from && !further)) return
    const item = name(from)
    move(from, to, how)
    refocus.current = { index: to, key }
    announce(say ? say(item, to, how) : t('form.moved', { item, position: to + 1, count }))
  }
  const mark = (to?: number) =>
    boxes.current.forEach((box, index) => {
      box?.toggleAttribute('data-dragging', to !== undefined && index === drag.current?.from)
      box?.toggleAttribute('data-drop', to !== undefined && index === to && to !== drag.current?.from)
    })
  const end = (suppress: boolean) => {
    const current = drag.current
    if (!current) return null
    mark()
    window.removeEventListener('keydown', current.key)
    drag.current = null
    dragged.current = suppress && current.on
    return current
  }
  return {
    item: (index) => ({ ref: (element) => { boxes.current[index] = element }, 'data-reorder-item': '' }),
    handle: (index, key) => {
      const label = t('form.reorder_handle', { item: name(index) })
      const [first, last] = span(index)
      const at = (event: PointerEvent) => (axis === 'x' ? event.clientX : event.clientY)
      return (
        <DropdownMenu
          label={label}
          align="start"
          trigger={
            <button
              type="button"
              ref={(element) => { if (element) handles.current.set(`${index}:${key}`, element); else handles.current.delete(`${index}:${key}`) }}
              aria-label={label}
              aria-describedby={REORDER_HINT}
              aria-disabled={busy || undefined}
              className="inline-flex size-6 shrink-0 cursor-grab touch-none items-center justify-center rounded-sm text-muted-foreground outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring [&_svg]:size-4"
              onPointerDown={(event) => {
                if (event.button !== 0) return
                end(false)
                dragged.current = false
                event.currentTarget.setPointerCapture?.(event.pointerId)
                const key = (keyEvent: KeyboardEvent) => keyEvent.key === 'Escape' && end(true)
                window.addEventListener('keydown', key)
                drag.current = { from: index, to: index, x: event.clientX, y: event.clientY, on: false, key }
              }}
              onPointerMove={(event) => {
                const current = drag.current
                if (!current || (!current.on && Math.hypot(event.clientX - current.x, event.clientY - current.y) < 4)) return
                current.on = true
                // The place in its run: how many of the run's other items have their midpoint before
                // the pointer. Items outside the run (a collapsed group's, which have no box) don't count.
                const place = first + boxes.current.slice(first, last + 1).filter((box, offset) => {
                  if (!box || first + offset === current.from) return false
                  const rect = box.getBoundingClientRect()
                  return (axis === 'x' ? rect.left + rect.width / 2 : rect.top + rect.height / 2) < at(event)
                }).length
                current.to = Math.min(Math.max(place, first), last)
                mark(current.to)
              }}
              onPointerUp={() => {
                const current = end(true)
                if (current?.on) go(current.from, current.to, key)
              }}
              onPointerCancel={() => end(false)}
              onLostPointerCapture={() => end(false)}
              onClick={(event) => {
                if (!dragged.current) return
                dragged.current = false
                event.stopPropagation()
              }}
              onKeyDown={(event) => {
                // A key press is no drag's click: Enter and Space open the menu.
                dragged.current = false
                if (!event.altKey || (event.key !== 'ArrowUp' && event.key !== 'ArrowDown')) return
                // Prevented, so the menu doesn't open on the arrow.
                event.preventDefault()
                go(index, index + (event.key === 'ArrowUp' ? -1 : 1), key)
              }}
            >
              <GripVertical />
            </button>
          }
          items={[
            { label: t('form.move_up'), disabled: busy || index === first, onSelect: () => go(index, index - 1, key) },
            { label: t('form.move_down'), disabled: busy || index === last, onSelect: () => go(index, index + 1, key) },
            { label: t('form.move_top'), disabled: busy || (index === first && !open(index).top), onSelect: () => go(index, first, key, 'top') },
            { label: t('form.move_bottom'), disabled: busy || (index === last && !open(index).bottom), onSelect: () => go(index, last, key, 'bottom') },
          ]}
        />
      )
    },
    refocus: (index, key) => {
      refocus.current = { index, key }
    },
  }
}

/** `list` with the item at `from` moved to `to`. */
export function moved<T>(list: T[], from: number, to: number): T[] {
  const next = [...list]
  next.splice(to, 0, ...next.splice(from, 1))
  return next
}
