import { ChevronDown } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { ApiError, api } from '../api/client'
import type { ResourceField, WriteReply } from '../api/types'
import { t } from '../i18n'
import { afterWrite, startWrite, writeCurrent, writeLanded } from '../lib/data'
import { cn, optionLabel, optionsOf } from '../lib/utils'
import { useToast } from './feedback'
import { Dot, DropdownMenu, type MenuItem } from './ui'
import { badgeTone } from './Value'
import { apiPath } from '../api/paths'

/** A cell's value while its write is in flight. */
interface Pending {
  field: string
  value: unknown
}

/** A written cell's value, shown until the list it was written on is replaced. */
interface Settled {
  value: unknown
  /** The list reply current when the write answered. */
  on: unknown
}

/** Whether a list cell edits `field` in place for this actor. */
export function editableOnIndex(field: ResourceField, canUpdate: boolean): boolean {
  const admin = field['x-admin']
  return Boolean(admin?.editable_on_index && admin.writable_on_update && canUpdate)
}

/**
 * Writes of single list cells through the record's ordinary update: one column, the row's version as
 * `If-Match`. A row takes one write at a time (its other cells wait, disabled), and a row without a
 * known version takes none. The next write on a row sends the version the last one answered until
 * the list, read again, carries a newer one. A refused write puts the cell back, says why, and reads
 * the list again. `held` says whether another write (a one-click run) holds the row.
 */
export function useInlineEdits(slug: string, versions: Record<string, string> | null | undefined, list: unknown, held: (key: string) => boolean = () => false) {
  const toast = useToast()
  const [pending, setPending] = useState<Record<string, Pending>>({})
  const [settled, setSettled] = useState<Record<string, Record<string, Settled>>>({})
  // Rows with a write in flight, read and set synchronously so two quick clicks can't both start one.
  const inflight = useRef(new Set<string>())
  // By row: the version a write answered, and the list version current when it answered.
  const carried = useRef(new Map<string, { from: string; version: string }>())
  const latest = useRef({ versions, list, held })
  latest.current = { versions, list, held }

  // Once the list is read again, its rows say what they hold: written cells let go, and so does a
  // carried version the list has moved from (a row's version can come back to an older one).
  useEffect(() => {
    for (const [key, last] of carried.current) {
      if (last.from !== latest.current.versions?.[key]) carried.current.delete(key)
    }
    setSettled((current) => {
      let changed = false
      const kept: Record<string, Record<string, Settled>> = {}
      for (const [key, cells] of Object.entries(current)) {
        const still = Object.entries(cells).filter(([, cell]) => cell.on === list)
        if (still.length !== Object.keys(cells).length) changed = true
        if (still.length) kept[key] = Object.fromEntries(still)
      }
      return changed ? kept : current
    })
  }, [list])

  /** The version the next write on `key` sends: the last answer while the list hasn't moved past it. */
  const versionOf = useCallback((key: string): string | undefined => {
    const listed = latest.current.versions?.[key]
    const last = carried.current.get(key)
    return last && last.from === listed ? last.version : listed
  }, [])

  const write = useCallback(
    async (key: string, field: ResourceField, value: unknown) => {
      const name = field['x-admin']!.name!
      const version = versionOf(key)
      // Without a version the update would skip its stale check, so nothing is sent.
      if (inflight.current.has(key) || latest.current.held(key) || !version) return
      inflight.current.add(key)
      setPending((current) => ({ ...current, [key]: { field: name, value } }))
      const ticket = startWrite(`inline:${slug}:${key}`)
      try {
        const reply = await api.patch<WriteReply>(apiPath.record(slug, key), { [name]: value }, version, slug)
        if (!writeCurrent(ticket, [])) return
        const listed = latest.current.versions?.[key]
        if ('version' in reply && reply.version && listed) carried.current.set(key, { from: listed, version: reply.version })
        setSettled((current) => ({ ...current, [key]: { ...current[key], [name]: { value, on: latest.current.list } } }))
      } catch (reason) {
        if (!writeLanded(ticket, [])) return
        // Whatever the row holds now, the list read again will say.
        carried.current.delete(key)
        setSettled((current) => {
          if (!current[key]?.[name]) return current
          const { [name]: _reverted, ...cells } = current[key]
          return { ...current, [key]: cells }
        })
        // A read-only view-as session already says why, once, for every refused write.
        const readOnly = reason instanceof ApiError && reason.body.key === 'impersonation.read_only'
        if (!readOnly) {
          const own = reason instanceof ApiError ? reason.body.fields?.[name]?.[0] : undefined
          toast({ tone: 'critical', title: t('form.save_failed'), description: own ?? (reason instanceof Error ? reason.message : String(reason)) })
        }
        afterWrite(slug)
      } finally {
        inflight.current.delete(key)
        setPending((current) => {
          const { [key]: _done, ...rest } = current
          return rest
        })
      }
    },
    [slug, toast, versionOf],
  )

  return useMemo(
    () => ({
      /** The value a cell shows: its write's while in flight or not yet read back, else the row's. */
      shown: (key: string, name: string, value: unknown) => {
        if (pending[key]?.field === name) return pending[key].value
        const cell = settled[key]?.[name]
        return cell && cell.on === list ? cell.value : value
      },
      /** Whether `key` has a write in flight, or (with `name`) whether that write is this cell's. */
      busy: (key: string, name?: string) => Boolean(pending[key] && (name === undefined || pending[key].field === name)),
      /** Whether a cell write on `key` is in flight, as of now (not of the last render). */
      inFlight: (key: string) => inflight.current.has(key),
      versionOf,
      write,
    }),
    [pending, settled, list, versionOf, write],
  )
}

