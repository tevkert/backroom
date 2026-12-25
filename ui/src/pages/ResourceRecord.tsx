import { ChevronDown, Copy, CopyPlus, ExternalLink, MoreHorizontal, Pencil, RotateCcw, Trash2, VenetianMask, Zap } from 'lucide-react'
import { type ComponentProps, Fragment, type ReactNode, useEffect, useId, useMemo, useRef, useState } from 'react'
import { ApiError, api, exactJson, integerOrNumber, isGenericInvalid, parseExact, recordChanged } from '../api/client'
import type { ActionOutcome, ActionSchema, DuplicateDraft, JsonSchema, Labels, Manifest, InlineRows, RecordResponse, ResourceDryRun, ResourceSchema, Row, WireLink, WriteReply } from '../api/types'
import { ActionModal, placedIn, type RunEnd } from '../components/ActionModal'
import { runsOnClick, useInstant } from '../lib/instant'
import { ActivityTab } from '../components/Activity'
import { useConfirm, useToast } from '../components/feedback'
import { useViewAs, useViewAsIn } from '../components/Impersonation'
import { PendingBanner } from '../components/PendingBanner'
import { LatestPanel, RelatedTab, type RelatedTabRel } from '../components/RelatedTab'
import { TabPanel } from '../components/TabPanel'
import { APPROVALS_CHANGED, PageHeader } from '../components/Shell'
import { Chips, type FileSource, LinkIcon, linkItems, Value } from '../components/Value'
import { Alert, Button, buttonVariants, Card, CardHeader, Dialog, DropdownMenu, type MenuItem, Pending, Skeleton, Tabs } from '../components/ui'
import { createDefaults, FieldElement, type FormScreen, formFieldsOf, resourceFields, SchemaForm } from '../forms/SchemaForm'
import { requestTags, useBroken } from '../extensions/registry'
import { DetailScreenHost, readScreenChoice, ScreenToggle, useScreenChoice } from '../extensions/screens'
import { InlineTable } from '../forms/InlineRows'
import { Arranged, panelColumns, spanClass, tabOf } from '../forms/Layout'
import { shapeOf } from '../forms/Shapes'
import { visible } from '../forms/when'
import { renderMarkdown } from '../lib/markdown'
import { CreateIntent } from '../lib/createKey'
import { useFailureFocus } from '../lib/failureFocus'
import { errorStampOf, gate, generationStartStamp, keyIdentities, peek, revoke, setData, stampOf, startWrite, storeStamp, useData, useGeneration, useRevoked, type WriteTicket, writeCurrent, writeLanded } from '../lib/data'
import { now, usePendingFlag } from '../lib/pending'
import { PreviewChanges } from './PreviewChanges'
import { recordKey, recordUrl, recordWidgetKey, recordWidgetUrl } from '../lib/keys'
import { Board, Slot } from '../components/Board'
import { ItemSlotCard } from './Dashboard'
import { cn, display, homePath, humanLabel, relativeTime } from '../lib/utils'
import { canGoBack, Link, navigate, useBlocker, useQuery } from '../router'
import { readsAudit } from '../lib/audit'
import { relationHref, viaHref } from '../lib/columns'
import { labelOf, createRecordLabel, newRecordTitle } from '../i18n/manifest'
import { appText, serverText, T, t } from '../i18n'
import { target as mark } from '../lib/landmarks'
import { useReportTitle } from '../lib/crumbs'
import { apiPath, spaPath } from '../api/paths'
import { displayBody, useDisplays } from '../extensions/display'

/** The record page's request: the record with its pending approvals, so the banner, tabs and
 * panels paint in one commit. The route preload and the page share it. */
const WITH_PENDING = '?with=pending'
/** A record opened from Deleted (`?trashed=1`) reads with `trashed=with`, under its own key;
 * both variants hold the record's identity, so a revocation or a write drops them together. */
const WITH_TRASHED = '?with=pending&trashed=with'
const detailRest = (trashed: boolean) => (trashed ? WITH_TRASHED : WITH_PENDING)
export const detailKey = (slug: string, id: string, trashed = false) => recordKey(slug, id, detailRest(trashed))
export const detailUrl = (slug: string, id: string, trashed = false) => recordUrl(slug, id, detailRest(trashed))
/** The duplicate prefill (`GET …/{id}/duplicate`): a record key, so it shares the record's identity. */
const DUPLICATE = '/duplicate'

/** Whether a record route's query opens the record from trash (`?trashed=1`). */
const opensTrashed = (search: string) => new URLSearchParams(search).get('trashed') === '1'

/**
 * The record route's preload: its gate is the record with `with=pending` (and `trashed=with`
 * from Deleted). A navigation to Details also loads the detail screen's module beside it, unless
 * this person chose the standard page; a hover, the trash and another tab load none.
 */
export function preloadRecord(resource: ResourceSchema, id: string, navigationId: number, search: string, actorId: string, { navigation = true }: { navigation?: boolean } = {}) {
  const trashed = opensTrashed(search)
  const screen = resource.screens?.detail
  const tab = new URLSearchParams(search).get('tab')
  if (navigation && screen && !trashed && (tab === null || tab === 'details') && readScreenChoice(actorId, resource.slug, 'detail') === 'custom') requestTags([screen.tag])
  return gate(detailKey(resource.slug, id, trashed), detailUrl(resource.slug, id, trashed), navigationId)
}

/** After a save: the response is what the record pages show next (the pending requests are kept
 * until the record revalidates). Its `labels`, `relations` and `truncated` are the reply's own:
 * a chip shows the reply's label, else the key, never a picker's. */
function storeSaved(slug: string, id: string, response: RecordResponse) {
  const previous = peek<RecordResponse>(detailKey(slug, id))
  // A write reply's links are authoritative (`{}` or none clears them): no fallback.
  setData(detailKey(slug, id), { ...response, links: response.links, pending: previous?.pending }, detailUrl(slug, id))
  setData(recordKey(slug, id), response, recordUrl(slug, id))
}

/**
 * The record header: one fixed box per width (title and description truncate, buttons don't
 * wrap), shared by the placeholder and the record, so the record's arrival never moves it.
 */
function RecordHeader({ title, meta, description, actions }: { title: React.ReactNode; meta?: React.ReactNode; description: React.ReactNode; actions: React.ReactNode }) {
  return (
    <div data-record-header className="mb-4 flex h-14 flex-nowrap items-start justify-between gap-3">
      <div className="min-w-0 flex-1">
        <div className="flex h-7 min-w-0 flex-nowrap items-center gap-2.5">
          <h1 className="min-w-0 truncate text-xl/7 font-semibold tracking-tight">{title}</h1>
          {meta && <span className="shrink-0">{meta}</span>}
        </div>
        <div className="mt-1 h-5 truncate text-sm text-muted-foreground">{description}</div>
      </div>
      <div data-record-actions className="flex h-8 shrink-0 flex-nowrap items-center gap-2">{actions}</div>
    </div>
  )
}

/**
 * A header action's button: disabled with the reason it can't run on this record as its title and
 * description, busy while its one-click run is in flight, or `held` while another one is.
 */
function RefusableButton({ refusal, busy = false, held, children, ...props }: Omit<ComponentProps<typeof Button>, 'disabled'> & { refusal: string | null; busy?: boolean; held?: boolean }) {
  const reason = useId()
  if (refusal === null) return <Button {...props} aria-busy={busy || undefined} disabled={busy || held}>{children}</Button>
  return (
    <>
      <Button {...props} onClick={undefined} disabled title={refusal} aria-describedby={reason}>{children}</Button>
      <span id={reason} hidden>{refusal}</span>
    </>
  )
}

