// A provider's options (`options_with`), read through the cache keyed by their URL.

import { useState } from 'react'
import { useData } from './data'
import type { Key } from './keys'
import { apiPath } from '../api/paths'

/** One offered value: `value` keeps its JSON type. */
export interface Choice {
  value: string | number
  label: string
}

/** Above this many choices a control shows a search box. */
export const SEARCH_ABOVE = 20

const LIMIT = 'limit=200'

/** A field's provider options (`GET /resources/{slug}/options?field=`). */
export const fieldOptionsKey = (slug: string, field: string): Key => ['provided', slug, `field:${field}`]
export const fieldOptionsUrl = (slug: string, field: string) => apiPath.collection(slug, 'options', `?field=${encodeURIComponent(field)}&${LIMIT}`)

/** A list filter's provider options. */
export const filterOptionsKey = (slug: string, name: string): Key => ['provided', slug, `filter:${name}`]
export const filterOptionsUrl = (slug: string, name: string) => apiPath.filterOptions(slug, name, `?${LIMIT}`)

/** A board filter's provider options: the dashboard's, or a page's (after the page's own gate). */
export const boardOptionsKey = (page: string | undefined, name: string): Key => ['provided', '', `board:${page ?? ''}:${name}`]
export const boardOptionsUrl = (page: string | undefined, name: string) =>
  page ? `/pages/${encodeURIComponent(page)}/filters/${encodeURIComponent(name)}/options?${LIMIT}` : `/filters/${encodeURIComponent(name)}/options?${LIMIT}`

/** The choices once loaded (`null` while loading or when `key` is `null`), and a load error. */
export function useProvided(key: Key | null, url: string | null): { choices: Choice[] | null; error: Error | null } {
  const { data, error } = useData<{ data: Choice[] }>(key, url)
  return { choices: data?.data ?? null, error }
}

/**
 * A search term over `choices` (shown above {@link SEARCH_ABOVE}): the choices whose label holds it,
 * plus those in `keep` (the current values), in their order.
 */
export function useSearch(choices: readonly Choice[], keep: readonly string[] = []): { searchable: boolean; term: string; setTerm: (term: string) => void; shown: Choice[] } {
  const [term, setTerm] = useState('')
  const searchable = choices.length > SEARCH_ABOVE
  const needle = term.trim().toLocaleLowerCase()
  const shown = !searchable || !needle ? [...choices] : choices.filter((choice) => keep.includes(String(choice.value)) || String(choice.label).toLocaleLowerCase().includes(needle))
  return { searchable, term, setTerm, shown }
}
