// The extension kit, served at `/vendor/backroom/kit/v1/kit.js`: what every element would otherwise
// write by hand (declared properties, batched renders, styling under the page's nonce, a signal per
// connection) and the path builders the SPA uses. ABI 1: it only grows.
import { apiPath, spaPath } from '../api/paths.js'
import type { BackroomHostV1, DisplaySpec, ElementSpec, FormBindingV1, FormElementSpec, FormValue, KitPaths, ScreenSpec, ScreenValues, Seam, Update } from './abi.js'
import { DISPLAY_PROPS, FORM_PROPS, SCREEN_PROPS, SEAM_PROPS } from './abiLists.js'

export type * from './abi.js'

/** Every element's base style, before its own. */
const BASE = ':host{display:block}'
/** A display element's: it sits in a line of text, a link or a table cell. */
const INLINE = ':host{display:inline-block;max-width:100%;vertical-align:middle}'

/** How long a linked stylesheet may keep the element hidden. */
const STYLE_WAIT_MS = 4000

/**
 * Defines custom element `tag` from `spec`, or returns the class already defined for it (a module
 * loaded twice never throws). Its properties are accessors: a set while connected queues one render
 * in a microtask, with every name set before it in `update.changed`.
 */
export function defineElement<S extends Seam | undefined = undefined, P extends object = Record<never, never>>(tag: string, spec: ElementSpec<S, P>): CustomElementConstructor {
  return define(tag, spec.seam ? SEAM_PROPS[spec.seam] : [], BASE, spec as never, false)
}

/**
 * Defines display element `tag` from `spec`, as `defineElement` does: it declares `value`, `label`,
 * `schema`, `host` and `context`, sits inline, and shares its constructed sheets between its
 * instances (read them, never edit them).
 */
export function defineDisplay<P extends object = Record<never, never>>(tag: string, spec: DisplaySpec<P>): CustomElementConstructor {
  return define(tag, DISPLAY_PROPS, INLINE, spec as never, true)
}

/**
 * Defines form element `tag` from `spec`, as `defineElement` does: it declares `form`, `host` and
 * `context`, and gets `focusField` from `spec.focus`. It tells the form it is ready after its first
 * render, once its stylesheets apply (or holds the element's own `form.ready()` until then with
 * `ready: 'manual'`), and declines when a later render throws, so the standard fields take over.
 */
export function defineFormElement<P extends object = Record<never, never>, F extends { [K in keyof F]: FormValue } = Record<string, FormValue>>(tag: string, spec: FormElementSpec<P, F>): CustomElementConstructor {
  return define(tag, FORM_PROPS, BASE, spec as never, false, FORM)
}

/**
 * Defines screen `tag` from `spec`, as `defineElement` does: an index screen declares `page`, a
 * detail screen `detail`, and both `refresh`, `ready`, `decline`, `host` and `context`. It tells the
 * host it is ready after its first render, once its stylesheets apply (or holds the element's own
 * `ready()` until then with `ready: 'manual'`), and declines when a later render throws, so the
 * standard body takes over. `ready` and `decline` are the same functions for the element's life.
 */
export function defineScreen<M extends 'index' | 'detail', P extends object = Record<never, never>, V extends ScreenValues = ScreenValues, A extends string = string>(tag: string, spec: ScreenSpec<M, P, V, A>): CustomElementConstructor {
  return define(tag, SCREEN_PROPS[spec.mode], BASE, spec as never, false, SCREEN)
}

/** How an element tells backroom it took over: through its `form`, or its own `ready` and `decline`. */
const FORM = 1
const SCREEN = 2

