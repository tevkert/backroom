// What every test file shares: a jsdom window with the kit, and a wait for React's commits.
import { JSDOM } from 'jsdom'
import { setupDom } from '../_kit/testing.js'

/** Opens the window; the returned `cleanup` closes it. */
export const openDom = () => setupDom(JSDOM)

/** Waits until `check()` is true, failing after `ms`. */
export async function until(check, what, ms = 2000) {
  const end = Date.now() + ms
  while (!check()) {
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`)
    await new Promise((resolve) => setTimeout(resolve, 5))
  }
}

/** A promise and the function that settles it. */
export function deferred() {
  let resolve
  const promise = new Promise((done) => {
    resolve = done
  })
  return { promise, resolve }
}

/**
 * Types `text` into `control` as a person does: through the element's own value setter (React
 * tracks the property, so a plain assignment looks like no change), then the event React hears.
 */
export function typeInto(control, text, event = 'input') {
  const proto = Object.getPrototypeOf(control)
  Object.getOwnPropertyDescriptor(proto, 'value').set.call(control, text)
  control.dispatchEvent(new control.ownerDocument.defaultView.Event(event, { bubbles: true }))
}
