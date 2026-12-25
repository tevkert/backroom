import { type ReactNode, useMemo, useSyncExternalStore } from 'react'
import type { JsonSchema } from '../api/types'
import { pageNonce } from '../lib/brand'
import { optionLabel } from '../lib/utils'
import type { DisplayHostV1, DisplayPlacement } from './abi'
import { Mounted } from './ExtensionElement'
import { adoptedSheets, declaration, isLive, subscribe, useWatched } from './registry'

/** A field's display element tag, live or not. */
export const displayTag = (field: JsonSchema | undefined): string | undefined => field?.['x-admin']?.display_element?.tag

const subscribeNone = () => () => {}

/**
 * The live display element of each field a placement renders. One registry subscription for the
 * whole placement (none when no field has a display element), and a re-render only when one of
 * its own tags becomes live or breaks. Pass only the fields the placement draws: each tag's
 * undefined warning is armed while a placement holds it.
 */
export function useDisplays(fields: readonly (JsonSchema | undefined)[]): (field: JsonSchema | undefined) => string | null {
  const tags = [...new Set(fields.map(displayTag).filter((tag): tag is string => Boolean(tag)))]
  const key = tags.join(' ')
  useWatched(tags)
  const live = useSyncExternalStore(tags.length ? subscribe : subscribeNone, () => tags.map((tag) => (isLive(tag) ? '1' : '0')).join(''))
  return useMemo(() => {
    const shown = new Set(key ? key.split(' ').filter((_, index) => live[index] === '1') : [])
    return (field) => {
      const tag = displayTag(field)
      return tag && shown.has(tag) ? tag : null
    }
  }, [key, live])
}

/**
 * A display element's label: the option label of an enum, an integer with choices or a labelled
 * boolean; `null` for anything else, and for `null` (whose option label would read "Null").
 */
export function displayLabel(schema: JsonSchema | undefined, value: unknown): string | null {
  if (value === null || value === undefined) return null
  if (schema?.enum) return optionLabel(schema, value)
  const named = schema?.oneOf?.some((branch) => branch.const !== undefined && branch.const !== null && branch.const === value && branch.title)
  return named ? optionLabel(schema, value) : null
}

/** What a display element is told about its value: these, its `context` and its `host`. */
export function displayProps(value: unknown, label: string | null, schema: JsonSchema) {
  return { value, label, schema }
}

const hosts = new Map<string, { sheets: readonly CSSStyleSheet[]; host: DisplayHostV1 }>()

/**
 * The display host of `tag`: one frozen object for every display element of the tag, rebuilt only
 * when its extension's sheets arrive late. It holds no closure, signal or request.
 */
export function displayHost(tag: string): DisplayHostV1 {
  const sheets = adoptedSheets(tag)
  const cached = hosts.get(tag)
  if (cached && cached.sheets === sheets) return cached.host
  const host: DisplayHostV1 = Object.freeze({ abi: 1, nonce: pageNonce(), stylesheets: declaration(tag)?.stylesheets ?? Object.freeze([]), adoptedStyleSheets: sheets })
  hosts.set(tag, { sheets, host })
  return host
}

interface DisplayValueProps {
  tag: string
  value: unknown
  schema: JsonSchema
  resource: string
  recordId: string | null
  placement: DisplayPlacement
}

/** A live display element showing one value. */
export function DisplayValue({ tag, value, schema, resource, recordId, placement }: DisplayValueProps) {
  const field = schema['x-admin']?.name ?? ''
  return (
    <Mounted
      tag={tag}
      display
      scope={false}
      fallback={null}
      props={{ ...displayProps(value, displayLabel(schema, value), schema), host: displayHost(tag) }}
      context={{ resource, recordId, field, placement }}
    />
  )
}

/**
 * The body a placement hands `Value` for a field: its display element when `tag` is live and the
 * row has the key, else `undefined` (the built-in value). An absent key mounts nothing.
 */
export function displayBody(tag: string | null, row: Record<string, unknown> | null | undefined, schema: JsonSchema, at: Omit<DisplayValueProps, 'tag' | 'value' | 'schema'>): ReactNode | undefined {
  const name = schema['x-admin']?.name
  if (!tag || !row || !name || !Object.hasOwn(row, name)) return undefined
  return <DisplayValue tag={tag} value={row[name]} schema={schema} {...at} />
}
