import type { MessageKey } from '../i18n'
import type { ClientNum } from './num'
import type * as Wire from './wire.generated'
export type Bootstrap = Wire.Bootstrap

/** An extension as the shell names it: its id, the tags it declares, its stylesheets' URLs. */
export type ExtensionBoot = Wire.ExtensionBoot

/** A panel of the switcher. */
export type PanelChoice = Wire.PanelChoice

/** The panel's banner (its `message` is Markdown). */
export type Banner = Wire.Banner

export type ActorKind = Wire.ActorKind

/** Display names by kind, then by actor id. */
export type ActorNames = Wire.ActorNames

export type JsonSchema = {
  type?: string | string[]
  title?: string
  description?: string
  default?: unknown
  enum?: unknown[]
  format?: string
  items?: JsonSchema
  properties?: Record<string, JsonSchema>
  required?: string[]
  minimum?: number
  maximum?: number
  minLength?: number
  maxLength?: number
  /** Structured shapes' bounds and a key-value's values. */
  maxItems?: number
  maxProperties?: number
  additionalProperties?: JsonSchema | boolean
  /** Titled values beside `enum` (labels and descriptions; `{"type": "null"}` for null). */
  oneOf?: { const?: unknown; title?: string; description?: string; type?: string }[]
  const?: unknown
  'x-admin'?: AdminHints
}

/** A resource's field: its schema, always with its (translated) title. */
export type ResourceField = JsonSchema & { title: string }

// A type, not an interface: its implicit index signature lets it stand for the open `x-admin` the ABI promises.
export type AdminHints = {
  dependent_options?: boolean
  /** The extension element that renders the field's control and detail value. */
  element?: string
  /** The extension element that renders the field's value, read-only, wherever a value shows. */
  display_element?: Wire.DisplayElement
  name?: string
  /** An inline field's child resource and what the actor may do with its rows. */
  inline?: Wire.InlineHints
  /** A resource field's kind; an action input or a shape's leaf says `text`, `code` or `markdown`. */
  kind?: Wire.FieldKind | 'code' | 'markdown'
  /** A value the server fills in (`default_with`, `slug_from`, `set_on_create`, `set_on_save`). */
  server_value?: string
  /** The field a generated slug comes from. */
  slug_from?: string
  slug_ascii?: boolean
  /** Rules the SPA checks or names. */
  rules?: AdminRule[]
  read_only?: boolean
  sortable?: boolean
  filterable?: boolean
  searchable?: boolean
  show_in_list?: boolean
  /** In the Columns menu, off by default. */
  list_optional?: boolean
  /** A bool or small enum the list's cell edits in place, for people who may update it. */
  editable_on_index?: boolean
  computed?: boolean
  search_mode?: string
  raw_json?: boolean
  required?: boolean
  writable?: boolean
  writable_on_create?: boolean
  writable_on_update?: boolean
  create_schema?: JsonSchema
  update_schema?: JsonSchema
  placeholder?: string | null
  panel?: string | null
  hide_on_detail?: boolean
  hide_on_create?: boolean
  hide_on_update?: boolean
  write_only?: boolean
  display?: Display | null
  /** The list's total of this column (its footer and group headers). */
  summary?: Wire.SummaryOp
  /** A copy button, truncation, a link's label, a code block's language. */
  hints?: CellHints
  relation?: { target_resource: string; display_field: string } | null
  /** An action input whose values come from the app (`GET …/actions/{name}/options/{input}`).
   * `dynamic`, a field whose values a provider offers (`GET …/options?field=`). */
  options?: 'computed' | 'dynamic'
  /** A `Vec<String>` option input that starts with every offered value. */
  default_all?: boolean
  /** The field may carry a link (`links` in list and record responses). */
  link?: boolean
  /** On belongs-to and many fields. */
  relation_kind?: 'belongs_to' | 'many'
  /** A many field's mode, cap and pivot columns. */
  many?: { mode: 'field' | 'tab'; max_items: number; /** The related resource. */ target?: string; pivot: { name: string; label: string; schema: JsonSchema }[]; detach_needs_approval_for_bots?: boolean; /** The related fields a tab shows (absent: its list's). */ columns?: string[] }
  /** A via field; `field` is the first-hop FK, and only a one-hop cell links. */
  via?: { resource: string; field: string; hops?: number }
  /** A count or sum over `resource`. */
  aggregate?: { op: string; resource: string }
  /** The author's help text, shown under the input (`description` is the agents' text). */
  help?: string
  /** The condition (a `FilterExpr` wire form), and its clearing and required-when-shown. */
  visible_when?: import('../forms/when').Clause | null
  clear_when_hidden?: boolean
  required_when_visible?: boolean
  /** Read-only while this holds on the stored row (the draft on create); required while this holds on the draft. */
  readonly_when?: import('../forms/when').Clause | null
  /** A belongs-to field whose picker lists its write set (`with`: the form's controller columns). */
  picker?: { purpose: 'write'; with: string[] }
  /** The `purpose` values the field's options take (`display` first). */
  option_purposes?: ('display' | 'create' | 'set' | 'attach')[]
  /** The operators a filter on the field takes, on fields the viewer may filter by. */
  filter_operators?: string[]
  /** The actor may create the target in a dialog beside the picker. */
  create_inline?: boolean
  required_when?: import('../forms/when').Clause | null
  /** An integer controller's signed range. */
  int_range?: { min: number; max: number } | null
  /** A presence toggle over a stamp. */
  toggle?: boolean
  /** The field's tab key, and its span in its panel's grid. */
  tab?: string | null
  span?: number | 'full' | null
  /** A file field's hints (the server decides; these only guide the picker). An action's list file input adds its counts. */
  file?: { image: boolean; accept: string[]; extensions: string[]; max_size: number; public: boolean; multiple?: boolean; max_files?: number; min_files?: number }
  /** An action file input's upload field (`@action.input`). */
  target?: string
}

