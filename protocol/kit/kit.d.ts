import type { DisplaySpec, ElementSpec, FormElementSpec, FormValue, KitPaths, ScreenSpec, ScreenValues, Seam } from './abi.js';
export type * from './abi.js';
/**
 * Defines custom element `tag` from `spec`, or returns the class already defined for it (a module
 * loaded twice never throws). Its properties are accessors: a set while connected queues one render
 * in a microtask, with every name set before it in `update.changed`.
 */
export declare function defineElement<S extends Seam | undefined = undefined, P extends object = Record<never, never>>(tag: string, spec: ElementSpec<S, P>): CustomElementConstructor;
/**
 * Defines display element `tag` from `spec`, as `defineElement` does: it declares `value`, `label`,
 * `schema`, `host` and `context`, sits inline, and shares its constructed sheets between its
 * instances (read them, never edit them).
 */
export declare function defineDisplay<P extends object = Record<never, never>>(tag: string, spec: DisplaySpec<P>): CustomElementConstructor;
/**
 * Defines form element `tag` from `spec`, as `defineElement` does: it declares `form`, `host` and
 * `context`, and gets `focusField` from `spec.focus`. It tells the form it is ready after its first
 * render, once its stylesheets apply (or holds the element's own `form.ready()` until then with
 * `ready: 'manual'`), and declines when a later render throws, so the standard fields take over.
 */
export declare function defineFormElement<P extends object = Record<never, never>, F extends {
    [K in keyof F]: FormValue;
} = Record<string, FormValue>>(tag: string, spec: FormElementSpec<P, F>): CustomElementConstructor;
/**
 * Defines screen `tag` from `spec`, as `defineElement` does: an index screen declares `page`, a
 * detail screen `detail`, and both `refresh`, `ready`, `decline`, `host` and `context`. It tells the
 * host it is ready after its first render, once its stylesheets apply (or holds the element's own
 * `ready()` until then with `ready: 'manual'`), and declines when a later render throws, so the
 * standard body takes over. `ready` and `decline` are the same functions for the element's life.
 */
export declare function defineScreen<M extends 'index' | 'detail', P extends object = Record<never, never>, V extends ScreenValues = ScreenValues, A extends string = string>(tag: string, spec: ScreenSpec<M, P, V, A>): CustomElementConstructor;
type Attrs = Record<string, unknown>;
type Child = Node | string | number | null | undefined | false | readonly Child[];
/**
 * An element: `on*` attributes add listeners, `class` sets `className`, `true` sets an empty
 * attribute, and `false`, `null` and `undefined` leave it out. Children are flattened; `null`,
 * `undefined` and `false` are skipped.
 */
export declare function h<K extends keyof HTMLElementTagNameMap>(tag: K, attrs?: Attrs | null, ...children: Child[]): HTMLElementTagNameMap[K];
export declare function h(tag: string, attrs?: Attrs | null, ...children: Child[]): HTMLElement;
/** Tells backroom a field element's new value: the field contract's one event. */
export declare function emitChange(el: Element, value: unknown): void;
/** Path builders: API paths for `host.api`, panel paths for `host.navigate`. */
export declare const paths: KitPaths;
