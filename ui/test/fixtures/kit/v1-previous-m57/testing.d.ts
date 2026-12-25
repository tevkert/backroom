import type { BackroomHostV1, CreatedRecord, DisplayContext, DisplayElementProps, DisplayHostV1, FieldHostV1, FormBindingV1, FormContext, FormFieldState, FormFields, FormOptionsReply, FormResult, FormValue, HostActionOutcome, RecordModalOptions, RunActionOptions, Seam, SeamProps, ToastOptions, UploadReceipt } from './abi.js';
/** The `JSDOM` class from the `jsdom` package (the caller's own copy). */
export interface JSDOMClass {
    new (html?: string, options?: {
        url?: string;
        pretendToBeVisual?: boolean;
    }): {
        window: Window & typeof globalThis;
    };
}
export interface SetupOptions {
    /** The page's URL (default `http://localhost/admin`). */
    url?: string;
    /** `innerWidth` and `innerHeight` (default 1024 × 768). */
    viewport?: {
        width: number;
        height: number;
    };
}
/**
 * Opens a jsdom window and installs its globals (never Node's own: jsdom's `addEventListener`
 * rejects Node's `AbortSignal`), `CSS.supports` (answering `false` when jsdom has none) and the
 * viewport size; maps the kit's URL to the `kit.js` beside this file, once per process.
 * `cleanup()` restores the globals and closes the window.
 */
export declare function setupDom(JSDOM: JSDOMClass, options?: SetupOptions): {
    window: Window & typeof globalThis;
    cleanup(): void;
};
export interface FakeHostOptions {
    /** Answers `host.api`: a `Response` as it is, any other value as a JSON `200`; `undefined` is a `404`. */
    api?: (path: string, init?: RequestInit) => unknown;
    runAction?: (opts: RunActionOptions) => HostActionOutcome | null | Promise<HostActionOutcome | null>;
    openRecordModal?: (opts: RecordModalOptions) => CreatedRecord | null | Promise<CreatedRecord | null>;
    /** Present only when given: a file field's host. */
    upload?: (file: File) => UploadReceipt | Promise<UploadReceipt>;
    landmark?: (target: string, within?: Element | string) => Element | null;
    headerSlot?: () => Element | null;
    nonce?: string | null;
    stylesheets?: readonly string[];
    adoptedStyleSheets?: readonly CSSStyleSheet[];
}
/** A host (with `upload` when the options give one) and what the element asked it for. */
export type FakeHost = BackroomHostV1 & {
    readonly upload?: FieldHostV1['upload'];
} & {
    readonly calls: {
        path: string;
        init?: RequestInit;
    }[];
    readonly toasts: ToastOptions[];
    readonly navigations: string[];
    readonly actions: RunActionOptions[];
    readonly modals: RecordModalOptions[];
};
/** A frozen host with every ABI 1 member, recording calls instead of making them. */
export declare function fakeHost(options?: FakeHostOptions): FakeHost;
export interface MountOptions<S extends Seam> {
    seam?: S;
    /** The seam's properties (or any), set before the element connects. */
    props?: Partial<Omit<SeamProps[S], 'context' | 'host'>> & Record<string, unknown>;
    /** Merged over `{ panel: 'main', locale: 'en', theme: 'light' }` and the seam's defaults. */
    context?: Partial<SeamProps[S]['context']>;
    host?: BackroomHostV1;
    /** Where to append it (default `document.body`). */
    parent?: Element;
}
export interface Mounted<S extends Seam> {
    el: HTMLElement & Partial<SeamProps[S]>;
    host: BackroomHostV1;
    /** Sets properties, then settles. */
    set(props: Record<string, unknown>): Promise<void>;
    /** The events of that name the element dispatched since it mounted. */
    events<T = unknown>(name: string): CustomEvent<T>[];
    unmount(): void;
}
/** Lets queued renders and promise chains run: one macrotask. */
export declare function settle(): Promise<void>;
/**
 * Mounts `tag` as backroom does: `host`, `context` and `props` set as properties, then appended,
 * then settled.
 */
