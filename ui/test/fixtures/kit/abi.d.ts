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
/** A value the form holds for a supported field. An integer beyond 2^53 is `{ digits }`. */
export type FormValue = string | number | boolean | null | {
    readonly digits: string;
};
/** Each member's value type by name: the default when a form element doesn't name its fields. */
export type FormFields = Record<string, FormValue>;
/** Why a form call changed nothing. */
export type FormRefusalCode = 
/** The mount, the draft or the binding is no longer the one this object belongs to. */
'stale'
/** Not a current member: not in the binding, not projected to this person, or hidden by a condition. */
 | 'unavailable'
/** A read-only session (an impersonation that may not write). */
 | 'read_only'
/** A save is in flight, or the binding isn't the live editor yet. */
 | 'busy'
/** The person may not write it in this mode, or a `readonly_when` clause holds. */
 | 'not_writable'
/** The wrong JSON type, outside the enum, or text where a typed value is needed. */
 | 'invalid_value'
/** A JS number that already lost integer precision. */
 | 'lossy';
/** What a synchronous form call did. Never thrown. */
export type FormResult = {
    readonly ok: true;
} | {
    readonly ok: false;
    readonly code: FormRefusalCode;
};
/** A form element's context: the resource, the record on edit, and the bound panel's or group's name. */
export interface FormContext extends CommonContext {
    resource: string;
    /** The record's key on edit; `null` on create. */
    recordId: string | null;
    mode: 'create' | 'edit';
    /** The bound panel's or group's name. */
    binding: string | null;
}
/** One member of a form element's binding, as the form holds it now. */
export interface FormFieldState {
    readonly name: string;
    /** The field's label, in the viewer's language. */
    readonly label: string;
    /** Absent when the form holds nothing for the field; `null` and `''` are values. */
    readonly value?: FormValue;
    /** Text the form holds that didn't parse (`setDraft`), else `null`. Save and Preview wait while one is set. */
    readonly draft: string | null;
    /** The field's schema, `x-admin` included, frozen. */
    readonly schema: JsonSchema;
    /** Writable now: the person's write access in this mode, no `readonly_when`, no read-only session. */
    readonly writable: boolean;
    readonly required: boolean;
    readonly dirty: boolean;
    /** The selected value's label (a relation's title, a provider's or an enum's label); `null` when unknown. */
    readonly choiceLabel: string | null;
    /**
     * This field's problems as the error summary shows them: a local parse error alone when there is
     * one, else the last refusal's messages and nested paths.
     */
    readonly errors: readonly {
        readonly path: readonly (string | number)[];
        readonly message: string;
    }[];
}
/** A choice `form.options` offers. */
export interface FormChoice {
    readonly value: FormValue;
    readonly label: string;
}
/** What `form.options` found. Never rejects. */
export type FormOptionsReply = {
    readonly ok: true;
    readonly choices: readonly FormChoice[];
} | {
    readonly ok: false;
    readonly code: 'stale' | 'unavailable' | 'read_only' | 'not_writable' | 'invalid_value' | 'failed';
    readonly message?: string;
};
/**
 * A form element's view of the draft: its members, and the only way to change them. A new frozen
 * object on each relevant update; its methods are the same functions every time. Every call checks
 * the live form and changes nothing when refused.
 */
