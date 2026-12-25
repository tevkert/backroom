// `host.landmark(target, within?)`, every host's optional member.
import { CONTAINS, PATTERNS, SCOPE, SCOPES, TARGET } from '../lib/landmarks'
import { extendHost } from './host'

const all = (attribute: string) => [...document.querySelectorAll(`[${attribute}]`)]

/** The next element up: the parent, or a portalled menu's open trigger (its items are in the trigger's scope). */
const up = (node: Element): Element | null =>
  (node.getAttribute('role') == 'menu' && node.id && all('aria-controls').find((trigger) => trigger.getAttribute('aria-controls') == node.id)) || node.parentElement

/** `element`'s nearest scope: `root`, or the first element up that is a scope. */
export function nearestScope(element: Element, root?: Element): Element | null {
  for (let node = up(element); node; node = up(node)) if (node === root || node.hasAttribute(SCOPE)) return node
  return null
}

/** Rendered with a box, and not `visibility: hidden`. */
const visible = (element: Element) =>
  element.checkVisibility ? element.checkVisibility({ visibilityProperty: true }) : element.getClientRects().length > 0 && getComputedStyle(element).visibility != 'hidden'

function landmark(key: string, within?: Element | string): Element | null {
  // A scope by name is the last visible one; none of that name finds nothing. `null` or
  // `undefined` is the whole document.
  const root = typeof within == 'string' ? all(SCOPE).filter((element) => element.getAttribute(SCOPE) == within && visible(element)).pop() ?? null : within
  if (root === null && within !== null) return null
  // Keys are compared, never put in a selector: any string is safe.
  const find = (attribute: string, holds: (value: string) => boolean) =>
    all(attribute).find((element) => holds(element.getAttribute(attribute)!) && (!root || nearestScope(element, root) == root) && visible(element))
  return find(TARGET, (value) => value == key) ?? find(CONTAINS, (value) => value.split(' ').includes(key)) ?? null
}

extendHost('landmark', () => landmark)

// Every landmark in the document, with its scope and nav instance (tests only).
if (__BACKROOM_TEST__ && typeof window !== 'undefined') {
  const instance = (element: Element) => {
    for (let node: Element | null = element; node; node = up(node)) {
      if (node.tagName === 'HEADER') return 'top'
      if (node.tagName === 'ASIDE') return node.parentElement?.classList.contains('fixed') ? 'drawer' : 'aside'
    }
    return null
  }
  const scopeOf = (element: Element) => nearestScope(element)?.getAttribute(SCOPE) ?? null
  Object.assign(window, {
    __backroomLandmarks: () => ({
      targets: all(TARGET).map((element) => ({ key: element.getAttribute(TARGET), scope: scopeOf(element), instance: instance(element) })),
      contains: all(CONTAINS).map((element) => ({ keys: element.getAttribute(CONTAINS), scope: scopeOf(element), instance: instance(element) })),
      scopes: all(SCOPE).map((element) => element.getAttribute(SCOPE)),
      landmark,
      nearestScope,
      patterns: PATTERNS,
      scopeNames: SCOPES,
    }),
  })
}