/**
 * The header's button slots, from the manifest: a primary action, Edit, and "⋯" (at most two plus
 * "⋯"); a record opened from Deleted has its built-ins (Restore, Delete permanently) instead.
 */
function buttonSlots(resource: ResourceSchema, trashed: boolean): string[] {
  const abilities = resource.abilities
  const detail = resource.actions.filter((candidate) => placedIn(candidate, 'detail') && Boolean(candidate.builtin) === trashed)
  if (trashed) return detail.map((candidate) => candidate.name)
  const slots: string[] = []
  // A primary record link takes the primary slot, which keeps its box when the record's link is `None`.
  if (detail.some((candidate) => candidate.primary) || resource.record_links?.some((link) => link.primary && link.placement.includes('detail'))) slots.push('primary')
  if (abilities.update) slots.push('edit')
  // A non-primary detail record link is in "⋯" too, and so is "View as …"
  // on the user resource (the slot is kept whether or not this record offers it).
  if (resource.view_as || detail.some((candidate) => !candidate.primary) || abilities.delete || abilities.duplicate || resource.record_links?.some((link) => !link.primary && link.placement.includes('detail'))) slots.push('more')
  return slots
}

/** The placeholder: only the header, in the real header's box; nothing is painted below it. */
function RecordPlaceholder({ resource, trashed, pending }: { resource: ResourceSchema; trashed: boolean; pending: 'idle' | 'waiting' | 'shown' }) {
  return (
    <Pending state={pending === 'idle' ? 'waiting' : pending}>
      <RecordHeader
        title={<Skeleton className="inline-block h-5 w-48 align-middle" />}
        description={<Skeleton className="inline-block h-3.5 w-40 align-middle" />}
        actions={buttonSlots(resource, trashed).map((slot) => <Skeleton key={slot} className={slot === 'more' ? 'h-8 w-8' : 'h-8 w-20'} />)}
      />
    </Pending>
  )
}

/** A record's title from its `title_field`, else its first searchable string field; `null` without one. */
function ownTitle(resource: ResourceSchema, record: Row | null): string | null {
  const name =
    resource.title_field ??
    resource.fields.find((field) => field['x-admin']?.searchable && field.type === 'string')?.['x-admin']?.name ??
    null
  const value = name && record ? record[name] : null
  return value ? display(value) : null
}

/** A record's title: its own (`ownTitle`), else `Label #id`. */
function recordTitle(resource: ResourceSchema, record: Row | null, id: string): string {
  return ownTitle(resource, record) ?? `${resource.label} #${id}`
}

/** Hands the record's title to the breadcrumb trail. */
function TitleCrumb({ resource, id, record }: { resource: ResourceSchema; id: string | null; record: Row | null }) {
  useReportTitle(resource.slug, id, ownTitle(resource, record))
  return null
}

function wide(field: JsonSchema): boolean {
  const kind = field['x-admin']?.kind
  const shape = shapeOf(field)
  return kind === 'text' || kind === 'raw_json' || field['x-admin']?.raw_json === true || (shape ? shape !== 'tags' && shape !== 'multi_select' : field.type === 'object')
}

/** Long text, clamped at six lines with "Show more"; Markdown is rendered in the same clamp. */
function Clamped({ field, value, link, file }: { field: JsonSchema; value: unknown; link?: WireLink; file?: FileSource }) {
  const [open, setOpen] = useState(false)
  const markdown = field['x-admin']?.display?.type === 'markdown' && typeof value === 'string' && !link
  const long = typeof value === 'string' && (value.length > 400 || value.split('\n').length > 6)
  // A text with a display (code, an image URL) or hints (truncate, copy) renders as itself.
  const plain = !field['x-admin']?.hints && (!field['x-admin']?.display || markdown)
  if (!plain) return <Value value={value} schema={field} full link={link} file={file} />
  if (markdown && !long) return renderMarkdown(value)
  if (!markdown && (field['x-admin']?.kind !== 'text' || !long || link)) return <Value value={value} schema={field} full link={link} file={file} />
  return (
    <div>
      <div className={cn(!markdown && 'whitespace-pre-wrap break-words', !open && (markdown ? 'max-h-36 overflow-hidden' : 'line-clamp-6'))}>{markdown ? renderMarkdown(value as string) : (value as string)}</div>
      <button type="button" className="mt-1 text-xs font-medium text-brand hover:underline" onClick={() => setOpen(!open)}>{open ? t('record.show_less') : t('record.show_more')}</button>
    </div>
  )
}

/** A key short enough to sit in a line: a UUID's first block and an ellipsis, anything short as it is. */
function shortKey(key: string): string {
  return key.length > 13 && /^[0-9a-f]{8}-/i.test(key) ? `${key.slice(0, 8)}…` : key
}

