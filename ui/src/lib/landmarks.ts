// The semantic landmarks. Every public `data-backroom-*` landmark attribute is written
// through this module (a source lint pins it), so the closed set lives in one place.

export const TARGET = 'data-backroom-target'
export const CONTAINS = 'data-backroom-contains'
export const SCOPE = 'data-backroom-scope'

/** The closed set. */
export type Landmark =
  | 'nav:dashboard'
  | 'nav:approvals'
  | `nav:resource:${string}`
  | `nav:page:${string}`
  | 'nav:audit'
  | 'nav:tokens'
  | `nav:group:${string}`
  | 'search'
  | 'create'
  | 'filters'
  | 'impersonate'
  | `action:${string}:${string}`
  | `field:${string}`
  | `widget:${string}`

/** The containers a scoped landmark is unique in. */
export type Scope = 'main' | `row:${string}` | `section:${string}` | 'dialog'

/** A nav model key, when it is public: `nav:link:<n>` (the declaration index) isn't. */
export const landmarkOf = (key: string | null | undefined): Landmark | undefined => (key && !key.startsWith('nav:link:') ? (key as Landmark) : undefined)

/** The attribute that makes an element the landmark `key` (none for `undefined`). */
export const target = (key: Landmark | undefined) => ({ [TARGET]: key })

/** The keys an element holds or opens, in order (none when there are none). */
export const contains = (keys: (string | null | undefined)[]) => ({ [CONTAINS]: keys.filter(Boolean).join(' ') || undefined })

/** The attribute that makes an element a landmark scope. */
export const scope = (name: Scope) => ({ [SCOPE]: name })

/** The patterns of the closed set and its scopes, as the guide's table writes them (tests only). */
export const PATTERNS = __BACKROOM_TEST__
  ? ['nav:dashboard', 'nav:approvals', 'nav:resource:<slug>', 'nav:page:<id>', 'nav:audit', 'nav:tokens', 'nav:group:<key>', 'search', 'create', 'filters', 'impersonate', 'action:<resource>:<action>', 'field:<name>', 'widget:<id>']
  : []
export const SCOPES = __BACKROOM_TEST__ ? ['main', 'row:<id>', 'section:<id>', 'dialog'] : []
