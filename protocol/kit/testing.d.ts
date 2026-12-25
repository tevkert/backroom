import type { ApiErrorBody, BackroomHostV1, CreatedRecord, DisplayContext, DisplayElementProps, DisplayHostV1, FieldHostV1, FormBindingV1, FormContext, FormFieldState, FormFields, FormOptionsReply, FormResult, FormValue, HostActionOutcome, MoveResult, RecordModalOptions, RunActionOptions, ScreenContext, ScreenDetail, ScreenPage, ScreenRecord, ScreenValues, Seam, SeamProps, ToastOptions, UploadReceipt, WireLink } from './abi.js';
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
/** A move a test offers: its result is what `run()` resolves when backroom's checks let it through. */
export interface FakeMoveSpec<A extends string = string> {
    action: A;
    /** Default: the action's name. */
    label?: string;
    /** The server's reason it can't run: `run()` answers `unavailable`, as backroom does. */
    refusal?: string | null;
    /** Default `{ kind: 'done', outcome: { status: 'completed' } }`; a promise keeps the dialog open until it settles. */
    result?: MoveResult | (() => MoveResult | Promise<MoveResult>);
}
/** A `run()` a screen made, in order: the row or record, the action, and what it resolved. */
export interface MoveCall {
    id: string;
    action: string;
    result: MoveResult;
}
/** What a fake page or record adds to the snapshot: what was run, and a way to retire it. */
export interface FakeMoves {
    readonly runs: readonly MoveCall[];
    /** From now on every move answers `stale`, as after a new query or a re-read. */
    retire(): void;
}
/** One row a test gives `fakePage`. */
export interface FakeRow<V extends ScreenValues = ScreenValues, A extends string = string> {
    id: string | number;
    values?: Partial<V>;
    labels?: Partial<Record<keyof V & string, Record<string, string>>>;
    links?: Partial<Record<keyof V & string, WireLink>>;
    tone?: {
        tone: string;
        label: string;
    };
    truncated?: readonly (keyof V & string)[];
    moves?: readonly FakeMoveSpec<A>[];
}
export interface FakePageOptions<V extends ScreenValues = ScreenValues> {
    /** Default `'ready'`: rows are dropped with `'error'`, and moves answer `stale` unless `'ready'`. */
    state?: ScreenPage['state'];
    error?: ApiErrorBody | null;
    page?: number;
    hasMore?: boolean;
    /** Default: every value name the rows hold. */
    fields?: readonly (keyof V & string)[];
    /** A read-only session: moves answer `read_only`. */
    readOnly?: boolean;
}
export type FakePage<V extends ScreenValues = ScreenValues, A extends string = string> = ScreenPage<V, A> & FakeMoves;
/** An index screen's page as backroom builds it: frozen, with moves that record their runs. */
export declare function fakePage<V extends ScreenValues = ScreenValues, A extends string = string>(rows: readonly FakeRow<V, A>[], options?: FakePageOptions<V>): FakePage<V, A>;
export interface FakeRecordOptions<V extends ScreenValues = ScreenValues, A extends string = string> {
    /** Default `'1'`. */
    id?: string | number;
    labels?: Partial<Record<keyof V & string, Record<string, string>>>;
    links?: Partial<Record<keyof V & string, WireLink>>;
    inline?: ScreenRecord<V, A>['inline'];
    truncated?: readonly (keyof V & string)[];
    pending?: number;
    actions?: readonly FakeMoveSpec<A>[];
    /** The file fields `fileUrl` answers for, with the URL it answers (`download=1` added on request). */
    files?: Partial<Record<keyof V & string, string>>;
    /** Default `'ready'`; with `'loading'` or `'error'` the record is `null`. */
    state?: ScreenDetail['state'];
    error?: ApiErrorBody | null;
    /** A read-only session: actions answer `read_only`. */
    readOnly?: boolean;
}
export type FakeDetail<V extends ScreenValues = ScreenValues, A extends string = string> = ScreenDetail<V, A> & FakeMoves;
/** A detail screen's snapshot as backroom builds it: frozen, with a `fileUrl` that stops answering once retired. */
export declare function fakeRecord<V extends ScreenValues = ScreenValues, A extends string = string>(values: Partial<V> | null, options?: FakeRecordOptions<V, A>): FakeDetail<V, A>;
export interface MountScreenOptions<M extends 'index' | 'detail' = 'index' | 'detail'> {
    mode: M;
    /** An index screen's page (default `fakePage([])`). */
    page?: ScreenPage;
    /** A detail screen's snapshot (default `fakeRecord({})`). */
    detail?: ScreenDetail;
    /** Merged over `{ panel: 'main', locale: 'en', theme: 'light', resource: 'items', mode, recordId, readOnly: false }`. */
    context?: Partial<ScreenContext>;
    host?: BackroomHostV1;
    /** Any of the element's own properties, set before it connects. */
    props?: Record<string, unknown>;
    /** Where to append it (default `document.body`). */
    parent?: Element;
}
export interface MountedScreen {
    el: HTMLElement & Record<string, unknown>;
    host: BackroomHostV1;
    /** Whether the element called `ready()`. */
    readonly readied: boolean;
    /** The reason the element declined with (`null` for none), or `undefined` when it didn't. */
    readonly declined: string | null | undefined;
    /** How many times the element called `refresh()`. */
    readonly refreshes: number;
    /** Sets a new page or snapshot, as backroom does after a read, then settles. A replaced fake snapshot is retired. */
    update(next: ScreenPage | ScreenDetail): Promise<void>;
    /** Removes the element and retires its fake page or snapshot: a kept move answers `stale`, a kept `fileUrl` null. */
    unmount(): void;
}
/**
 * Mounts screen `tag` as backroom does: `host`, `context`, `ready`, `decline`, `refresh` and the
 * page or snapshot set as properties, then appended, then settled. `ready` and `decline` are the
 * same functions for the mount, and stop counting once it unmounts.
 */
