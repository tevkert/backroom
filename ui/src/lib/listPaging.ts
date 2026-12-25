import type { ResourceSchema } from '../api/types'
import { currentGeneration, identityChangeCount } from './data'
import { continuation } from './cursors'
import { listKey } from './keys'

/**
 * On a list that pages by cursor, a page after the first that a shown reply handed a cursor for
 * reads by that cursor; any other (a deep link, a reload, a refused cursor) reads by its number.
 * The address keeps `?page=n` either way.
 */
export function byCursor(resource: ResourceSchema, page: number, offset: string): string {
  const cursor = resource.paging === 'cursor' && page > 1 ? continuation(listKey(resource.slug, offset), currentGeneration(), identityChangeCount()) : null
  if (!cursor) return offset
  const params = new URLSearchParams(offset.slice(1))
  params.delete('page')
  params.set('cursor', cursor)
  return `?${params}`
}
