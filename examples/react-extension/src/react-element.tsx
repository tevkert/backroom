// The glue between backroom's extension kit and React: a resource screen or a form element whose
// body is a React view. Copy this file into your own build: it imports React and the kit's URL,
// which backroom serves (keep it external when you bundle).
//
// - The view renders inside the element's shadow root, under its own React root, one per element.
// - The element becomes the body after the view's first commit (`ready`), never during a render.
// - A render that throws declines: backroom shows its standard body for this mount instead.
// - Removing the element unmounts its root; moving it (out and back in the same task) keeps it.
import { Component, useEffect, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import {
  defineFormElement,
  defineScreen,
  type DetailScreenProps,
  type FormElementProps,
  type FormElementSpec,
  type FormValue,
  type IndexScreenProps,
  type ScreenValues,
} from '/vendor/backroom/kit/v1/kit.js'

/** What an index screen's view draws from: the page, `refresh`, the context and the host. */
export type IndexView<V extends ScreenValues, A extends string> = (
  props: Pick<IndexScreenProps<V, A>, 'page' | 'refresh' | 'context' | 'host'>,
) => ReactNode
/** What a detail screen's view draws from: the record's snapshot, `refresh`, the context and the host. */
export type DetailView<V extends ScreenValues, A extends string> = (
  props: Pick<DetailScreenProps<V, A>, 'detail' | 'refresh' | 'context' | 'host'>,
) => ReactNode
/** What a form element's view draws from: the form, the context and the host. */
export type FormView<F extends { [K in keyof F]: FormValue }> = (props: FormElementProps<F>) => ReactNode

export interface ViewOptions {
  /** The element's CSS: the kit adopts it, or adds it under the page's nonce. */
  styles?: string | readonly string[]
}

/** Calls `onReady` once, after the first commit that rendered `children` without throwing. */
function Ready({ onReady, children }: { onReady: () => void; children: ReactNode }) {
  // The first commit only: a later render must not make the element the body again.
  useEffect(() => {
    onReady()
  }, [])
  return children
}

/** A render error becomes `decline(reason)`: backroom shows its standard body instead. */
class Declines extends Component<{ decline: (reason: string) => void; children: ReactNode }, { failed: boolean }> {
  state = { failed: false }
  static getDerivedStateFromError() {
    return { failed: true }
  }
  componentDidCatch(error: unknown) {
    this.props.decline(String(error))
  }
  render() {
    return this.state.failed ? null : this.props.children
  }
}

type Host = HTMLElement & { readonly shadowRoot: ShadowRoot }

/** Each element's React root and the container it renders into. */
const roots = new WeakMap<HTMLElement, { root: Root; mount: HTMLElement }>()

/** Renders `node` into `el`'s own root, created on first use; `decline` is read when an error escapes. */
function draw(el: Host, decline: () => (reason?: string) => void, node: ReactNode) {
  let held = roots.get(el)
  if (!held) {
    const mount = el.shadowRoot.appendChild(el.ownerDocument.createElement('div'))
    held = {
      mount,
      root: createRoot(mount, {
        onUncaughtError: (error) => decline()(String(error)),
        // `Declines` reports it, and backroom logs the reason with the standard body it shows.
        onCaughtError: () => {},
      }),
    }
    roots.set(el, held)
  }
  held.root.render(node)
}

/**
 * Unmounts `el`'s root once it has really left the document. Never inside React's own commit, and
 * not on a move: a move disconnects and reconnects in one task, so by the microtask the element is
 * connected again and keeps its root, container and state.
 */
function release(el: HTMLElement) {
  queueMicrotask(() => {
    if (el.isConnected) return
    const held = roots.get(el)
    roots.delete(el)
    held?.root.unmount()
    held?.mount.remove()
  })
}

/** Defines `tag` as an index screen whose body is `View`. */
export function reactScreen<V extends ScreenValues, A extends string>(
  tag: string,
  mode: 'index',
  View: IndexView<V, A>,
  options?: ViewOptions,
): CustomElementConstructor
/** Defines `tag` as a detail screen whose body is `View`. */
export function reactScreen<V extends ScreenValues, A extends string>(
  tag: string,
  mode: 'detail',
  View: DetailView<V, A>,
  options?: ViewOptions,
): CustomElementConstructor
export function reactScreen(
  tag: string,
  mode: 'index' | 'detail',
  View: IndexView<ScreenValues, string> | DetailView<ScreenValues, string>,
  options: ViewOptions = {},
): CustomElementConstructor {
  if (mode === 'index') {
    const Index = View as IndexView<ScreenValues, string>
    return defineScreen(tag, {
      mode,
      styles: options.styles,
      ready: 'manual',
      render(el) {
        draw(el, () => el.decline, (
          <Declines decline={el.decline}>
            <Ready onReady={el.ready}>
              <Index page={el.page} refresh={el.refresh} context={el.context} host={el.host} />
            </Ready>
          </Declines>
        ))
      },
      disconnected: release,
    })
  }
  const Detail = View as DetailView<ScreenValues, string>
  return defineScreen(tag, {
    mode,
    styles: options.styles,
    ready: 'manual',
    render(el) {
      draw(el, () => el.decline, (
        <Declines decline={el.decline}>
          <Ready onReady={el.ready}>
            <Detail detail={el.detail} refresh={el.refresh} context={el.context} host={el.host} />
          </Ready>
        </Declines>
      ))
    },
    disconnected: release,
  })
}

/**
 * Focuses the control whose `data-field`, else `name`, attribute is `name`, compared exactly (no
 * selector is built from the name, so `1st` or a name holding `"` still matches); `true` when focus
 * landed on it.
 */
export function focusField(el: { readonly shadowRoot: ShadowRoot }, name: string): boolean {
  const root = el.shadowRoot
  const named = (attribute: string) =>
    [...root.querySelectorAll(`[${attribute}]`)].find((node) => node.getAttribute(attribute) === name)
  const control = named('data-field') ?? named('name')
  if (!control || typeof (control as HTMLElement).focus !== 'function') return false
  ;(control as HTMLElement).focus()
  return root.activeElement === control
}

export interface FormViewOptions<F extends { [K in keyof F]: FormValue }> extends ViewOptions {
  /** Focuses a member's control for backroom's error summary (default: `focusField`). */
  focus?: FormElementSpec<Record<never, never>, F>['focus']
}

/** Defines `tag` as a form element (a bound panel or group, or a create and edit screen) whose body is `View`. */
export function reactFormElement<F extends { [K in keyof F]: FormValue }>(
  tag: string,
  View: FormView<F>,
  options: FormViewOptions<F> = {},
): CustomElementConstructor {
  return defineFormElement<Record<never, never>, F>(tag, {
    styles: options.styles,
    ready: 'manual',
    render(el) {
      draw(el, () => el.form.decline, (
        <Declines decline={el.form.decline}>
          <Ready onReady={el.form.ready}>
            <View form={el.form} context={el.context} host={el.host} />
          </Ready>
        </Declines>
      ))
    },
    focus: options.focus ?? ((el, name) => focusField(el, name)),
    disconnected: release,
  })
}
