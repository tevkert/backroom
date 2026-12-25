// Explore's URL helpers, apart from its screen (a part loaded on demand), so the list page and its
// route preload use them without pulling the screen into the entry.

/** Explore's own URL keys; the list's (`filter[..]`, `q`, `view`, `trashed`) are shared with the list. */
export const KEYS = new Set(['explore', 'measure', 'by', 'over', 'range', 'top'])

/** Whether the URL asks for Explore. */
export const exploring = (search: string) => new URLSearchParams(search).get('explore') === '1'

/** `list` (a list search, `''` or `?…`) with Explore's keys from `search` kept after it. */
export function keepExplore(list: string, search: string): string {
  const own = [...new URLSearchParams(search)].filter(([key]) => KEYS.has(key))
  if (own.length === 0) return list
  const kept = new URLSearchParams(own).toString()
  return list ? `${list}&${kept}` : `?${kept}`
}