export interface FormBindingV1<F extends {
    [K in keyof F]: FormValue;
} = FormFields> {
    /** The current members by name: in the binding, projected to this person, shown now. Any may be absent. */
    readonly fields: {
        readonly [K in keyof F & string]?: FormFieldState;
    };
    /** A save is in flight: every edit is refused with `busy`. */
    readonly busy: boolean;
    /** A read-only session: every edit is refused with `read_only`. */
    readonly readOnly: boolean;
    /** Sets a typed value, as the native control would. `undefined` clears it as emptying the control does. */
    readonly set: <K extends keyof F & string>(name: K, value: F[K] | bigint | undefined) => FormResult;
    /** Sets text that needs parsing (a number, a decimal, a date, a time). Invalid text stays as draft state. */
    readonly setDraft: <K extends keyof F & string>(name: K, text: string) => FormResult;
    /** Back to the value the form started from, with no draft, no local error and its start touched state. */
    readonly reset: <K extends keyof F & string>(name: K) => FormResult;
    /** The choices of a belongs-to or provider field for `text`, read as the native picker reads them. */
    readonly options: <K extends keyof F & string>(name: K, text: string) => Promise<FormOptionsReply>;
    /** The first usable render happened: this element becomes the editor. */
    readonly ready: () => void;
    /** This element can't edit this combination: the standard fields take over for this editing session. */
    readonly decline: (reason?: string) => void;
}
/** A form element: several fields of one draft, under backroom's form. */
export interface FormElementProps<F extends {
    [K in keyof F]: FormValue;
} = FormFields> {
    form: FormBindingV1<F>;
    context: FormContext;
    host: BackroomHostV1;
}
/** What backroom may call on a form element. */
export interface FormElementMethods {
    /** Focuses `name`'s control (and `path` inside it); `true` when focus landed inside the element. */
    focusField?(name: string, path: readonly (string | number)[]): boolean;
}
/** A row's or record's values by field: the default when a screen doesn't name them. */
export type ScreenValues = Record<string, unknown>;
/** An index or detail screen's context. Create and edit screens are form elements (`FormContext`, `binding: null`). */
export interface ScreenContext extends CommonContext {
    resource: string;
    mode: 'index' | 'detail';
    /** The record's key on the detail page; `null` on the index. */
    recordId: string | null;
    /** A read-only session: every move answers `read_only`. */
    readOnly: boolean;
}
/** How an index or detail screen takes over its body. Each is the same function for the element's whole mount. */
export interface ScreenReadiness {
    /** The first usable render happened: the screen becomes the body (the kit calls it after the first render and the styles). */
    readonly ready: () => void;
    /** This element can't draw this: the standard body takes over for this mount. */
    readonly decline: (reason?: string) => void;
}
/** What a move did. Never rejects. */
export type MoveResult = 
/** The action ran, waits for approval, was queued (`run_id`) or was already handled. */
{
    readonly kind: 'done';
    readonly outcome: HostActionOutcome;
}
/** Closed by the person, with no failure recorded. */
 | {
    readonly kind: 'cancelled';
}
/**
 * `stale`: the row or record changed, or the page moved on, since it was drawn. `unavailable`: the
 * action isn't offered here now. `read_only`: a read-only session. `busy`: another dialog is open.
 */
 | {
    readonly kind: 'refused';
    readonly code: 'stale' | 'unavailable' | 'read_only' | 'busy';
}
/** The run failed (a refused input, a server or network error), in the viewer's language. */
 | {
    readonly kind: 'failed';
    readonly code: 'failed';
    readonly message: string;
};
/** An action offered on a row or record, bound to the version it was drawn with. */
export interface ScreenMove<A extends string = string> {
    readonly action: A;
    readonly label: string;
    /** Why it can't run on this row or record now (the server's words, localized), else `null`. */
    readonly refusal: string | null;
    /** Opens the action's dialog for this row or record under the version this snapshot read. */
    readonly run: () => Promise<MoveResult>;
}
/** One row of an index screen's page. */
export interface ScreenRow<V extends ScreenValues = ScreenValues, A extends string = string> {
    readonly id: string;
    /** The screen's fields only; a key the reply doesn't carry is absent; an integer beyond 2^53 is `{ digits }`. */
    readonly values: Readonly<Partial<V>>;
    /** Relation titles of those fields' keys, by field and key, as text. */
    readonly labels: Readonly<Partial<Record<keyof V & string, Readonly<Record<string, string>>>>>;
    /** Field links the viewer may follow, for those fields. */
    readonly links?: Readonly<Partial<Record<keyof V & string, WireLink>>>;
    /** The row's tone, when a declared row tone matches. */
    readonly tone?: {
        readonly tone: string;
        readonly label: string;
    };
    /** Many fields among those fields cut at their limit. */
    readonly truncated?: readonly (keyof V & string)[];
    /** The row actions offered on this row. */
    readonly moves: readonly ScreenMove<A>[];
}
/** An index screen's page: one frozen snapshot, so rows, state and error always agree. */
export interface ScreenPage<V extends ScreenValues = ScreenValues, A extends string = string> {
    readonly rows: readonly ScreenRow<V, A>[];
    /** `stale`: the previous query's rows, kept while the next loads. `error`: no rows. */
    readonly state: 'loading' | 'ready' | 'stale' | 'error';
    /** An API error's body, else `{ code: 'network_error', message }`. */
    readonly error: ApiErrorBody | null;
    /** The rows on this page: never a lane or list total. */
    readonly count: number;
    /** This page's number, and whether rows follow it. */
    readonly page: number;
    readonly hasMore: boolean;
    /** The screen's fields for this viewer: what `values` may hold. */
    readonly fields: readonly (keyof V & string)[];
}
/** An index screen: the list's body for the current page. */
export interface IndexScreenProps<V extends ScreenValues = ScreenValues, A extends string = string> extends ScreenReadiness {
    page: ScreenPage<V, A>;
    /** Reads the same page again. */
    refresh: () => void;
    context: ScreenContext;
    host: BackroomHostV1;
}
/** The record a detail screen draws. */
export interface ScreenRecord<V extends ScreenValues = ScreenValues, A extends string = string> {
    readonly id: string;
    /** The fields the standard record page would show this viewer (any tab), as read; a key the record doesn't carry is absent. */
    readonly values: Readonly<Partial<V>>;
    readonly labels: Readonly<Partial<Record<keyof V & string, Readonly<Record<string, string>>>>>;
    readonly links: Readonly<Partial<Record<keyof V & string, WireLink>>>;
    /** Inline rows of those fields, as read. */
    readonly inline: Readonly<Partial<Record<keyof V & string, {
        readonly rows: readonly Readonly<Record<string, unknown>>[];
        readonly labels: Readonly<Record<string, Readonly<Record<string, string>>>>;
        readonly locked: boolean;
    }>>>;
    /** Many fields among those fields cut at their limit. */
    readonly truncated: readonly (keyof V & string)[];
    /** How many requests wait on this record (the page's banner lists them). */
    readonly pending: number;
    /** The record's own actions. */
    readonly actions: readonly ScreenMove<A>[];
}
/** A detail screen's record: one frozen snapshot, so the record, its state, its error and its file helper always agree. */
export interface ScreenDetail<V extends ScreenValues = ScreenValues, A extends string = string> {
    /** `null` while the first read loads and after a failed read. */
    readonly record: ScreenRecord<V, A> | null;
    /** `ready` also while a re-read is in flight; `loading` only with no record and no error. */
    readonly state: 'loading' | 'ready' | 'error';
    /** An API error's body, else `{ code: 'network_error', message }`. */
    readonly error: ApiErrorBody | null;
    /** A file field's URL in this snapshot's `values`, while this snapshot is the current one; else `null`. */
    readonly fileUrl: (field: keyof V & string, opts?: {
        download?: boolean;
    }) => string | null;
}
/** A detail screen: the record page's Details tab. */
export interface DetailScreenProps<V extends ScreenValues = ScreenValues, A extends string = string> extends ScreenReadiness {
    detail: ScreenDetail<V, A>;
    /** Reads the record again. */
    refresh: () => void;
    context: ScreenContext;
    host: BackroomHostV1;
}
/** A create or edit screen: a form element whose binding is the form's body (`context.binding` is `null`). */
export type FormScreenProps<F extends {
    [K in keyof F]: FormValue;
} = FormFields> = FormElementProps<F>;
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
/** An element `defineFormElement` built: the form element's properties, its own, and `focusField`. */
export type KitFormElement<P extends object, F extends {
    [K in keyof F]: FormValue;
} = FormFields> = HTMLElement & Readonly<FormElementProps<F> & P> & FormElementMethods & {
    readonly shadowRoot: ShadowRoot;
};
/** `defineFormElement`'s spec. */
export interface FormElementSpec<P extends object, F extends {
    [K in keyof F]: FormValue;
} = FormFields> {
    /** More properties than `form`, `context` and `host`. */
    props?: readonly (keyof P & string)[];
    /** The element's own CSS, before the extension's stylesheets. */
    styles?: string | readonly string[];
    /**
     * `'first-render'` (default): the kit calls `form.ready()` after the first render that doesn't
     * throw, once the element's stylesheets apply. `'manual'`: the element calls `this.form.ready()`,
     * and the kit holds a call made before the stylesheets apply. Either way, a later render that
     * throws calls `form.decline()`.
     */
    ready?: 'first-render' | 'manual';
    /** Draws the shadow root: synchronously on connection, then once per batch of property sets. */
    render: (el: KitFormElement<P, F>, update: Update) => void;
    /** Becomes `focusField`: focus `name`'s control (and `path` inside it); `true` when focus landed. */
    focus?: (el: KitFormElement<P, F>, name: keyof F & string, path: readonly (string | number)[]) => boolean;
    /** Called on each connection, before its first render, with the connection's signal. */
    connected?: (el: KitFormElement<P, F>, signal: AbortSignal) => void;
    /** Called on each disconnection, after its signal aborted. */
    disconnected?: (el: KitFormElement<P, F>) => void;
}
/** An index screen `defineScreen` built: the screen's properties and its own. */
export type KitIndexScreen<P extends object, V extends ScreenValues = ScreenValues, A extends string = string> = HTMLElement & Readonly<IndexScreenProps<V, A> & P> & {
    readonly shadowRoot: ShadowRoot;
};
/** A detail screen `defineScreen` built: the screen's properties and its own. */
export type KitDetailScreen<P extends object, V extends ScreenValues = ScreenValues, A extends string = string> = HTMLElement & Readonly<DetailScreenProps<V, A> & P> & {
    readonly shadowRoot: ShadowRoot;
};
/** `defineScreen`'s spec. */
export interface ScreenSpec<M extends 'index' | 'detail', P extends object, V extends ScreenValues = ScreenValues, A extends string = string> {
    /** Which body it replaces: the list's (`page`) or the Details tab's (`detail`). */
    mode: M;
    /** More properties than the mode's, `context` and `host`. */
    props?: readonly (keyof P & string)[];
    /** The element's own CSS, before the extension's stylesheets. */
    styles?: string | readonly string[];
    /**
     * `'first-render'` (default): the kit calls `ready()` after the first render that doesn't throw,
     * once the element's stylesheets apply. `'manual'`: the element calls `this.ready()`, and the kit
     * holds a call made before the stylesheets apply. Either way, a later render that throws calls
     * `decline()`.
     */
    ready?: 'first-render' | 'manual';
    /** Draws the shadow root: synchronously on connection, then once per batch of property sets. */
    render: (el: M extends 'index' ? KitIndexScreen<P, V, A> : KitDetailScreen<P, V, A>, update: Update) => void;
    /** Called on each connection, before its first render, with the connection's signal. */
    connected?: (el: M extends 'index' ? KitIndexScreen<P, V, A> : KitDetailScreen<P, V, A>, signal: AbortSignal) => void;
    /** Called on each disconnection, after its signal aborted. */
    disconnected?: (el: M extends 'index' ? KitIndexScreen<P, V, A> : KitDetailScreen<P, V, A>) => void;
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