export declare function mount<S extends Seam = Seam>(tag: string, options?: MountOptions<S>): Promise<Mounted<S>>;
export interface FakeDisplayHostOptions {
    nonce?: string | null;
    stylesheets?: readonly string[];
    adoptedStyleSheets?: readonly CSSStyleSheet[];
}
/** A frozen display host: the four members a display element gets, and nothing to call. */
export declare function fakeDisplayHost(options?: FakeDisplayHostOptions): DisplayHostV1;
export interface MountDisplayOptions {
    /** `value`, `label`, `schema` (default `null`, `null`, `{}`) and any of the element's own, set before it connects. */
    props?: Partial<Omit<DisplayElementProps, 'context' | 'host'>> & Record<string, unknown>;
    /** Merged over `{ panel: 'main', locale: 'en', theme: 'light', resource: 'items', recordId: '1', field: 'value', placement: 'index' }`. */
    context?: Partial<DisplayContext>;
    host?: DisplayHostV1;
    /** Where to append it (default `document.body`). */
    parent?: Element;
}
export interface MountedDisplay {
    el: HTMLElement & Partial<DisplayElementProps>;
    host: DisplayHostV1;
    /** Sets properties, then settles. */
    set(props: Record<string, unknown>): Promise<void>;
    unmount(): void;
}
/**
 * Mounts display element `tag` as backroom does: `host`, `context` and `props` set as properties,
 * then appended, then settled. A display element tells backroom nothing: a bubbling or composed
 * `backroom-*` event fails the test where it is dispatched.
 */
export declare function mountDisplay(tag: string, options?: MountDisplayOptions): Promise<MountedDisplay>;
/** A call a form element made on `fakeForm`, in order. */
export interface FormCall {
    method: 'set' | 'setDraft' | 'reset' | 'options' | 'ready' | 'decline';
    name?: string;
    value?: unknown;
    result?: FormResult;
}
export interface FakeFormOptions {
    /** A save is in flight: edits answer `busy`. */
    busy?: boolean;
    /** A read-only session: edits answer `read_only`. */
    readOnly?: boolean;
    mode?: 'create' | 'edit';
    /** Answers `options` for a writable member (default: no choices). */
    options?: (name: string, text: string) => FormOptionsReply | Promise<FormOptionsReply>;
}
/** A form the element can call, and what it called. */
export type FakeForm<F extends {
    [K in keyof F]: FormValue;
} = FormFields> = FormBindingV1<F> & {
    readonly calls: readonly FormCall[];
    /** Whether the element called `ready()`. */
    readonly readied: boolean;
    /** The reason the element declined with (`null` for none), or `undefined` when it didn't. */
    readonly declined: string | null | undefined;
    /** From now on every call answers `stale`, as after a remount. */
    retire(): void;
};
/**
 * A form binding over plain entries: `set` and `setDraft` check values as backroom does and apply
 * them to its own copy (the element sees them through `fields` at once, and through a re-assigned
 * `form` after `mountForm`'s `update`), `reset` restores the start, and every call is logged.
 */
export declare function fakeForm<F extends {
    [K in keyof F]: FormValue;
} = FormFields>(fields: {
    [K in keyof F & string]?: Partial<FormFieldState>;
}, options?: FakeFormOptions): FakeForm<F>;
export interface MountFormOptions<F extends {
    [K in keyof F]: FormValue;
} = FormFields> {
    /** Default: `fakeForm({})`. */
    form?: FormBindingV1<F>;
    /** Merged over `{ panel: 'main', locale: 'en', theme: 'light', resource: 'items', recordId: null, mode: 'create', binding: 'Details' }`. */
    context?: Partial<FormContext>;
    host?: BackroomHostV1;
    /** Any of the element's own properties, set before it connects. */
    props?: Record<string, unknown>;
    /** Where to append it (default `document.body`). */
    parent?: Element;
}
export interface MountedForm<F extends {
    [K in keyof F]: FormValue;
} = FormFields> {
    el: HTMLElement & Partial<{
        form: FormBindingV1<F>;
        context: FormContext;
        host: BackroomHostV1;
    }>;
    form: FormBindingV1<F>;
    host: BackroomHostV1;
    /** Re-assigns `form`, as backroom does after a change, then settles. */
    update(form: FormBindingV1<F>): Promise<void>;
    unmount(): void;
}
/** Mounts form element `tag` as backroom does: `host`, `context` and `form` set as properties, then appended, then settled. */
export declare function mountForm<F extends {
    [K in keyof F]: FormValue;
} = FormFields>(tag: string, options?: MountFormOptions<F>): Promise<MountedForm<F>>;
