// What the browser check sees in each page, and how it reads a screen's history from it.

/**
 * Installed before every document's scripts: each container's `data-body` in order, every CSP
 * violation with its directive, blocked URI and source, and every extension module the document
 * fetched. A form's screen or group that gives way leaves its form in the page, which draws the
 * fields as backroom's own: that counts as `native`, even if the page's path changes in the same
 * moment. Only a container whose own form left the page with it counts as `gone`, a dismissal;
 * the check then requires that the page reached the record the save opened. Each value also goes
 * to the session with the document and the path it came from, so a screen's history outlives
 * reloads and navigations.
 */
export const EVIDENCE = `(() => {
  const doc = Math.random().toString(36).slice(2)
  const record = (key, value) => {
    window.__bodies.push([key, value, performance.now()])
    window.__body?.([key, value, doc, location.pathname])
  }
  window.__bodies = []
  window.__violations = []
  window.__modules = []
  // An observer, not the resource buffer: the buffer stops at 250 entries and the API's reads fill it.
  new PerformanceObserver((list) => {
    for (const entry of list.getEntries()) {
      const url = new URL(entry.name)
      if (url.pathname.startsWith('/vendor/backroom/ext/') && url.pathname.endsWith('.js')) window.__modules.push(url.pathname + url.search)
    }
  }).observe({ type: 'resource', buffered: true })
  document.addEventListener('securitypolicyviolation', (event) => {
    const violation = { directive: event.effectiveDirective, blocked: event.blockedURI, source: event.sourceFile + ':' + event.lineNumber }
    window.__violations.push(violation)
    // To the run as well, which outlives the page: a violation on a page the check leaves counts.
    window.__cspViolation?.(violation)
  })
  const keyOf = (element) => (element.dataset?.screen ? 'screen:' + element.dataset.screen : element.dataset?.formElement ? 'group:' + element.dataset.formElement : null)
  new MutationObserver((records) => {
    // Records arrive in a batch after the task that made them. A container inserted as 'pending'
    // and made 'custom' in that same task reads 'custom' by now, so each element's values are
    // rebuilt from the batch: the value each change replaced, then the value it holds now.
    const values = new Map()
    const seen = (element) => {
      if (!values.has(element)) values.set(element, [])
      return values.get(element)
    }
    for (const change of records) {
      if (change.type === 'attributes') seen(change.target).push(change.oldValue)
      for (const node of change.addedNodes) {
        if (node.nodeType !== 1) continue
        if (node.dataset?.body !== undefined) seen(node)
        node.querySelectorAll('[data-body]').forEach(seen)
      }
    }
    for (const [element, before] of values) {
      const key = keyOf(element)
      if (!key) continue
      for (const value of [...before, element.dataset.body]) if (value) record(key, value)
    }
    for (const change of records) {
      for (const node of change.removedNodes) {
        if (node.nodeType !== 1) continue
        for (const element of [node, ...node.querySelectorAll('[data-screen], [data-form-element]')]) {
          const key = keyOf(element)
          const mode = element.dataset?.screen
          const form = mode === 'create' || mode === 'edit' || element.dataset?.formElement !== undefined
          if (!key || !form || element.dataset.body === 'native') continue
          // Removed alone, the container's ancestors stay in the page and it finds no form
          // among them: its form draws the fields instead. Removed with its form, it finds that
          // form, now out of the page.
          const owner = element.closest('form')
          record(key, owner && !owner.isConnected ? 'gone' : 'native')
        }
      }
    }
  }).observe(document, { subtree: true, childList: true, attributes: true, attributeOldValue: true, attributeFilter: ['data-body'] })
})()`

/**
 * `key`'s history in each document, from the session's `[key, value, document, path]` entries:
 * one list per document of the values it went through (repeats dropped), each with the path the
 * page was at.
 */
export function documentHistories(entries, key) {
  const documents = new Map()
  for (const [name, value, doc, path] of entries) {
    if (name !== key) continue
    const history = documents.get(doc) ?? []
    if (history.at(-1)?.value !== value) history.push({ value, path })
    documents.set(doc, history)
  }
  return [...documents.values()]
}

/** A document's history as the report shows it: `pending → custom → gone (/path)`. */
export function describeHistory(history) {
  return history.map(({ value, path }) => (value === 'gone' ? `gone (${path})` : value)).join(' → ')
}

/**
 * Why `histories` don't show a screen that stayed custom, or `null` if they do: each document's
 * history is `pending → custom`, ending there or `gone` at `savedTo`, the path of the record a
 * save opened. Without `savedTo` nothing may be gone; `native` never passes.
 */
export function notCustomThroughout(histories, savedTo) {
  for (const history of histories) {
    const values = history.map(({ value }) => value).join(' → ')
    if (!/^pending → custom( → gone)?$/.test(values)) return `a document went ${describeHistory(history)}`
    const last = history.at(-1)
    if (last.value !== 'gone') continue
    if (savedTo === undefined) return `a document dismissed it at ${last.path} with no save to open a record`
    if (last.path !== savedTo) return `a document dismissed it at ${last.path}, not at the saved record ${savedTo}`
  }
  return null
}
