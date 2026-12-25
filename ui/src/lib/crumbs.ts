import { useEffect, useSyncExternalStore } from 'react'

/**
 * Record titles for the breadcrumb trail: a record page reports its title once it has loaded, so
 * the crumb reads "A-1008" instead of the record's key. Until then (or without a title) the crumb
 * shows a short form of the key.
 */
const titles = new Map<string, string>()
const listeners = new Set<() => void>()

const keyOf = (slug: string, id: string) => `${slug}\u0000${id}`

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** Remembers `title` as the record's crumb (a `null` title forgets it). */
export function setRecordTitle(slug: string, id: string, title: string | null) {
  const key = keyOf(slug, id)
  if ((titles.get(key) ?? null) === title) return
  if (title === null) titles.delete(key)
  else titles.set(key, title)
  for (const listener of listeners) listener()
}

/** The record's reported title, if any. */
export function useRecordTitle(slug: string | null | undefined, id: string | null | undefined): string | null {
  return useSyncExternalStore(subscribe, () => (slug && id ? titles.get(keyOf(slug, id)) ?? null : null))
}

/** Reports a record's title to the breadcrumb trail while mounted. */
export function useReportTitle(slug: string, id: string | null, title: string | null) {
  useEffect(() => {
    if (id !== null) setRecordTitle(slug, id, title)
  }, [slug, id, title])
}

/** A key short enough for a crumb: a long one (a UUID) keeps its first 8 characters. */
export function shortKey(id: string): string {
  return id.length > 12 ? `#${id.slice(0, 8)}…` : `#${id}`
}
