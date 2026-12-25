import { createElement, Fragment } from 'react'
import { createPortal } from 'react-dom'
import { t } from '../i18n'
import { onGeneration } from './data'

let region: HTMLElement | null = null
let pending: ReturnType<typeof setTimeout> | undefined

/**
 * The app's one polite live region, and the reorder handles' shared hint. It is mounted when the app
 * starts: a region created on first use can drop its first message. It stands beside the page, not in
 * it: an open dialog makes the page inert, and nothing in there is spoken.
 */
export function Announcer() {
  return createElement(
    Fragment,
    null,
    createPortal(createElement('div', { ref: (element: HTMLElement | null) => { region = element }, 'aria-live': 'polite', 'aria-atomic': 'true', 'data-announcer': '', className: 'sr-only' }), document.body),
    createElement('span', { id: REORDER_HINT, hidden: true }, t('form.reorder_hint')),
  )
}

export const REORDER_HINT = 'backroom-reorder-hint'

/** Speaks `text`: the region is emptied first and written a moment later, so a repeat is spoken again. */
export function announce(text: string) {
  const target = region
  if (!target) return
  clearTimeout(pending)
  target.textContent = ''
  pending = setTimeout(() => { target.textContent = text }, 30)
}

// What was said to one person isn't left for the next.
onGeneration(() => {
  clearTimeout(pending)
  if (region) region.textContent = ''
})