function define(tag: string, props: readonly string[], base: string, spec: ElementSpec<undefined, Record<string, unknown>> & Pick<FormElementSpec<object>, 'ready' | 'focus'>, shared: boolean, gate?: number): CustomElementConstructor {
  const known = customElements.get(tag)
  if (known) return known
  const names: string[] = [...props, 'host', 'context', ...(spec.props ?? [])]
  // A lifecycle name would be read as the element's own callback.
  for (const name of names) if (name in HTMLElement.prototype || /Callback$/.test(name)) throw new Error(`backroom kit: \`${name}\` is an HTMLElement member or a lifecycle callback`)
  const own = typeof spec.styles === 'string' ? [spec.styles] : (spec.styles ?? [])
  // A display element's base and own sheets, once per window's `CSSStyleSheet`.
  const sheets = new WeakMap<object, CSSStyleSheet[]>()

  class KitElement extends HTMLElement {
    // The properties' accessors live in the class body, so their storage stays private: no
    // declared name can reach it.
    static {
      for (const name of names) {
        Object.defineProperty(this.prototype, name, {
          get(this: KitElement) {
            return this.#values.get(name)
          },
          set(this: KitElement, value: unknown) {
            this.#set(name, value)
          },
          configurable: true,
        })
      }
    }

    #values = new Map<string, unknown>()
    #changed = new Set<string>()
    #connection: AbortController | null = null
    #rendered = false
    #queued = false
    #first = true
    /** The `<style>` and `<link>`s kept first in the shadow root (when it can't adopt sheets). */
    #nodes: Element[] = []
    #styled = 0
    /** A form element or screen: its stylesheets apply, and it asked to take over. */
    #settled = true
    #asked = false

    focusField(name: string, path: readonly (string | number)[]) {
      return spec.focus ? spec.focus(this as never, name as never, path) : false
    }

    constructor() {
      super()
      this.attachShadow({ mode: 'open', delegatesFocus: true })
    }

    connectedCallback() {
      const view = (this.ownerDocument.defaultView ?? globalThis) as typeof globalThis
      this.#connection = new view.AbortController()
      this.#style(view)
      spec.connected?.(this as never, this.#connection.signal)
      this.#draw(new Set(names))
      if (gate && spec.ready !== 'manual') this.#ask()
    }

    // The host's `ready` and `decline`, read at each call: an element that kept them reaches the
    // current ones. `ready` is held until the stylesheets apply.
    #ask = () => {
      this.#asked = true
      if (this.#settled) (this.#values.get(' ready') as (() => void) | undefined)?.()
    }
    #decline = (reason?: string) => (this.#values.get(' decline') as ((reason?: string) => void) | undefined)?.(reason)

    disconnectedCallback() {
      this.#connection?.abort()
      this.#connection = null
      this.#rendered = false
      spec.disconnected?.(this as never)
    }

    #draw(changed: Set<string>) {
      const update: Update = { first: this.#first, changed, signal: this.#connection!.signal }
      this.#first = false
      spec.render(this as never, update)
      this.#rendered = true
      const root = this.shadowRoot!
      if (this.#nodes.some((node) => node.parentNode !== root)) root.prepend(...this.#nodes)
    }

    #set(name: string, value: unknown) {
      // The element sees the form, or its own `ready`, held until its stylesheets apply.
      if (gate === FORM && name === 'form' && value) {
        this.#values.set(' ready', (value as FormBindingV1).ready)
        this.#values.set(' decline', (value as FormBindingV1).decline)
        value = Object.freeze({ ...value, ready: this.#ask })
      }
      if (gate === SCREEN && (name === 'ready' || name === 'decline')) {
        this.#values.set(' ' + name, value)
        value = name === 'ready' ? this.#ask : this.#decline
      }
      this.#values.set(name, value)
      if (!this.#rendered) return
      this.#changed.add(name)
      if (this.#queued) return
      this.#queued = true
      queueMicrotask(() => {
        this.#queued = false
        const changed = this.#changed
        this.#changed = new Set()
        if (!this.#rendered) return
        try {
          this.#draw(changed)
        } catch (error) {
          // The standard body takes over first: a runtime without `reportError` (a test DOM) can't stop it.
          if (gate) this.#decline(String(error))
          ;((this.ownerDocument.defaultView ?? globalThis) as typeof globalThis).reportError?.(error)
        }
      })
    }

    /** The base and own sheets at the first connection; the host's at the first connection that has one. */
    #style(view: typeof globalThis) {
      const host = this.#values.get('host') as BackroomHostV1 | undefined
      const want = host ? 2 : 1
      if (this.#styled >= want) return
      const root = this.shadowRoot!
      const Sheet = view.CSSStyleSheet
      const adopts = 'adoptedStyleSheets' in root && Sheet && 'replaceSync' in Sheet.prototype
      const adopted = host?.adoptedStyleSheets ?? []
      const nonce = host?.nonce ?? ''
      if (adopts) {
        if (this.#styled < 1) {
          let built = sheets.get(Sheet)
          if (!built) {
            built = [base, ...own].map((css) => {
              const sheet = new Sheet()
              sheet.replaceSync(css)
              return sheet
            })
            if (shared) sheets.set(Sheet, built)
          }
          root.adoptedStyleSheets = built
        }
      } else {
        // Built again once a host brings the page's nonce: a nonce counts only when inserted.
        const style = view.document.createElement('style')
        style.nonce = nonce
        style.textContent = [base, ...own].join('\n')
        this.#nodes[0]?.remove()
        this.#nodes[0] = style
      }
      if (host) {
        if (adopted.length && adopts) root.adoptedStyleSheets = [...root.adoptedStyleSheets, ...adopted]
        else this.#link(view, host.stylesheets ?? [], nonce)
      }
      root.prepend(...this.#nodes)
      this.#styled = want
    }

    /** Links `hrefs`, hidden until each loads or fails, or `STYLE_WAIT_MS` pass. */
    #link(view: typeof globalThis, hrefs: readonly string[], nonce: string) {
      if (!hrefs.length) return
      let waiting = hrefs.length
      // Once: after the wait, `waiting` is 0, so a late `load` or `error` counts past it.
      const show = () => {
        waiting = 0
        view.clearTimeout(timer)
        this.style.removeProperty('visibility')
        this.#settled = true
        if (this.#asked) this.#ask()
      }
      const timer = view.setTimeout(show, STYLE_WAIT_MS)
      this.style.visibility = 'hidden'
      this.#settled = false
      for (const href of hrefs) {
        const link = h('link', { rel: 'stylesheet', href, nonce, onload: () => --waiting === 0 && show(), onerror: () => --waiting === 0 && show() })
        this.#nodes.push(link)
      }
    }
  }
  customElements.define(tag, KitElement)
  return KitElement
}

type Attrs = Record<string, unknown>
type Child = Node | string | number | null | undefined | false | readonly Child[]

/**
 * An element: `on*` attributes add listeners, `class` sets `className`, `true` sets an empty
 * attribute, and `false`, `null` and `undefined` leave it out. Children are flattened; `null`,
 * `undefined` and `false` are skipped.
 */
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs?: Attrs | null, ...children: Child[]): HTMLElementTagNameMap[K]
export function h(tag: string, attrs?: Attrs | null, ...children: Child[]): HTMLElement
export function h(tag: string, attrs?: Attrs | null, ...children: Child[]): HTMLElement {
  const node = document.createElement(tag)
  for (const [name, value] of Object.entries(attrs ?? {})) {
    if (value === false || value === null || value === undefined) continue
    if (name.startsWith('on') && typeof value === 'function') node.addEventListener(name.slice(2), value as EventListener)
    else if (name === 'class') node.className = String(value)
    else node.setAttribute(name, value === true ? '' : String(value))
  }
  append(node, children)
  return node
}

function append(node: Element, children: readonly Child[]) {
  for (const child of children) {
    if (Array.isArray(child)) append(node, child)
    else if (child !== null && child !== undefined && child !== false) node.append(child as Node | string)
  }
}

/** Tells backroom a field element's new value: the field contract's one event. */
export function emitChange(el: Element, value: unknown): void {
  const view = (el.ownerDocument.defaultView ?? globalThis) as typeof globalThis
  el.dispatchEvent(new view.CustomEvent('backroom-change', { detail: { value } }))
}

/** Path builders: API paths for `host.api`, panel paths for `host.navigate`. */
export const paths: KitPaths = {
  api: { list: apiPath.list, record: (slug, id) => apiPath.record(slug, id), collection: apiPath.collection, action: (slug, name) => apiPath.action(slug, name) },
  spa: { list: spaPath.list, create: (slug) => spaPath.create(slug), record: (slug, id) => spaPath.record(slug, id), edit: spaPath.edit },
}
