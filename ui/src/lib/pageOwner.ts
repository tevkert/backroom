import type { ActionSchema, Manifest, PageAction, PageManifest, PageSection, ResourceSchema } from '../api/types'

const PREFIX = 'page.'

/** The page a `page.{id}` slug names, if this viewer sees it. */
function pageFor(manifest: Manifest, slug: string): PageManifest | undefined {
  const id = slug.slice(PREFIX.length)
  return manifest.pages?.find((page) => page.id === id)
}

/** A page's sections: the shared ones, then every tab's. */
export const pageSections = (page: PageManifest): PageSection[] => [...page.sections, ...(page.tabs ?? []).flatMap((tab) => tab.sections)]

/** A page's action entries: the header's, then its groups' and its tabs' groups'. */
export const pageEntries = (page: PageManifest): PageAction[] => [...page.actions, ...pageSections(page).flatMap((section) => (section.kind === 'actions' ? section.actions : []))]

/** A page action's resource: its slug and labels (the action modal needs no more). */
export type ActionOwner = Pick<ResourceSchema, 'slug' | 'label' | 'plural_label'>

/** A resolved page action: its owner's slug and labels, and its schema. */
export type ResolvedAction = { owner: ActionOwner; schema: ActionSchema }

/**
 * A page's action entries with their schemas. The schema comes from the page reply,
 * so a viewer without `List` on the resource still has it; a reply without one falls back to
 * the manifest's resource.
 */
export function resolveActions(manifest: Manifest, entries: PageAction[]): ResolvedAction[] {
  return entries.flatMap(({ resource, action, schema: given, resource_label, resource_plural_label }) => {
    if (given) return [{ owner: { slug: resource, label: resource_label ?? resource, plural_label: resource_plural_label ?? resource }, schema: given }]
    const owner = manifest.resources.find((candidate) => candidate.slug === resource)
    const schema = owner?.actions.find((candidate) => candidate.name === action)
    return owner && schema ? [{ owner: owner as ActionOwner, schema }] : []
  })
}

/** Every action schema page `page` lists for its own `page.{id}` resource: the header's, its groups' and its tabs' groups'. */
function pageSchemas(page: PageManifest, slug: string): ActionSchema[] {
  const found = new Map<string, ActionSchema>()
  for (const entry of pageEntries(page)) if (entry.resource === slug && entry.schema && !found.has(entry.action)) found.set(entry.action, entry.schema)
  return [...found.values()]
}

/**
 * The resource an approval, run or audit row names, or, for a page's own actions
 * (`page.{id}`), a stand-in that carries the page's title and its action labels, with no fields and
 * no records (so nothing links to one). After the page is gone, or for a viewer who can't see it,
 * the stand-in is named by the slug and the actions by their names.
 */
export function resourceOrPage(manifest: Manifest, slug: string | null | undefined): ResourceSchema | undefined {
  if (!slug) return undefined
  const resource = manifest.resources.find((candidate) => candidate.slug === slug)
  if (resource || !slug.startsWith(PREFIX)) return resource
  const page = pageFor(manifest, slug)
  const title = page?.title ?? slug
  return {
    slug,
    label: title,
    plural_label: title,
    id_field: 'id',
    capabilities: {},
    abilities: { get: false, create: false, update: false, delete: false, soft_delete: false, duplicate: false },
    fields: [],
    actions: page ? pageSchemas(page, slug) : [],
  }
}

/** The audit filter's `page.{id}` choices: each visible page with its own actions. */
export function pageOwners(manifest: Manifest): [string, string][] {
  return (manifest.pages ?? []).flatMap((page) => {
    const slug = `${PREFIX}${page.id}`
    return pageSchemas(page, slug).length > 0 ? [[slug, page.title] as [string, string]] : []
  })
}

/** Whether `slug` is a page's own actions (`page.{id}`), which have no records to link to. */
export function isPageOwner(slug: string | null | undefined): boolean {
  return !!slug && slug.startsWith(PREFIX)
}
