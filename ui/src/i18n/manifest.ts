// The manifest's app text in the active language. The manifest arrives (and is cached)
// in English; the SPA translates its text positions once per load, so every page shows them
// translated without wrapping each render site. Names, keys and values are never touched.
import type { ActionSchema, Approval, Manifest, PageAction, PageSection, ResourceSchema } from '../api/types'
import { activeLocale, appText, t } from '.'
import { ExactInteger } from '../api/exact'
import { actionLabel, humanize } from '../lib/utils'

/** The members that hold app text, wherever they sit in the manifest. */
// A nav `group` is not here: it stays the raw name, which `group_keys` and `menu_order` match (the
// nav model translates it for display).
const TEXT = new Set(['label', 'plural_label', 'title', 'help', 'placeholder', 'description', 'confirm_text', 'confirm_button', 'brand', 'empty_text', 'link_label', 'empty_label', 'tooltip'])
/** Subtrees that hold data, not text: the viewer, values, schema keywords about values, and the raw group names the nav matches. */
// (`menu_order` holds no `TEXT` member, so skipping it changes nothing today: it says the names stay raw.)
const SKIP = new Set(['actor', 'const', 'enum', 'default', 'examples', 'pattern', 'name', 'slug', 'group_keys', 'menu_order'])

function walk(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(walk)
  // An exact integer (a bound beyond 2^53) is a value, not a record of text.
  if (!value || typeof value !== 'object' || value instanceof ExactInteger) return value
  const out: Record<string, unknown> = {}
  for (const [key, member] of Object.entries(value)) {
    // A schema's `properties` maps names to schemas: a property named `name` or `default` is a schema like any other.
    if ((key === 'properties' || key === 'patternProperties' || key === '$defs') && member && typeof member === 'object' && !Array.isArray(member)) {
      out[key] = Object.fromEntries(Object.entries(member).map(([name, schema]) => [name, walk(schema)]))
    } else if (SKIP.has(key)) out[key] = member
    else if (typeof member === 'string' && TEXT.has(key)) out[key] = appText(member)
    else out[key] = walk(member)
  }
  return out
}

/** A built-in action's text from backroom's own keys (its English is the server's, so it isn't app text). */
function builtin(action: Record<string, unknown>, english: ResourceSchema): Record<string, unknown> {
  const name = String(action.name)
  if (name === '@restore') return { ...action, label: t('action.restore'), description: t('action.restore_description') }
  if (name === '@force_delete') {
    return { ...action, label: t('action.force_delete'), description: t('action.force_delete_description'), confirm_text: t('action.force_delete_confirm') }
  }
  const relation = /^@(at|de)tach\.(.+)/.exec(name)
  if (!relation) return action
  const field = english.fields.find((candidate) => candidate['x-admin']?.name === relation[2])?.title ?? humanize(relation[2])
  const attach = relation[1] === 'at'
  const schema = action.input_schema as { properties?: { ids?: Record<string, unknown> } } | undefined
  const ids = schema?.properties?.ids
  return {
    ...action,
    label: t(attach ? 'action.attach' : 'action.detach', { relation: { app: field, lower: true } }),
    description: t(attach ? 'action.attach_description' : 'action.detach_description', { relation: { app: field } }),
    input_schema: ids ? { ...schema, properties: { ...schema!.properties, ids: { ...ids, description: t(attach ? 'action.attach_ids' : 'action.detach_ids', { relation: { app: field } }) } } } : schema,
  }
}

/** The import check's inputs: their title and help, and their choices' labels. */
const IMPORT_INPUTS: Record<string, { title: () => string; help: () => string; options?: Record<string, () => string> }> = {
  file: { title: () => t('action.import_file'), help: () => t('action.import_file_help') },
  mode: {
    title: () => t('action.import_mode'),
    help: () => t('action.import_mode_help'),
    options: { create: () => t('action.import_mode_create'), update: () => t('action.import_mode_update'), upsert: () => t('action.import_mode_upsert') },
  },
  format: { title: () => t('action.import_format'), help: () => t('action.import_format_help'), options: { csv: () => 'CSV', jsonl: () => 'JSONL' } },
  delimiter: {
    title: () => t('action.import_delimiter'),
    help: () => t('action.import_delimiter_help'),
    options: { ',': () => t('action.import_comma'), ';': () => t('action.import_semicolon'), '\t': () => t('action.import_tab') },
  },
  columns: { title: () => t('action.import_columns'), help: () => t('action.import_columns_help') },
}

/** A kernel import action's text from backroom's own keys, as a built-in's: its English is the server's. */
function importAction(action: Record<string, unknown>): Record<string, unknown> {
  if (action.name === '@import') return { ...action, label: t('action.import_commit'), description: t('action.import_commit_description') }
  const schema = action.input_schema as { properties?: Record<string, Record<string, unknown>> } | undefined
  const properties = Object.fromEntries(Object.entries(schema?.properties ?? {}).map(([name, property]) => {
    const text = IMPORT_INPUTS[name]
    if (!text) return [name, property]
    const out: Record<string, unknown> = { ...property, title: text.title(), description: text.help() }
    // The choices keep their values; `oneOf` gives each its label.
    if (text.options && Array.isArray(property.enum)) {
      out.oneOf = property.enum.map((value) => (value === null ? { type: 'null' } : { const: value, title: text.options![String(value)]?.() ?? String(value) }))
    }
    return [name, out]
  }))
  return { ...action, label: t('action.import'), description: t('action.import_description'), input_schema: { ...schema, properties } }
}