/** A resource's tabs and panels, projected for the actor. */
export type FormPanel = Wire.FormPanel
export type FormLayout = Wire.FormLayout

/** One nested problem of a `422`, with its message's key and params when keyed. */
export type ErrorPath = Wire.PathProblem

/** A link: external (new tab), an SPA route (`spa`, panel-relative), or a same-origin path. */
export type WireLink = Wire.WireLink

/** Field links by record key, then field name. */
export type FieldLinks = Record<string, Record<string, WireLink>>

/** A sidebar link from the manifest, shown in `group` after that group's resources. */
export type NavItem = Wire.NavItem

export type Display = Wire.Display

/** Hints that combine with any display (each omitted when unset). */
export type CellHints = Wire.CellHints

export type SideEffect = Wire.SideEffect

export type Placement = Wire.ActionPlacement

export type ActionSchema = Wire.ActionEntry

export type MetricSummary = Wire.MetricSummary

export type MetricResult =
  | { kind: 'metric_value'; name: string; label: string; value: unknown; previous: unknown; change: number | null; range: string; ranges: string[]; display: Display | null }
  | { kind: 'metric_trend'; name: string; label: string; points: [string, unknown][]; total: unknown; range: string; ranges: string[]; display: Display | null }

/** `GET /governance`'s tiles; `null` where the viewer may not see a number. */
export type Governance = Wire.Governance
export type ExploreAbility = Wire.ExploreAbility
export type ExploreDimension = Wire.ExploreDimension

