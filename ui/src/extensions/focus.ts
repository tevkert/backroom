/**
 * Focus that sees into an extension element's open shadow root. `Dialog` uses
 * these for its first focus and its Tab trap; `ExtensionElement` uses `focusInto` when an element
 * replaces a focused fallback.
 */

// A `hidden` file input (clicked through its button) can't take focus.
export const FOCUSABLE = 'a[href], button, input:not([type=hidden]):not([hidden]), select, textarea, [tabindex]:not([tabindex="-1"])'

/** The attribute `ExtensionElement` sets on each element it creates. */
export const ELEMENT_MARK = 'data-backroom-element'

/** The attribute a display element gets instead: a value, which no focus rule treats as a control. */
export const DISPLAY_MARK = 'data-backroom-display'

const enabled = (element: HTMLElement) => !element.hasAttribute('disabled')

/** Where a key is typed text: every editable node, `plaintext-only` regions included. */
const EDITABLE = 'input, textarea, select, [contenteditable]:not([contenteditable=false])'

/**
 * Whether a page-wide shortcut leaves `event` alone: someone handled it, it is typed into an
 * editable node, or it comes from inside an extension element's shadow root, where the element owns
 * the keyboard. The whole path, not the target: a key typed in a shadow root reaches the window
 * retargeted to its host. `also` adds places of the caller's own (a dialog, a menu).
 */
export function keyIsTaken(event: KeyboardEvent, also = ''): boolean {
  if (event.defaultPrevented) return true
  const selector = also ? `${EDITABLE}, ${also}` : EDITABLE
  // A key sent to the document or the window has nodes with no `matches` on its path.
  return event.composedPath().some((node) =>
    node instanceof window.ShadowRoot ? node.host.hasAttribute(ELEMENT_MARK) : Boolean((node as Partial<Element>).matches?.(selector)),
  )
}

/** Whether `node` is `container` or inside it, through the shadow roots between them. */
export function composedContains(container: Node, node: Node | null): boolean {
  let current = node
  while (current) {
    if (container === current || container.contains(current)) return true
    const root = current.getRootNode()
    current = root instanceof window.ShadowRoot ? root.host : null
  }
  return false
}

/** Whether focus is now inside `host` (in its light DOM or its open shadow roots). */
const focusWithin = (host: HTMLElement): boolean => composedContains(host, deepActiveElement())

/**
 * Focuses `host`'s first control: `host.focus()` (which `delegatesFocus` forwards), else the first
 * focusable control in its open shadow roots, else its first light-DOM control. Returns whether
 * focus landed inside `host`.
 */
export function focusInto(host: HTMLElement): boolean {
  // The prototype's `focus`: an extension element's own fields may hide it.
  window.HTMLElement.prototype.focus.call(host)
  if (focusWithin(host)) return true
  ;[...(host.shadowRoot ? tabStops(host.shadowRoot) : []), ...tabStops(host)][0]?.focus()
  return focusWithin(host)
}

/** The focused element, through open shadow roots. */
export function deepActiveElement(doc: Document = document): Element | null {
  let active: Element | null = doc.activeElement
  while (active?.shadowRoot?.activeElement) active = active.shadowRoot.activeElement
  return active
}

/** `container`'s tab stops in order, each open shadow root's expanded in place of its host. */
export function tabStops(container: ParentNode): HTMLElement[] {
  const stops: HTMLElement[] = []
  for (const element of container.querySelectorAll<HTMLElement>('*')) {
    // An open root's controls take the host's place.
    if (element.shadowRoot) stops.push(...tabStops(element.shadowRoot))
    else if (element.matches(FOCUSABLE) && enabled(element)) stops.push(element)
    // An element whose root is closed (focus stays on the host) is one stop, its host.
    else if (element.hasAttribute(ELEMENT_MARK) && ![...element.querySelectorAll<HTMLElement>(FOCUSABLE)].some(enabled)) stops.push(element)
  }
  return stops
}

/**
 * The Tab trap's decision for a Tab (`shift`: Shift+Tab) from `active` in `container`: the stop to
 * move to when the press wraps (from the real last stop forwards, the real first backwards, or from
 * outside), else `null` and the browser moves focus.
 */
export function trapTarget(container: HTMLElement, active: Element | null, shift: boolean): HTMLElement | null {
  const stops = tabStops(container)
  if (!stops.length) return null
  const [head, tail] = [stops[0], stops[stops.length - 1]]
  const inside = composedContains(container, active)
  if (shift ? active === head || active === container || !inside : active === tail || !inside) return shift ? tail : head
  return null
}

if (__BACKROOM_TEST__ && typeof window !== 'undefined') Object.assign(window, { __backroomFocus: { focusInto, tabStops, trapTarget, deepActiveElement } })
