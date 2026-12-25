/** Why a host call refused: the action or record isn't available, a dialog is open, or a path is out of bounds. */
export type HostErrorCode = 'unavailable' | 'busy' | 'invalid_path';
/** A host call's refusal (`error.name === 'HostError'`). */
export interface HostError extends Error {
    readonly code: HostErrorCode;
}
/** A toast's tone. */
export type ToastTone = 'neutral' | 'info' | 'positive' | 'warning' | 'critical';
/** `host.toast`'s options: `message` is shown as text, trimmed and cut at 300 characters. */
export interface ToastOptions {
    message: string;
    tone?: ToastTone;
}
/** `host.runAction`'s options: `resource` is a resource's slug, or `page.<id>` for a page's own action. */
export interface RunActionOptions {
    resource: string;
    action: string;
    /** The records the action runs on. */
    ids?: string[];
    /** The form's starting values. */
    defaults?: Record<string, unknown>;
}
/** `host.openRecordModal`'s options: a create form starting from `defaults`, or a record's read-only sheet. */
export interface RecordModalOptions {
    mode: 'create' | 'peek';
    resource: string;
    /** The record to peek at. */
    id?: string;
    /** The peek sheet's title (default: the resource's label and the id). */
    title?: string;
    /** The create form's starting values (only its own fields). */
    defaults?: Record<string, unknown>;
}
/** A link a reply names: `spa` is the panel path to navigate to, else `href` opens (in a new tab when `external`). */
export interface WireLink {
    href: string;
    external: boolean;
    spa: string | null;
}
/** What `host.runAction` resolves: the action's outcome, never with its revealed secret (the modal shows that). */
export interface HostActionOutcome {
    /** `completed`, `queued`, `pending_approval`, `already_handled`, … */
    status: string;
    result?: unknown;
    message?: string | null;
    tone?: string;
    /** A record to open next. */
    visit?: {
        resource: string;
        id: string;
    } | null;
    /** A file to download. */
    download?: {
        name: string;
        url: string;
    } | null;
    /** A link to open next. */
    open?: WireLink | null;
    /** The approval the run waits for. */
    approval_id?: string;
    expires_at?: string;
    /** A queued run's id. */
    run_id?: string;
    queued_at?: string;
}
/** `host.upload`'s receipt: send `{ upload: receipt.upload }` as the field's value. */
export interface UploadReceipt {
    upload: string;
    name: string;
    type: string;
    size: number;
    expires_at: string;
}
/** A record `host.openRecordModal` created: its key and title (or key). */
export interface CreatedRecord {
    id: string;
    label: string;
}
/** Every element's host: one frozen object per mounted element, never a global. */
export interface BackroomHostV1 {
    /** Always `1`. */
    readonly abi: 1;
    /**
     * Requests `path` under the panel's API with the page's session, identity and CSRF token, and
     * resolves the `Response` unread, whatever its status. Rejects with `HostError('invalid_path')`
     * for a path outside the API, an odd method or the session's own routes. Aborts when the element
     * unmounts, the person signs out or the page's identity changes.
     */
    readonly api: (path: string, init?: RequestInit) => Promise<Response>;
    /**
     * Opens the action's own modal (summary, form, confirm, approval, dry run) and resolves its
     * outcome, or `null` when the modal closes without one. Rejects with `unavailable` or `busy`.
     */
    readonly runAction: (opts: RunActionOptions) => Promise<HostActionOutcome | null>;
    /** Opens a create form or a record's peek sheet; resolves the created record, or `null`. Rejects with `unavailable` or `busy`. */
    readonly openRecordModal: (opts: RecordModalOptions) => Promise<CreatedRecord | null>;
    /** Goes to `path` inside the panel through the router (an unsaved form still asks first). */
    readonly navigate: (path: string) => void;
    /** Shows `message` as a toast. */
    readonly toast: (opts: ToastOptions) => void;
    /** The page's CSP nonce, for the element's `<style>` and `<link>` elements. */
    readonly nonce: string | null;
    /** The extension's stylesheet URLs, for the shadow root's `<link>`s. */
    readonly stylesheets: readonly string[];
    /**
     * `stylesheets`, already fetched and built, for the shadow root's `adoptedStyleSheets`: all of
     * them or none (empty when the browser can't adopt sheets or one failed; link `stylesheets` then).
     */
    readonly adoptedStyleSheets: readonly CSSStyleSheet[];
    /** The panel's own UI by its landmark `target` (or the visible element that holds or opens it), or `null`. Feature-test it. */
    readonly landmark?: (target: string, within?: Element | string) => Element | null;
    /** The header's slot for a shell element's own small control, or `null` while no header shows. Feature-test it. */
    readonly headerSlot?: () => Element | null;
}
/** A resource file field's element host: `upload` sends a file for that field, and the form waits for it. */
export interface FieldHostV1 extends BackroomHostV1 {
    readonly upload: (file: File) => Promise<UploadReceipt>;
}
/** A row: a record's values by field. */
export type Row = Record<string, unknown>;
/** Relation titles: field → key → title. */
export type Labels = Record<string, Record<string, unknown>>;
/** A number on the wire: a JSON number, an exact decimal string, or an exact integer beyond 2^53. */
export type Num = number | string | {
    readonly digits: string;
};
/** How a number reads. */
export type Format = {
    type: 'number';
    decimals?: number | null;
    unit?: string | null;
} | {
    type: 'currency';
    code: string;
    minor_units: boolean;
} | {
    type: 'percent';
    decimals?: number | null;
} | {
    type: 'duration';
    unit: 'seconds' | 'milliseconds';
} | {
    type: 'bytes';
    decimals?: number | null;
} | {
    type: 'compact';
    decimals?: number | null;
};
/** The hints backroom adds to a field's schema (`x-admin`): the documented ones, and others it may add. */
export interface AdminHints {
    /** The field's name. */
    name?: string;
    /** The field's kind (`string`, `integer`, `relation`, `file`, …). */
    kind?: string;
    /** The extension element that renders it. */
    element?: string;
    /** The extension element that renders its value, read-only, and the list column's sizing. */
    display_element?: {
        tag: string;
        min_width?: number;
        grow?: number;
    };
    [key: string]: unknown;
}
/** A field's JSON schema, `x-admin` included. */
export interface JsonSchema {
    type?: string | string[];
    title?: string;
    description?: string;
    default?: unknown;
    enum?: unknown[];
    format?: string;
    items?: JsonSchema;
    properties?: Record<string, JsonSchema>;
    required?: string[];
    'x-admin'?: AdminHints;
}
/** An error reply's `error`. */
export interface ApiErrorBody {
    /** A stable code (`validation_failed`, `forbidden`, …). */
    code: string;
    /** The message, in the viewer's language. */
    message: string;
    /** Field errors, by field. */
    fields?: Record<string, string[]>;
}
/** Who acted, by kind and id: their display names. */
export interface ActorNames {
    human: Record<string, string>;
    agent: Record<string, string>;
}
/** Record titles for a table's record cells: resource → key → title, and whether it links. */
export type RecordTitles = Record<string, Record<string, {
    title?: string | null;
    link: boolean;
}>>;
/** A page's board filter values that differ from each filter's default, by filter name. */
export type BoardValues = Readonly<Record<string, string>>;
/** A comparison with an earlier period. */
export interface Compare {
    label: string;
    value: Num | null;
    change: number | null;
}
/** One series of a chart. */
export interface ChartSeries {
    key: string;
    label: string;
    values: (Num | null)[];
    /** A scatter series' points (`values` is then empty). */
    points?: {
        x: Num;
        y: Num;
        label?: string | null;
    }[];
}
/** A single figure. */
export interface ValueData {
    kind: 'value';
    value: Num | null;
    format: Format;
    label?: string | null;
    tone?: string | null;
    compare?: Compare | null;
    /** A small chart under the figure. */
    spark?: Omit<ChartData, 'kind'> | null;
}
/** A figure against a target. */
export interface ProgressData {
    kind: 'progress';
    value: Num | null;
    target: Num;
    format: Format;
    label?: string | null;
}
/** A chart: one value per category and series. */
export interface ChartData {
    kind: 'chart';
    chart: 'line' | 'area' | 'bar' | 'donut' | 'scatter';
    categories: string[];
    series: ChartSeries[];
    format: Format;
}
/** A table: `rows` are arrays, one cell per column. */
export interface TableData {
    kind: 'table';
    columns: {
        key: string;
        label: string;
        cell: {
            type: string;
        };
    }[];
    rows: unknown[][];
    /** One cell per column, for a footer. */
    totals?: unknown[] | null;
    empty_text?: string | null;
}
/** Labelled values. */
export interface KeyValueData {
    kind: 'key_value';
    entries: {
        label: string;
        value: unknown;
        format?: Format | null;
        tone?: string | null;
        code?: boolean;
    }[];
}
/** Several titled figures (a page's item feed only: a widget element never gets one). */
export interface StatsData {
    kind: 'stats';
    stats: {
        title: string;
        card: Omit<ValueData, 'kind'>;
    }[];
}
/** A widget's or metric's data, by `kind`. */
export type WidgetData = ValueData | ProgressData | ChartData | TableData | KeyValueData | StatsData;
/** What a widget element gets: any data but `stats`, which can't take an element. */
export type ElementWidgetData = Exclude<WidgetData, {
    kind: 'stats';
}>;
/** A widget's shape. */
export type WidgetShape = 'value' | 'chart' | 'progress' | 'table' | 'key_value' | 'stats';
/** A failed refresh while the last data shows. */
export interface ItemError {
    message: string;
    trace_id?: string;
}
/** One board item as the manifest describes it. */
export interface DashboardItem {
    id: string;
    kind: 'governance' | 'metric' | 'widget';
    title: string;
    resource?: string;
    metric?: string;
    shape?: WidgetShape;
    ranges?: string[];
    range?: string | null;
    element?: string;
}
/** A page's record section. */
export interface PageRecord {
    kind: 'record';
    /** The section's id. */
    section: string;
    title: string;
    resource: string;
}
/** A page's board filter. */
export interface BoardFilter {
    name: string;
    label: string;
    multiple: boolean;
}
/** One page the viewer sees. */
export interface PageManifest {
    id: string;
    title: string;
    element?: string;
    group: string | null;
    icon: string | null;
    /** The page's shared sections, above its tabs. */
    sections: {
        kind: 'board' | 'record' | 'actions';
    }[];
    /** The tabs with something visible (absent when none). */
    tabs?: {
        id: string;
        label: string;
    }[];
    filters?: BoardFilter[];
}
/** A saved record: its values, version and relation titles. */
export interface RecordReply {
    data: Row;
    version: string;
    labels?: Labels;
}
/** A committed write whose record the viewer may no longer read. */
export interface SavedWithoutData {
    saved: true;
    id: null;
    data: null;
}
/** A create's or update's reply. */
export type WriteReply = RecordReply | SavedWithoutData;
export type Seam = 'field' | 'widget' | 'page' | 'shell';
/** The context every element gets. */
export interface CommonContext {
    panel: string;
    locale: string;
    theme: 'light' | 'dark';
}
export interface FieldContext extends CommonContext {
    resource: string | null;
    action: string | null;
    recordId: string | null;
    field: string;
    mode: 'create' | 'edit' | 'detail' | 'action';
}
export interface WidgetContext extends CommonContext {
    widgetId: string;
    resource: string | null;
    recordId: string | null;
    pageId: string | null;
}
export interface PageContext extends CommonContext {
    pageId: string;
}
export interface ShellContext extends CommonContext {
    navStyle: 'sidebar' | 'top_bar';
}
/** A field element: the control in forms, and the value (read-only) on the record page. */
export interface FieldElementProps {
    /** Exactly what the form holds. */
    value: unknown;
    schema: JsonSchema;
    /** The field is disabled, or the form busy. */
    disabled: boolean;
    readOnly: boolean;
    /** The field has an error shown. */
    invalid: boolean;
    required: boolean;
    /** The relation titles the form holds for this field's keys. */
    labels: Record<string, unknown> | null;
    context: FieldContext;
    host: BackroomHostV1 | FieldHostV1;
}
/** The sidecars a widget's data comes with. */
export interface WidgetMeta {
    actors?: ActorNames;
    records?: RecordTitles;
    computedAt: string | null;
    /** The server wrote the data in the viewer's language. */
    localized: boolean;
}
/** A widget element: the card's body. */
export interface WidgetElementProps {
    data: ElementWidgetData;
    shape: WidgetShape;
    /** A refresh in flight while the last data shows. */
    loading: boolean;
    error: ItemError | null;
    meta: WidgetMeta;
    context: WidgetContext;
    host: BackroomHostV1;
}
/** A page's tabs. */
export interface PageTabs {
    activeId: string | null;
    items: {
        id: string;
        label: string;
    }[];
    /** Switches the tab (`?tab=`); the feeds follow. */
    select: (id: string) => void;
}
/** A page's board filters. */
export interface PageFilters {
    values: BoardValues;
    set: (name: string, value: unknown) => void;
    reset: () => void;
}
/** One board item's live feed. */
export interface ItemFeed {
    item: DashboardItem;
    data: WidgetData | null;
    loading: boolean;
    stale: boolean;
    error: ItemError | null;
    revoked: boolean;
    range: string | null;
    setRange: (range: string) => void;
    refresh: () => void;
}
/** One record section's live feed. */
export interface SectionFeed {
    section: PageRecord;
    data: Row | null;
    labels?: Labels;
    version: string | null;
    editable: boolean;
    loading: boolean;
    saving: boolean;
    error: ApiErrorBody | null;
    notice: string | null;
    revoked: boolean;
    /** Saves under the section's version; `null` when superseded, gone or changed by someone else. */
    save: (patch: Record<string, unknown>) => Promise<WriteReply | null>;
}
/** An action a page element may run with `host.runAction`. */
export interface PageActionDescriptor {
    resource: string;
    action: string;
    label: string;
    side_effect: string;
    place: 'header' | 'group' | 'inline';
    section: string | null;
}
/** A page element: the page's body below its header and filter bar. */
export interface PageElementProps {
    page: PageManifest;
    tabs: PageTabs;
    filters: PageFilters;
    /** The shared sections' items and the active tab's, by item id. */
    items: Record<string, ItemFeed>;
    /** The record sections, shared and the active tab's, by section id. */
    sections: Record<string, SectionFeed>;
    actions: PageActionDescriptor[];
    context: PageContext;
    host: BackroomHostV1;
}
/** Where the shell is: set after the new page has rendered. */
export interface ShellRoute {
    path: string;
    query: string;
    view: 'dashboard' | 'list' | 'record' | 'create' | 'edit' | 'page' | 'approvals' | 'audit' | 'tokens' | 'runs' | 'run' | 'not_found';
    resource: string | null;
    recordId: string | null;
    pageId: string | null;
}
/** Who is signed in. */
export interface ShellActor {
    id: string;
    name: string;
    kind: string;
    roles: string[];
    impersonating: boolean;
}
/** A shell element: mounted on every signed-in screen, outside the page. */
export interface ShellElementProps {
    route: ShellRoute;
    actor: ShellActor;
    context: ShellContext;
    host: BackroomHostV1;
}
export interface SeamProps {
    field: FieldElementProps;
    widget: WidgetElementProps;
    page: PageElementProps;
    shell: ShellElementProps;
}
/** The events an element of each seam dispatches (`field`) or receives (`shell`). */
export interface SeamEvents {
    field: {
        'backroom-change': CustomEvent<{
            value: unknown;
        }>;
    };
    widget: Record<never, never>;
    page: Record<never, never>;
    shell: {
        'backroom-revoked': CustomEvent<{
            identities: string[];
        }>;
    };
}
/** Where a display element shows its value. */
export type DisplayPlacement = 'index' | 'related' | 'detail' | 'peek' | 'aside';
/** A display element's context: the record's identity and where it is drawn. */
export interface DisplayContext extends CommonContext {
    resource: string;
    /** The record's key; `null` in a create form's aside. */
    recordId: string | null;
    field: string;
    placement: DisplayPlacement;
}
/** What a display element may use to style itself: no requests, navigation, toasts or dialogs. */
export interface DisplayHostV1 {
    /** Always `1`. */
    readonly abi: 1;
    /** The page's CSP nonce, for the element's `<style>` and `<link>` elements. */
    readonly nonce: string | null;
    /** The extension's stylesheet URLs, for the shadow root's `<link>`s. */
    readonly stylesheets: readonly string[];
    /** `stylesheets`, built, shared by every display element of the tag: read them, never edit them. */
    readonly adoptedStyleSheets: readonly CSSStyleSheet[];
}
/**
 * A display element: one field's value, read-only, in a list cell, a related cell, the record page,
 * the peek sheet or a form's aside. It dispatches no events and holds no links or controls.
 */