export interface ResourceSchema {
  evaluation?: Wire.Evaluation
  slug: string
  label: string
  plural_label: string
  /** The English labels, when the SPA translated the manifest (count phrases look up their forms by them). */
  english?: { label: string; plural_label: string }
  id_field: string
  icon?: string | null
  title_field?: string | null
  capabilities: Record<string, boolean>
  /** A create takes an `Idempotency-Key` (absent: it takes none). */
  create_idempotency?: boolean
  abilities: Wire.ResourceAbilities
  default_sort?: string | null
  /** The list's position column and partition, when this actor may reorder it. */
  reorder?: { column: string; within: string | null }
  per_page_options?: number[]
  group?: string | null
  /** Its weight inside its navigation group (absent: `0`). */
  nav_order?: number
  in_navigation?: boolean
  subtitle_field?: string | null
  related?: RelatedList[]
  metrics?: MetricSummary[]
  fields: ResourceField[]
  actions: ActionSchema[]
  layout?: FormLayout
  /** The list's columns in order (readable ones only), when the resource names them exactly. */
  list_columns?: string[] | null
  /** The filters the list keeps beside its search, in order (fields and named filters this actor may use, at most three). */
  quick_filters?: string[]
  totals?: Totals
  /** `cursor`: page by each reply's `next_cursor`. */
  paging?: 'cursor'
  /** The row limit of this actor's exports, or `null` for none. */
  export_limit?: number | null
  filters?: NamedFilter[]
  views?: ViewSummary[]
  badge?: { tone: string; view: string | null } | null
  /** The query string the panel opens the list with (`''` for the bare list). */
  home?: string
  /** Row scopes may change without the manifest changing: never reuse a stored count as current. */
  scope_dynamic?: boolean
  /** The resources whose rows this resource's views display (a write to one refreshes them). */
  depends_on?: string[]
  /** The record widgets the actor may discover. */
  record_widgets?: RecordWidgetSummary[]
  /** The list widgets above the list, after the metric cards. */
  list_widgets?: ListWidgetSummary[]
  /** The record links whose columns the actor reads. */
  record_links?: RecordLinkSummary[]
  /** The user resource, when the actor may view as people (its rows and records say whom). */
  view_as?: { read_only: boolean }
  /** The list's extra query parameters for this actor: the trash modes when they may read the trash. */
  list_query?: { trashed?: { enum: Array<'with' | 'only'> } } | null
  /** The soft-delete column, when there is one and the actor reads it. */
  soft_delete_field?: string
  /** Up to three places each row shows as its own buttons, in order. Each names actions, record
   * links, `@edit` or `@view`: one, or alternatives of which a row shows the first that applies. */
  row_buttons?: string[][]
  /** How the row buttons look: labels, icons before labels, or icons alone. */
  row_button_look?: Wire.RowButtonLook
  /** The fields this actor may group the list by, a date with its units. */
  group_by?: Wire.GroupOption[]
  /** Whether the create and edit pages offer "Preview changes". */
  preview_changes?: boolean
  /** The bodies an extension draws for this actor: the list's, the Details tab's, the forms'. */
  screens?: Wire.ResourceScreens
}

/** How a resource reports list totals. */
export type Totals = Wire.TotalsManifest

/** A named filter the actor may use. */
export interface NamedFilter {
  name: string
  label: string
  help?: string | null
  input_schema: JsonSchema
  /** A provider offers the values (`GET /resources/{slug}/filters/{name}/options`). */
  options?: 'dynamic'
}

/** A preset view the actor may use. */
export type ViewSummary = Wire.ViewEntry

/** `GET /resources/{slug}/count`. */
export type CountResult = Wire.CountReply

/** One sidebar badge from `GET /badges`. */
export type NavBadge = Wire.Badge

/** A has-many list on a record's page: `resource`'s records whose `field` is the record's key. */
export type RelatedList = Wire.RelatedView

/** One record as `GET /resources/{slug}/records/{id}` returns it. */
export interface RecordResponse {
  data: Row
  labels?: Labels
  version: string
  /** The record and single-record actions the actor may run on it: `null`, or why not. */
  actions?: Record<string, string | null>
  /** With `with=pending`: the live approval requests on this record. */
  pending?: { data: Approval[]; actors?: ActorNames }
  /** The record is in trash (read with `trashed=with`). */
  trashed?: boolean
  links?: FieldLinks
  /** Per many field, the parent's affordances (`selected`, `can_edit`, …). */
  relations?: Record<string, unknown>
  /** The many fields cut at `max_items`. */
  truncated?: string[]
  /** On the user resource, whether the actor may view the panel as this person. */
  can_impersonate?: boolean
  /** The other panels the actor may view as this person in (read-only). */
  view_as_in?: ViewAsIn[]
  /** Each inline field's rows, by field. */
  inline?: Record<string, InlineRows>
}

