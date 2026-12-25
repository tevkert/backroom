// List continuations: the `next_cursor` a shown list page handed out, kept beside the data cache
// under the key its next page's offset read would have, so the page after reads by cursor. A key
// holds the whole list query (sort, filters, page size, grouping, trash, …) and the page, so a
// different query never finds another's cursor. Each entry is stamped with the cache generation
// and identity reset it was recorded under, and nothing stamped otherwise is ever sent.

import type { Key } from './keys'

interface Entry {
  cursor: string
  /** The offset key without its page: every page of one query. */
  family: string
  page: number
  generation: number
  resets: number
}

const MAX = 200
const entries = new Map<string, Entry>()
const listeners = new Set<() => void>()
let version = 0

function changed() {
  version++
  listeners.forEach((listener) => listener())
}

/** The offset key's query split into the key without its page, and the page (1 when absent). */
function split(offsetKey: Key): { family: string; page: number } {
  const params = new URLSearchParams(offsetKey[2] ?? '')
  const page = Number(params.get('page') ?? 1)
  params.delete('page')
  return { family: JSON.stringify([...offsetKey.slice(0, 2), String(params), ...offsetKey.slice(3)]), page }
}

/** The cursor that reads the page `offsetKey` names, when one was recorded under these stamps. */
export function continuation(offsetKey: Key, generation: number, resets: number): string | null {
  const entry = entries.get(JSON.stringify(offsetKey))
  return entry && entry.generation === generation && entry.resets === resets ? entry.cursor : null
}

/**
 * Records what a shown, current reply for the page `offsetKey` names says about the next one
 * (`nextKey`): its `next_cursor`, or without one, that no later page of the query continues.
 */
export function record(offsetKey: Key, nextKey: Key, next: string | null | undefined, generation: number, resets: number) {
  const { family, page } = split(offsetKey)
  if (!next) {
    let dropped = false
    for (const [k, entry] of entries) {
      if (entry.family === family && entry.page > page) dropped = entries.delete(k)
    }
    if (dropped) changed()
    return
  }
  const k = JSON.stringify(nextKey)
  if (entries.get(k)?.cursor === next) return
  entries.delete(k)
  entries.set(k, { cursor: next, family, page: page + 1, generation, resets })
  if (entries.size > MAX) entries.delete(entries.keys().next().value!)
  changed()
}

/**
 * A list read by `url` was refused on its cursor: forgets that cursor when it is still the one
 * recorded under this identity, so the page reads by offset instead. Whether it was a cursor read.
 */
export function refused(url: string, resets: number): boolean {
  const cursor = new URLSearchParams(url.split('?')[1] ?? '').get('cursor')
  if (!cursor) return false
  for (const [k, entry] of entries) {
    if (entry.cursor === cursor && entry.resets === resets) {
      entries.delete(k)
      changed()
    }
  }
  return true
}

/** The offset key the cursor `cursor` was recorded to read. */
export function offsetOf(cursor: string | null): Key | undefined {
  for (const [k, entry] of entries) if (entry.cursor === cursor) return JSON.parse(k)
}

/** Forgets every continuation (an identity change). */
export function clearContinuations() {
  if (!entries.size) return
  entries.clear()
  changed()
}

/** Re-renders a list when its continuations change. */
export function subscribeContinuations(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export const continuationsVersion = () => version