export function ResourceDetail({ manifest, resource, id, readOnlySession = false }: { manifest: Manifest; resource: ResourceSchema; id: string; readOnlySession?: boolean }) {
  const search = useQuery()
  const params = new URLSearchParams(search)
  const fromTrash = opensTrashed(search)
  const state = useData<RecordResponse>(detailKey(resource.slug, id, fromTrash), detailUrl(resource.slug, id, fromTrash))
  const record = state.data
  const error = state.error && !record ? state.error.message : null
  const reload = state.reload
  // A change this tab's writes didn't make (a decision whose reply failed but may have committed, a
  // request that expired) changes the banner: a fresh read, never one already in flight that may
  // hold the earlier state. This tab's own writes refetch the record through `afterWrite` alone.
  useEffect(() => {
    const onChange = () => void reload()
    window.addEventListener(APPROVALS_CHANGED, onChange)
    return () => window.removeEventListener(APPROVALS_CHANGED, onChange)
  }, [reload])
  const abilities = resource.abilities
  const [action, setAction] = useState<ActionSchema | null>(null)
  const [ran, setRan] = useState(false)
  const instant = useInstant(resource.slug)
  // The dialog's run, forgotten as the person leaves the page.
  const release = useRef<((end: RunEnd) => void) | null>(null)
  useEffect(() => () => void (release.current = null), [])
  const confirm = useConfirm()
  const viewAs = useViewAs(resource)
  const viewAsElsewhere = useViewAsIn()
  const toast = useToast()
  const restoreAction = resource.actions.find((candidate) => candidate.name === '@restore')
  const auditReader = readsAudit(manifest.actor)
  // A latest panel is a card on Details, not a tab.
  const related = (resource.related ?? []).filter((list) => list.kind !== 'latest')
  const panels = (resource.related ?? []).filter((list) => list.kind === 'latest')
  // The fields the record shows, by their condition on it: a hidden field's tag arms no
  // undefined-tag warning. Before the early returns, so the hooks run on every render.
  const detailFields = useMemo(
    () => (record ? resource.fields.filter((field) => !field['x-admin']?.hide_on_detail && !field['x-admin']?.write_only && field['x-admin']?.many?.mode !== 'tab' && visible(field, resource.fields, record.data)) : []),
    [resource, record],
  )
  // Details, then the resource's second and later field tabs, then related lists and Activity.
  // Details also holds the widgets and latest panels, so it stays; a later field tab with nothing
  // to show on this record isn't offered, and a link to it opens Details.
  const fieldTabs = resource.layout?.tabs ?? []
  const laterTabs = fieldTabs.slice(1).filter((candidate) => !record || detailFields.some((field) => tabOf(field['x-admin'], resource.layout) === candidate.key))
  const tabs = [
    { value: 'details', label: t('form.details') },
    ...laterTabs.map((candidate) => ({ value: `field:${candidate.key}`, label: candidate.label })),
    ...related.map((list) => ({ value: list.key, label: list.label })),
    ...(auditReader ? [{ value: 'activity', label: t('record.activity') }] : []),
  ]
  const requested = params.get('tab') ?? 'details'
  const tab = tabs.some((candidate) => candidate.value === requested) ? requested : 'details'
  const relatedPage = Math.max(1, Number(params.get('page')) || 1)
  const here = spaPath.record(resource.slug, id)
  // A record opened from Deleted keeps `trashed=1` across its tabs.
  const go = (next: string, page = 1) =>
    navigate(
      next === 'details'
        ? `${here}${fromTrash ? '?trashed=1' : ''}`
        : `${here}?${fromTrash ? 'trashed=1&' : ''}tab=${encodeURIComponent(next)}${page > 1 ? `&page=${page}` : ''}`,
    )

  const remove = async () => {
    const title = record ? recordTitle(resource, record.data, id) : t('audit.this', { label: labelOf(resource, true) })
    const soft = Boolean(abilities.soft_delete)
    const { confirmed } = await confirm(
      soft
        ? {
            title: t('record.trash_title', { title }),
            description: restoreAction ? t('list.trash_restorable') : t('list.trash_kept'),
            confirmLabel: t('list.move_to_trash'),
            destructive: true,
          }
        : {
            title: t('record.delete_title', { label: labelOf(resource, true) }),
            description: t('list.delete_description'),
            confirmLabel: t('list.delete'),
            destructive: true,
          },
    )
    if (!confirmed) return
    // The reply's toast and navigation belong to the session it was sent under. Neither carries
    // the record's data, so they also show when only the person's rights changed meanwhile.
    const ticket = startWrite(`delete:${resource.slug}:${id}`)
    try {
      // The write path (`api`) refetches the resource's lists and records (`afterWrite`); this
      // record's own key is dropped, not refetched (it would answer 404).
      const { trashedAt } = await api.delete(apiPath.record(resource.slug, id), record?.version)
      if (!writeLanded(ticket, [])) return
      // Undo's ticket is taken with its toast: an Undo from an older session, or one a newer
      // deletion of this record superseded, does nothing.
      const undo = startWrite(`undo:${resource.slug}:${id}`)
      toast({
        tone: 'positive',
        title: soft ? t('list.moved_to_trash') : t('list.deleted_toast', { label: labelOf(resource) }),
        // Undo restores this deletion only (`if_trashed_at`), offered when the server said this
        // actor may restore this record. It opens the record again only when the restore
        // completed in the session it was sent from.
        action: soft && trashedAt
          ? {
              label: t('list.undo'),
              onSelect: () => {
                if (!writeLanded(undo, [])) return
                const sent = startWrite(`undo:${resource.slug}:${id}`)
                void api
                  .post<ActionOutcome>(apiPath.action(resource.slug, '@restore'), { target_ids: [id], if_trashed_at: trashedAt })
                  .then((result) => {
                    if (result.status === 'completed' && writeCurrent(sent, [detailKey(resource.slug, id)])) navigate(here)
                  })
                  .catch((reason: unknown) => {
                    if (writeLanded(sent, [])) toast({ tone: 'critical', title: t('list.restore_failed'), description: (reason as Error).message })
                  })
              },
            }
          : undefined,
      })
      navigate(homePath(resource))
    } catch (reason) {
      if (!writeLanded(ticket, [])) return
      if (recordChanged(reason)) {
        toast({ tone: 'warning', title: t('record.changed_since'), description: t('record.changed_since_delete') })
        reload()
        return
      }
      toast({ tone: 'critical', title: t('list.delete_failed'), description: (reason as Error).message })
    }
  }

  const displayOf = useDisplays(detailFields)
  // The detail screen draws Details unless the person chose the standard page, or it gave way in
  // this data generation (a fallback is never remembered).
  const declared = resource.screens?.detail ?? null
  const [screenChoice, chooseScreen] = useScreenChoice(manifest.actor.id, resource.slug, 'detail')
  const screenBroken = useBroken(declared?.tag)
  const generation = useGeneration()
  const [fellBack, setFellBack] = useState<number | null>(null)

  // An action may take the record out of this person's reach. Its result is still theirs to read, so
  // the dialog of one that ran outlives the record: the same key wherever the page returns. A form
  // nobody sent goes with it.
  const lastTitle = useRef(id)
  if (record) lastTitle.current = recordTitle(resource, record.data, id)
  const dialogs = (
    <Fragment key="dialogs">
      {instant.result && (
        <ActionModal
          slug={resource.slug}
          action={instant.result.action}
          targetIds={[instant.result.key]}
          titles={[lastTitle.current]}
          noun={resource}
          outcome={instant.result.outcome}
          onClose={instant.dismiss}
        />
      )}
      {action && (record || ran) && (
        <ActionModal
          slug={resource.slug}
          action={action}
          targetIds={[id]}
          titles={[lastTitle.current]}
          noun={resource}
          refusal={record?.actions?.[action.name] ?? null}
          onRun={() => {
            setRan(true)
            return (release.current = instant.hold([id]))
          }}
          onOutcome={(outcome) => release.current?.({ outcome })}
          onClose={() => {
            setAction(null)
            setRan(false)
          }}
          // Only after a completed run (a request sent for approval changed nothing).
          // The write already refetched the record (`afterWrite`); a restored record
          // opens live, a permanently deleted one returns to Deleted.
          onDone={() => {
            // Someone who closed the dialog and left this page stays where they went.
            if (!release.current) return
            if (action.name === '@restore') navigate(here)
            else if (action.name === '@force_delete') navigate(spaPath.list(resource.slug, '?trashed=only'))
          }}
        />
      )}
    </Fragment>
  )

  if (error) return <><Alert tone="critical" title={t('record.load_failed')}>{error}</Alert>{dialogs}</>
  if (!record) return <><RecordPlaceholder resource={resource} trashed={fromTrash} pending={state.pending} />{dialogs}</>
  const data = record.data
  const labels = record.labels ?? {}
  const links = record.links?.[String(data[resource.id_field])] ?? {}
  const readable = (field: JsonSchema) => !field['x-admin']?.write_only
  const statusField =
    resource.fields.find((field) => readable(field) && field['x-admin']?.display?.type === 'badge') ??
    resource.fields.find((field) => field.enum && field['x-admin']?.filterable)
  const updatedAt = resource.fields.some((field) => field['x-admin']?.name === 'updated_at') ? data.updated_at : undefined
  const runnable = record.actions
  const trashed = Boolean(record.trashed)
  // A trashed record offers only the built-ins (Restore, Delete permanently); a live one never does.
  // An action the record names is offered: `null` runs, a reason shows it disabled with that reason
  // (left out with `hide_when_refused`).
  // Why the record refuses `candidate`, in the reader's language: an app's own reason may have a
  // translation in its catalog (the server wrote a keyed one already).
  const refusalOf = (candidate: ActionSchema) => {
    const reason = runnable?.[candidate.name]
    return reason == null ? null : serverText(reason)
  }
  const detailActions = resource.actions.filter(
    (candidate) =>
      placedIn(candidate, 'detail') &&
      (!runnable || (candidate.name in runnable && !(runnable[candidate.name] !== null && candidate.hide_when_refused))) &&
      Boolean(candidate.builtin) === trashed,
  )
  // An instant action runs on the click, against the version this page read; any other opens its dialog.
  const runAction = (candidate: ActionSchema) => {
    if (runsOnClick(candidate)) void instant.run(candidate, id, record.version)
    else setAction(candidate)
  }
  const primaryAction = trashed ? undefined : detailActions.find((candidate) => candidate.primary)
  // The record's links; the primary one is the header's primary slot.
  const recordLinks = trashed ? [] : linkItems(resource, links, 'detail')
  const primaryLink = recordLinks.find((item) => item.primary)
  const linkSlot = !trashed && resource.record_links?.some((link) => link.primary && link.placement.includes('detail'))
  const moreSlot = !trashed && buttonSlots(resource, false).includes('more')
  // On a trashed record the built-ins are header buttons, so the menu doesn't repeat them.
  const menu: (MenuItem | 'separator')[] = detailActions
    .filter((candidate) => candidate !== primaryAction && !trashed)
    .map((candidate): MenuItem | 'separator' => ({
      label: candidate.label,
      icon: <Zap />,
      target: `action:${resource.slug}:${candidate.name}`,
      disabled: refusalOf(candidate) !== null,
      hint: refusalOf(candidate) ?? undefined,
      onSelect: () => runAction(candidate),
    }))
  const otherLinks = recordLinks.filter((item) => !item.primary)
  if (otherLinks.length) menu.unshift(...otherLinks, ...(menu.length ? ['separator' as const] : []))
  if (abilities.duplicate && !trashed) {
    menu.push({ label: t('record.duplicate'), icon: <CopyPlus />, onSelect: () => navigate(spaPath.create(resource.slug, `?from=${encodeURIComponent(id)}`)) })
  }
  // "View as" here, then "View as in {panel}" for each other panel, as flat items.
  const viewAsHere = Boolean(viewAs && record.can_impersonate && !trashed)
  const viewAsIn = trashed ? [] : (record.view_as_in ?? [])
  if (viewAsHere || viewAsIn.length) {
    if (menu.length) menu.push('separator')
    if (viewAs && viewAsHere) menu.push({ label: t('impersonation.ui.start'), icon: <VenetianMask />, target: 'impersonate', onSelect: () => void viewAs(id, recordTitle(resource, data, id)) })
    for (const entry of viewAsIn) {
      menu.push({ label: t('impersonation.ui.view_as_in', { panel: appText(entry.name) }), icon: <VenetianMask />, onSelect: () => void viewAsElsewhere(id, recordTitle(resource, data, id), entry) })
    }
  }
  if (abilities.delete && !trashed) {
    if (menu.length) menu.push('separator')
    menu.push({ label: abilities.soft_delete ? t('list.move_to_trash') : t('list.delete'), icon: <Trash2 />, destructive: true, onSelect: remove })
  }
  const deletedWhen = typeof data.deleted_at === 'string' ? relativeTime(data.deleted_at) : null
  // A record from the trash always shows the standard page.
  const eligible = declared && !trashed && !fromTrash ? declared : null
  const screenShown = Boolean(eligible && screenChoice === 'custom' && fellBack !== generation && !screenBroken)
  // A tab-mode many relation is a tab, not a field.
  // A field whose condition is false on the record is hidden.
  const shown = resource.fields.filter((field) => !field['x-admin']?.hide_on_detail && readable(field) && field['x-admin']?.many?.mode !== 'tab' && visible(field, resource.fields, data))
  /**
   * A field's value: its display element when live (inside the field link and beside the copy
   * button), else its `.element()` read-only, else the built-in value. A key the record doesn't
   * carry mounts neither.
   */
  const withElement = (field: JsonSchema, value: unknown, fieldLabels: Labels[string] | null, builtIn: ReactNode, link?: WireLink) => {
    const name = field['x-admin']!.name!
    if (!Object.hasOwn(data, name)) return builtIn
    const body = displayBody(displayOf(field), data, field, { resource: resource.slug, recordId: id, placement: 'detail' })
    if (body) return <Value value={value} schema={field} full link={link} body={body} />
    const tag = field['x-admin']?.element
    if (!tag) return builtIn
    return (
      <FieldElement
        tag={tag}
        fallback={builtIn}
        value={value}
        schema={field}
        disabled={false}
        readOnly
        invalid={false}
        required={false}
        labels={fieldLabels}
        context={{ resource: resource.slug, action: null, recordId: id, field: name, mode: 'detail' }}
      />
    )
  }
  /** One tab's panels, the top-level ones and the aside, as the form lays them out. */
  const detailLayout = (key: string | null) => (
    <Arranged
      items={shown}
      hints={(field) => field['x-admin'] ?? {}}
      layout={resource.layout}
      tab={key}
      card={(panel, title, items, cardKey) => {
        const cells = items.map((field) => {
              const name = field['x-admin']!.name!
              const value = data[name]
              const label = field['x-admin']?.relation && value !== null && value !== undefined ? labels[name]?.[display(value)] : undefined
              const target = field['x-admin']?.relation?.target_resource
              const link = links[name]
              const via = viaHref(field, data, manifest.resources)
              return (
                <div key={name} className={cn('min-w-0', spanClass(field['x-admin'], wide(field), panel))} {...mark(`field:${name}`)}>
                  <dt className="text-xs font-medium text-muted-foreground">{field.title}</dt>
                  <dd className="mt-1 min-w-0 text-sm break-words [&_time]:whitespace-normal">
                    {withElement(field, value, labels[name] ?? null, field['x-admin']?.inline ? (
                      <InlineTable schema={field} set={record.inline?.[name]} parent={data[resource.id_field]} />
                    ) : field['x-admin']?.relation_kind === 'many' ? (
                      // Chips, labels from the record's sidecar, else the key.
                      <Chips keys={value} labels={labels[name] as Record<string, unknown> | undefined} truncated={record.truncated?.includes(name)} />
                    ) : via ? (
                      <Value value={value} schema={field} full via={via} link={link} />
                    ) : label !== undefined ? (
                      <Value value={value} schema={field} full label={label} href={target ? relationHref(field, value, manifest.resources) : undefined} link={link} />
                    ) : (
                      <Clamped field={field} value={value} link={link} file={{ base: here, trashed }} />
                    ), link)}
                  </dd>
                </div>
              )
            })
        // A group is its list alone: no card, heading or padding.
        if (panel?.group) return <dl key={cardKey} data-group={panel.name} className={cn('grid gap-x-8 gap-y-5', panelColumns(panel))}>{cells}</dl>
        const header = <CardHeader title={title || t('form.details')} description={panel?.description ?? undefined} actions={panel?.collapsed || panel?.collapsible ? <ChevronDown className="size-4 text-muted-foreground" aria-hidden /> : undefined} />
        const list = <dl className={cn('grid gap-x-8 gap-y-5 p-5', panelColumns(panel))}>{cells}</dl>
        // A collapsed panel starts closed here too, as in the form;
        // A collapsible one starts open.
        return panel?.collapsed || panel?.collapsible ? (
          <Card key={cardKey}>
            <details data-collapsible={panel.collapsible || undefined} open={panel.collapsible || undefined}>
              <summary className="cursor-pointer list-none [&::-webkit-details-marker]:hidden">{header}</summary>
              {list}
            </details>
          </Card>
        ) : (
          <Card key={cardKey}>
            {header}
            {list}
          </Card>
        )
      }}
    />
  )

  // Details as the standard page draws it: the widget strip, the field panels and the latest panels.
  const standardDetails = (
    <>
      {/* [trim-2] The record widget strip, its slots from the manifest, before the field panels. */}
      {!trashed && resource.record_widgets?.length ? (
        <Board max={4} label={t('record.widgets')}>
          {resource.record_widgets.map((widget) => (
            <Slot key={widget.id} id={widget.id} span={widget.span} rows={widget.rows} label={widget.title}>
              <ItemSlotCard
                item={{ ...widget, kind: 'widget' }}
                at={(range) => [recordWidgetKey(resource.slug, id, widget.id, range), recordWidgetUrl(resource.slug, id, widget.id, range)]}
                identity={keyIdentities(recordWidgetKey(resource.slug, id, widget.id, null))[0]}
                seam={{ resource: resource.slug, recordId: id }}
              />
            </Slot>
          ))}
        </Board>
      ) : null}
      {detailLayout(fieldTabs[0]?.key ?? null)}
      {panels.map((list) => (
        <LatestPanel key={list.key} manifest={manifest} parent={resource} parentId={id} list={list} parentKey={data[resource.id_field] ?? id} />
          ))}
    </>
  )

  return (
    <>
      <TitleCrumb resource={resource} id={id} record={data} />
      <RecordHeader
        title={<>{recordTitle(resource, data, id)}{resource.title_field && <LinkIcon link={links[resource.title_field]} />}</>}
        meta={statusField ? <Value value={data[statusField['x-admin']!.name!]} schema={statusField} /> : undefined}
        description={
          <span className="flex flex-nowrap items-center gap-1.5">
            <span>{resource.label}</span>
            <span aria-hidden>·</span>
            {/* A long key (a UUID) shows its first block; the full key is its title and what Copy copies. */}
            <span className="font-mono text-xs" title={display(data[resource.id_field] ?? id)}>#{shortKey(display(data[resource.id_field] ?? id))}</span>
            <button type="button" aria-label={t('record.copy_id')} className="text-muted-foreground hover:text-foreground" onClick={() => navigator.clipboard?.writeText(display(data[resource.id_field] ?? id))}>
              <Copy className="size-3.5" />
            </button>
            {typeof updatedAt === 'string' && (
              <>
                <span aria-hidden>·</span>
                <span>{t('record.updated', { when: relativeTime(updatedAt) })}</span>
              </>
            )}
          </span>
        }
        actions={
          <>
            {trashed &&
              detailActions.map((candidate) => (
                <RefusableButton
                  key={candidate.name}
                  refusal={refusalOf(candidate)}
                  size="sm"
                  variant={candidate.name === '@force_delete' ? 'destructive' : 'outline'}
                  {...mark(`action:${resource.slug}:${candidate.name}`)}
                  held={instant.busyRow(id)}
                  onClick={() => setAction(candidate)}
                >
                  {candidate.name === '@restore' ? <RotateCcw /> : <Trash2 />}
                  {candidate.label}
                </RefusableButton>
              ))}
            {primaryAction && (
              <RefusableButton
                refusal={refusalOf(primaryAction)}
                size="sm"
                {...mark(`action:${resource.slug}:${primaryAction.name}`)}
                busy={instant.busy(primaryAction.name, id)}
                held={instant.busyRow(id)}
                onClick={() => runAction(primaryAction)}
              >
                <Zap />{primaryAction.label}
              </RefusableButton>
            )}
            {linkSlot && !primaryAction && (primaryLink ? (
              primaryLink.spa ? (
                <Link data-primary-link to={primaryLink.spa} className={buttonVariants({ size: 'sm' })}><ExternalLink />{primaryLink.label}</Link>
              ) : (
                <a data-primary-link href={primaryLink.href} className={buttonVariants({ size: 'sm' })} {...(primaryLink.external ? { target: '_blank', rel: 'noopener noreferrer' } : {})}><ExternalLink />{primaryLink.label}</a>
              )
            ) : <span data-primary-link aria-hidden className="inline-block h-8 w-20" />)}
            {abilities.update && !trashed && <Button size="sm" variant="outline" onClick={() => navigate(`${here}/edit`)}><Pencil />{t('list.edit')}</Button>}
            {menu.length > 0 ? (
              <DropdownMenu
                label={t('list.more')}
                items={menu}
                trigger={(() => {
                  // The menu's own instant runs show on its trigger.
                  const busy = detailActions.some((candidate) => candidate !== primaryAction && instant.busy(candidate.name, id))
                  return <Button size="icon" variant="outline" aria-label={t('list.more')} aria-busy={busy || undefined} disabled={instant.busyRow(id)}><MoreHorizontal /></Button>
                })()}
              />
            ) : (
              // A "⋯" the placeholder reserved keeps its box when nothing resolved into it.
              moreSlot && <span data-more-slot aria-hidden="true" className="inline-block h-8 w-8" />
            )}
          </>
        }
      />
      {trashed && (
        <Alert className="mb-4" tone="warning" title={deletedWhen ? t('record.deleted_when', { when: deletedWhen }) : t('list.deleted')}>
          {t('record.in_trash', { label: labelOf(resource, true) })}
        </Alert>
      )}
      <PendingBanner resource={resource} id={id} approvals={record.pending?.data ?? []} names={record.pending?.actors} onExpire={reload} />
      {tabs.length > 1 && (
        <div className="mb-4">
          <Tabs label={t('record.sections')} value={tab} onChange={(next) => go(next)} options={tabs} />
        </div>
      )}
      <TabPanel tab={tab}>
      {tab === 'details' && (
        <div className="space-y-4">
          {eligible && (
            <ScreenToggle
              tag={eligible.tag}
              label={eligible.label ? appText(eligible.label) : t('screen.custom')}
              standard={t('screen.standard')}
              value={screenShown ? 'custom' : 'standard'}
              onChange={(next) => {
                setFellBack(null)
                chooseScreen(next)
              }}
            />
          )}
          {/* The screen replaces the widgets, the field panels and the latest panels as a unit: none of them reads while it shows. */}
          {screenShown && eligible ? (
            <DetailScreenHost
              resource={resource}
              screen={eligible}
              id={id}
              record={record}
              error={state.error}
              shown={shown}
              title={recordTitle(resource, data, id)}
              reload={reload}
              readOnly={readOnlySession}
              onNative={() => setFellBack(generation)}
            />
          ) : eligible ? (
            <div data-screen="detail" data-body="native" className="space-y-4">{standardDetails}</div>
          ) : (
            standardDetails
          )}
        </div>
      )}
      {tab.startsWith('field:') && <div className="space-y-4">{detailLayout(tab.slice(6))}</div>}
      {related.map((list) =>
        tab === list.key ? (
          <RelatedTab key={list.key} manifest={manifest} parent={resource} parentId={id} list={list} parentKey={data[resource.id_field] ?? id} rel={record.relations?.[list.field] as RelatedTabRel} page={relatedPage} onPage={(page) => go(list.key, page)} />
        ) : null,
      )}
      {tab === 'activity' && <ActivityTab resource={resource} id={id} />}
      </TabPanel>
      {dialogs}
    </>
  )
}