/** An inline field's rows, their version and whether they're locked. */
export type InlineRows = Wire.InlineRows

/** A panel the actor may view as a person in: its id, brand, page, and the view's minutes. */
export type ViewAsIn = Wire.ViewAsPanel

/** A committed write whose record the actor may no longer view. */
export type SavedWithoutData = Wire.SavedWithoutData

/** A create's or update's reply: the record, or the "saved, no data" receipt. */
export type WriteReply = RecordResponse | SavedWithoutData

/** One audit row. */
export type AuditRow = Wire.AuditLog

/** What a token may do, weakest first. */
export type AccessMode = Wire.AccessMode

/** The caps on a person's own agents' tokens. */
export type PersonalTokens = Wire.PersonalTokens

/** What the OAuth consent page asks about. */
export type OAuthConsent = Wire.OAuthConsent

/** A token as `GET /tokens` lists it. */
export type TokenRecord = Wire.TokenRecord

export interface Manifest {
  today?: string
  /** `timezone` is the panel's IANA zone, its charts' clock (`UTC` when absent). */
  panel: {
    name: string
    brand: string
    allow_self_approval: boolean
    timezone?: string
    /** The nav groups shown first, in order. */
    menu_order?: string[]
    /** Approvals can happen here (absent: shown). */
    has_approvals?: boolean
    /** `GET /banner` answers. */
    has_banner?: boolean
    /** The layout: `top_bar`, or absent for the sidebar. */
    navigation?: Wire.NavStyle
    /** Each shown group's key, by its raw name. */
    group_keys: Record<string, string>
    /** The shell elements this viewer mounts, in order (absent when none). */
    shell_elements?: string[]
  }
  actor: {
    id: string
    display_name?: string
    kind: string
    roles: string[]
    read_only: boolean
    is_admin: boolean
    /** Whether the actor reads the audit log (under tenancy, exempt admins only). */
    can_read_audit?: boolean
    can_manage_tokens: boolean
    /** The roles the actor may give a bot that acts for nobody (its own, less the admin roles). */
    bot_roles?: string[]
    /** What the actor's token may do (`full` for a person). */
    access_mode?: AccessMode
    /** The person a delegated agent acts for. */
    on_behalf_of?: string | null
    /** What the person may mint for their own agents, when they may. */
    personal_tokens?: PersonalTokens | null
    /** Whether the person may connect apps through OAuth (the per-person limit aside). */
    oauth?: boolean
    /** Whether the person holds an active app connection (OAuth on or not). */
    has_oauth_tokens?: boolean
    can_impersonate?: boolean
    /** The admin viewing the panel as this actor. */
    impersonated_by?: { id: string; name: string } | null
    /** `from` names the panel the admin views this one from (absent for this panel's own view). */
    impersonation?: { read_only: boolean; expires_at: string; from?: { panel: string; name: string; url: string } | null } | null
  }
  /** The identity this manifest was built for. */
  identity?: string
  /** Where the actor stands in the panel's tenancy (`null` without tenancy). */
  tenancy?: { bound: boolean; tenant: string | null } | null
  resources: ResourceSchema[]
  widgets: { id: string; title: string }[]
  /** The dashboard's layout, filtered by what the actor may see. */
  dashboard?: DashboardManifest
  /** The sidebar's links (missing means none). */
  nav?: NavItem[]
  /** The pages the actor sees. */
  pages?: PageManifest[]
  /** The panel's assistant, for someone who has it. */
  assistant?: AssistantManifest
}

/** What the assistant takes and may do. */
export type AssistantManifest = Wire.AssistantManifest
/** One event of the assistant's answer. */
export type AssistantEvent = Wire.AssistantEvent