export declare function mountScreen(tag: string, options: MountScreenOptions): Promise<MountedScreen>;
/** A state an element meets in backroom: a viewer who may do or read less, a form that isn't the editor yet or a first read, a value that is absent, a retired mount or snapshot. */
export type ScenarioState = 'restricted' | 'pending' | 'missing' | 'stale';
/** What `scenario` takes for a form, a page and a record: `fakeForm`'s, `fakePage`'s and `fakeRecord`'s results, and its own. */
interface ScenarioForm {
    readonly calls: readonly FormCall[];
    readonly fields: object;
}
interface ScenarioPage {
    readonly rows: readonly {
        readonly moves: readonly {
            readonly action: string;
        }[];
    }[];
    readonly fields: readonly string[];
    readonly runs: readonly MoveCall[];
}
interface ScenarioDetail {
    readonly record: {
        readonly actions: readonly {
            readonly action: string;
        }[];
    } | null;
    readonly fileUrl: (field: never, opts?: {
        download?: boolean;
    }) => string | null;
    readonly runs: readonly MoveCall[];
}
/** A page's field names and its moves' action names: what `scenario` takes for a page. */
export type PageName<T extends ScenarioPage> = T['fields'][number] | T['rows'][number]['moves'][number]['action'];
/** A record's field names and its actions' names: what `scenario` takes for a record. */
export type RecordName<T extends ScenarioDetail> = Parameters<T['fileUrl']>[0] | NonNullable<T['record']>['actions'][number]['action'];
/**
 * A copy of a fake form, page or record in a state an element meets in backroom, refusing with
 * the codes backroom answers, in its order. On a form, `restricted` makes the named members (every
 * member without `names`) read-only, `pending` makes its edits answer `busy` (with `form.busy`
 * still false: that is a save in flight) until the test hands the element another form, `missing`
 * takes the named members away, and `stale` retires it. On a page or record, `restricted` takes
 * away the named fields and the moves or actions of the named actions (names may hold both; a
 * field and an action of one name both go), `missing` takes away the named fields' values,
 * `pending` is the first read, and `stale` retires it. `stale` retires the fake and every copy of
 * it, as backroom retires a mount; a mount's update or unmount retires only the snapshot it
 * replaces. A move or `options` read still waiting when its snapshot retires answers `stale` at
 * once. `pending` and `stale` take no names. Calls go to the same log as the fake's.
 */
export declare function scenario<T extends ScenarioForm>(fake: T, state: 'restricted', names?: readonly (keyof T['fields'] & string)[]): T;
export declare function scenario<T extends ScenarioForm>(fake: T, state: 'missing', names: readonly (keyof T['fields'] & string)[]): T;
export declare function scenario<T extends ScenarioForm>(fake: T, state: 'pending' | 'stale'): T;
export declare function scenario<T extends ScenarioPage>(fake: T, state: 'restricted' | 'missing', names: readonly PageName<T>[]): T;
export declare function scenario<T extends ScenarioPage>(fake: T, state: 'pending' | 'stale'): T;
export declare function scenario<T extends ScenarioDetail>(fake: T, state: 'restricted' | 'missing', names: readonly RecordName<T>[]): T;
export declare function scenario<T extends ScenarioDetail>(fake: T, state: 'pending' | 'stale'): T;
export {};