const isImport = (name: unknown) => name === '@import_check' || name === '@import'

/**
 * What a request asks for, in words, when the manifest lists its action to other people only. An
 * app's action brings its own text; a built-in's is the server's in English and backroom's own
 * keys in any other language.
 */
export function requestedAction(request: Pick<Approval, 'action_name' | 'action_label' | 'action_description'>, resource?: ResourceSchema): { label: string; description: string | null } {
  const { action_name: name, action_label: label, action_description: description } = request
  if (!name.startsWith('@')) return { label: label ? appText(label) : actionLabel(name), description: description ? appText(description) : null }
  if (activeLocale() === 'en' || name === '@delete') return { label: label && name !== '@delete' ? label : actionLabel(name), description: description ?? null }
  const said = isImport(name) ? importAction({ name }) : resource ? builtin({ name }, resource) : {}
  return { label: (said.label as string | undefined) ?? actionLabel(name), description: (said.description as string | undefined) ?? null }
}

/** `manifest` with its app text translated, each resource keeping its English labels (`english`) for count phrases. */
export function translateManifest(manifest: Manifest): Manifest {
  if (activeLocale() === 'en') return manifest
  const translated = walk(manifest) as Manifest
  const words = manifest.assistant
  if (words) {
    translated.assistant = {
      ...words,
      ...(words.name ? { name: appText(words.name) } : {}),
      ...(words.welcome ? { welcome: appText(words.welcome) } : {}),
      ...(words.suggestions ? { suggestions: words.suggestions.map((text) => appText(text)) } : {}),
    }
  }
  translated.resources = translated.resources.map((resource, index) => {
    const english = manifest.resources[index]
    return {
      ...resource,
      english: { label: english.label, plural_label: english.plural_label },
      actions: resource.actions.map((action, at) => {
        const source = english.actions[at] as unknown as Record<string, unknown> | undefined
        if (source && isImport(source.name)) return importAction(source) as unknown as typeof action
        return source?.builtin ? (builtin(source, english) as unknown as typeof action) : action
      }),
    }
  })
  // A page's header buttons and action cards carry their action's own entry: an import or a
  // built-in there takes backroom's text too, as it does on its resource.
  const resourceOf = (slug: string) => manifest.resources.find((resource) => resource.slug === slug)
  const headerAction = <A extends PageAction>(action: A, english: PageAction | undefined): A => {
    const source = english?.schema as unknown as Record<string, unknown> | undefined
    if (!source) return action
    if (isImport(source.name)) return { ...action, schema: importAction(source) as unknown as ActionSchema }
    const resource = resourceOf(english!.resource)
    return source.builtin && resource ? { ...action, schema: builtin(source, resource) as unknown as ActionSchema } : action
  }
  const sections = (list: PageSection[], english: PageSection[] | undefined) =>
    list.map((section, at) => {
      const source = english?.[at]
      if (section.kind !== 'actions' || source?.kind !== 'actions') return section
      return { ...section, actions: section.actions.map((action, index) => headerAction(action, source.actions[index])) }
    })
  if (translated.pages) {
    translated.pages = translated.pages.map((page, index) => {
      const english = manifest.pages?.[index]
      return {
        ...page,
        actions: page.actions.map((action, at) => headerAction(action, english?.actions[at])),
        sections: sections(page.sections, english?.sections),
        ...(page.tabs ? { tabs: page.tabs.map((tab, at) => ({ ...tab, sections: sections(tab.sections, english?.tabs?.[at]?.sections) })) } : {}),
      }
    })
  }
  return translated
}

/** A resource's labels as an `appText` noun: the English (for the catalog's count forms) when the manifest was translated. */
export function nounOf(resource: { label: string; plural_label: string; english?: { label: string; plural_label: string } }, lower = false) {
  const english = resource.english ?? resource
  return { app: english.label, plural: english.plural_label, lower }
}

type Labelled = { label: string; plural_label: string; english?: { label: string; plural_label: string } }
/** A resource's singular label as a sentence param (its English, translated through `app`). */
export const labelOf = (resource: Labelled, lower = false) => ({ app: (resource.english ?? resource).label, lower })
/** A resource's plural label as a sentence param. */
export const pluralOf = (resource: Labelled, lower = false) => ({ app: (resource.english ?? resource).plural_label, lower })

/**
 * "New order" for a resource: the app's own phrase when its catalog has one (`"New Order"`, so a
 * language can inflect the adjective: «Новый заказ»), else the panel's pattern with the label.
 */
export function newRecordTitle(resource: Labelled): string {
  const phrase = `New ${(resource.english ?? resource).label}`
  const own = appText(phrase)
  return own !== phrase ? own : t('list.new_record', { label: labelOf(resource, true) })
}

/** "Create order", the create form's button: the app's own phrase (`"Create Order"`), else the pattern. */
export function createRecordLabel(resource: Labelled): string {
  const phrase = `Create ${(resource.english ?? resource).label}`
  const own = appText(phrase)
  return own !== phrase ? own : t('record.create', { label: labelOf(resource, true) })
}