export type Row = Record<string, unknown>

/** Relation labels: field → id → the related record's display value. */
export type Labels = Record<string, Record<string, unknown>>

/** By row key, each offered action's refusal (`null`: it can run). */
export type RowActions = Record<string, Record<string, string | null>>

export interface Page<T = Row> {
  data: T[]
  page: number
  per_page: number
  total: number | null
  labels?: Labels
  /** Whether rows follow this page. */
  has_more?: boolean
  has_more_exact?: boolean
  total_exact?: boolean
  /** The cursor that reads the page after this one. */
  next_cursor?: string
  /** With `trashed=with|only`, the keys of the rows in trash. */
  trashed?: unknown[]
  /**
   * With `with=row_actions`, by row key: the actions offered on that row, each `null` when it can run
   * and the reason when it can't. An action that isn't named isn't offered (trashed rows: the
   * built-ins; a relation page: its detach).
   */
  row_actions?: RowActions
  /** With `versions=1`, by row key: the row's version (a write's `If-Match`, an action's `expected_versions`). */
  versions?: Record<string, string> | null
  links?: FieldLinks
  /** By row key, the many fields cut at `max_items`. */
  truncated?: Record<string, string[]>
  /** From the relation route: by target key, the link's pivot columns. */
  pivot?: Record<string, Record<string, unknown>>
  /** On the user resource, the row keys the actor may view the panel as. */
  impersonatable?: string[]
  /** By row key: the first row tone that matched (its label in the reader's language). */
  tones?: Record<string, Wire.RowTone>
  /** With `group_by`: the page's runs of rows (`from`, `len` index `data`) and their counts. */
  groups?: Wire.ListGroups | null
}

export type SearchHit = Wire.SearchHit

/** backroom's error envelope's `error` (the SPA shows `message` translated from `key`). */
export type ApiErrorBody = Wire.ErrorDetail

/** A target an action didn't run on, with why. */
export type SkippedTarget = Wire.SkippedTarget

/** One line of a skip summary: how many targets were skipped for one reason. */
export type SkipCount = Wire.SkipCount

/** An approval request. */
export type Approval = Wire.ApprovalView

/** A dry run's target: its planned values (only the changed fields), keyed by the target's id as a string. */
export interface PlannedChange {
  id: string
  fields: Record<string, { before: unknown; after: unknown }>
}

/** A relation key as an approval preview shows it, with its title when the viewer reads one. */
export type RelationKey = Wire.RelationPreviewKey

/** What a viewer may do to a record's many field, and the rule that holds their changes. */
export type RelationAffordance = Wire.RelationAffordance

/** The list query an action runs on instead of ids ("all matching"). */
export type TargetQuery = Wire.TargetQuery

export type RunStatus = Wire.RunStatus

export type RunProgress = Wire.RunProgress

/** An approval's `run` sidecar. */
export type RunLink = Wire.RunLink

/** An action's structured result (`view`): widget data with its record titles. */
export interface ActionView {
  data: WidgetData
  records?: RecordTitles
  actors?: ActorNames
}

/** What a stored result shows its requester. */
export interface StoredResult {
  message?: string | null
  tone?: string
  data?: unknown
  view?: ActionView | null
  view_unavailable?: boolean
  download?: { name: string; url: string } | null
  /** The managed file the action produced. */
  artifact?: ArtifactMeta | null
  visit?: { resource: string; id: string } | null
  open?: WireLink | null
}

/** What an `@import_check` run stores as its `result.data`. */
export type ImportReport = Wire.ImportReport

/** A managed artifact's metadata. */
export type ArtifactMeta = Wire.ArtifactMeta

/** A stored file input as projected (`download_url` on a pending approval's detail). */
export interface InputFile extends ArtifactMeta {
  download_url?: string
}

/** One run as `GET /runs` and `GET /runs/{id}` return it; the client reads its error's `params` as an object. */
export type RunView = Omit<Wire.RunView, 'error'> & {
  error: (Omit<Wire.RunError, 'params'> & { params?: Record<string, unknown> | null }) | null
}

