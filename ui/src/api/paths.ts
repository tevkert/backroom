// Every `/resources/…` path the SPA builds or reads, for the API and for its own pages, in one
// module. Records sit under their own `records/` segment, so a key never reads as a collection
// route (`count`, `export`, `new`). API and page paths are separate functions even where they
// read alike, so a change to one doesn't move the other. A test keeps the literals out of every
// other file.

const key = (id: string) => encodeURIComponent(id)

/** A path segment, decoded; a malformed escape is kept as it is. */
function decoded(segment: string): string {
  try {
    return decodeURIComponent(segment)
  } catch {
    return segment
  }
}

/** API paths, relative to `apiBase`. `query` is a query string with its `?`, or `''`. */
export const apiPath = {
  /** `GET` a page of the list, `POST` a create. */
  list: (slug: string, query = '') => `/resources/${slug}${query}`,
  /** One of the resource's collection routes (`count`, `views`, `options`, `aggregate`, `export`, `reorder`, `dry-run`). */
  collection: (slug: string, op: string, query = '') => `/resources/${slug}/${op}${query}`,
  /** One record, or (with `rest`, such as `/dry-run`) one of its routes. */
  record: (slug: string, id: string, rest = '') => `/resources/${slug}/records/${key(id)}${rest}`,
  recordDryRun: (slug: string, id: string) => apiPath.record(slug, id, '/dry-run'),
  related: (slug: string, id: string, relation: string, query = '') => apiPath.record(slug, id, `/relations/${key(relation)}${query}`),
  tab: (slug: string, id: string, tab: string, query = '') => apiPath.record(slug, id, `/tabs/${key(tab)}${query}`),
  widget: (slug: string, id: string, widget: string, query = '') => apiPath.record(slug, id, `/widgets/${key(widget)}${query}`),
  file: (slug: string, id: string, field: string) => apiPath.record(slug, id, `/files/${key(field)}`),
  duplicate: (slug: string, id: string) => apiPath.record(slug, id, '/duplicate'),
  filterOptions: (slug: string, name: string, query = '') => `/resources/${slug}/filters/${key(name)}/options${query}`,
  /** An action (`name` as the manifest gives it, `@restore` included), or (with `rest`) one of its routes. */
  action: (slug: string, name: string, rest = '') => `/resources/${slug}/actions/${name}${rest}`,
  listWidget: (slug: string, id: string, query = '') => `/resources/${slug}/list-widgets/${key(id)}${query}`,
}

/** The SPA's own pages, relative to the panel's web path. */
export const spaPath = {
  list: (slug: string, query = '') => `/resources/${slug}${query}`,
  create: (slug: string, query = '') => `/resources/${slug}/new${query}`,
  record: (slug: string, id: string, query = '') => `/resources/${slug}/records/${key(id)}${query}`,
  edit: (slug: string, id: string) => `/resources/${slug}/records/${key(id)}/edit`,
}

/** The page routes, as `router.match` patterns. */
export const ROUTES = {
  list: '/resources/:slug',
  create: '/resources/:slug/new',
  record: '/resources/:slug/records/:id',
  edit: '/resources/:slug/records/:id/edit',
} as const

/**
 * The page path a record page had before records moved under `records/`, as today's path; `null`
 * when `path` (a pathname, without query or hash) is a page's path already or no record's. A
 * canonical route always wins: `/resources/x/new` stays the create form, and
 * `/resources/x/records/edit` the page of record `edit`.
 */
export function canonicalPath(path: string): string | null {
  const segments = path.split('/').filter(Boolean)
  if (segments[0] !== 'resources') return null
  const [, slug, id, rest] = segments
  if (segments.length === 3 && id !== 'new') return `/resources/${slug}/records/${id}`
  if (segments.length === 4 && id !== 'records' && rest === 'edit') return `/resources/${slug}/records/${id}/edit`
  return null
}

/** Reads API paths (without their query) back. */
export const parse = {
  /** The resource a path is under, decoded. */
  resourceOf: (path: string): string | undefined => {
    const slug = /^\/resources\/([^/?]+)/.exec(path)?.[1]
    return slug === undefined ? undefined : decoded(slug)
  },
  /** The record a `DELETE` removes, decoded. */
  deletedRecord: (method: string, path: string): string | undefined => {
    const id = method === 'DELETE' ? /^\/resources\/[^/?]+\/records\/([^/?]+)$/.exec(path)?.[1] : undefined
    return id === undefined ? undefined : decoded(id)
  },
  /**
   * Whether the request is a dry run: a create's, a record's update or delete, or an action's. A
   * dry run writes nothing, so it is a read whatever its method. The record id is one segment, so
   * an update of a record whose id is `dry-run` stays a write.
   */
  dryRun: (method: string, path: string) =>
    (method === 'POST' && /^\/resources\/[^/?]+\/(actions\/[^/?]+\/)?dry-run$/.test(path)) ||
    ((method === 'PATCH' || method === 'DELETE') && /^\/resources\/[^/?]+\/records\/[^/?]+\/dry-run$/.test(path)),
  /** The two resource draft reads. An action can also be named evaluate. */
  evaluation: (method: string, path: string) => (method === 'POST' && /^\/resources\/[^/?]+\/(records\/[^/?]+\/)?evaluate$/.test(path)),
  /** Whether the request runs `@force_delete`. */
  forceDelete: (method: string, path: string) => method === 'POST' && /^\/resources\/[^/?]+\/actions\/@force_delete$/.test(path),
  /** Whether the path runs an action (whose receipt may name a queued run). */
  action: (path: string) => /^\/resources\/[^/?]+\/actions\/[^/?]+$/.test(path),
}