/** Values from `?fill[field]=…` for fields the actor may set on create (a related list's "New"). */
function fillValues(search: string, resource: ResourceSchema, resources: ResourceSchema[]): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const [key, text] of new URLSearchParams(search)) {
    const name = /^fill\[(.+)\]$/.exec(key)?.[1]
    const field = name ? resource.fields.find((candidate) => candidate['x-admin']?.name === name) : undefined
    if (!name || !field?.['x-admin'] || !(field['x-admin'].writable_on_create ?? field['x-admin'].writable)) continue
    const relation = field['x-admin'].relation
    const target = relation ? resources.find((candidate) => candidate.slug === relation.target_resource) : undefined
    const keySchema = relation ? target?.fields.find((candidate) => candidate['x-admin']?.name === target.id_field) : field
    const types = [keySchema?.type ?? []].flat()
    if (types.includes('object') || types.includes('array')) {
      try {
        const parsed = parseExact(text)
        if (parsed !== null && typeof parsed === 'object' && Array.isArray(parsed) === types.includes('array')) out[name] = parsed
      } catch {
        // An unparsable prefill is left out.
      }
      continue
    }
    const integer = keySchema ? keySchema['x-admin']?.kind === 'integer' || types.includes('integer') : /^-?(0|[1-9]\d*)$/.test(text)
    if (integer && /^-?\d+$/.test(text)) out[name] = integerOrNumber(text)
    else if (types.includes('number') && text !== '' && !Number.isNaN(Number(text))) out[name] = Number(text)
    else if (types.includes('boolean')) out[name] = text === 'true'
    else out[name] = text
  }
  return out
}