/** `GET /runs`. */
export type RunPage = Wire.RunsPage

/** `POST …/actions/{name}/dry-run`; the client reads a planned change's `id` as a string. */
export type DryRun = Omit<Wire.ActionDryRun, 'changes'> & { changes: PlannedChange[] | null }

/** A record's create, update or delete dry run (`…/dry-run`), and its parts. */
export type ResourceDryRun = Wire.ResourceDryRun
export type ResourceFieldChange = Wire.ResourceFieldChange
export type ResourceInlineChange = Wire.ResourceInlineChange

/** `GET /inbox`: the header's counts (`notifications_unread` is capped at 100, "99+"). */
export type Inbox = Wire.Inbox

/** One notice of `GET /notifications`, with its keyed title and body as the SPA reads them. */
export type Notice = Omit<Wire.NoticeView, 'title_i18n' | 'body_i18n'> & {
  title_i18n: MessageKey[] | null
  body_i18n: MessageKey[] | null
}

export interface ActionOutcome {
  status: string
  result?: unknown
  message?: string | null
  tone?: string
  visit?: { resource: string; id: string } | null
  download?: { name: string; url: string } | null
  /** The managed file the action produced (`download` fetches it). */
  artifact?: ArtifactMeta | null
  /** A link to open next: `spa` routes navigate inside the panel, external ones open a tab. */
  open?: WireLink | null
  approval_id?: string
  expires_at?: string
  /** A queued run's receipt (`202`), or the run a replay returns. */
  run_id?: string
  queued_at?: string
  run?: RunView
  view?: ActionView | null
  /** A secret shown once; held only in the transient slot, never stored. */
  reveal?: { label: string; value: string; note?: string | null } | null
  /** What happened to each target, for an action that runs on the targets it can. */
  outcomes?: Wire.TargetOutcomes | null
}

// ── Typed widget and metric data ────────────────────────────────────────────────────────

/** A number on the wire: a JSON integer (exact beyond 2^53 as `ExactInteger`), a float, or an exact decimal string. */
export type Num = ClientNum

/**
 * How a number reads. Looser than `Wire.Format`: the client builds its own formats (a cell's
 * default, an axis's) and leaves unset fields out.
 */
export type Format =
  | { type: 'number'; decimals?: number | null; unit?: string | null }
  | { type: 'currency'; code: string; minor_units: boolean }
  | { type: 'percent'; decimals?: number | null }
  | { type: 'duration'; unit: 'seconds' | 'milliseconds' }
  | { type: 'bytes'; decimals?: number | null }
  | { type: 'compact'; decimals?: number | null }

export type ToneName = Wire.Tone
export type Polarity = Wire.Polarity
export type Shape = Wire.Shape
export type Span = Wire.Span

export type Compare = Wire.Compare

export interface Series {
  key: string
  label: string
  values: (Num | null)[]
  tone?: ToneName | null
  /** A table's plot only: the axis it reads on, `left` by default. */
  axis?: 'left' | 'right'
  /** A table's plot only: its own format, for its axis and the tooltip. */
  format?: Format
  /** The series starts hidden; the legend still toggles it. */
  hidden?: boolean
  /** A scatter series' points (`values` is then empty). */
  points?: ScatterPoint[]
}

/** One point of a scatter series. */
export interface ScatterPoint {
  x: Num
  y: Num
  label?: string | null
}