/**
 * A list cell's control for a bool (a switch) or a small enum (a radio menu). Choosing writes at
 * once; the arrow keys in the menu only move between values. A click never opens or selects the row.
 */
export function InlineEdit({ field, value, rowTitle, busy, disabled, onChange }: {
  field: ResourceField
  value: unknown
  rowTitle: string
  /** This cell's write is in flight. */
  busy: boolean
  /** Another cell of the row is being written. */
  disabled: boolean
  onChange: (value: unknown) => void
}) {
  const label = `${field.title}: ${rowTitle}`
  const nullable = Array.isArray(field.type) ? field.type.includes('null') : Boolean(field.oneOf?.some((branch) => branch.type === 'null'))
  if (field['x-admin']?.kind === 'bool' || field.type === 'boolean' || (Array.isArray(field.type) && field.type.includes('boolean'))) {
    const on = value === true
    return (
      <button
        type="button"
        role="switch"
        aria-checked={on}
        aria-label={label}
        aria-description={value === null || value === undefined ? t('form.not_set') : undefined}
        aria-busy={busy || undefined}
        disabled={busy || disabled}
        data-inline-edit={field['x-admin']?.name}
        onClick={() => onChange(!on)}
        className={cn(
          'relative inline-flex h-4.5 w-8 shrink-0 items-center rounded-full border transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-60',
          on ? 'border-brand bg-brand' : 'border-input bg-muted',
        )}
      >
        <span aria-hidden className={cn('inline-block size-3.5 rounded-full bg-surface shadow-xs transition-transform', on ? 'translate-x-3.5' : 'translate-x-0.5')} />
      </button>
    )
  }
  // Picking the value the cell already holds writes nothing.
  const pick = (next: unknown) => () => {
    if (next !== (value ?? null)) onChange(next)
  }
  const items: MenuItem[] = [
    ...(nullable ? [{ label: '—', checked: value === null || value === undefined, onSelect: pick(null) }] : []),
    ...optionsOf(field).map((option) => ({ label: option.label, checked: option.value === value, onSelect: pick(option.value) })),
  ]
  const unset = value === null || value === undefined
  const text = unset ? '—' : optionLabel(field, value)
  return (
    <DropdownMenu
      label={label}
      align="start"
      items={items}
      trigger={
        // One control: the choice's tone dot, its name and the menu arrow inside a single border.
        // A badge inside the border would draw a second box and leave the name less room.
        // Its name starts with the choice it shows, so a voice command that says what is on screen
        // ("Urgent") finds it, and a screen reader says the value before the field and the row.
        <button
          type="button"
          aria-label={`${unset ? t('form.not_set') : text}, ${label}`}
          aria-busy={busy || undefined}
          disabled={busy || disabled}
          data-inline-edit={field['x-admin']?.name}
          className="inline-flex h-6.5 max-w-full cursor-pointer items-center gap-1.5 rounded-md border border-input bg-surface pr-1.5 pl-2 text-xs font-medium whitespace-nowrap text-foreground shadow-xs outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-default disabled:opacity-60"
        >
          {!unset && <Dot tone={badgeTone(field, value)} className="size-1.5 shrink-0" />}
          {/* A long name gives way (truncated) before the arrow, which says this is a menu. */}
          <span data-inline-value className="min-w-0 truncate">{text}</span>
          <ChevronDown aria-hidden className="size-3.5 shrink-0 text-muted-foreground" />
        </button>
      }
    />
  )
}