/**
 * The values and version a form starts from, with the record's relation `labels`, `relations`
 * sidecar and `truncated` fields; a revalidation never replaces them.
 */
interface Start {
  values: Record<string, unknown>
  version: string | null
  labels?: Labels
  relations?: Record<string, unknown>
  truncated?: string[]
  /** The record's field links, for the values in an aside. */
  links?: Record<string, WireLink>
}
const startOf = (record: RecordResponse, idField: string): Start => ({ values: { ...record.data, ...record.inline }, version: record.version, labels: record.labels, relations: record.relations, truncated: record.truncated, links: record.links?.[String(record.data[idField])] })

interface Conflict {
  submitted: Record<string, unknown>
  latest: RecordResponse
}

/** An open preview: the body it checked, its answer once it lands, and when it started. */
interface Preview {
  values: Record<string, unknown>
  answer: ResourceDryRun | null
  since: number
}

export function ResourceForm({ manifest, resource, id }: { manifest: Manifest; resource: ResourceSchema; id: string | null }) {
  const key = id === null ? null : recordKey(resource.slug, id)
  const loaded = useData<RecordResponse>(key, id === null ? null : recordUrl(resource.slug, id))
  const search = useQuery()
  const [busy, setBusy] = useState(false)
  // Every save holds this from its first moment, before a render shows it busy: a form element's
  // edit in that moment would land after the body was built and be lost, and a second submit in
  // the same moment would send the record twice.
  const saving = useRef(false)
  const [failure, setFailure] = useState<ApiError | null>(null)
  const failed = useFailureFocus(failure)
  const [dirty, setDirty] = useState(0)
  const [leave, setLeave] = useState<(() => void) | null>(null)
  const [conflict, setConflict] = useState<Conflict | null>(null)
  const [start, setStart] = useState<Start | null>(null)
  const [preview, setPreview] = useState<Preview | null>(null)
  // A preview's answer shows only while its dialog is the one open and the form is as it was
  // previewed: closing, a newer preview or unmounting moves `previews`; an edit moves `edits`.
  const previews = useRef(0)
  const edits = useRef(0)
  useEffect(() => () => void previews.current++, [])
  const previewState = usePendingFlag(preview !== null && preview.answer === null, preview?.since)
  // The form starts from a successful read made by this mount in this generation, never a cached
  // record (`basis`: the generation and the store stamp before it). A sign-out, denial or identity
  // change drops the form's copy of the record and any conflict: the record reads again.
  const generation = useGeneration()
  const [basis, setBasis] = useState(() => ({ generation, stamp: storeStamp() }))
  // "Duplicate" opens the create form with `?from=<id>`: it starts from the server's draft
  // (`GET …/{id}/duplicate`), read like the edit form's record — this mount's own read, held once
  // the form starts, dropped with the generation.
  const from = id === null ? new URLSearchParams(search).get('from') : null
  const draftKey = from === null ? null : recordKey(resource.slug, from, DUPLICATE)
  const drafted = useData<DuplicateDraft>(draftKey, from === null ? null : recordUrl(resource.slug, from, DUPLICATE))
  const [draft, setDraft] = useState<DuplicateDraft | null>(null)
  // Another source (`?from=1` → `?from=2`, or plain `/new`, by a link or Back/Forward): the form
  // starts again from that source's own read, with nothing of the previous one.
  const [source, setSource] = useState(from)
  if (source !== from) {
    setSource(from)
    setBasis({ generation, stamp: storeStamp() })
    setDraft(null)
    setFailure(null)
    setPreview(null)
  }
  if (basis.generation !== generation) {
    // From the generation's boundary, not from now: its own reply or error may already have landed.
    setBasis({ generation, stamp: generationStartStamp() })
    setStart(null)
    setDraft(null)
    setConflict(null)
    setFailure(null)
    setPreview(null)
  }
  // The record revoked (a masking 404 anywhere) drops the form's copy and any conflict too; the
  // record reads again, and its own answer (the 404) is what shows. A duplicate's source is
  // watched the same way: its draft goes, and the draft reads again.
  const sourceId = id ?? from
  const revoked = useRevoked(sourceId === null ? '' : `record:${resource.slug}:${sourceId}`)
  const [seenRevoked, setSeenRevoked] = useState(revoked)
  const [rereads, setRereads] = useState(0)
  if (revoked !== seenRevoked) {
    setSeenRevoked(revoked)
    if (revoked && (start !== null || conflict !== null || draft !== null)) {
      setBasis({ generation, stamp: storeStamp() })
      setStart(null)
      setDraft(null)
      setConflict(null)
      setFailure(null)
      setPreview(null)
      setRereads((count) => count + 1)
    }
  }
  const reloadRecord = loaded.reload
  const reloadDraft = drafted.reload
  useEffect(() => {
    if (rereads === 0) return
    void (id === null ? reloadDraft() : reloadRecord())
  }, [rereads, reloadRecord, reloadDraft, id])
  const ownRead = key !== null && (stampOf(key) ?? -1) > basis.stamp
  const record = loaded.data && ownRead && !loaded.revalidating ? loaded.data : null
  const leaving = useRef(false)
  const toast = useToast()
  const mode = id === null ? 'create' : 'edit'
  // A form element's lazy module loads with the record read, not after it: the screen's tag and the
  // tags of the bound panels and groups that hold a field of this form, except those whose every
  // field the screen claims (they show only if the screen gives way).
  const entry = resource.screens?.[mode]
  const screen = useMemo<FormScreen | undefined>(
    () => (entry ? { tag: entry.tag, fields: entry.fields, label: entry.label ? appText(entry.label) : resource.label } : undefined),
    [entry, resource],
  )
  useEffect(() => {
    const own = resourceFields(resource.fields, mode, resource.layout).filter((field) => !field.asValue)
    const claimed = new Set(entry?.fields ?? [])
    const covered = (panel: string) => {
      const members = own.filter((field) => field.schema['x-admin']?.panel === panel)
      return members.length > 0 && members.every((field) => claimed.has(field.name))
    }
    const shown = new Set(own.map((field) => field.schema['x-admin']?.panel))
    const tags = (resource.layout?.panels ?? []).filter((panel) => panel.form_element && shown.has(panel.name) && !covered(panel.name)).map((panel) => panel.form_element!)
    if (entry) tags.unshift(entry.tag)
    if (tags.length) requestTags(tags)
  }, [resource, mode, entry])
  const createStart = useMemo<Start>(
    () => ({ values: { ...createDefaults(resource.fields), ...fillValues(search, resource, manifest.resources) }, version: null }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [resource],
  )
  useEffect(() => {
    // Not while a save is on its way: it may still leave this page, with whatever was typed into
    // a form that started over meanwhile.
    if (id !== null && record && start === null && !busy) setStart(startOf(record, resource.id_field))
  }, [id, record, start, busy])
  const ownDraft = draftKey !== null && (stampOf(draftKey) ?? -1) > basis.stamp
  const freshDraft = drafted.data && ownDraft && !drafted.revalidating ? drafted.data : null
  useEffect(() => {
    if (freshDraft && draft === null && !busy) setDraft(freshDraft)
  }, [freshDraft, draft, busy])
  const current = id === null ? (from === null || draft ? createStart : null) : start
  // This mount's read failed: its error shows, never an older cached record nor an older error.
  const ownError = key !== null && (errorStampOf(key) ?? -1) > basis.stamp
  const ownDraftError = draftKey !== null && (errorStampOf(draftKey) ?? -1) > basis.stamp
  const error = current
    ? null
    : !record && ownError && loaded.error
      ? loaded.error.message
      : !draft && ownDraftError && drafted.error
        ? drafted.error.message
        : null
  // The form's placeholder waits `PLACEHOLDER_MS` like every other.
  const placeholder = usePendingFlag(!current && !error, id === null ? drafted.since : loaded.since)

  useBlocker(dirty > 0, (proceed) => {
    if (leaving.current) proceed()
    else setLeave(() => proceed)
  })

  const finish = (row: Row) => {
    leaving.current = true
    toast({ tone: 'positive', title: mode === 'create' ? t('record.created_toast', { label: labelOf(resource) }) : t('record.saved_toast') })
    navigate(spaPath.record(resource.slug, display(row[resource.id_field])))
  }

  // A create form's saves are scoped to its source (`?from=`): moving to another source
  // supersedes them, so a late reply from an earlier source never shows its error on the new form
  // nor navigates (below).
  const scope = `${resource.slug}${id === null ? `:new:${from ?? ''}` : `:${id}`}`
  const previousScope = useRef(scope)
  const intent = useRef(new CreateIntent())
  useEffect(() => {
    if (previousScope.current !== scope) startWrite(previousScope.current)
    previousScope.current = scope
  }, [scope])
  /** Whether a save that started with `ticket` is still current for the record `saved`. */
  const stillCurrent = (ticket: WriteTicket, saved: string) => writeCurrent(ticket, [detailKey(resource.slug, saved), recordKey(resource.slug, saved)])

  /** Whether the save happened for this person and form, though the panel may have moved on since. */
  const landed = (ticket: WriteTicket, saved: string) => writeLanded(ticket, [detailKey(resource.slug, saved), recordKey(resource.slug, saved)])

  /** Whether the save happened for this person, who can't see the record any more since their rights
   * changed: they hear it on the list. */
  const landedUnseen = (ticket: WriteTicket) => writeLanded(ticket, []) && !writeCurrent(ticket, [])
  const leaveUnseen = () => {
    leaving.current = true
    toast({ tone: 'positive', title: t('record.saved_hidden') })
    navigate(homePath(resource))
    return null
  }

  /** The saved row, or `null` when its reply is no longer this form's (a sign-out, a newer save, or
   * the record revoked since the save started). It is stored only while it is current: after a change
   * of the person's rights, or a denied read, the record's page reads it again. */
  const send = async (ticket: WriteTicket, values: Record<string, unknown>, version: string | null) => {
    const response = id === null
      ? await api.post<WriteReply>(apiPath.list(resource.slug), values, false, values, intent.current.headers(resource, values, scope))
      : await api.patch<WriteReply>(apiPath.record(resource.slug, id), values, version)
    // The write committed, but the actor may no longer view the record: nothing of it is
    // stored or shown, its record keys are revoked (under the route's id and the record's own,
    // which may be spelled differently), and the form leaves for the list.
    if (response.data === null) {
      if (!(id === null ? writeLanded(ticket, []) : landed(ticket, id) || landedUnseen(ticket))) return null
      if (id !== null) {
        for (const held of new Set([id, display(start?.values[resource.id_field] ?? id)])) revoke(`record:${resource.slug}:${held}`, { revalidate: false })
      }
      return leaveUnseen()
    }
    const saved = display(response.data[resource.id_field])
    if (!landed(ticket, saved)) return landedUnseen(ticket) ? leaveUnseen() : null
    if (stillCurrent(ticket, saved)) storeSaved(resource.slug, saved, response)
    return response.data
  }

  const closePreview = () => {
    previews.current++
    setPreview(null)
  }
  // An edit makes an open preview's answer stale, whether it landed or not (a field element can
  // change the form while the dialog is open).
  const bumpEdits = () => {
    edits.current++
    closePreview()
  }

  /**
   * Sends the body Save would send as a dry run. Its ticket is in the saves' scope, so a save, a
   * newer preview, another source or an identity change supersedes it like a save.
   */
  const previewChanges = async (values: Record<string, unknown>) => {
    const ticket = startWrite(scope)
    const seq = ++previews.current
    const edited = edits.current
    const since = now()
    setPreview({ values, answer: null, since })
    // `null`: the dialog closed or a newer preview took it over; `false`: this answer is stale.
    const live = () => (previews.current !== seq ? null : writeCurrent(ticket, id === null ? [] : [detailKey(resource.slug, id), recordKey(resource.slug, id)]) && edits.current === edited)
    try {
      const answer = id === null
        ? await api.post<ResourceDryRun>(apiPath.collection(resource.slug, 'dry-run'), values)
        : await api.patch<ResourceDryRun>(apiPath.recordDryRun(resource.slug, id), values, current?.version ?? null)
      const state = live()
      if (state) setPreview({ values, answer, since })
      else if (state === false) closePreview()
    } catch (reason) {
      const state = live()
      if (state === null) return
      closePreview()
      if (!state) return
      if (id !== null && recordChanged(reason)) {
        try {
          const latest = await api.get<RecordResponse>(apiPath.record(resource.slug, id))
          if (stillCurrent(ticket, id)) setConflict({ submitted: values, latest })
        } catch (fetchFailure) {
          setFailure(fetchFailure instanceof ApiError ? fetchFailure : new ApiError(0, { code: 'network_error', message: (fetchFailure as Error).message }))
        }
      } else {
        setFailure(reason instanceof ApiError ? reason : new ApiError(0, { code: 'network_error', message: (reason as Error).message }))
      }
    }
  }

  /** Shows why a save failed. A form with a record's values in it started over if the panel changed
   * meanwhile, so there a toast says it; a plain new record's form kept what was typed. */
  const refused = (ticket: WriteTicket, reason: unknown) => {
    if (!writeLanded(ticket, [])) return
    const error = reason instanceof ApiError ? reason : new ApiError(0, { code: 'network_error', message: (reason as Error).message })
    if ((id !== null || from !== null) && !writeCurrent(ticket, [])) toast({ tone: 'critical', title: t('form.save_failed'), description: error.message })
    else setFailure(error)
  }

  const save = async (values: Record<string, unknown>) => {
    if (saving.current) return
    saving.current = true
    setBusy(true)
    setFailure(null)
    const ticket = startWrite(scope)
    try {
      let row: Row | null
      try {
        row = await send(ticket, values, current?.version ?? null)
        intent.current.settle()
      } catch (reason) {
        // A create's key lives while its outcome is unknown: a retry of the same values reuses it.
        intent.current.settle(reason)
        throw reason
      }
      if (row) finish(row)
    } catch (reason) {
      // A refusal belongs to the form that sent it: none after a newer save, another source or
      // another session.
      if (id !== null && recordChanged(reason) && writeCurrent(ticket, [])) {
        // The conflict belongs to the save that started it: one that is no longer current (a
        // sign-out, denial, identity change, newer save or revocation since) is dropped, and
        // "Overwrite with mine" is never offered for it.
        if (!stillCurrent(ticket, id)) return
        try {
          const latest = await api.get<RecordResponse>(apiPath.record(resource.slug, id))
          if (stillCurrent(ticket, id)) setConflict({ submitted: values, latest })
          else refused(ticket, reason)
        } catch (fetchFailure) {
          refused(ticket, stillCurrent(ticket, id) ? fetchFailure : reason)
        }
      } else {
        refused(ticket, reason)
      }
    } finally {
      saving.current = false
      setBusy(false)
    }
  }

  const overwrite = async () => {
    if (!conflict || saving.current) return
    const { latest } = conflict
    saving.current = true
    setConflict(null)
    setBusy(true)
    const ticket = startWrite(scope)
    try {
      // Rows whose set changed since the form started are never overwritten: they're applied
      // again by hand after a Reload. Unchanged sets go again, under their own version.
      const row = await send(ticket, mine, latest.version)
      if (row) finish(row)
    } catch (reason) {
      refused(ticket, reason)
    } finally {
      saving.current = false
      setBusy(false)
    }
  }

  const reloadLatest = () => {
    if (!conflict) return
    setStart(startOf(conflict.latest, resource.id_field))
    setConflict(null)
    setFailure(null)
  }

  const cancel = () => {
    leaving.current = true
    if (canGoBack()) window.history.back()
    else navigate(id === null ? homePath(resource) : spaPath.record(resource.slug, id))
  }

  const width = resource.layout?.wide ? 'max-w-6xl' : 'max-w-3xl'
  if (error) return <Alert tone="critical" title={t('record.load_failed')}>{error}</Alert>
  if (!current) return <div className={width}><Pending state={placeholder === 'idle' ? 'waiting' : placeholder}><Skeleton className="h-96 rounded-xl" /></Pending></div>
  const fieldErrors = failure?.body.fields && Object.keys(failure.body.fields).length > 0
  // A record-level message (`Invalid::record`) shows even beside field errors.
  const recordMessage = failure && (!fieldErrors || !isGenericInvalid(failure))
  const schemaOf = (name: string) => resource.fields.find((field) => field['x-admin']?.name === name)
  const theirs = conflict
    ? resource.fields
        .map((field) => field['x-admin']!.name!)
        .filter((name) => name && !schemaOf(name)?.['x-admin']?.write_only && !schemaOf(name)?.['x-admin']?.inline && exactJson(conflict.latest.data[name]) !== exactJson(current.values[name]))
    : []
  // The inline fields the save carried, and those whose rows changed since the form started.
  const sentInline = conflict ? Object.keys(conflict.submitted).filter((name) => schemaOf(name)?.['x-admin']?.inline) : []
  const linesChanged = sentInline.filter((name) => conflict?.latest.inline?.[name]?.version !== (current.values[name] as InlineRows | undefined)?.version)
  const mine = Object.fromEntries(Object.entries(conflict?.submitted ?? {}).filter(([name]) => !linesChanged.includes(name)))
  return (
    <div className={width}>
      {mode !== 'create' && <TitleCrumb resource={resource} id={id ?? null} record={current.values as Row} />}
      <PageHeader
        compact
        title={mode === 'create' ? newRecordTitle(resource) : t('record.edit_title', { title: recordTitle(resource, current.values, id ?? '') })}
        description={
          draft
            ? t('record.duplicating', { title: draft.title === null || draft.title === undefined ? `#${from}` : display(draft.title) })
            : mode === 'create'
              ? t('record.required_note')
              : t('record.changed_only_note')
        }
      />
      {recordMessage && <Alert ref={failed} tabIndex={-1} className="mb-4 scroll-mt-20 outline-none" tone="critical" title={t('form.save_failed')}>{failure.message}</Alert>}
      <SchemaForm
        page
        evaluation={resource.evaluation?.[mode === 'create' ? 'create' : 'update']}
        version={current.version}
        review={failure?.body}
        fields={formFieldsOf(resource, mode)}
        initial={current.values}
        prefill={draft?.data}
        resource={resource.slug}
        labels={current.labels}
        relations={id === null ? undefined : current.relations ?? {}}
        truncated={current.truncated}
        links={current.links}
        recordId={id ?? undefined}
        submitLabel={mode === 'create' ? createRecordLabel(resource) : t('form.save_changes')}
        busy={busy}
        errors={failure?.body.fields}
        paths={failure?.body.paths}
        layout={resource.layout}
        all={resource.fields}
        changedOnly={mode === 'edit'}
        files={id === null ? undefined : { base: apiPath.record(resource.slug, id) }}
        onDirty={setDirty}
        onSubmit={save}
        onCancel={cancel}
        onPreview={resource.preview_changes ? previewChanges : undefined}
        onEdit={bumpEdits}
        formElements
        saving={saving}
        readOnlySession={Boolean(manifest.actor.impersonation?.read_only)}
        screen={screen}
      />
      <Dialog
        open={preview !== null}
        onClose={closePreview}
        size="lg"
        title={t('form.preview')}
        description={
          mode === 'create' && Object.entries(preview?.values ?? {}).some(([name, value]) => schemaOf(name)?.['x-admin']?.inline && (value as { rows?: unknown[] } | null)?.rows?.length)
            ? `${t('form.preview_advisory')} ${t('form.preview_advisory_lines')}`
            : t('form.preview_advisory')
        }
        footer={
          <>
            <Button variant="outline" onClick={closePreview}>{t('form.preview_back')}</Button>
            <RefusableButton
              refusal={preview?.answer?.refused ? preview.answer.refusal_message ?? t('form.save_failed') : null}
              busy={preview?.answer === null}
              onClick={() => {
                if (!preview?.answer) return
                const values = preview.values
                closePreview()
                void save(values)
              }}
            >
              {mode === 'create' ? createRecordLabel(resource) : t('form.save_changes')}
            </RefusableButton>
          </>
        }
      >
        {preview?.answer ? (
          <PreviewChanges manifest={manifest} resource={resource} answer={preview.answer} stored={current.values} />
        ) : (
          <Pending state={previewState}><Skeleton className="h-24 rounded-md" /></Pending>
        )}
      </Dialog>
      <Dialog
        open={leave !== null}
        onClose={() => setLeave(null)}
        size="sm"
        title={t('record.discard_title')}
        description={t('record.discard_description', { count: dirty })}
        footer={
          <>
            <Button variant="outline" onClick={() => setLeave(null)}>{t('record.keep_editing')}</Button>
            <Button
              variant="destructive"
              onClick={() => {
                const proceed = leave
                setLeave(null)
                leaving.current = true
                proceed?.()
              }}
            >
              {t('record.discard')}
            </Button>
          </>
        }
      />
      <Dialog
        open={conflict !== null}
        onClose={() => setConflict(null)}
        title={t('record.conflict_title', { label: labelOf(resource, true) })}
        description={t('record.conflict_description')}
        footer={
          <>
            <Button variant="outline" onClick={() => setConflict(null)}>{t('shell.cancel')}</Button>
            <Button variant="outline" onClick={reloadLatest}>{t('record.reload')}</Button>
            {Object.keys(mine).length > 0 && <Button onClick={overwrite}>{linesChanged.length ? t('form.overwrite_fields') : t('record.overwrite')}</Button>}
          </>
        }
      >
        {conflict && (
          <dl className="grid gap-x-4 gap-y-2 text-sm sm:grid-cols-[max-content_minmax(0,1fr)]">
            {theirs.length + linesChanged.length === 0 && <p className="text-muted-foreground sm:col-span-2">{t('record.hidden_fields_changed')}</p>}
            {linesChanged.map((name) => <p key={name} className="sm:col-span-2">{t('form.inline_changed', { field: schemaOf(name)?.title ?? humanLabel(name) })}</p>)}
            {theirs.map((name) => (
              <div key={name} className="contents">
                <dt className="text-xs font-medium text-muted-foreground sm:pt-0.5">{schemaOf(name)?.title ?? humanLabel(name)}</dt>
                <dd className="min-w-0 space-y-0.5 break-words">
                  <p><T k="record.theirs" values={{ value: <Value value={conflict.latest.data[name]} schema={schemaOf(name)} /> }} /></p>
                  {name in conflict.submitted && <p><T k="record.yours" values={{ value: <Value value={conflict.submitted[name]} schema={schemaOf(name)} /> }} /></p>}
                </dd>
              </div>
            ))}
          </dl>
        )}
      </Dialog>
    </div>
  )
}