export interface ChartData {
  chart: 'line' | 'area' | 'bar' | 'donut' | 'scatter'
  stacked: boolean
  horizontal: boolean
  /** `instant` categories are UTC instants, labelled on the panel's clock. */
  x: { type: 'date'; bucket: 'day' | 'week' | 'month' } | { type: 'instant'; bucket: 'hour' } | { type: 'category' } | { type: 'number' }
  categories: string[]
  series: Series[]
  format: Format
  total?: Num | null
  /** What `total` stands for when it isn't a sum or a count: an average trend's is its average. */
  total_kind?: Wire.TotalKind | null
  compare?: Compare | null
  /** Up to four figures in the card's header. */
  stats?: ChartStat[]
  /** The table shows under the chart, and the toggle goes. */
  with_table?: boolean
  /** A line at each category's total over stacked bars. */
  total_line?: boolean
  /** Each category's exact total over every series. */
  totals?: (Num | null)[] | null
  /** A tone per category (a partition by a badged field): the donut's slices wear them. */
  tones?: (ToneName | null)[] | null
  /** A scatter's x axis format (`format` is the y axis'). */
  x_format?: Format | null
  /** The axes' names. */
  x_label?: string | null
  y_label?: string | null
}

/** One figure in a chart's header. */
export type ChartStat = Wire.ChartStat

export interface ValueCard {
  kind: 'value'
  value: Num | null
  format: Format
  label?: string | null
  tone?: ToneName | null
  compare?: Compare | null
  spark?: ChartData | null
  polarity?: Polarity
}

export interface ProgressCard {
  kind: 'progress'
  value: Num | null
  target: Num
  format: Format
  label?: string | null
  polarity?: Polarity
}

// Hand-written: the generated type reads a badge's `(value, tone)` pair as `[unknown, unknown]`.
export type CellKind =
  | { type: 'text' }
  | { type: 'number'; format: Format }
  | { type: 'date' }
  | { type: 'instant' }
  | { type: 'badge'; tones: [unknown, ToneName][] }
  | { type: 'actor' }
  | { type: 'record'; resource: string }
  /** A signed change, ▲ or ▼ and its magnitude. */
  | { type: 'delta'; format: Format; polarity: Polarity }
  /** `{ label, href }`. */
  | { type: 'link' }

/** A link cell's value. */
export type LinkCell = Wire.LinkCell

/** A chart over a table's own columns, by key. */
export type TablePlot = Wire.TablePlot

export interface TableData {
  kind: 'table'
  columns: { key: string; label: string; cell: CellKind }[]
  rows: unknown[][]
  empty_text?: string | null
  /** One cell per column, in a footer. */
  totals?: unknown[] | null
  /** The viewer may sort the rows by a header. */
  sortable?: boolean
  /** The item downloads as CSV. */
  export_csv?: boolean
  /** Drawn above the table. */
  chart?: TablePlot | null
  /** A link to the whole list the rows were taken from, in the card's header. */
  more?: LinkCell | null
}

export interface KeyValueData {
  kind: 'key_value'
  /** `code` entries are preformatted text. */
  entries: { label: string; value: unknown; format?: Format | null; tone?: ToneName | null; code?: boolean }[]
}

/** Several titled value cards (each without its own `kind`). */
export interface StatsData {
  kind: 'stats'
  stats: { title: string; card: Omit<ValueCard, 'kind'> }[]
}

export type WidgetData = ValueCard | (ChartData & { kind: 'chart' }) | ProgressCard | TableData | KeyValueData | StatsData

/** Record titles for `Record` cells: resource → key → title and whether to link. */
export type RecordTitles = Record<string, Record<string, { title?: string | null; link: boolean }>>

/** One dashboard or strip item: its data or its error. */
export interface ItemResult {
  id: string
  kind: 'widget' | 'metric'
  title: string
  resource?: string | null
  metric?: string | null
  /** On a page, the id of the tab whose board holds the item. */
  tab?: string
  range?: string | null
  ranges: string[]
  computed_at: string
  /** The dates a date-bound metric covers, both ends inclusive. */
  /** `timezone` is the panel's zone the period was resolved on. */
  period?: { start: string; end: string; timezone?: string } | null
  /** Served from the cache. */
  cached?: boolean
  data?: WidgetData
  error?: ApiErrorBody
  actors?: ActorNames
  records?: RecordTitles
  /** The widget wrote its data in the viewer's language: shown as sent (absent: false). */
  localized?: boolean
}