export interface DisplayElementProps {
    /** The value as the record reply projects it (`null` included). */
    value: unknown;
    /** The option label of an enum, choices or labelled boolean value; `null` for any other value, and for `null`. */
    label: string | null;
    /** The field's schema, `x-admin` included. */
    schema: JsonSchema;
    context: DisplayContext;
    host: DisplayHostV1;
}
/** What a render is told: whether it is the connection's first, the properties set since the last, and the connection's signal. */
export interface Update {
    readonly first: boolean;
    readonly changed: ReadonlySet<string>;
    /** Aborts when the element disconnects: pass it to `addEventListener`. */
    readonly signal: AbortSignal;
}
/** An element `defineElement` built: its seam's properties (or `host` and `context`) and its own. */
export type KitElement<S extends Seam | undefined, P extends object> = HTMLElement & Readonly<(S extends Seam ? SeamProps[S] : {
    host: BackroomHostV1;
    context: CommonContext;
}) & P> & {
    readonly shadowRoot: ShadowRoot;
};
/** `defineElement`'s spec. */
export interface ElementSpec<S extends Seam | undefined, P extends object> {
    /** Declares the seam's properties, `host` and `context`. */
    seam?: S;
    /** More properties (a nested element's, an element of no seam). */
    props?: readonly (keyof P & string)[];
    /** The element's own CSS, before the extension's stylesheets. */
    styles?: string | readonly string[];
    /** Draws the shadow root: synchronously on connection, then once per batch of property sets. */
    render: (el: KitElement<S, P>, update: Update) => void;
    /** Called on each connection, before its first render, with the connection's signal. */
    connected?: (el: KitElement<S, P>, signal: AbortSignal) => void;
    /** Called on each disconnection, after its signal aborted. */
    disconnected?: (el: KitElement<S, P>) => void;
}
/** An element `defineDisplay` built: the display properties and its own. */
export type KitDisplayElement<P extends object> = HTMLElement & Readonly<DisplayElementProps & P> & {
    readonly shadowRoot: ShadowRoot;
};
/** `defineDisplay`'s spec: `defineElement`'s, without a seam. */
export interface DisplaySpec<P extends object> {
    /** More properties than `value`, `label`, `schema`, `context` and `host`. */
    props?: readonly (keyof P & string)[];
    /** The element's own CSS, before the extension's stylesheets. */
    styles?: string | readonly string[];
    /** Draws the shadow root: synchronously on connection, then once per batch of property sets. */
    render: (el: KitDisplayElement<P>, update: Update) => void;
    /** Called on each connection, before its first render, with the connection's signal. */
    connected?: (el: KitDisplayElement<P>, signal: AbortSignal) => void;
    /** Called on each disconnection, after its signal aborted. */
    disconnected?: (el: KitDisplayElement<P>) => void;
}
/** Pure path builders: API paths for `host.api`, panel paths for `host.navigate`. A record id is encoded; a slug, collection route or action name goes in as the manifest gives it. */
export interface KitPaths {
    api: {
        list: (slug: string, query?: string) => string;
        record: (slug: string, id: string) => string;
        collection: (slug: string, op: string, query?: string) => string;
        action: (slug: string, name: string) => string;
    };
    spa: {
        list: (slug: string, query?: string) => string;
        create: (slug: string) => string;
        record: (slug: string, id: string) => string;
        edit: (slug: string, id: string) => string;
    };
}
