// The runtime name lists ABI 1's types describe: bundled into the SPA and the kit, never shipped
// as declarations. `abi.check.ts` keeps each list exactly the keys of its type.

/** Host members every host has (`upload` on a file field's host only); no later member may take these names. */
export const CORE_MEMBERS = ['abi', 'api', 'navigate', 'toast', 'runAction', 'openRecordModal', 'nonce', 'stylesheets', 'adoptedStyleSheets', 'upload'] as const

/** Optional host members, each added by its own module (`extendHost`); an element feature-tests them. */
export const EXTENDED_MEMBERS = ['landmark', 'headerSlot'] as const

export type ExtendedMember = (typeof EXTENDED_MEMBERS)[number]

/** Each seam's properties, apart from `context` and `host`. */
export const SEAM_PROPS = {
  field: ['value', 'schema', 'disabled', 'readOnly', 'invalid', 'required', 'labels'],
  widget: ['data', 'shape', 'loading', 'error', 'meta'],
  page: ['page', 'tabs', 'filters', 'items', 'sections', 'actions'],
  shell: ['route', 'actor'],
} as const

/** Each seam's own `context` keys, apart from `panel`, `locale` and `theme`. */
export const SEAM_CONTEXT = {
  field: ['resource', 'action', 'recordId', 'field', 'mode'],
  widget: ['widgetId', 'resource', 'recordId', 'pageId'],
  page: ['pageId'],
  shell: ['navStyle'],
} as const

/** A display element's properties, apart from `context` and `host`. */
export const DISPLAY_PROPS = ['value', 'label', 'schema'] as const

/** A display element's own `context` keys, apart from `panel`, `locale` and `theme`. */
export const DISPLAY_CONTEXT = ['resource', 'recordId', 'field', 'placement'] as const

/** A display element's host members: a strict subset of the full host's. */
export const DISPLAY_HOST = ['abi', 'nonce', 'stylesheets', 'adoptedStyleSheets'] as const

/** A form element's properties, apart from `context` and `host`. */
export const FORM_PROPS = ['form'] as const

/** A form element's own `context` keys, apart from `panel`, `locale` and `theme`. */
export const FORM_CONTEXT = ['resource', 'recordId', 'mode', 'binding'] as const

/** The members of a form element's binding object. */
export const FORM_MEMBERS = ['fields', 'busy', 'readOnly', 'set', 'setDraft', 'reset', 'options', 'ready', 'decline'] as const

/** The keys of one member's entry (`value` absent when the form holds nothing). */
export const FORM_FIELD = ['name', 'label', 'value', 'draft', 'schema', 'writable', 'required', 'dirty', 'choiceLabel', 'errors'] as const

/** A screen's own `context` keys, apart from `panel`, `locale` and `theme`. */
export const SCREEN_CONTEXT = ['resource', 'mode', 'recordId', 'readOnly'] as const

/** Each screen mode's properties, apart from `context` and `host`. */
export const SCREEN_PROPS = {
  index: ['page', 'refresh', 'ready', 'decline'],
  detail: ['detail', 'refresh', 'ready', 'decline'],
} as const

/** An index screen's properties, apart from `context` and `host`. */
export const INDEX_PROPS = SCREEN_PROPS.index

/** A detail screen's properties, apart from `context` and `host`. */
export const DETAIL_PROPS = SCREEN_PROPS.detail

/** The keys of an index screen's page. */
export const SCREEN_PAGE = ['rows', 'state', 'error', 'count', 'page', 'hasMore', 'fields'] as const

/** The keys of one row (`links`, `tone` and `truncated` absent when empty). */
export const SCREEN_ROW = ['id', 'values', 'labels', 'links', 'tone', 'truncated', 'moves'] as const

/** The keys of one move. */
export const SCREEN_MOVE = ['action', 'label', 'refusal', 'run'] as const

/** The keys of a detail screen's snapshot. */
export const SCREEN_DETAIL = ['record', 'state', 'error', 'fileUrl'] as const

/** The keys of a detail screen's record. */
export const SCREEN_RECORD = ['id', 'values', 'labels', 'links', 'inline', 'truncated', 'pending', 'actions'] as const