export interface DashboardItem {
  id: string
  kind: 'governance' | 'metric' | 'widget'
  title: string
  tile?: 'waiting' | 'agent_actions' | 'refused' | 'active_tokens'
  resource?: string
  metric?: string
  shape?: Shape
  span: Span
  rows: number
  poll?: number | null
  ranges?: string[]
  range?: string | null
  /** The board filters the item reads, its cache lifetime, and a stats card's capacity. */
  filters?: string[]
  cache_secs?: number | null
  stats?: number | null
  /** The extension element that renders the item's body. */
  element?: string
}

/** A board filter the actor can see. */
export type BoardFilterDef = Wire.BoardFilterEntry

export type ResourceListEntry = Wire.ResourceListEntry

export interface DashboardManifest {
  /** The panel's own title for the dashboard (`BackroomPanel::dashboard_title`); absent: the locale's "Dashboard". */
  title?: string
  columns: number
  flow: 'dense' | 'rows'
  poll?: number | null
  filters?: BoardFilterDef[]
  items: DashboardItem[]
  resource_lists?: ResourceListEntry[]
}

/** A rule the SPA checks or shows (`x-admin.rules`). */
export interface AdminRule {
  rule: string
  source?: string
  message?: string
  portable?: boolean
  schemes?: string[]
  columns?: string[]
}

/** A duplicate's prefill (`GET /resources/{slug}/records/{id}/duplicate`). */
export type DuplicateDraft = Wire.Draft

// ── Files, pages, record widgets and record links ──────────────────────────────────────────────────────

/** A file field's read value; never a storage key. */
export interface FileValue {
  name: string
  type: string
  size: number | null
  version: string
  /** Only a `.public()` field's managed object. */
  url?: string
}

/** `POST /uploads`'s receipt. */
export type UploadReceipt = Wire.UploadReceipt

/** A record widget in the manifest. */
export type RecordWidgetSummary = Wire.RecordWidgetEntry

/** A list widget in the manifest; a synced one reads the list's rows. */
export type ListWidgetSummary = Wire.ListWidgetEntry

/** A record link in the manifest; its target is the reply's `links[key]["@name"]`. */
export type RecordLinkSummary = Wire.RecordLinkEntry

/** A page's board section. */
export interface PageBoard {
  kind: 'board'
  columns: number
  flow: 'dense' | 'rows'
  poll?: number | null
  items: DashboardItem[]
  resource_lists?: ResourceListEntry[]
}

/** A page's record section; its key never leaves the server. */
export type PageRecord = Wire.RecordSection

/** A page header action (or an action group's): the action's manifest entry and its resource's labels. */
export interface PageAction {
  resource: string
  action: string
  schema?: ActionSchema
  resource_label?: string
  resource_plural_label?: string
}

/** A card of action buttons, or one shared input form with a button per action. */
export type PageActions = Wire.ActionsSection

export type PageSection = PageBoard | PageRecord | PageActions

/** A tab of a page and its visible sections. */
export interface PageTab {
  id: string
  label: string
  sections: PageSection[]
}

/** One page the actor sees. */
export interface PageManifest {
  id: string
  title: string
  /** The extension element that renders the page's body. */
  element?: string
  group: string | null
  /** Its weight inside its navigation group (absent: `0`). */
  nav_order?: number
  icon: string | null
  nav: boolean
  columns: number
  /** Each header action carries its manifest entry, so it doesn't depend on `manifest.resources`. */
  actions: PageAction[]
  /** The page-wide board filters. */
  filters?: BoardFilterDef[]
  /** The shared sections, above the tabs. */
  sections: PageSection[]
  /** The tabs with something visible (absent when none). */
  tabs?: PageTab[]
  /** The page has a navigation badge (its count is `/badges`' `pages`). */
  badge?: boolean
}

/** A record section's reply. */
export interface SectionResponse {
  data: Row
  labels?: Labels
  relations?: Record<string, unknown>
  truncated?: string[]
  version: string
  editable: boolean
  abilities?: { update: boolean }
}
