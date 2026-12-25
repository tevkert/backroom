// Generated from contract.schema.json by `npm run contract:gen`. Do not edit.
import type { ClientNum } from './num'

/**
 * How much an actor may do without its owner (`backroom::AccessMode`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AccessMode".
 */
export type AccessMode = 'read_only' | 'standard' | 'full'
/**
 * How an import matches its rows to records.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportMode".
 */
export type ImportMode = 'create' | 'update' | 'upsert'
/**
 * What running an action does to data (`backroom::SideEffect`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SideEffect".
 */
export type SideEffect = 'read_only' | 'mutating' | 'destructive'
/**
 * What an action runs on (`backroom::action::ActionTarget`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActionTarget".
 */
export type ActionTarget = 'records' | 'single' | 'standalone'
/**
 * Where the SPA offers an action (`backroom::action::Placement`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActionPlacement".
 */
export type ActionPlacement = 'bulk' | 'row' | 'detail' | 'index'
/**
 * Whether agents must send each target's version (`backroom::Freshness`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Freshness".
 */
export type Freshness = 'optional' | 'required'
/**
 * What an action does when some targets can't run (`backroom::OnRefusal`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OnRefusal".
 */
export type OnRefusal = 'fail_all' | 'skip_and_report'
/**
 * Whether an action is offered, or whether it runs.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActionStep".
 */
export type ActionStep = 'advertised' | 'run'
/**
 * What kind of principal an actor is (`backroom::ActorKind`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActorKind".
 */
export type ActorKind = 'human' | 'agent' | 'service'
/**
 * A field's kind (`backroom::schema::FieldType`'s tag).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FieldKind".
 */
export type FieldKind =
  | 'string'
  | 'text'
  | 'integer'
  | 'float'
  | 'bool'
  | 'enum'
  | 'timestamp'
  | 'date'
  | 'uuid'
  | 'decimal'
  | 'time'
  | 'date_time'
  | 'password'
  | 'raw_json'
  | 'relation'
  | 'many'
  | 'tags'
  | 'multi_select'
  | 'key_value'
  | 'struct'
  | 'repeater'
  | 'file'
  | 'inline_related'
/**
 * How free-text search matches a field (`backroom::schema::SearchMode`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SearchMode".
 */
export type SearchMode = 'auto' | 'contains' | 'prefix' | 'exact'
/**
 * How the SPA presents a value (`backroom::schema::Display`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Display".
 */
export type Display =
  | {
      type: 'email'
    }
  | {
      type: 'url'
    }
  | {
      type: 'currency'
      /**
       * The ISO 4217 code.
       */
      code: string
      /**
       * Whether the integer counts minor units.
       */
      minor_units: boolean
    }
  | {
      type: 'badge'
      /**
       * `(value, tone)` pairs.
       */
      tones: [unknown, unknown][]
    }
  | {
      type: 'code'
    }
  | {
      type: 'markdown'
    }
  | {
      type: 'image_url'
    }
  | {
      type: 'bytes'
    }
  | {
      type: 'compact'
    }
  | {
      type: 'relative'
    }
  | {
      type: 'progress'
      /**
       * The value of a full bar.
       */
      max: number
    }
  | {
      type: 'color'
    }
/**
 * What a column's footer shows, over every row the list selects.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SummaryOp".
 */
export type SummaryOp = 'sum' | 'avg' | 'count' | 'min' | 'max'
/**
 * The columns an item spans: a count, or `"full"` for the whole row.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Span".
 */
export type Span = number | WholeRow
/**
 * The whole row.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "WholeRow".
 */
export type WholeRow = 'full'
/**
 * Options a provider offers, fetched by the viewer.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Dynamic".
 */
export type Dynamic = 'dynamic'
/**
 * A row predicate the SPA evaluates on a form (`backroom::security::FilterExpr`'s wire form,
 * without the server-only nodes).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Condition".
 */
export type Condition =
  | {
      op: 'eq'
      /**
       * The column.
       */
      col: string
      val: Scalar
    }
  | {
      op: 'ne'
      /**
       * The column.
       */
      col: string
      val: Scalar
    }
  | {
      op: 'in'
      /**
       * The column.
       */
      col: string
      /**
       * The values.
       */
      vals: Scalar[]
    }
  | {
      op: 'gt'
      /**
       * The column.
       */
      col: string
      val: Scalar
    }
  | {
      op: 'gte'
      /**
       * The column.
       */
      col: string
      val: Scalar
    }
  | {
      op: 'lt'
      /**
       * The column.
       */
      col: string
      val: Scalar
    }
  | {
      op: 'lte'
      /**
       * The column.
       */
      col: string
      val: Scalar
    }
  | {
      op: 'contains'
      /**
       * The column.
       */
      col: string
      /**
       * The substring.
       */
      val: string
    }
  | {
      op: 'is_null'
      /**
       * The column.
       */
      col: string
      /**
       * `true` for `IS NULL`.
       */
      is_null: boolean
    }
  | {
      op: 'and'
      /**
       * The operands.
       */
      items: Condition[]
    }
  | {
      op: 'or'
      /**
       * The operands.
       */
      items: Condition[]
    }
/**
 * A scalar bound in a [`Condition`] (`backroom::security::FilterValue`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Scalar".
 */
export type Scalar = null | boolean | number | string
/**
 * A value the server fills in (`backroom::schema::ServerValue::name`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ServerValue".
 */
export type ServerValue =
  | 'default_with'
  | 'slug_from'
  | 'set_on_create'
  | 'set_on_save'
  | 'default_actor_key'
  | 'stamp_actor_on_create'
  | 'stamp_actor_on_save'
/**
 * A rule the SPA checks or names (`backroom::schema::rules`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AdminRule".
 */
export type AdminRule =
  | {
      rule: 'unique'
    }
  | {
      rule: 'unique_within'
      /**
       * The columns it is unique within.
       */
      columns: string[]
    }
  | {
      rule: 'url'
      /**
       * The schemes it accepts.
       */
      schemes: string[]
    }
  | {
      rule: 'pattern'
      /**
       * The expression.
       */
      source: string
      /**
       * What every surface shows when the value doesn't match.
       */
      message: string
      /**
       * Whether a browser's regular expressions read it the same way.
       */
      portable: boolean
    }
/**
 * Which relation a field is.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationKind".
 */
export type RelationKind = 'belongs_to' | 'many'
/**
 * How a many-to-many field shows.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ManyMode".
 */
export type ManyMode = 'field' | 'tab'
/**
 * A relation aggregate.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AggregateOp".
 */
export type AggregateOp = 'count' | 'sum'
/**
 * A `purpose` of a relation's options.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OptionPurpose".
 */
export type OptionPurpose = 'display' | 'create' | 'set' | 'attach'
/**
 * A column filter's operator.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FilterOperator".
 */
export type FilterOperator =
  'eq' | 'ne' | 'gt' | 'gte' | 'lt' | 'lte' | 'in' | 'contains' | 'null' | 'has' | 'has_none' | 'within'
/**
 * How the `after_import` hook went.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AfterImport".
 */
export type AfterImport = 'ok' | 'failed' | 'timed_out' | 'not_run'
/**
 * One step of a path inside a field's value (`backroom::fields::PathSegment`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PathSegment".
 */
export type PathSegment = number | string
/**
 * The import's format.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportFormat".
 */
export type ImportFormat = 'csv' | 'jsonl'
/**
 * An approval's lifecycle state (`backroom::approvals::ApprovalStatus`). `executing` is never
 * seen outside its transaction.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ApprovalStatus".
 */
export type ApprovalStatus =
  'pending' | 'executing' | 'executed' | 'approved' | 'rejected' | 'expired' | 'stale' | 'withdrawn' | 'failed'
/**
 * The surface a call arrived through (`backroom::Surface`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Surface".
 */
export type Surface = 'web' | 'api' | 'mcp' | 'cli' | 'system' | 'app'
/**
 * How a decided request ended (`backroom::approvals::DecisionKind`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DecisionKind".
 */
export type DecisionKind = 'approved' | 'rejected' | 'refused' | 'stale' | 'failed' | 'expired' | 'withdrawn'
/**
 * A run's state (`backroom::runs::RunStatus`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunStatus".
 */
export type RunStatus = 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled' | 'denied' | 'stale'
/**
 * An approval receipt's status.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ApprovalReceiptStatus".
 */
export type ApprovalReceiptStatus =
  'pending_approval' | 'executing' | 'executed' | 'approved' | 'rejected' | 'expired' | 'stale' | 'withdrawn' | 'failed'
/**
 * How a reply ended.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AssistantEnd".
 */
export type AssistantEnd = 'finished' | 'stopped' | 'max_steps' | 'incomplete' | 'error'
/**
 * One event of `POST /assistant/messages`, sent as an SSE event named by its `type`. The last one
 * is `done`; a stream that ends without it was cut off.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AssistantEvent".
 */
export type AssistantEvent =
  | {
      type: 'start'
      /**
       * The trace the audit log keeps with what it does.
       */
      trace_id: string
      mode: AccessMode
    }
  | {
      type: 'text'
      /**
       * The text to add.
       */
      delta: string
    }
  | {
      type: 'tool_call'
      /**
       * The call, within this reply.
       */
      id: string
      /**
       * The tool.
       */
      name: string
    }
  | {
      type: 'tool_result'
      /**
       * The call.
       */
      id: string
      /**
       * The tool.
       */
      name: string
      /**
       * Whether it did what was asked (a request that waits for a person counts).
       */
      ok: boolean
      /**
       * Whether the panel's data may differ now.
       */
      changed: boolean
      /**
       * The refusal's code.
       */
      code: string | null
      /**
       * The refusal's message.
       */
      message: string | null
      /**
       * The message's catalog key and parameters, when it has them.
       */
      message_i18n: MessageRef | null
    }
  | {
      type: 'approval'
      /**
       * The call.
       */
      id: string
      /**
       * The request (`/approvals/{id}`).
       */
      approval_id: string
      /**
       * Whether the person who asked confirms it; the organization decides otherwise.
       */
      confirm: boolean
      /**
       * The roles that decide it, when the organization does.
       */
      approver_roles: string[]
      /**
       * The tool.
       */
      tool: string
      /**
       * When it lapses (RFC 3339).
       */
      expires_at: string
    }
  | {
      type: 'stopped'
      reason: AssistantStop
      /**
       * Why, for people.
       */
      message: string
      /**
       * The message's catalog key and parameters, when it has them.
       */
      message_i18n: MessageRef | null
    }
  | {
      type: 'error'
      /**
       * `provider_failed` or `timeout`.
       */
      code: string
      /**
       * What happened, for people.
       */
      message: string
      /**
       * The message's catalog key and parameters, when it has them.
       */
      message_i18n: MessageRef | null
    }
  | {
      type: 'done'
      reason: AssistantEnd
    }
/**
 * Why backroom ended a run.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AssistantStop".
 */
export type AssistantStop =
  'pending_approval' | 'guardrail' | 'unauthenticated' | 'tenant_changed' | 'provider_failed' | 'outcome_unknown'
/**
 * An audit outcome (`backroom::audit::Outcome`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AuditOutcome".
 */
export type AuditOutcome = 'ok' | 'denied' | 'error' | 'pending_approval' | 'expired' | 'queued'
/**
 * The visual tone of a value.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Tone".
 */
export type Tone = 'neutral' | 'positive' | 'info' | 'warning' | 'critical'
/**
 * A board filter's default.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardFilterDefault".
 */
export type BoardFilterDefault = string | string[]
/**
 * What a board filter picks.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardFilterKind".
 */
export type BoardFilterKind = 'dates' | 'select'
/**
 * A board filter's options.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardFilterOptions".
 */
export type BoardFilterOptions = BoardFilterOption[] | Dynamic
/**
 * A range of whole days on the panel's clock: `today`, `Nd` (the last N days, 1–730), `mtd`, `qtd`, `ytd`, or `all`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Range".
 */
export type Range = string
/**
 * A governance tile's key (`backroom::governance::Tile`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "GovernanceTile".
 */
export type GovernanceTile = 'waiting' | 'agent_actions' | 'refused' | 'active_tokens'
/**
 * One item of a board (`backroom::widget::board_items`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardItem".
 */
export type BoardItem = BoardGovernance | BoardWidget | BoardMetric
/**
 * A card's shape: its placeholder and default size follow from it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Shape".
 */
export type Shape = 'value' | 'chart' | 'progress' | 'table' | 'key_value' | 'stats'
/**
 * How later items fill a grid (`backroom::layout::Flow`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Flow".
 */
export type Flow = 'dense' | 'rows'
/**
 * How a trend buckets days. On the wire: `day`, `week`, `month`, `hour`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Bucketing".
 */
export type Bucketing = 'day' | 'week' | 'month' | 'hour'
/**
 * A table cell's kind.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "CellKind".
 */
export type CellKind =
  | {
      type: 'text'
    }
  | {
      type: 'number'
      format: Format
    }
  | {
      type: 'date'
    }
  | {
      type: 'instant'
    }
  | {
      type: 'badge'
      /**
       * `(value, tone)` pairs.
       */
      tones: [unknown, unknown][]
    }
  | {
      type: 'actor'
    }
  | {
      type: 'record'
      /**
       * The target resource's slug.
       */
      resource: string
    }
  | {
      type: 'delta'
      format: Format
      polarity: Polarity
    }
  | {
      type: 'link'
    }
/**
 * How a number reads.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Format".
 */
export type Format =
  | {
      type: 'number'
      /**
       * Fraction digits to show (`None`: as many as the value has).
       */
      decimals: number | null
      /**
       * A suffix such as "kg".
       */
      unit: string | null
    }
  | {
      type: 'currency'
      /**
       * The ISO 4217 code, such as "EUR".
       */
      code: string
      /**
       * Whether the value counts the currency's minor units.
       */
      minor_units: boolean
    }
  | {
      type: 'percent'
      /**
       * Fraction digits to show.
       */
      decimals: number | null
    }
  | {
      type: 'duration'
      unit: TimeUnit
    }
  | {
      type: 'bytes'
      /**
       * Fraction digits to show (`None`: 1, or 0 below 1 KiB).
       */
      decimals: number | null
    }
  | {
      type: 'compact'
      /**
       * Fraction digits at most (`None`: 1); trailing zeros are dropped.
       */
      decimals: number | null
    }
/**
 * The unit a [`Format::Duration`] counts.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TimeUnit".
 */
export type TimeUnit = 'seconds' | 'milliseconds'
/**
 * Whether a higher or a lower value is good: it colours a change.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Polarity".
 */
export type Polarity = 'higher_is_better' | 'lower_is_better'
/**
 * Who wrote a value a resource dry run shows.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ChangeOrigin".
 */
export type ChangeOrigin = 'server' | 'derived'
/**
 * A chart's form.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ChartKind".
 */
export type ChartKind = 'line' | 'area' | 'bar' | 'donut' | 'scatter'
/**
 * What a chart's x axis shows.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "XAxis".
 */
export type XAxis =
  | {
      type: 'date'
      bucket: Bucketing
    }
  | {
      type: 'instant'
      bucket: Bucketing
    }
  | {
      type: 'category'
    }
  | {
      type: 'number'
    }
/**
 * A number: a JSON integer, a finite JSON number, or an exact decimal string such as "12.50" (big integers and decimals are strings so no digit is lost).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Num".
 */
export type Num = ClientNum
/**
 * What [`ChartData::total`] stands for when it isn't a sum or a count.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TotalKind".
 */
export type TotalKind = 'average'
/**
 * What kind of check.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "CheckKind".
 */
export type CheckKind =
  | 'store'
  | 'policy'
  | 'access_hook'
  | 'tenancy'
  | 'owner_ceiling'
  | 'actor_mode'
  | 'actor_kind'
  | 'roles'
  | 'field'
  | 'inline'
  | 'required_fields'
  | 'row_scope'
  | 'can_run'
  | 'approval'
  | 'queue'
  | 'reveal'
  | 'input'
  | 'impersonation'
  | 'relation'
  | 'declaration'
  | 'tool'
/**
 * A choice's value as the wire contract describes it: a string or an integer.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ChoiceValueSchema".
 */
export type ChoiceValueSchema = string | number
/**
 * One claim's value: a string, an integer, a bool, or a list of scalars of one kind.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ClaimValue".
 */
export type ClaimValue = string | number | boolean | ClaimValue[]
/**
 * What a dashboard item shows.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "WidgetData".
 */
export type WidgetData =
  | (ValueCard & {
      kind: 'value'
    })
  | (ChartData & {
      kind: 'chart'
    })
  | (ProgressCard & {
      kind: 'progress'
    })
  | (TableData & {
      kind: 'table'
    })
  | (KeyValueData & {
      kind: 'key_value'
    })
  | (StatsData & {
      kind: 'stats'
    })
/**
 * What a table's chart draws.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PlotKind".
 */
export type PlotKind = 'line' | 'bars' | 'area' | 'donut'
/**
 * The operation a CRUD dry run checked.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DryOp".
 */
export type DryOp = 'create' | 'update' | 'delete'
/**
 * Why the real call would be refused although every check passed.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DryRefusal".
 */
export type DryRefusal = 'confirmation_unsupported'
/**
 * What a decision or a check came out as.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Verdict".
 */
export type Verdict = 'allowed' | 'denied' | 'conditional' | 'error'
/**
 * What a decision is about.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ExplainSubject".
 */
export type ExplainSubject =
  | {
      kind: 'operation'
      op: OperationName
    }
  | {
      kind: 'field'
      /**
       * The field's name.
       */
      field: string
      access: FieldAccess
    }
  | {
      kind: 'action'
      /**
       * The action's name.
       */
      action: string
      step: ActionStep
    }
  | {
      kind: 'relation'
      /**
       * The many field's name.
       */
      field: string
      op: RelationOp
    }
  | {
      kind: 'related'
      /**
       * The tab's key (`many.{field}` for a many field's tab).
       */
      tab: string
    }
  | {
      kind: 'tool'
      /**
       * The tool's name.
       */
      tool: string
    }
/**
 * A CRUD operation an explanation decides.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OperationName".
 */
export type OperationName =
  'list' | 'get' | 'create' | 'update' | 'delete' | 'duplicate' | 'export' | 'restore' | 'force_delete'
/**
 * Reading a field, or writing it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FieldAccess".
 */
export type FieldAccess = 'read' | 'create' | 'update'
/**
 * A write through a many field.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationOp".
 */
export type RelationOp = 'create' | 'set' | 'attach'
/**
 * How an Explore dimension groups.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ExploreDimensionKind".
 */
export type ExploreDimensionKind = 'date' | 'enum' | 'bool' | 'text'
/**
 * What a date column is grouped by.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "GroupUnit".
 */
export type GroupUnit = 'day' | 'week' | 'month'
/**
 * A group's key on the wire: the enum's stored value, the bool, the belongs-to key, or a date
 * bucket's first day (`YYYY-MM-DD`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "GroupValue".
 */
export type GroupValue = boolean | number | string
/**
 * Why a column was ignored.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "IgnoredReason".
 */
export type IgnoredReason = 'sidecar' | 'key' | 'version' | 'read_only'
/**
 * What a row error is.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportErrorCode".
 */
export type ImportErrorCode =
  | 'parse'
  | 'invalid'
  | 'required'
  | 'not_found'
  | 'ambiguous'
  | 'exists'
  | 'record_changed'
  | 'denied'
  | 'validate'
  | 'relation'
  | 'too_long'
/**
 * Whether a sampled row creates or updates.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportRowOp".
 */
export type ImportRowOp = 'create' | 'update'
/**
 * Why a commit stopped early.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportStop".
 */
export type ImportStop =
  'max_errors' | 'max_denied' | 'needs_approval' | 'cancelled' | 'unauthorized' | 'busy' | 'outcome_unknown' | 'stale'
/**
 * What a resource dry run would do to an inline child row.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "InlineRowChange".
 */
export type InlineRowChange = 'create' | 'update' | 'delete'
/**
 * One dashboard item, resolved (`backroom::data::ItemResult`, whose own schema leaves out
 * `actors`): `data` or `error`, flattened in.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ItemResult".
 */
export type ItemResult = {
  /**
   * `widget-id`, or `metric:{slug}:{name}`.
   */
  id: string
  kind: ItemKind
  /**
   * The title.
   */
  title: string
  /**
   * A metric's resource.
   */
  resource: string | null
  /**
   * A metric's name.
   */
  metric: string | null
  /**
   * On a page, the id of the tab whose board holds the item.
   */
  tab?: string
  /**
   * The range shown.
   */
  range: Range | null
  /**
   * The ranges offered.
   */
  ranges: Range[]
  period?: ItemPeriod
  /**
   * When the data was computed.
   */
  computed_at: string
  /**
   * The data came from the cache.
   */
  cached: boolean
  actors?: ActorNames
  /**
   * Titles of the records in the item's tables, by resource and key.
   */
  records?: {
    [k: string]: {
      [k: string]: RecordTitle
    }
  }
  /**
   * The widget wrote its data in the viewer's language (present only when it did).
   */
  localized?: true
} & ItemResult1
/**
 * An item of the dashboard universe: a widget or a dashboard metric.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ItemKind".
 */
export type ItemKind = 'widget' | 'metric'
export type ItemResult1 =
  | {
      data: WidgetData
    }
  | {
      error: ErrorBody
    }
/**
 * Where a record link shows (`backroom::link::LinkPlacement`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "LinkPlacement".
 */
export type LinkPlacement = 'row' | 'detail'
/**
 * A trash mode of a list.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TrashedMode".
 */
export type TrashedMode = 'with' | 'only'
/**
 * A navigation layout other than the sidebar (`backroom::navigation::NavStyle`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "NavStyle".
 */
export type NavStyle = 'top_bar'
/**
 * The kind of a related list.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelatedKind".
 */
export type RelatedKind = 'has_many' | 'latest' | 'morph' | 'many' | 'through'
/**
 * What a metric shows (`backroom::metric::MetricKind`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "MetricKind".
 */
export type MetricKind = 'value' | 'trend' | 'partition'
/**
 * How a list row's buttons look (`Options::row_buttons(..)` then `.with_icons()` or
 * `.icons_only()`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RowButtonLook".
 */
export type RowButtonLook = 'text' | 'icon_and_text' | 'icon'
/**
 * How a list counts its rows.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TotalsMode".
 */
export type TotalsMode = 'exact' | 'up_to' | 'off'
/**
 * How a client should page a list.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Paging".
 */
export type Paging = 'cursor'
/**
 * A page section.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PageSection".
 */
export type PageSection = BoardSection | ActionsSection | RecordSection
/**
 * Where an OAuth client comes from.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OAuthClientKind".
 */
export type OAuthClientKind = 'cli' | 'registered'
/**
 * The resource an OAuth token is bound to.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OAuthResource".
 */
export type OAuthResource = 'mcp' | 'api'
/**
 * A record's key: an integer or a string, as its key column holds it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RecordKey".
 */
export type RecordKey = number | string
/**
 * One change a resource dry run previews.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceDryChange".
 */
export type ResourceDryChange = ResourceFieldChange | ResourceRelationChange | ResourceInlineChange
/**
 * A key as a client submitted it: any number or string. A text key column takes a number too (it
 * binds its text), so `1.5` is a key a request may send and a reply may echo.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SubmittedKey".
 */
export type SubmittedKey = number | string
/**
 * A run receipt's status: `queued` until the run ends.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunReceiptStatus".
 */
export type RunReceiptStatus = 'queued' | 'succeeded' | 'failed' | 'cancelled' | 'denied' | 'stale'
/**
 * A subject's decision on one surface.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SurfaceCell".
 */
export type SurfaceCell =
  | {
      state: 'decided'
      verdict: Verdict
      /**
       * The check that decided, when not `allowed`.
       */
      reason?: ExplainCheck | null
    }
  | {
      state: 'absent'
    }
/**
 * An action's approval rule.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActionApproval".
 */
export interface ActionApproval {
  /**
   * The roles that approve it.
   */
  by: string[]
  /**
   * How long a request waits, in seconds.
   */
  ttl_seconds: number
}
/**
 * What a run sent now would be told (`backroom::approvals::DryRun`). Nothing was stored.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActionDryRun".
 */
export interface ActionDryRun {
  /**
   * Always `dry_run`.
   */
  status: 'dry_run'
  targets: DryTargets
  /**
   * The approval the request would wait for.
   */
  approval: DryApproval | null
  /**
   * The owner's confirmation it would wait for instead.
   */
  confirmation: DryConfirmation | null
  /**
   * How it would run in the background (`null`: during the request).
   */
  queued: DryQueued | null
  /**
   * The planned changes on the first targets, when the action previews them and the caller
   * may read every column they set.
   */
  changes: PlannedChange[] | null
  /**
   * How many of the columns the action's preview sets the caller may not read (`0`: none, or
   * no preview). When it isn't `0`, the dry run shows no changes.
   */
  changes_hidden: number
  /**
   * For an action that takes no records: what the dry run checked, since its `targets` are
   * empty.
   */
  note?: string
}
/**
 * What a dry run says about the targets.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DryTargets".
 */
export interface DryTargets {
  /**
   * The records the request names or its query selects.
   */
  matched: number
  /**
   * Those the action would run on.
   */
  runnable: number
  /**
   * The first runnable records' titles the caller may read.
   */
  titles: string[]
  /**
   * How many would be skipped, by reason.
   */
  skipped: SkipCount[]
  /**
   * Whether the request selects all matching records.
   */
  query: boolean
  /**
   * The most targets the action takes.
   */
  max_targets: number
  /**
   * An action that skips what it can't run: each target it would skip, with why.
   */
  rejected?: SkippedTarget[]
}
/**
 * One line of a skip summary (`backroom::runs::SkipCount`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SkipCount".
 */
export interface SkipCount {
  /**
   * The reason, when the viewer may see it.
   */
  reason: string | null
  /**
   * How many.
   */
  count: number
}
/**
 * A skipped target.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SkippedTarget".
 */
export interface SkippedTarget {
  /**
   * Its key (an import's row: `row:<n>`).
   */
  id: string
  /**
   * `out_of_scope`, `refused`, `changed` or `stale_context`; an import row's error code (`parse`, `invalid`, `required`, `not_found`, `ambiguous`, `exists`, `record_changed`, `denied` or `too_long`).
   */
  reason_code: string
  /**
   * Why.
   */
  reason: string | null
}
/**
 * The approval a dry-run request would wait for.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DryApproval".
 */
export interface DryApproval {
  /**
   * The roles that may decide.
   */
  by: string[]
  /**
   * How long the request would wait.
   */
  ttl_seconds: number
}
/**
 * The owner's confirmation a dry-run request would wait for.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DryConfirmation".
 */
export interface DryConfirmation {
  /**
   * The person who confirms it (`user:42`).
   */
  by: string
  /**
   * How long the request would wait.
   */
  ttl_seconds: number
}
/**
 * How a dry-run request would run in the background.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DryQueued".
 */
export interface DryQueued {
  /**
   * The run's timeout.
   */
  timeout_seconds: number
}
/**
 * One target's planned change: an action's preview sets `fields`, a relation built-in sets
 * `relations`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PlannedChange".
 */
export interface PlannedChange {
  /**
   * The target's key.
   */
  id: string
  /**
   * The columns that would change, by name.
   */
  fields?: {
    [k: string]: FieldChange
  }
  /**
   * The relation's planned attaches and detaches, by relation name.
   */
  relations?: {
    [k: string]: RelationPlan
  }
}
/**
 * A column's value before and after.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FieldChange".
 */
export interface FieldChange {
  /**
   * Now.
   */
  before: unknown
  /**
   * After the run.
   */
  after: unknown
}
/**
 * A relation built-in's plan.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationPlan".
 */
export interface RelationPlan {
  /**
   * The related records it would attach, as the caller may see them.
   */
  attach: PlannedKey[]
  /**
   * Those it would detach.
   */
  detach: PlannedKey[]
  /**
   * How many requested keys are already in place.
   */
  unchanged: number
}
/**
 * A related record in a plan: its key, and its title when the caller may read it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PlannedKey".
 */
export interface PlannedKey {
  /**
   * Its key.
   */
  id: unknown
  /**
   * Its title.
   */
  title?: unknown
}
/**
 * An action the actor may run, as a resource and a page's header actions list it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActionEntry".
 */
export interface ActionEntry {
  /**
   * Import sheet options for the check action.
   */
  import_options?: ImportOptions | null
  /**
   * The action's name.
   */
  name: string
  /**
   * Its label.
   */
  label: string
  /**
   * Its description.
   */
  description: string
  side_effect: SideEffect
  /**
   * The schema of its input.
   */
  input_schema: {
    [k: string]: unknown
  }
  target: ActionTarget
  /**
   * Where the SPA offers it.
   */
  placement: ActionPlacement[]
  /**
   * The views where this actor sees the action. Absent for an unrestricted placement.
   */
  views?: string[] | null
  /**
   * The confirmation's question.
   */
  confirm_text: string | null
  /**
   * The confirming button's label.
   */
  confirm_button: string | null
  /**
   * Whether it is the primary action.
   */
  primary: boolean
  /**
   * Whether one click on a record runs it, with no dialog first.
   */
  instant: boolean
  /**
   * Whether its dialog slides in from the side, as a sheet.
   */
  sheet: boolean
  /**
   * Its icon's name, when it declares one.
   */
  icon: string | null
  /**
   * Whether a record it refuses leaves it out instead of showing it disabled with the reason.
   */
  hide_when_refused: boolean
  /**
   * Whether it is a built-in.
   */
  builtin: boolean
  /**
   * Who approves it, when it needs approval.
   */
  approval: ActionApproval | null
  /**
   * Whether running it waits for the person the actor acts for.
   */
  confirmation: boolean
  /**
   * How long a queued run may take, when it is queued.
   */
  queued: ActionQueue | null
  /**
   * Whether it previews its changes.
   */
  preview: boolean
  /**
   * The most records it runs on by key.
   */
  max_targets: number
  /**
   * Whether it shows a secret once.
   */
  reveals: boolean
  /**
   * Whether the action suggests input values for one record
   * (`GET /resources/{slug}/actions/{name}/prefill/{id}`).
   */
  prefill: boolean
  freshness: Freshness
  on_refusal: OnRefusal
}
/**
 * The modes offered for this actor's import and CSV templates.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportOptions".
 */
export interface ImportOptions {
  /**
   * Modes the actor can check.
   */
  modes: ImportMode[]
  /**
   * Modes with a usable CSV header.
   */
  csv_template_modes: ImportMode[]
}
/**
 * A queued action's time limit.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActionQueue".
 */
export interface ActionQueue {
  /**
   * How long a run may take, in seconds.
   */
  timeout_seconds: number
}
/**
 * `GET /resources/{slug}/actions/{name}/prefill/{id}`: the input values an action suggests for
 * one record.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActionPrefill".
 */
export interface ActionPrefill {
  /**
   * Values by input name: a subset of the action's input schema (published in `/schema`).
   */
  data: {
    [k: string]: unknown
  }
}
/**
 * A group of action buttons.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActionsSection".
 */
export interface ActionsSection {
  /**
   * Always `actions`.
   */
  kind: 'actions'
  /**
   * The group's id.
   */
  id: string
  /**
   * Its heading.
   */
  label: string | null
  /**
   * Whether the buttons sit inline.
   */
  inline: boolean
  /**
   * The actions the actor may run.
   */
  actions: HeaderAction[]
}
/**
 * A page's header action, with the action's manifest entry and its resource's labels.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "HeaderAction".
 */
export interface HeaderAction {
  /**
   * The resource's slug.
   */
  resource: string
  /**
   * The action's name.
   */
  action: string
  schema: ActionEntry
  /**
   * The resource's singular label.
   */
  resource_label: string
  /**
   * The resource's plural label.
   */
  resource_plural_label: string
}
/**
 * The manifest's `actor`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Actor".
 */
export interface Actor {
  /**
   * The actor's ID.
   */
  id: string
  /**
   * The name people see.
   */
  display_name: string
  kind: ActorKind
  /**
   * Its roles, sorted.
   */
  roles: string[]
  /**
   * Whether it may only read.
   */
  read_only: boolean
  access_mode: AccessMode
  /**
   * The person an agent acts for.
   */
  on_behalf_of: string | null
  /**
   * Whether it holds an admin role.
   */
  is_admin: boolean
  /**
   * Whether it may read the audit log.
   */
  can_read_audit: boolean
  /**
   * Whether it may manage API tokens.
   */
  can_manage_tokens: boolean
  /**
   * The roles it may give an agent or service that acts for nobody: its own, less the panel's
   * admin roles. Empty unless it may manage API tokens.
   */
  bot_roles: string[]
  /**
   * What the person may mint for their own agents, when they may.
   */
  personal_tokens: PersonalTokens | null
  /**
   * Whether the person may connect apps.
   */
  oauth: boolean
  /**
   * Whether the person holds an app connection.
   */
  has_oauth_tokens: boolean
  /**
   * The token the request came with.
   */
  token: OwnToken | null
  /**
   * Whether it may view the panel as someone else.
   */
  can_impersonate: boolean
  /**
   * The admin viewing as this actor.
   */
  impersonated_by: Impersonator | null
  /**
   * The view-as session this manifest was built in.
   */
  impersonation: ManifestImpersonation | null
}
/**
 * The personal-token rules a person mints under (`backroom::security::tokens::PersonalTokens`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PersonalTokens".
 */
export interface PersonalTokens {
  /**
   * The roles a token may carry.
   */
  roles: string[]
  max_mode: AccessMode
  /**
   * The longest lifetime, in seconds.
   */
  max_ttl_seconds: number
  /**
   * The most live tokens per person.
   */
  max_per_user: number
}
/**
 * The token a request came with (`backroom::acting::WhoToken`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OwnToken".
 */
export interface OwnToken {
  /**
   * The token ID.
   */
  id: string
  /**
   * Its name.
   */
  name: string
  /**
   * When it expires.
   */
  expires_at: string | null
}
/**
 * The admin viewing as another person.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Impersonator".
 */
export interface Impersonator {
  /**
   * The admin's ID.
   */
  id: string
  /**
   * Their name.
   */
  name: string
}
/**
 * A view-as session (`backroom::impersonation::ManifestImpersonation`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ManifestImpersonation".
 */
export interface ManifestImpersonation {
  /**
   * Whether changes are off.
   */
  read_only: boolean
  /**
   * When it ends.
   */
  expires_at: string
  from?: ImpersonationSource
}
/**
 * The panel a cross-panel view started on.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImpersonationSource".
 */
export interface ImpersonationSource {
  /**
   * Its id.
   */
  panel: string
  /**
   * Its brand.
   */
  name: string
  /**
   * Its web path.
   */
  url: string
}
/**
 * Display names by actor kind, then by actor ID (`backroom::actors::ActorNames`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ActorNames".
 */
export interface ActorNames {
  /**
   * People.
   */
  human: {
    [k: string]: string
  }
  /**
   * AI agents.
   */
  agent: {
    [k: string]: string
  }
  /**
   * Automated services.
   */
  service: {
    [k: string]: string
  }
}
/**
 * A field's rendering and write hints, in publication order.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AdminHints".
 */
export interface AdminHints {
  /**
   * The field's name.
   */
  name: string
  kind: FieldKind
  /**
   * Whether a value is required.
   */
  required: boolean
  /**
   * Whether the actor may write it.
   */
  writable: boolean
  /**
   * Whether the actor may write it on create.
   */
  writable_on_create: boolean
  /**
   * Whether the actor may write it on update.
   */
  writable_on_update: boolean
  /**
   * Never written.
   */
  read_only?: boolean
  /**
   * The list sorts by it.
   */
  sortable?: boolean
  /**
   * The list filters by it.
   */
  filterable?: boolean
  /**
   * Search covers it.
   */
  searchable?: boolean
  search_mode?: SearchMode
  /**
   * A list column by default.
   */
  show_in_list?: boolean
  /**
   * In the Columns menu, off by default.
   */
  list_optional?: boolean
  /**
   * The list edits it in place.
   */
  editable_on_index?: boolean
  /**
   * Computed by the app.
   */
  computed?: boolean
  /**
   * Raw JSON.
   */
  raw_json?: boolean
  relation?: RelationTarget
  /**
   * The input's placeholder.
   */
  placeholder?: string
  display?: Display
  summary?: SummaryOp
  hints?: CellHints
  /**
   * The panel that holds it.
   */
  panel?: string
  /**
   * The tab that holds it.
   */
  tab?: string
  span?: Span
  /**
   * Hidden on the record page.
   */
  hide_on_detail?: boolean
  /**
   * Hidden on the create form.
   */
  hide_on_create?: boolean
  /**
   * Hidden on the edit form.
   */
  hide_on_update?: boolean
  /**
   * Written, never read back.
   */
  write_only?: boolean
  /**
   * The field may carry a link.
   */
  link?: boolean
  /**
   * The author's help text.
   */
  help?: string
  options?: Dynamic
  /**
   * A presence toggle over a timestamp.
   */
  toggle?: boolean
  /**
   * The extension element that renders its control and value.
   */
  element?: string
  display_element?: DisplayElement
  visible_when?: Condition
  /**
   * A dependent select rendered as its raw value on a record section.
   */
  dependent_options?: boolean
  /**
   * Cleared when hidden (beside `visible_when`).
   */
  clear_when_hidden?: boolean
  /**
   * Required while shown (beside `visible_when`).
   */
  required_when_visible?: boolean
  readonly_when?: Condition
  required_when?: Condition
  server_value?: ServerValue
  /**
   * The field a generated slug comes from.
   */
  slug_from?: string
  /**
   * Whether the generated slug is ASCII.
   */
  slug_ascii?: boolean
  /**
   * The rules the SPA checks or names.
   */
  rules?: AdminRule[]
  /**
   * A decimal's lower bound, exactly as declared.
   */
  minimum?: string
  /**
   * A decimal's upper bound, exactly as declared.
   */
  maximum?: string
  int_range?: IntRange
  file?: FileHints
  /**
   * The schema of a create, when it differs from the read schema.
   */
  create_schema?: {
    [k: string]: unknown
  }
  /**
   * The schema of an update, when it differs from the read schema.
   */
  update_schema?: {
    [k: string]: unknown
  }
  relation_kind?: RelationKind
  many?: ManyHints
  inline?: InlineHints
  via?: ViaHints
  aggregate?: AggregateHints
  picker?: PickerHints
  /**
   * The actor may create the target beside the picker.
   */
  create_inline?: boolean
  /**
   * The `purpose` values the field's options take, `display` first.
   */
  option_purposes?: OptionPurpose[]
  /**
   * The operators a filter on the field takes, on a field the actor may filter by.
   */
  filter_operators?: FilterOperator[]
}
/**
 * A belongs-to field's target (`backroom::schema::RelationDef`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationTarget".
 */
export interface RelationTarget {
  /**
   * The target resource's slug.
   */
  target_resource: string
  /**
   * The target field shown as the option label.
   */
  display_field: string
}
/**
 * Presentation hints that combine with any display (`backroom::schema::CellHints`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "CellHints".
 */
export interface CellHints {
  /**
   * A copy button beside the value.
   */
  copyable?: boolean
  /**
   * Text cut to this many characters.
   */
  truncate?: number
  /**
   * The text a link shows instead of the URL.
   */
  link_label?: string
  /**
   * A code value's language.
   */
  code_lang?: string
  /**
   * What an empty value (`null` or `""`) shows instead of "—", trimmed.
   */
  empty_label?: string
  /**
   * A short explanation of the column, offered beside its list header, trimmed.
   */
  tooltip?: string
}
/**
 * The extension element that renders a field's value read-only (`backroom::DisplayElement`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DisplayElement".
 */
export interface DisplayElement {
  /**
   * The custom element's tag, declared with `Extension::element`.
   */
  tag: string
  /**
   * The index column's narrowest width, in rem.
   */
  min_width?: number
  /**
   * The index column's share of spare width.
   */
  grow?: number
}
/**
 * An integer controller's signed range.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "IntRange".
 */
export interface IntRange {
  /**
   * The lowest value.
   */
  min: number
  /**
   * The highest value.
   */
  max: number
}
/**
 * A file field's hints (`backroom::files::FileDef::admin_json`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FileHints".
 */
export interface FileHints {
  /**
   * It is an image.
   */
  image: boolean
  /**
   * The MIME types it accepts.
   */
  accept: string[]
  /**
   * The extensions it accepts.
   */
  extensions: string[]
  /**
   * The largest file, in bytes.
   */
  max_size: number
  /**
   * It is served publicly.
   */
  public: boolean
}
/**
 * A many field's hints.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ManyHints".
 */
export interface ManyHints {
  mode: ManyMode
  /**
   * The most keys a reply carries.
   */
  max_items: number
  /**
   * The related resource.
   */
  target: string
  /**
   * The pivot columns.
   */
  pivot: PivotColumn[]
  /**
   * Whether an agent's or a service's detach waits for approval.
   */
  detach_needs_approval_for_bots: boolean
  /**
   * A tab's chosen columns, when it has some.
   */
  columns?: string[]
}
/**
 * A pivot column of a many relation.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PivotColumn".
 */
export interface PivotColumn {
  /**
   * The column's name.
   */
  name: string
  /**
   * Its label.
   */
  label: string
  /**
   * Its value's schema.
   */
  schema: {
    [k: string]: unknown
  }
}
/**
 * An inline field's rows as the actor may edit them (`x-admin.inline`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "InlineHints".
 */
export interface InlineHints {
  /**
   * The child resource's slug.
   */
  resource: string
  /**
   * The child's key field.
   */
  key: string
  /**
   * The most rows the set holds.
   */
  max_items: number
  /**
   * Whether the actor may add rows.
   */
  can_create: boolean
  /**
   * Whether the actor may change stored rows.
   */
  can_update: boolean
  /**
   * Whether the actor may remove stored rows.
   */
  can_delete: boolean
  /**
   * Whether the actor may move rows.
   */
  reorderable: boolean
  /**
   * The child's column that holds the parent's key, for an actor who may filter the child's
   * list by it.
   */
  foreign_key?: string
  /**
   * The child column the rows are ordered by, for an actor who reads it.
   */
  order_by?: string
}
/**
 * A field read through belongs-to hops.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ViaHints".
 */
export interface ViaHints {
  /**
   * The first hop's resource.
   */
  resource: string
  /**
   * The first hop's foreign key.
   */
  field: string
  /**
   * How many hops it takes.
   */
  hops: number
}
/**
 * A count or sum over related rows.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AggregateHints".
 */
export interface AggregateHints {
  op: AggregateOp
  /**
   * The resource it reads.
   */
  resource: string
}
/**
 * A belongs-to field whose picker lists its write set.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PickerHints".
 */
export interface PickerHints {
  /**
   * Always `write`.
   */
  purpose: 'write'
  /**
   * The form's controller columns.
   */
  with: string[]
}
/**
 * `409 already_ran`: the envelope, plus the first run's secret without its value and how that
 * run ended (`BackroomError::AlreadyRan`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AlreadyRanEnvelope".
 */
export interface AlreadyRanEnvelope {
  error: ErrorDetail
  reveal?: WithheldReveal
  /**
   * How the first run ended (`completed`).
   */
  outcome?: string
}
/**
 * The inside of [`ErrorEnvelope`]. `key` and `params` travel together.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ErrorDetail".
 */
export interface ErrorDetail {
  /**
   * The machine-readable code (`not_found`, `validation_failed`, ..).
   */
  code: string
  /**
   * The message, in English.
   */
  message: string
  /**
   * The message's catalog key, when it has one.
   */
  key?: string
  /**
   * The key's parameters.
   */
  params?: {
    [k: string]: unknown
  }
  /**
   * The field messages, in English, by field name.
   */
  fields?: {
    [k: string]: string[]
  }
  /**
   * The field messages' keys, index for index (`null` for a message without a key). Present
   * only when at least one message has a key.
   */
  field_keys?: {
    [k: string]: (MessageRef | null)[]
  }
  /**
   * The nested problems (a `422` with paths into field values).
   */
  paths?: PathProblem[]
  /**
   * The request's trace ID.
   */
  trace_id?: string
  /**
   * On a `409 record_changed`: the record's version now, which a retry sends once it has read
   * the record again (absent when the caller can no longer read it).
   */
  current_version?: string
  /**
   * Current panel date on a day conflict.
   */
  today?: string
  /**
   * Current projected conditions on a day conflict.
   */
  conditions?: ConditionState[]
  /**
   * On a `409 stale_context`: the keys the caller sent a version for that changed since.
   */
  stale?: string[]
  /**
   * On a `403 nothing_runnable`, or a `409 stale_context` of an action that skips what it
   * can't run: every target the request couldn't run, each with why.
   */
  rejected?: SkippedTarget[]
  /**
   * On a `429 budget_exceeded` or a `422 budget_cost_exceeds_limit`: the guardrail budget
   * (`mutations_per_hour`, `targets_per_hour`, `denied_burst`, `action:<resource>.<action>`, or an `owner.`
   * one).
   */
  budget?: string
  /**
   * That budget's size.
   */
  limit?: number
  /**
   * On a `429 budget_exceeded`: the seconds until a call of the same size fits again.
   */
  retry_after?: number
}
/**
 * A catalog key with its parameters (`backroom::i18n::Text::key_json`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "MessageRef".
 */
export interface MessageRef {
  /**
   * The catalog key.
   */
  key: string
  /**
   * Its parameters.
   */
  params: {
    [k: string]: unknown
  }
}
/**
 * A problem inside a field's value (`backroom::fields::FieldError`, plus its message's key).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PathProblem".
 */
export interface PathProblem {
  /**
   * The top-level field.
   */
  field: string
  /**
   * Where inside the field's value (empty: the value itself).
   */
  path: PathSegment[]
  /**
   * What is wrong, in English.
   */
  message: string
  /**
   * The message's catalog key, when it has one.
   */
  key?: string
  /**
   * The key's parameters.
   */
  params?: {
    [k: string]: unknown
  }
}
/**
 * Literal rules and their current decisions.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ConditionState".
 */
export interface ConditionState {
  /**
   * The target field.
   */
  field: string
  visible_when?: Condition
  readonly_when?: Condition
  required_when?: Condition
  /**
   * Visible.
   */
  visible: boolean
  /**
   * Whether the stored read-only gate holds.
   */
  readonly: boolean
  /**
   * Required.
   */
  required: boolean
}
/**
 * A secret that isn't shown here (`backroom::action::WithheldReveal`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "WithheldReveal".
 */
export interface WithheldReveal {
  /**
   * The secret's label.
   */
  label: string
  /**
   * Always `true`.
   */
  withheld: true
  /**
   * Why the value isn't shown.
   */
  reason: string
}
/**
 * `GET /approvals?view=waiting|history`: one page of an inbox view.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ApprovalInboxPage".
 */
export interface ApprovalInboxPage {
  /**
   * The requests.
   */
  data: ApprovalView[]
  /**
   * This page.
   */
  page: number
  /**
   * Rows per page.
   */
  per_page: number
  /**
   * Whether another request follows.
   */
  has_more: boolean
  actors: ActorNames
}
/**
 * An approval as one viewer sees it (`backroom::approvals::ApprovalView`, with the stored
 * `Approval`'s serialized fields inline).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ApprovalView".
 */
export interface ApprovalView {
  /**
   * ID.
   */
  id: string
  /**
   * The requester's idempotency key.
   */
  idempotency_key: string
  /**
   * The resource.
   */
  resource_slug: string
  /**
   * The action.
   */
  action_name: string
  side_effect: SideEffect
  /**
   * The targets the viewer may see (at most 100).
   */
  target_ids: string[]
  /**
   * The frozen input, as the action declared it.
   */
  input: unknown
  /**
   * A redacted preview of the targets and the input.
   */
  diff_preview: DiffPreview | null
  /**
   * The roles that may decide.
   */
  approver_roles: string[]
  status: ApprovalStatus
  /**
   * The requester.
   */
  requested_by_id: string
  requested_by_kind: ActorKind
  /**
   * The requester's roles when it asked.
   */
  requested_roles: string[]
  /**
   * The requester's token.
   */
  requested_token_id: string | null
  /**
   * The approver.
   */
  approved_by_id: string | null
  /**
   * Why it was rejected, denied or failed.
   */
  decision_reason: string | null
  /**
   * The stored result, as this viewer may see it.
   */
  result: unknown
  /**
   * The decision deadline.
   */
  expires_at: string
  /**
   * When it ended.
   */
  decided_at: string | null
  /**
   * When it was requested.
   */
  created_at: string
  /**
   * The run it handed off to.
   */
  run_id: string | null
  /**
   * The surface it arrived through.
   */
  surface: Surface | null
  /**
   * The request's trace ID.
   */
  trace_id: string | null
  /**
   * The person a delegated requester acts for.
   */
  on_behalf_of: string | null
  /**
   * The person who confirms a self-confirmation request.
   */
  confirm_by_id: string | null
  /**
   * Why the requester asks, in their own words.
   */
  request_reason: string | null
  provenance: Provenance
  /**
   * Who decided it.
   */
  decided_by_id: string | null
  /**
   * How it ended (`null` while pending).
   */
  decision_kind: DecisionKind | null
  decision: Decision
  /**
   * The viewer may take the request back now.
   */
  can_withdraw: boolean
  /**
   * How many targets it names.
   */
  target_count: number
  /**
   * More targets than `target_ids` shows.
   */
  target_ids_truncated: boolean
  /**
   * The frozen list query of an "all matching" request, for viewers who may list it.
   */
  target_query: TargetQuery | null
  /**
   * It has a query the viewer may not see.
   */
  target_query_hidden: boolean
  /**
   * A stored result exists that this view doesn't carry.
   */
  result_withheld: boolean
  /**
   * The run it handed off to, for viewers who may see that run.
   */
  run: RunLink | null
  /**
   * `decision_reason`'s message key and params, when the kernel worded it for this view.
   */
  decision_reason_i18n?: MessageRef | null
  /**
   * How many targets the request named when some couldn't run (or an "all matching" query
   * matched); `target_count` of them will run.
   */
  matched_count: number | null
  /**
   * The targets frozen out at the request (an action that skips what it can't run), counted by
   * the reason this viewer may see (`null` otherwise).
   */
  skips: SkipCount[]
  /**
   * Those of them this viewer may open now, each with why when the viewer may read it.
   */
  rejected: SkippedTarget[]
  /**
   * The action's label now (`null`: the app no longer has the action).
   */
  action_label: string | null
  /**
   * The action's description now, also for a viewer who can't run it.
   */
  action_description: string | null
  /**
   * The targets whose values, as this viewer sees them, changed since the request (`null`: not
   * compared). Only a single read of a pending request compares them.
   */
  changed_since: ChangedTarget[] | null
}
/**
 * An approval's preview as a viewer reads it (`backroom::approvals::Approval::diff_preview`): the
 * targets' snapshots and the input when it was requested, and the planned changes or a relation's
 * keys, each as the viewer may see them now. Every key is optional: what a request stored depends
 * on its action and its age.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DiffPreview".
 */
export interface DiffPreview {
  /**
   * The first 100 targets' snapshots, each `{}` where the viewer may not open the record.
   */
  targets?: {
    [k: string]: unknown
  }[]
  /**
   * The input, as the action declared it.
   */
  input?: unknown
  /**
   * How many records an "all matching" request named.
   */
  targets_total?: number
  /**
   * How many targets the request had: the records an "all matching" query matched when it was
   * requested, or every key a request that skips what it can't run sent, the skipped ones
   * included.
   */
  matched?: number
  /**
   * The changes the action planned, per target the viewer may open.
   */
  changes?: PreviewChange[]
  /**
   * The columns the planned changes read.
   */
  changes_columns?: string[]
  /**
   * How many of the planned changes' columns this viewer may not read, at least `1` (present
   * only when the changes are hidden).
   */
  changes_hidden?: number
  /**
   * A relation request's keys, by relation.
   */
  relations?: {
    [k: string]: RelationPreview
  }
  /**
   * An import commit's counts, columns and file (its only key: an import shows no row).
   */
  import?: ImportPreview | null
}
/**
 * One target's planned changes.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PreviewChange".
 */
export interface PreviewChange {
  /**
   * The target's key (absent when the viewer may not read keys).
   */
  id?: unknown
  /**
   * Each changed field's values, in the order the action planned them.
   */
  fields: {
    [k: string]: PreviewFieldChange
  }
}
/**
 * A changed field's values, before and after.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PreviewFieldChange".
 */
export interface PreviewFieldChange {
  /**
   * The value now.
   */
  before: unknown
  /**
   * The value the action plans.
   */
  after: unknown
}
/**
 * A relation request's keys as the viewer sees them now: hidden keys are dropped with no count.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationPreview".
 */
export interface RelationPreview {
  /**
   * The keys it attaches.
   */
  attach: RelationPreviewKey[]
  /**
   * The keys it detaches.
   */
  detach: RelationPreviewKey[]
  /**
   * The field is redacted: no keys show (present only when it is).
   */
  redacted?: boolean
}
/**
 * A related record's key, with its title when the viewer reads one.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationPreviewKey".
 */
export interface RelationPreviewKey {
  /**
   * The key.
   */
  id: unknown
  /**
   * Its title.
   */
  title?: unknown
}
/**
 * What an approver sees of an `@import` request: counts, columns and the file, never a row.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportPreview".
 */
export interface ImportPreview {
  /**
   * The related columns used for this file, without their values.
   */
  lookups?: ImportLookup[]
  /**
   * The check run.
   */
  check: string
  mode: ImportMode
  format: ImportFormat
  /**
   * The field rows are matched on.
   */
  match_on: string | null
  file: ImportFile
  /**
   * The fields it writes.
   */
  columns: string[]
  /**
   * Data records.
   */
  rows: number
  /**
   * Rows the check found it would write.
   */
  would_write: number
  /**
   * The most rows the commit may write: what is approved.
   */
  write_bound: number
  /**
   * Rows the check refused.
   */
  invalid: number
}
/**
 * A lookup used by a pending import.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportLookup".
 */
export interface ImportLookup {
  /**
   * Destination field.
   */
  field: string
  /**
   * Related column.
   */
  lookup: string
}
/**
 * The imported file.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportFile".
 */
export interface ImportFile {
  /**
   * The client's name for it.
   */
  name: string
  /**
   * Bytes.
   */
  size: number
  /**
   * The SHA-256 of its bytes, in lowercase hex.
   */
  sha256: string
}
/**
 * Where a request came from.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Provenance".
 */
export interface Provenance {
  /**
   * The surface it arrived through.
   */
  surface: Surface | null
  /**
   * The request's trace ID.
   */
  trace_id: string | null
  /**
   * The requester's token name.
   */
  token_name: string | null
}
/**
 * Whether the viewer may decide, and why not.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Decision".
 */
export interface Decision {
  /**
   * The viewer may approve or reject it now.
   */
  can_decide: boolean
  /**
   * Why not.
   */
  reason: string | null
  /**
   * Which reason it is (`expired`, `not_human`, `read_only`, `role`, `self`, `sight`).
   */
  reason_code?: string
}
/**
 * The frozen list query of an "all matching" request (`backroom::approvals::TargetQuery`). Each
 * key is left out when unset.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TargetQuery".
 */
export interface TargetQuery {
  /**
   * The search term.
   */
  q?: string
  /**
   * Filter conditions, as MCP `{slug}_list` takes them.
   */
  filters?: {
    [k: string]: unknown
  }
  /**
   * A preset view.
   */
  view?: string
  /**
   * Named-filter inputs.
   */
  inputs?: {
    [k: string]: unknown
  }
}
/**
 * An approval's `run`: the run it handed off to.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunLink".
 */
export interface RunLink {
  /**
   * The run's ID.
   */
  id: string
  status: RunStatus
  progress: RunProgress
}
/**
 * A run's counts.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunProgress".
 */
export interface RunProgress {
  /**
   * How many targets the body works through, when it said.
   */
  total: number | null
  /**
   * Done.
   */
  done: number
  /**
   * Failed.
   */
  failed: number
  /**
   * Skipped.
   */
  skipped: number
}
/**
 * A target that changed since it was requested, as this viewer sees it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ChangedTarget".
 */
export interface ChangedTarget {
  /**
   * The record.
   */
  id: string
  /**
   * The fields whose values differ, by name.
   */
  fields: string[]
}
/**
 * `GET /approvals`: the requests the caller may see, with their actors' names.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ApprovalList".
 */
export interface ApprovalList {
  /**
   * The requests.
   */
  data: ApprovalView[]
  actors: ActorNames
}
/**
 * `GET /approvals/{id}` and a decision's reply.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ApprovalOne".
 */
export interface ApprovalOne {
  data: ApprovalView
  actors: ActorNames
}
/**
 * The receipt of a request that waits for an approval or a confirmation (HTTP `202`,
 * `backroom::approvals::ApprovalReceipt`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ApprovalReceipt".
 */
export interface ApprovalReceipt {
  status: ApprovalReceiptStatus
  /**
   * The approval ID.
   */
  approval_id: string
  /**
   * The decision deadline.
   */
  expires_at: string
  /**
   * The person who confirms it, for a confirmation request.
   */
  confirm_by: string | null
  /**
   * The roles whose holders decide an org request (empty for a confirmation request).
   */
  approver_roles: string[]
  /**
   * The run an approved queued request handed off to.
   */
  run_id?: string
  run?: RunView
}
/**
 * A run as one viewer may see it (`backroom::runs::RunView`). Lists leave out `result`, `note`,
 * `outcomes` and `target_ids` (`null`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunView".
 */
export interface RunView {
  /**
   * ID.
   */
  id: string
  /**
   * The resource.
   */
  resource: string
  /**
   * The action.
   */
  action: string
  /**
   * The action's label.
   */
  action_label: string
  status: RunStatus
  progress: RunProgress
  /**
   * Queued for more than 30 s.
   */
  waiting_for_worker: boolean
  /**
   * The requester.
   */
  requested_by: string
  requested_by_kind: ActorKind
  /**
   * The approval it was born from.
   */
  approval_id: string | null
  /**
   * The approver.
   */
  approved_by: string | null
  /**
   * How many targets it runs on.
   */
  target_count: number
  /**
   * How many records its query matched.
   */
  matched_count: number | null
  /**
   * Target IDs inside the viewer's scope.
   */
  target_ids: string[] | null
  /**
   * More than `target_ids` lists.
   */
  target_ids_truncated: boolean
  /**
   * The frozen list query, for viewers who may list it.
   */
  target_query: TargetQuery | null
  /**
   * It has a query the viewer may not see.
   */
  target_query_hidden: boolean
  /**
   * Per-target outcomes inside the viewer's scope.
   */
  outcomes: RunOutcomes | null
  /**
   * More outcomes than the lists keep.
   */
  outcomes_truncated: boolean
  /**
   * Skipped targets by reason.
   */
  skips: SkipCount[]
  /**
   * Why it ended badly.
   */
  error: RunError | null
  /**
   * The body's latest note.
   */
  note: string | null
  /**
   * The stored result, as this viewer may see it.
   */
  result: unknown
  /**
   * Stored output exists that this viewer isn't shown.
   */
  result_withheld: boolean
  /**
   * The viewer's own unread notice about this run.
   */
  notification_id: string | null
  /**
   * When it was queued.
   */
  queued_at: string
  /**
   * When it started.
   */
  started_at: string | null
  /**
   * When it ended.
   */
  finished_at: string | null
  /**
   * When a cancel was asked for.
   */
  cancel_requested_at: string | null
  /**
   * Whether the viewer may cancel it now.
   */
  can_cancel: boolean
}
/**
 * Per-target outcomes, each list capped.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunOutcomes".
 */
export interface RunOutcomes {
  /**
   * Failed targets.
   */
  failed: FailedTarget[]
  /**
   * Skipped targets.
   */
  skipped: SkippedTarget[]
}
/**
 * A failed target.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FailedTarget".
 */
export interface FailedTarget {
  /**
   * Its key.
   */
  id: string
  /**
   * Why.
   */
  reason: string | null
}
/**
 * Why a run ended badly.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunError".
 */
export interface RunError {
  /**
   * The machine code.
   */
  code: string
  /**
   * The message, for the entitled requester.
   */
  message: string | null
  /**
   * The message's key.
   */
  key?: string
  /**
   * The key's params.
   */
  params?: unknown
}
/**
 * A published artifact as the viewer sees it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ArtifactMeta".
 */
export interface ArtifactMeta {
  /**
   * The file name.
   */
  name: string
  /**
   * Its content type.
   */
  type: string
  /**
   * Its size in bytes.
   */
  size: number
}
/**
 * The assistant of someone who has it (`assistant` in `GET /schema`). Configuration only, so the
 * `ETag` never moves with a trip or a spent quota.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AssistantManifest".
 */
export interface AssistantManifest {
  /**
   * What the panel calls it, when the app gave it a name.
   */
  name?: string
  /**
   * What an empty conversation says.
   */
  welcome?: string
  /**
   * Prompts an empty conversation offers.
   */
  suggestions?: string[]
  /**
   * The longest prompt, in characters.
   */
  max_prompt_chars: number
  /**
   * The most earlier turns a prompt may come with.
   */
  max_turns: number
  /**
   * The most characters those turns hold together.
   */
  max_history_chars: number
  max_mode: AccessMode
}
/**
 * A stored audit row (`backroom::audit::AuditLog`, without its panel).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AuditLog".
 */
export interface AuditLog {
  /**
   * ID.
   */
  id: string
  /**
   * The request's trace ID.
   */
  trace_id: string
  surface: Surface
  /**
   * The acting principal.
   */
  actor_id: string
  actor_kind: ActorKind
  /**
   * The Bearer token used.
   */
  token_id: string | null
  /**
   * The original requester, for an approval's execution.
   */
  requested_by_id: string | null
  /**
   * Its kind.
   */
  requested_by_kind: ActorKind | null
  /**
   * The approver.
   */
  approved_by_id: string | null
  /**
   * The admin who acted as `actor_id`, while impersonating.
   */
  impersonator_id: string | null
  /**
   * The person a delegated agent acted for.
   */
  on_behalf_of: string | null
  /**
   * A token actor's access mode.
   */
  access_mode: string | null
  /**
   * The event's name.
   */
  event: string
  /**
   * The resource.
   */
  resource_slug: string | null
  /**
   * The record's key.
   */
  record_id: string | null
  /**
   * The record the event is about, when there is exactly one.
   */
  subject_id: string | null
  /**
   * That record's title when it was written.
   */
  subject_title: string | null
  /**
   * The action.
   */
  action_name: string | null
  outcome: AuditOutcome
  /**
   * The redacted state before: the declared fields an event chose to keep.
   */
  before: unknown
  /**
   * The redacted state after.
   */
  after: unknown
  /**
   * When it happened.
   */
  created_at: string
}
/**
 * `GET /audit`: a page of audit rows, newest first, with their actors' names.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "AuditPage".
 */
export interface AuditPage {
  /**
   * The rows.
   */
  data: AuditLog[]
  /**
   * 1-based page.
   */
  page: number
  /**
   * Rows per page.
   */
  per_page: number
  /**
   * Total matching rows, when counted.
   */
  total: number | null
  actors: ActorNames
}
/**
 * One sidebar badge (`backroom::filters::Badge`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Badge".
 */
export interface Badge {
  /**
   * The count.
   */
  count: number
  /**
   * Whether it is exact.
   */
  exact: boolean
  tone: Tone
  /**
   * The view it counts (`null` for a whole-resource badge).
   */
  view: string | null
  /**
   * The view's label.
   */
  label: string | null
}
/**
 * `GET /badges`: the sidebar's badges, by resource slug and by page ID.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Badges".
 */
export interface Badges {
  /**
   * By resource slug.
   */
  data: {
    [k: string]: Badge
  }
  /**
   * By page ID.
   */
  pages: {
    [k: string]: Badge
  }
}
/**
 * A banner's wire form (`backroom::banner::Banner::wire`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Banner".
 */
export interface Banner {
  /**
   * 1–64 of `[A-Za-z0-9._-]`.
   */
  id: string
  tone: Tone
  /**
   * The message, trimmed.
   */
  message: string
  /**
   * A link after the message, dropped when it isn't safe.
   */
  link: BannerLink | null
  /**
   * Whether people may dismiss it.
   */
  dismissible: boolean
}
/**
 * A banner's link.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BannerLink".
 */
export interface BannerLink {
  /**
   * 1–40 characters.
   */
  label: string
  /**
   * A path on this host or an `http(s)` URL.
   */
  href: string
}
/**
 * `GET /banner`: the panel's banner, or `null` when there is none to show.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BannerReply".
 */
export interface BannerReply {
  /**
   * The banner.
   */
  banner: Banner | null
}
/**
 * A board filter (`backroom::board_filter::BoardFilter::manifest`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardFilterEntry".
 */
export interface BoardFilterEntry {
  /**
   * The filter's name.
   */
  name: string
  /**
   * Its label.
   */
  label: string
  kind: BoardFilterKind
  /**
   * Whether a select takes several values.
   */
  multiple: boolean
  options: BoardFilterOptions
  /**
   * Its default: a range, one value or several, or `null`.
   */
  default: BoardFilterDefault | null
  /**
   * A dates filter's ranges, in the panel's order (any `Nd` and `YYYY-MM-DD..YYYY-MM-DD` work
   * too).
   */
  presets?: Range[]
}
/**
 * A board filter's option.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardFilterOption".
 */
export interface BoardFilterOption {
  /**
   * The value.
   */
  value: string
  /**
   * Its label.
   */
  label: string
}
/**
 * A governance tile on a board.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardGovernance".
 */
export interface BoardGovernance {
  /**
   * `governance:<tile>`.
   */
  id: string
  /**
   * Always `governance`.
   */
  kind: 'governance'
  tile: GovernanceTile
  /**
   * Its title.
   */
  title: string
  /**
   * The columns it spans.
   */
  span: number
  /**
   * The rows it spans.
   */
  rows: number
  /**
   * Its refresh interval in seconds.
   */
  poll: number | null
}
/**
 * A widget on a board.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardWidget".
 */
export interface BoardWidget {
  /**
   * The widget's id.
   */
  id: string
  /**
   * Always `widget`.
   */
  kind: 'widget'
  /**
   * Its title.
   */
  title: string
  shape: Shape
  span: Span
  /**
   * The rows it spans.
   */
  rows: number
  /**
   * Its refresh interval in seconds.
   */
  poll: number | null
  /**
   * The ranges it offers.
   */
  ranges: Range[]
  /**
   * The default range.
   */
  range: Range | null
  /**
   * The board filters it reads.
   */
  filters: string[]
  /**
   * How long the board caches it, in seconds.
   */
  cache_secs: number | null
  /**
   * A stats card's capacity.
   */
  stats: number | null
  /**
   * The extension element that renders it.
   */
  element?: string
}
/**
 * A resource's metric on a board.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardMetric".
 */
export interface BoardMetric {
  /**
   * `metric:<slug>:<name>`.
   */
  id: string
  /**
   * Always `metric`.
   */
  kind: 'metric'
  /**
   * The resource's slug.
   */
  resource: string
  /**
   * The metric's name.
   */
  metric: string
  /**
   * Its title.
   */
  title: string
  shape: Shape
  span: Span
  /**
   * The rows it spans.
   */
  rows: number
  /**
   * Its refresh interval in seconds.
   */
  poll: number | null
  /**
   * The ranges it offers (none when the board's dates bind it).
   */
  ranges: Range[]
  /**
   * The default range (`null` when the board's dates bind it).
   */
  range: Range | null
  /**
   * The board filters it reads.
   */
  filters: string[]
  /**
   * How long the board caches it, in seconds.
   */
  cache_secs: number | null
  /**
   * Always `null`.
   */
  stats: null
}
/**
 * A board section.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BoardSection".
 */
export interface BoardSection {
  /**
   * Always `board`.
   */
  kind: 'board'
  /**
   * The grid's columns.
   */
  columns: number
  flow: Flow
  /**
   * The default refresh interval in seconds.
   */
  poll: number | null
  /**
   * The items the actor may see.
   */
  items: BoardItem[]
  /**
   * Live resource lists below the grid, in declaration order.
   */
  resource_lists?: ResourceListEntry[]
}
/**
 * A live, independently paged resource list on a board.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceListEntry".
 */
export interface ResourceListEntry {
  /**
   * Local to this board.
   */
  id: string
  /**
   * Card heading.
   */
  label: string
  /**
   * Resource slug.
   */
  resource: string
  /**
   * Encoded view, sort and field conditions, without a leading question mark.
   */
  query: string
  /**
   * Rows per page.
   */
  per_page: number
  /**
   * Whether this actor can search the list.
   */
  search: boolean
  /**
   * Declared or preset columns readable by the actor.
   */
  columns?: string[] | null
}
/**
 * What the shell page tells the SPA before its first request.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Bootstrap".
 */
export interface Bootstrap {
  /**
   * The panel's id.
   */
  panel: string
  /**
   * The session API's base path.
   */
  apiBase: string
  /**
   * Where the bundle's assets are served.
   */
  assetsBase: string
  /**
   * The panel's web path.
   */
  webPath: string
  /**
   * The brand.
   */
  brand: string
  /**
   * Where sign-out posts.
   */
  logoutUrl: string | null
  /**
   * The logo: a path on this host or an `https` URL.
   */
  logo: string | null
  /**
   * The accent colour (`#rgb` or `#rrggbb`).
   */
  accent: string | null
  /**
   * The environment ribbon.
   */
  environment: Environment | null
  /**
   * A truncated hash of the session: the session half of the caches' identity.
   */
  session_key: string | null
  /**
   * The identity the page was rendered for (`null` without a signed-in viewer).
   */
  identity: string | null
  /**
   * The `ETag` `GET /schema` answers this viewer with, as the page was built (`null` without a
   * signed-in viewer). A tab whose stored schema carries the same tag uses it without asking.
   */
  schema_etag: string | null
  /**
   * The resolved language.
   */
  locale: string
  /**
   * The registered languages, English first.
   */
  locales: LocaleChoice[]
  /**
   * The catalog to fetch (`null` for English).
   */
  catalogUrl: string | null
  /**
   * The spinner's label, in the page's language.
   */
  loadingLabel: string
  /**
   * The panels this person may enter, when more than one.
   */
  panels?: PanelChoice[]
  banner?: FirstBanner
  /**
   * The panel's extensions, when it has any.
   */
  extensions?: ExtensionBoot[]
}
/**
 * The environment ribbon: its label, and whether it warns.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Environment".
 */
export interface Environment {
  /**
   * The label.
   */
  label: string
  /**
   * It warns (production-like).
   */
  warning: boolean
}
/**
 * A language of the menu.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "LocaleChoice".
 */
export interface LocaleChoice {
  /**
   * The locale code.
   */
  locale: string
  /**
   * Its name, in itself.
   */
  name: string
}
/**
 * A panel of the switcher.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PanelChoice".
 */
export interface PanelChoice {
  /**
   * The panel's id.
   */
  id: string
  /**
   * Its brand, in this page's language.
   */
  name: string
  /**
   * Its web path.
   */
  webPath: string
  /**
   * It is this panel.
   */
  current: boolean
}
/**
 * The bootstrap's banner: the `GET /banner` reply and its `ETag`, which the SPA revalidates with.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FirstBanner".
 */
export interface FirstBanner {
  body: BannerReply
  /**
   * Its `ETag` (quoted).
   */
  etag: string
}
/**
 * An extension as the shell names it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ExtensionBoot".
 */
export interface ExtensionBoot {
  /**
   * Its id.
   */
  id: string
  /**
   * The custom element tags it declares.
   */
  elements: string[]
  /**
   * Its stylesheets' URLs.
   */
  stylesheets: string[]
  /**
   * Its lazy entry modules (present only when it has some).
   */
  lazy?: LazyModuleBoot[]
  /**
   * It has no eager entry module (present only when true).
   */
  lazy_only?: true
}
/**
 * A lazy entry module as the shell names it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "LazyModuleBoot".
 */
export interface LazyModuleBoot {
  /**
   * Its versioned URL.
   */
  url: string
  /**
   * The custom element tags it defines.
   */
  elements: string[]
}
/**
 * One guardrail budget and how much of it is used (`backroom::guardrails::BudgetUse`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "BudgetUse".
 */
export interface BudgetUse {
  /**
   * The budget (`mutations_per_hour`, `targets_per_hour`, `denied_burst`, or an `owner.` one).
   */
  name: string
  /**
   * Its size.
   */
  limit: number
  /**
   * What the rolling window holds now (approximate).
   */
  used: number
  /**
   * The rolling window, in seconds.
   */
  window_seconds: number
}
/**
 * A chart: columnar series over categories.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ChartData".
 */
export interface ChartData {
  chart: ChartKind
  /**
   * Bars stack.
   */
  stacked: boolean
  /**
   * Bars run horizontally.
   */
  horizontal: boolean
  x: XAxis
  /**
   * Civil dates (`2026-12-01`) or labels.
   */
  categories: string[]
  /**
   * The series.
   */
  series: Series[]
  format: Format
  /**
   * The total over the categories.
   */
  total: Num | null
  /**
   * What `total` stands for when it isn't a sum or a count (absent for those).
   */
  total_kind?: TotalKind | null
  /**
   * The previous period: `values` aligned with the categories draw as a dashed overlay.
   */
  compare: Compare | null
  /**
   * Up to four header figures (they replace `total` in the header).
   */
  stats?: ChartStat[]
  /**
   * The chart's table shows below it (never on a sparkline).
   */
  with_table?: boolean
  /**
   * A line over stacked bars at each category's total.
   */
  total_line?: boolean
  /**
   * Each category's exact total over every series, hidden ones included (null where every
   * series is a gap).
   */
  totals?: (Num | null)[] | null
  /**
   * A tone per category, when the categories are a badged field's values: a donut's slices wear
   * the badges' colours. Empty for any other chart.
   */
  tones?: (Tone | null)[]
  /**
   * How a number x axis reads (a scatter's); `format` is the y axis's.
   */
  x_format?: Format | null
  /**
   * The x axis' name (a scatter's tooltip and table).
   */
  x_label?: string | null
  /**
   * The y axis' name.
   */
  y_label?: string | null
}
/**
 * One series of a chart: values aligned with the categories.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Series".
 */
export interface Series {
  /**
   * Stable key.
   */
  key: string
  /**
   * Label (legend, tooltip, table).
   */
  label: string
  /**
   * One value per category; `None` is a gap.
   */
  values: (Num | null)[]
  /**
   * A status tone for the series (never a fallback colour).
   */
  tone: Tone | null
  /**
   * The series starts hidden (the legend still shows it).
   */
  hidden?: boolean
  /**
   * A scatter series' points (`values` is then empty).
   */
  points?: ScatterPoint[]
}
/**
 * One point of a scatter series.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ScatterPoint".
 */
export interface ScatterPoint {
  x: Num
  y: Num
  /**
   * What the point is (a product's name), shown in its tooltip and the table.
   */
  label?: string | null
}
/**
 * A comparison with an earlier period.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Compare".
 */
export interface Compare {
  /**
   * What the comparison is, such as "vs previous 30 days".
   */
  label: string
  /**
   * The earlier period's value.
   */
  value: Num | null
  /**
   * The change in percent; `None` when the earlier value is zero or missing.
   */
  change: number | null
  /**
   * For charts: the earlier period's values aligned with the categories (the dashed overlay).
   */
  values: (Num | null)[] | null
}
/**
 * One figure in a chart's header, such as "Average 12.4".
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ChartStat".
 */
export interface ChartStat {
  /**
   * What it is.
   */
  label: string
  /**
   * The value; `None` shows "—".
   */
  value: Num | null
  format: Format
  /**
   * Its tone.
   */
  tone: Tone | null
}
/**
 * One choice of a computed option input (`backroom::action::Choice`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Choice".
 */
export interface Choice {
  value: ChoiceValueSchema
  /**
   * What people see.
   */
  label: string
}
/**
 * `GET /resources/{slug}/actions/{name}/options/{input}`: a computed option input's choices.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ChoiceOptions".
 */
export interface ChoiceOptions {
  /**
   * The choices.
   */
  data: Choice[]
}
/**
 * A select whose choices depend on the current draft.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ChoicePlan".
 */
export interface ChoicePlan {
  /**
   * The target field.
   */
  field: string
  /**
   * Readable draft inputs.
   */
  depends_on: string[]
}
/**
 * An actor's claims, by name.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Claims".
 */
export interface Claims {
  [k: string]: ClaimValue
}
/**
 * What an action that ran reports (`backroom::approvals::ActionOutcome::Completed`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Completed".
 */
export interface Completed {
  /**
   * Always `completed`.
   */
  status: 'completed'
  /**
   * The action's data, for API and agent callers: whatever the action returned.
   */
  result: unknown
  /**
   * The message to show.
   */
  message: string | null
  tone: Tone
  /**
   * A record to open next, when the viewer may open it.
   */
  visit: Visit | null
  /**
   * A file to fetch.
   */
  download: Download | null
  /**
   * A link to open next, as the viewer may see it.
   */
  open: WireLink | null
  /**
   * A structured result, projected for the viewer.
   */
  view: ViewWire | null
  artifact?: ArtifactMeta
  reveal?: Reveal
  /**
   * What happened to each target, for an action that runs on the targets it can and reports
   * the rest.
   */
  outcomes?: TargetOutcomes | null
}
/**
 * A record to open after an action (`backroom::Visit`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Visit".
 */
export interface Visit {
  /**
   * The resource's slug.
   */
  resource: string
  /**
   * The record's key.
   */
  id: string
}
/**
 * A file to fetch after an action (`backroom::Download`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Download".
 */
export interface Download {
  /**
   * The file name to show.
   */
  name: string
  /**
   * Where to fetch it.
   */
  url: string
}
/**
 * A link on the wire (`backroom::link::WireLink`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "WireLink".
 */
export interface WireLink {
  /**
   * An absolute path or URL.
   */
  href: string
  /**
   * Whether it leaves the app.
   */
  external: boolean
  /**
   * The panel-relative SPA route, for record and list links.
   */
  spa: string | null
}
/**
 * A structured result as the viewer gets it (`backroom::view::ViewWire`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ViewWire".
 */
export interface ViewWire {
  data: WidgetData
  /**
   * The records the viewer may open, by resource slug then key.
   */
  records: {
    [k: string]: {
      [k: string]: RecordTitle
    }
  }
  actors?: ActorNames
}
/**
 * One number.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ValueCard".
 */
export interface ValueCard {
  /**
   * The value; `None` means no value (an empty average, minimum, or maximum), shown as "—".
   */
  value: Num | null
  format: Format
  /**
   * A sub-caption such as "Waiting for an admin".
   */
  label: string | null
  /**
   * Its tone.
   */
  tone: Tone | null
  /**
   * The previous period.
   */
  compare: Compare | null
  /**
   * A one-series line drawn beside the value, without axes.
   */
  spark: ChartData | null
  polarity: Polarity
}
/**
 * Progress towards a target.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ProgressCard".
 */
export interface ProgressCard {
  /**
   * The value; `None` when there is none (an empty average).
   */
  value: Num | null
  target: Num
  format: Format
  /**
   * A sub-caption.
   */
  label: string | null
  polarity: Polarity
}
/**
 * A small table of typed cells.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TableData".
 */
export interface TableData {
  /**
   * The columns.
   */
  columns: TableColumn[]
  /**
   * At most the item's row cap (50 unless its widget says), one cell per column
   * (`null` for none).
   */
  rows: unknown[][]
  /**
   * Shown when there are no rows.
   */
  empty_text: string | null
  /**
   * A summary row, one cell per column, outside the row cap.
   */
  totals?: unknown[] | null
  /**
   * A chart of the table's own columns, shown above it.
   */
  chart?: TablePlot | null
  /**
   * The viewer may sort the rows by a column (in the browser).
   */
  sortable?: boolean
  /**
   * The item may be downloaded as CSV.
   */
  export_csv?: boolean
  /**
   * A link to the whole list the rows were taken from ("View all orders"), in the card's header.
   */
  more?: LinkCell | null
}
/**
 * A table column.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TableColumn".
 */
export interface TableColumn {
  /**
   * Stable key.
   */
  key: string
  /**
   * Header.
   */
  label: string
  cell: CellKind
}
/**
 * A chart drawn from a table's own columns, shown above it. Keys are column keys.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TablePlot".
 */
export interface TablePlot {
  kind: PlotKind
  /**
   * The x column: a date, an instant, or text.
   */
  x: string
  /**
   * The number columns on the left axis.
   */
  series: string[]
  /**
   * One number column on a right axis.
   */
  right_y: string | null
  /**
   * Bars or areas stacked.
   */
  stacked: boolean
  /**
   * Number columns the viewer may pick for the left axis instead (includes `series`).
   */
  picker: string[]
}
/**
 * A link cell's value. `href` is an `http(s)` URL or a same-origin path.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "LinkCell".
 */
export interface LinkCell {
  /**
   * What the link reads, 1 to 200 characters.
   */
  label: string
  /**
   * Where it goes.
   */
  href: string
}
/**
 * Labelled values.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "KeyValueData".
 */
export interface KeyValueData {
  /**
   * At most 50 entries.
   */
  entries: KeyValueEntry[]
}
/**
 * One labelled value.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "KeyValueEntry".
 */
export interface KeyValueEntry {
  /**
   * The label.
   */
  label: string
  /**
   * The value (text, or a number read with `format`).
   */
  value: unknown
  /**
   * How a number reads.
   */
  format: Format | null
  /**
   * Its tone.
   */
  tone: Tone | null
  /**
   * The value is code (text shown preformatted), at most 64 KiB.
   */
  code?: boolean
}
/**
 * A stats card: up to its declared capacity of titled value cards.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "StatsData".
 */
export interface StatsData {
  /**
   * The entries, in order (at most 8, and at most the widget's capacity).
   */
  stats: Stat[]
}
/**
 * One entry of a stats card.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Stat".
 */
export interface Stat {
  /**
   * Its title.
   */
  title: string
  card: ValueCard
}
/**
 * A record's title and whether the reader may open it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RecordTitle".
 */
export interface RecordTitle {
  /**
   * The title, when the reader may read it.
   */
  title: string | null
  /**
   * Whether the reader may open the record.
   */
  link: boolean
}
/**
 * A revealed secret.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Reveal".
 */
export interface Reveal {
  /**
   * What it is.
   */
  label: string
  /**
   * The secret itself.
   */
  value: string
  /**
   * A note to show with it, when the action gave one.
   */
  note?: string
}
/**
 * What happened to each target (`backroom::runs::TargetOutcomes`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TargetOutcomes".
 */
export interface TargetOutcomes {
  /**
   * How many targets the work completed.
   */
  completed: number
  /**
   * The targets that never ran, each with why.
   */
  rejected: SkippedTarget[]
  /**
   * The targets that ran and failed.
   */
  failed: FailedTarget[]
  /**
   * The targets never reached (after a cancel or an abort).
   */
  not_attempted: string[]
  /**
   * Whether a list was cut at 100 entries.
   */
  truncated: boolean
}
/**
 * The schema's `conventions`: what the routes share, one paragraph per topic.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Conventions".
 */
export interface Conventions {
  /**
   * The base path.
   */
  base: string
  /**
   * The parts of this document that can be read alone.
   */
  discovery: string
  /**
   * Record keys.
   */
  ids: string
  list: ListConventions
  /**
   * Abilities and capabilities.
   */
  abilities: string
  /**
   * Versions and `If-Match`.
   */
  concurrency: string
  /**
   * Writes.
   */
  writes: string
  /**
   * Actions.
   */
  actions: string
  /**
   * Approvals.
   */
  approvals: string
  /**
   * Dry runs.
   */
  dry_runs: string
  /**
   * Runs.
   */
  runs: string
  /**
   * Uploads.
   */
  uploads: string
  /**
   * Board filters.
   */
  board_filters: string
  /**
   * Dashboard and page items.
   */
  items: string
  /**
   * Errors.
   */
  errors: string
}
/**
 * A list's query parameters, each with what it does.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ListConventions".
 */
export interface ListConventions {
  /**
   * A column filter.
   */
  'filter[{field}][{op}]={value}': string
  /**
   * A named filter.
   */
  'filter[{name}]={value}': string
  /**
   * The sort.
   */
  sort: string
  /**
   * Free-text search.
   */
  q: string
  /**
   * A saved view.
   */
  view: string
  /**
   * The page.
   */
  page: string
  /**
   * The cursor of the page after another.
   */
  cursor: string
  /**
   * Rows per page.
   */
  per_page: string
  /**
   * The fields to return.
   */
  fields: string
  /**
   * The trash modes.
   */
  trashed: string
}
/**
 * `GET /resources/{slug}/count`: a list request's total
 * (`backroom::security::enforce::CountResponse`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "CountReply".
 */
export interface CountReply {
  /**
   * The total, or `null` when it isn't counted or can't be.
   */
  total: number | null
  /**
   * Whether `total` is exact.
   */
  exact: boolean
  /**
   * With `with=summaries`: the column summaries over every row the list selects, by field;
   * empty when the total isn't exact.
   */
  summaries?: {
    [k: string]: SummaryValue
  } | null
}
/**
 * One column summary on the wire.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SummaryValue".
 */
export interface SummaryValue {
  op: SummaryOp
  /**
   * The value: a sum or a smallest or largest value in its column's kind (a decimal as its
   * digits), an average as a float, a count as an integer; `null` over no values.
   */
  value: Num | null
}
/**
 * The manifest's `dashboard` (`backroom::widget::dashboard_manifest`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DashboardManifest".
 */
export interface DashboardManifest {
  /**
   * The grid's columns.
   */
  columns: number
  flow: Flow
  /**
   * The default refresh interval in seconds.
   */
  poll: number | null
  /**
   * The board's filters the actor may use.
   */
  filters: BoardFilterEntry[]
  /**
   * The items the actor may see, in layout order.
   */
  items: BoardItem[]
  /**
   * Live resource lists below the grid, in declaration order.
   */
  resource_lists?: ResourceListEntry[]
  /**
   * The panel's own title for the dashboard (absent: the locale's "Dashboard").
   */
  title?: string
}
/**
 * A detail screen: its element and its switch label.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DetailScreenEntry".
 */
export interface DetailScreenEntry {
  /**
   * The element's tag.
   */
  tag: string
  /**
   * The switch's name for it, when the resource gives one.
   */
  label?: string
}
/**
 * A form-only calculation and its placement.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DisplayPlan".
 */
export interface DisplayPlan {
  /**
   * Name.
   */
  name: string
  /**
   * Label.
   */
  label: string
  /**
   * Readable draft inputs.
   */
  depends_on: string[]
  /**
   * Tab.
   */
  tab?: string
  /**
   * Panel.
   */
  panel?: string
}
/**
 * `GET /resources/{slug}/records/{id}/duplicate`: a create form's prefill (`backroom::enforce::Draft`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Draft".
 */
export interface Draft {
  /**
   * The values to prefill.
   */
  data: {
    [k: string]: unknown
  }
  /**
   * Relation labels for the prefilled values.
   */
  labels: {
    [k: string]: {
      [k: string]: unknown
    }
  }
  /**
   * The source record's title, or `null` when the actor may not read the title field.
   */
  title: unknown
  /**
   * The readable fields the copy leaves out, which a create sets anew.
   */
  omitted: string[]
}
/**
 * The offered values for a draft select.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DraftChoices".
 */
export interface DraftChoices {
  /**
   * The target field.
   */
  field: string
  /**
   * Allowed values in display order.
   */
  options: Offered[]
}
/**
 * One offered value (`backroom::provider::Offered`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Offered".
 */
export interface Offered {
  /**
   * The value a request sends, in its JSON type.
   */
  value: unknown
  /**
   * What people see.
   */
  label: string
}
/**
 * Calculated plain text or null for an incomplete draft.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "DraftDisplay".
 */
export interface DraftDisplay {
  /**
   * Name.
   */
  name: string
  /**
   * The formatted result, if available.
   */
  value: string | null
}
/**
 * One route of the schema's `endpoints`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Endpoint".
 */
export interface Endpoint {
  /**
   * Its methods, comma-separated (`PATCH, DELETE`).
   */
  methods: string
  /**
   * Its template under the API's base path.
   */
  path: string
  /**
   * What it does.
   */
  does: string
}
/**
 * The error object of the error envelope.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ErrorBody".
 */
export interface ErrorBody {
  /**
   * A stable code such as `not_found`.
   */
  code: string
  /**
   * A message for people.
   */
  message: string
  /**
   * The message's key, when it has one (the SPA translates it).
   */
  key?: string | null
  /**
   * The key's params.
   */
  params?: {
    [k: string]: unknown
  } | null
  /**
   * The request's trace ID.
   */
  trace_id?: string | null
}
/**
 * backroom's error envelope, `{ "error": { .. } }` (`backroom::BackroomError::envelope`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ErrorEnvelope".
 */
export interface ErrorEnvelope {
  error: ErrorDetail
}
/**
 * Draft plans visible to the caller.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Evaluation".
 */
export interface Evaluation {
  create?: EvaluationPlan
  update?: EvaluationPlan
}
/**
 * Triggers and outputs for one operation.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "EvaluationPlan".
 */
export interface EvaluationPlan {
  /**
   * Fields whose changes trigger a new evaluation.
   */
  evaluates_on: string[]
  /**
   * Choices.
   */
  choices: ChoicePlan[]
  /**
   * Derived.
   */
  derived: DisplayPlan[]
}
/**
 * Projected results for one draft snapshot.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "EvaluationReply".
 */
export interface EvaluationReply {
  /**
   * The civil day in the panel time zone.
   */
  today: string
  /**
   * Choices.
   */
  choices: DraftChoices[]
  /**
   * Derived.
   */
  derived: DraftDisplay[]
  /**
   * Conditions.
   */
  conditions: ConditionState[]
}
/**
 * The actor an explanation is about.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ExplainActor".
 */
export interface ExplainActor {
  kind: ActorKind
  /**
   * The actor's roles, sorted.
   */
  roles: string[]
  access_mode: AccessMode
  /**
   * Whether the actor is hypothetical (`--kind`): rules that depend on who it is stay
   * conditional.
   */
  hypothetical: boolean
  /**
   * A concrete actor's id.
   */
  id?: string | null
  /**
   * The names of the actor's claims.
   */
  claims?: string[]
}
/**
 * One check the code made for a decision.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ExplainCheck".
 */
export interface ExplainCheck {
  kind: CheckKind
  verdict: Verdict
  /**
   * What it checked, in a sentence.
   */
  detail: string
}
/**
 * One decision, the checks the code made for it, and the one that decided.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ExplainDecision".
 */
export interface ExplainDecision {
  /**
   * The current revision of an action, on its run decision.
   */
  revision?: number | null
  subject: ExplainSubject
  verdict: Verdict
  /**
   * The checks the code made, in order.
   */
  checks: ExplainCheck[]
  /**
   * The index in `checks` of the check that decided; absent when the decision is `allowed`.
   */
  reason?: number | null
}
/**
 * Every decision about one actor on one resource, with the checks behind each.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ExplainReport".
 */
export interface ExplainReport {
  /**
   * The report's format version.
   */
  version: number
  /**
   * The resource's slug (`page.{id}` for a page's actions).
   */
  resource: string
  /**
   * The page id, for a page's actions.
   */
  page?: string | null
  actor: ExplainActor
  surface: Surface
  /**
   * The record key the per-record decisions were checked against.
   */
  record?: string | null
  /**
   * Whether the record was looked up in the trash (sent only when it was).
   */
  trashed?: boolean
  /**
   * The decisions, in a stable order: operations, fields, actions, relations, related tabs,
   * tools.
   */
  decisions: ExplainDecision[]
}
/**
 * What `GET /resources/{slug}/aggregate` accepts from this actor: exactly what its gate admits.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ExploreAbility".
 */
export interface ExploreAbility {
  /**
   * The measures (`count` first, then `sum:total`, `avg:total`, … by field).
   */
  measures: string[]
  /**
   * The fields it groups by, in field order.
   */
  dimensions: ExploreDimension[]
  /**
   * The units a date dimension takes (`hour` only when one is hourly).
   */
  units: Bucketing[]
  /**
   * The range presets to offer.
   */
  ranges: Range[]
}
/**
 * A field Explore groups by.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ExploreDimension".
 */
export interface ExploreDimension {
  /**
   * The field.
   */
  field: string
  kind: ExploreDimensionKind
  /**
   * A date dimension that also groups by hour.
   */
  hourly?: boolean
  /**
   * A field that may sit beside a date dimension.
   */
  split?: boolean
}
/**
 * A field as a JSON Schema document. Its JSON Schema keywords are open; its `x-admin` hints are
 * typed.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FieldSchema".
 */
export interface FieldSchema {
  /**
   * The field's label.
   */
  title: string
  'x-admin': AdminHints
  [k: string]: unknown
}
/**
 * A filter's options: `GET /resources/{slug}/filters/{name}/options`, and the page and board
 * filter routes.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FilterOptions".
 */
export interface FilterOptions {
  /**
   * The options.
   */
  data: Offered[]
}
/**
 * A resource's tabs and panels, projected for the actor (`backroom::fields::layout::project`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FormLayout".
 */
export interface FormLayout {
  /**
   * The tabs that hold a field.
   */
  tabs: FormTab[]
  /**
   * The panels and groups that hold a field.
   */
  panels: FormPanel[]
  /**
   * Whether an aside, a 3–4 column panel or a row of two or more stacks remains.
   */
  wide: boolean
}
/**
 * A tab of the form and the record page (`backroom::fields::layout::FormTab`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FormTab".
 */
export interface FormTab {
  /**
   * The slugified name.
   */
  key: string
  /**
   * The name as declared.
   */
  label: string
}
/**
 * A panel (titled) or a group (untitled) of fields (`backroom::fields::layout::FormPanel`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FormPanel".
 */
export interface FormPanel {
  /**
   * The panel's name, or the group's key.
   */
  name: string
  /**
   * The tab key it belongs to.
   */
  tab: string | null
  /**
   * Grid columns, 1–4.
   */
  columns: number
  /**
   * In the right-hand column.
   */
  aside: boolean
  /**
   * Starts closed.
   */
  collapsed: boolean
  /**
   * Starts open and can be closed (present only when it can).
   */
  collapsible?: boolean
  /**
   * Text under the heading.
   */
  description: string | null
  /**
   * An untitled field grid whose name is a key, never shown (present only when it is one).
   */
  group?: true
  row?: RowPlace
  /**
   * The form element that edits this panel's fields (present only when set).
   */
  form_element?: string
}
/**
 * A panel's place in a row of stacks (`backroom::fields::layout::RowPlace`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RowPlace".
 */
export interface RowPlace {
  /**
   * The row's key.
   */
  key: string
  /**
   * The stack, from 0, in order.
   */
  stack: number
  /**
   * The stack's shares of the row's width.
   */
  weight: number
}
/**
 * A create or edit screen: its element, its name and the form fields it edits.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "FormScreenEntry".
 */
export interface FormScreenEntry {
  /**
   * The element's tag.
   */
  tag: string
  /**
   * The screen's name, when the resource gives one.
   */
  label?: string
  /**
   * The form fields it edits; the form's others render below it.
   */
  fields: string[]
}
/**
 * The governance row (`backroom::governance::Governance`); `null` where the actor may not see a
 * number.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Governance".
 */
export interface Governance {
  /**
   * Requests the actor could decide.
   */
  waiting: Waiting | null
  /**
   * What agents did in the window.
   */
  agent_actions: number | null
  /**
   * The outcomes `agent_actions` counts, for the audit link.
   *
   * @minItems 4
   * @maxItems 4
   */
  agent_outcomes: [AuditOutcome, AuditOutcome, AuditOutcome, AuditOutcome]
  /**
   * What was refused in the window.
   */
  refused: number | null
  /**
   * Unrevoked, unexpired tokens.
   */
  active_tokens: number | null
  /**
   * Active tokens a guardrail tripped (on a panel with guardrails).
   */
  tripped_tokens?: number | null
  window: Window
}
/**
 * Requests the actor could decide.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Waiting".
 */
export interface Waiting {
  /**
   * How many.
   */
  count: number
  /**
   * When the oldest was made.
   */
  oldest: string | null
}
/**
 * The 24 hours the audit numbers count, `from <= created_at < to`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Window".
 */
export interface Window {
  /**
   * Start (inclusive).
   */
  from: string
  /**
   * End (exclusive).
   */
  to: string
}
/**
 * `GET /governance`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "GovernanceReply".
 */
export interface GovernanceReply {
  data: Governance
}
/**
 * One grouping a list offers.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "GroupOption".
 */
export interface GroupOption {
  /**
   * The field.
   */
  field: string
  /**
   * A date field's units; empty for any other field.
   */
  units: GroupUnit[]
}
/**
 * `GET /guardrails`: the caller's tripped circuit breaker and budgets, read fresh.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "GuardrailsReply".
 */
export interface GuardrailsReply {
  data: GuardrailsView
}
/**
 * The caller's guardrails (`backroom::guardrails::GuardrailsView`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "GuardrailsView".
 */
export interface GuardrailsView {
  /**
   * The caller's tripped circuit breaker, if any.
   */
  tripped: TrippedSummary | null
  /**
   * The panel budgets that apply to the caller (empty for a person, or when none is set).
   */
  budgets: BudgetUse[]
}
/**
 * A token's tripped circuit breaker (`backroom::guardrails::TrippedSummary`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TrippedSummary".
 */
export interface TrippedSummary {
  mode: AccessMode
  /**
   * When.
   */
  at: string
  /**
   * The budget that ran out (`mutations_per_hour`, `targets_per_hour`, `denied_burst`,
   * `action:<resource>.<action>`, or an `owner.` one).
   */
  reason: string
}
/**
 * The inside of [`IdentityChangedEnvelope`].
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "IdentityChangedDetail".
 */
export interface IdentityChangedDetail {
  /**
   * The machine-readable code (`not_found`, `validation_failed`, ..).
   */
  code: string
  /**
   * The message, in English.
   */
  message: string
  /**
   * The message's catalog key, when it has one.
   */
  key?: string
  /**
   * The key's parameters.
   */
  params?: {
    [k: string]: unknown
  }
  /**
   * The field messages, in English, by field name.
   */
  fields?: {
    [k: string]: string[]
  }
  /**
   * The field messages' keys, index for index (`null` for a message without a key). Present
   * only when at least one message has a key.
   */
  field_keys?: {
    [k: string]: (MessageRef | null)[]
  }
  /**
   * The nested problems (a `422` with paths into field values).
   */
  paths?: PathProblem[]
  /**
   * The request's trace ID.
   */
  trace_id?: string
  /**
   * On a `409 record_changed`: the record's version now, which a retry sends once it has read
   * the record again (absent when the caller can no longer read it).
   */
  current_version?: string
  /**
   * Current panel date on a day conflict.
   */
  today?: string
  /**
   * Current projected conditions on a day conflict.
   */
  conditions?: ConditionState[]
  /**
   * On a `409 stale_context`: the keys the caller sent a version for that changed since.
   */
  stale?: string[]
  /**
   * On a `403 nothing_runnable`, or a `409 stale_context` of an action that skips what it
   * can't run: every target the request couldn't run, each with why.
   */
  rejected?: SkippedTarget[]
  /**
   * On a `429 budget_exceeded` or a `422 budget_cost_exceeds_limit`: the guardrail budget
   * (`mutations_per_hour`, `targets_per_hour`, `denied_burst`, `action:<resource>.<action>`, or an `owner.`
   * one).
   */
  budget?: string
  /**
   * That budget's size.
   */
  limit?: number
  /**
   * On a `429 budget_exceeded`: the seconds until a call of the same size fits again.
   */
  retry_after?: number
  /**
   * The panel the admin goes back to.
   */
  return?: string | null
}
/**
 * `409 identity_changed` from the session mount's authentication: the envelope, plus the panel to
 * go back to when the screen was a view that ended (`null` when that panel is gone).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "IdentityChangedEnvelope".
 */
export interface IdentityChangedEnvelope {
  error: IdentityChangedDetail
}
/**
 * `POST` and `DELETE /impersonation` on one panel: the screen's new identity.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "IdentityReply".
 */
export interface IdentityReply {
  /**
   * The screen's identity.
   */
  identity: string
}
/**
 * `DELETE /impersonation` of a view started from another panel: the screen's identity, and that
 * panel's web path when it is still registered (`backroom::http::authenticate_session`, from
 * `backroom::view_as::Stop::Ended`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "IdentityReturn".
 */
export interface IdentityReturn {
  /**
   * The screen's own identity now, or `null` for an older screen going back while a newer view
   * stays live.
   */
  identity: string | null
  /**
   * Where to return.
   */
  return: string | null
}
/**
 * A column the import didn't write, and why.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "IgnoredColumn".
 */
export interface IgnoredColumn {
  /**
   * The header (or JSONL key).
   */
  column: string
  reason: IgnoredReason
}
/**
 * `POST /impersonation` of a person on another panel: the identity there, and where to go.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImpersonationCrossPanel".
 */
export interface ImpersonationCrossPanel {
  /**
   * The identity on the other panel.
   */
  identity: string
  /**
   * The other panel's ID.
   */
  panel: string
  /**
   * The other panel's web path.
   */
  url: string
  /**
   * The other panel's API base.
   */
  api_base: string
}
/**
 * Whether committing the check needs an approval.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportApproval".
 */
export interface ImportApproval {
  /**
   * Whether a commit of this check waits for approval (`write_bound > above`).
   */
  required: boolean
  /**
   * The declared row count above which an approval is needed (`null`: never).
   */
  above: number | null
  /**
   * Who approves.
   */
  roles: string[]
}
/**
 * One planned change of a sampled row.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportFieldChange".
 */
export interface ImportFieldChange {
  /**
   * The field.
   */
  field: string
  /**
   * The stored value (absent on a create, or when the requester may not read it).
   */
  before?: unknown
  /**
   * The value the row writes (`null` when redacted).
   */
  after: unknown
}
/**
 * A readable input column and its destination.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportMapping".
 */
export interface ImportMapping {
  /**
   * Submitted header or JSONL key.
   */
  header: string
  /**
   * Destination field.
   */
  field: string
  /**
   * Related column, for a lookup.
   */
  lookup?: string | null
}
/**
 * What a check found (`result.data` of a succeeded `@import_check` run).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportReport".
 */
export interface ImportReport {
  /**
   * Readable header bindings in encounter order.
   */
  mappings?: ImportMapping[]
  /**
   * More mappings than fit in the report.
   */
  mappings_truncated?: boolean | null
  /**
   * `"import_check"`.
   */
  kind: 'import_check'
  format: ImportFormat
  mode: ImportMode
  /**
   * The field rows are matched on (`null` in create mode).
   */
  match_on: string | null
  file: ImportFile
  /**
   * Data records.
   */
  rows: number
  /**
   * Rows that would create a record.
   */
  would_create: number
  /**
   * Rows that would update a record.
   */
  would_update: number
  /**
   * Rows equal to the stored record.
   */
  unchanged: number
  /**
   * Rows refused.
   */
  invalid: number
  /**
   * `would_create + would_update`.
   */
  would_write: number
  /**
   * Of `invalid`: the rows the file alone refuses.
   */
  codec_errors: number
  /**
   * `rows − codec_errors`: what the approval gate counts.
   */
  write_bound: number
  /**
   * The fields the import writes, in the file's order.
   */
  columns: string[]
  /**
   * The columns it doesn't, with why.
   */
  ignored_columns: IgnoredColumn[]
  /**
   * The first refused rows (at most 20).
   */
  sample_errors: ImportRowError[]
  /**
   * The first rows that would write (at most 20).
   */
  sample_changes: ImportRowChange[]
  /**
   * Whether samples were dropped to keep the stored result small.
   */
  samples_truncated: boolean
  /**
   * Whether an errors file was stored.
   */
  errors_file: boolean
  /**
   * Whether the errors file stopped at the panel's artifact size.
   */
  errors_truncated: boolean
  /**
   * `"not_run"`: the check doesn't run the `validate` hook.
   */
  validate_hook: 'not_run'
  approval: ImportApproval
  /**
   * When the check can no longer be committed.
   */
  commit_by: string
  /**
   * Of `columns`, the ones each operation writes. The declaration names some fields for one
   * operation only, so in upsert mode a created row and an updated row may write different
   * columns. A commit ends stale when its declaration would write either list differently.
   * Missing from a check stored before it existed.
   */
  writes?: ImportWrites | null
}
/**
 * One row the import refused.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportRowError".
 */
export interface ImportRowError {
  /**
   * The 1-based data record.
   */
  row: number
  /**
   * The 1-based physical line the record starts on (the header counts).
   */
  line: number
  /**
   * The field, or `null` for a whole-row error.
   */
  field: string | null
  code: ImportErrorCode
  /**
   * The message the single-record API shows this requester.
   */
  message: string
}
/**
 * One row the check would write, with its planned changes.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportRowChange".
 */
export interface ImportRowChange {
  /**
   * The 1-based data record.
   */
  row: number
  /**
   * The physical line it starts on.
   */
  line: number
  op: ImportRowOp
  /**
   * The matched record's key (update only).
   */
  id?: string | null
  /**
   * The changes, at most 32.
   */
  changes: ImportFieldChange[]
  /**
   * How many changed fields the requester may not read.
   */
  changes_hidden: number
}
/**
 * The columns a check's created rows and updated rows write.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportWrites".
 */
export interface ImportWrites {
  /**
   * The columns a created row writes (empty in update mode).
   */
  create: string[]
  /**
   * The columns an updated row writes (empty in create mode). The key and the match column
   * aren't listed: an update only reads them.
   */
  update: string[]
}
/**
 * What a commit did (`result.data` of an `@import` run that reached its body), and what an
 * `after_import` hook receives.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ImportSummary".
 */
export interface ImportSummary {
  /**
   * `"import"`.
   */
  kind: 'import'
  /**
   * The check run it committed.
   */
  check: string
  format: ImportFormat
  mode: ImportMode
  /**
   * The field rows were matched on (`null` in create mode).
   */
  match_on: string | null
  file: ImportFile
  /**
   * Data records.
   */
  rows: number
  /**
   * Records created.
   */
  created: number
  /**
   * Records updated.
   */
  updated: number
  /**
   * Rows equal to the stored record, not written.
   */
  unchanged: number
  /**
   * Rows refused before their write.
   */
  rejected: number
  /**
   * Rows that failed at their write.
   */
  failed: number
  /**
   * Rows never reached (after a stop).
   */
  not_attempted: number
  /**
   * Of the refused rows: the denied ones.
   */
  denied: number
  /**
   * The most rows the commit could write (the check's bound, or the approved one).
   */
  allowed_writes: number
  outcomes: TargetOutcomes
  /**
   * Why it stopped early, or `null`.
   */
  stopped: ImportStop | null
  /**
   * Whether an errors file was stored.
   */
  errors_file: boolean
  /**
   * `"unavailable"` when the errors file couldn't be stored.
   */
  errors_file_error: 'unavailable' | null
  /**
   * Whether the errors file stopped at the panel's artifact size.
   */
  errors_truncated: boolean
  after_import: AfterImport
}
/**
 * `GET /inbox`: the header's counts in one read.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Inbox".
 */
export interface Inbox {
  /**
   * Requests waiting for the caller's decision.
   */
  approvals_waiting: number
  /**
   * Unread notices, exact up to 99 (`100` means more); `null` for agents and services.
   */
  notifications_unread: number | null
  /**
   * The caller's queued and running runs.
   */
  runs_active: number
  /**
   * Whether the Approvals link shows.
   */
  has_approvals: boolean
}
/**
 * What the actor may do with a resource of the index.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "IndexAbilities".
 */
export interface IndexAbilities {
  /**
   * Open a record.
   */
  get: boolean
  /**
   * Create records.
   */
  create: boolean
  /**
   * Update records.
   */
  update: boolean
  /**
   * Delete records.
   */
  delete: boolean
  /**
   * Deleting moves records to trash.
   */
  soft_delete: boolean
  /**
   * Start a new record from a copy.
   */
  duplicate: boolean
  /**
   * Put the records in order.
   */
  reorder: boolean
  /**
   * Aggregate the records.
   */
  explore: boolean
  /**
   * Import records from a file.
   */
  import: boolean
  /**
   * Restore records from trash.
   */
  restore: boolean
  /**
   * Delete records in trash for good.
   */
  force_delete: boolean
}
/**
 * An index screen: its element, its switch label and the fields its rows carry.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "IndexScreenEntry".
 */
export interface IndexScreenEntry {
  /**
   * The element's tag.
   */
  tag: string
  /**
   * The switch's name for it, when the resource gives one.
   */
  label?: string
  /**
   * The fields the list request adds for it and its rows carry.
   */
  fields: string[]
}
/**
 * One inline field's child rows (`f.inline_related`), as the actor reads them.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "InlineRows".
 */
export interface InlineRows {
  /**
   * The child rows the actor may list, in order, each with its key; at most `max_items`.
   */
  rows: {
    [k: string]: unknown
  }[]
  /**
   * The set's version: send it back with `rows` to change the set.
   */
  version: string
  /**
   * Labels of the rows' belongs-to values, by field and key.
   */
  labels?: {
    [k: string]: {
      [k: string]: unknown
    }
  }
  /**
   * The set can't be written inline here (more rows than it holds, or rows this viewer can't
   * see).
   */
  locked?: boolean
}
/**
 * One item's own failure, at the status of its error's code: the item's envelope, with `error`
 * in place of `data`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ItemErrorReply".
 */
export interface ItemErrorReply {
  /**
   * The item, with its error.
   */
  data: ItemResult & {
    error: ErrorBody
  }
}
/**
 * An item's resolved period in UTC days, both ends inclusive.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ItemPeriod".
 */
export interface ItemPeriod {
  /**
   * The first day (`YYYY-MM-DD`).
   */
  start: string
  /**
   * The last day (`YYYY-MM-DD`), inclusive.
   */
  end: string
  /**
   * The panel clock the days are on (an IANA name, `UTC` by default).
   */
  timezone: string
}
/**
 * One item with its data, at `200`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ItemReply".
 */
export interface ItemReply {
  /**
   * The item, with its data.
   */
  data: ItemResult & {
    data: WidgetData
  }
}
/**
 * A board, strip or record's items: `GET /widgets`, `/resources/{slug}/list-widgets`,
 * `/resources/{slug}/records/{id}/widgets`, `/pages/{page}/items` and `/metrics/{slug}`. Each item has its
 * data or its own error.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ItemsReply".
 */
export interface ItemsReply {
  /**
   * The items.
   */
  data: ItemResult[]
}
/**
 * laravel's own JSON error (`laravel::http` error rendering): a CSRF `403`, a wrong method's
 * `405`, an upload limit's `413`, a throttle's `429`, a panic's `500`, a timeout's `503`. In debug
 * mode a server error adds the error's type, where it was raised, and its causes.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "LaravelError".
 */
export interface LaravelError {
  /**
   * The message.
   */
  message: string
  /**
   * The error's type name (debug mode, server errors).
   */
  error?: string
  /**
   * The source file it was raised in (debug mode, server errors).
   */
  file?: string
  /**
   * The line it was raised on (debug mode, server errors).
   */
  line?: number
  /**
   * The messages of its causes (debug mode, server errors).
   */
  causes?: string[]
}
/**
 * The panel's request limits (`backroom::acting::Limits`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Limits".
 */
export interface Limits {
  /**
   * The most records one action runs on.
   */
  max_targets: number
  /**
   * The most rows per list page.
   */
  max_per_page: number
  /**
   * The most global-search hits per resource.
   */
  search_max_limit: number
  /**
   * The per-resource manifest keys that hold row caps.
   */
  per_resource: string[]
}
/**
 * One run of a grouped page.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ListGroup".
 */
export interface ListGroup {
  /**
   * The key; `null` for the rows without a value.
   */
  key: GroupValue | null
  /**
   * The run's first row, as an index into the page's `data`.
   */
  from: number
  /**
   * How many of the page's rows the run holds.
   */
  len: number
  /**
   * The group's rows over the whole list; `null` when the list's total isn't exact or the
   * count failed.
   */
  count: number | null
  /**
   * The group's column summaries over the whole list, by field.
   */
  summaries?: {
    [k: string]: SummaryValue
  }
}
/**
 * A grouped page's groups.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ListGroups".
 */
export interface ListGroups {
  /**
   * The field grouped by.
   */
  by: string
  /**
   * A date field's unit.
   */
  unit: GroupUnit | null
  /**
   * Whether the groups run from the largest key.
   */
  descending: boolean
  /**
   * The page's runs of rows with the same key, in order.
   */
  items: ListGroup[]
}
/**
 * A resource's extra list query parameters.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ListQuery".
 */
export interface ListQuery {
  trashed?: TrashedQuery
}
/**
 * The values `trashed` takes.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TrashedQuery".
 */
export interface TrashedQuery {
  /**
   * `with` and `only`.
   */
  enum: TrashedMode[]
}
/**
 * `GET /resources/{slug}` and a record's tab: a list page with its relation labels
 * (`backroom::enforce::ListResponse`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ListReply".
 */
export interface ListReply {
  /**
   * The rows, projected for the actor.
   */
  data: {
    [k: string]: unknown
  }[]
  /**
   * 1-based page.
   */
  page: number
  /**
   * Rows per page.
   */
  per_page: number
  /**
   * Total matching rows, capped by the resource's totals, or `null`.
   */
  total: number | null
  /**
   * Whether rows follow this page.
   */
  has_more: boolean
  /**
   * Whether `has_more` is exact.
   */
  has_more_exact: boolean
  /**
   * Whether `total` is exact.
   */
  total_exact: boolean
  /**
   * On a read with trash, the keys of the rows in trash.
   */
  trashed?: unknown[]
  /**
   * By row key, the actions the actor may run on that row, each with why it can't (`null` when it can).
   */
  row_actions?: {
    [k: string]: {
      [k: string]: string | null
    }
  }
  /**
   * On a resource with field links, the links the viewer may follow.
   */
  links?: {
    [k: string]: {
      [k: string]: WireLink
    }
  }
  /**
   * By row key, the many fields with more than `max_items` visible keys.
   */
  truncated?: {
    [k: string]: string[]
  }
  /**
   * On the user resource, the row keys the viewer may view the panel as.
   */
  impersonatable?: string[]
  /**
   * By row key, the tone of each row a declared row tone matches.
   */
  tones?: {
    [k: string]: RowTone
  }
  /**
   * With `group_by`: the page's runs of rows with the same key, each with its count and
   * summaries over the whole list when the total is exact.
   */
  groups?: ListGroups | null
  /**
   * The relation labels for the page's rows.
   */
  labels: {
    [k: string]: {
      [k: string]: unknown
    }
  }
  /**
   * Each row's `version` by key (the value a read of the record answers), to send back as an
   * action's `expected_versions`: for agents and services, and for people who ask
   * (`versions=1`). Absent when the reader can't read the key.
   */
  versions?: {
    [k: string]: string
  } | null
  /**
   * With `with=summaries`: the column summaries over every row the list selects, by field;
   * empty when the total isn't exact (or wasn't counted).
   */
  summaries?: {
    [k: string]: SummaryValue
  } | null
  /**
   * An opaque cursor for the next page of the same list, when there is one.
   */
  next_cursor?: string
}
/**
 * A list row's tone on the wire.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RowTone".
 */
export interface RowTone {
  tone: Tone
  /**
   * The label, in the requester's language.
   */
  label: string
}
/**
 * A list widget (`backroom::list_widget::manifest`): a board widget that may follow the list.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ListWidgetEntry".
 */
export interface ListWidgetEntry {
  /**
   * The widget's id.
   */
  id: string
  /**
   * Always `widget`.
   */
  kind: 'widget'
  /**
   * Its title.
   */
  title: string
  shape: Shape
  span: Span
  /**
   * The rows it spans.
   */
  rows: number
  /**
   * Its refresh interval in seconds.
   */
  poll: number | null
  /**
   * The ranges it offers.
   */
  ranges: Range[]
  /**
   * The default range.
   */
  range: Range | null
  /**
   * The board filters it reads.
   */
  filters: string[]
  /**
   * How long the board caches it, in seconds.
   */
  cache_secs: number | null
  /**
   * A stats card's capacity.
   */
  stats: number | null
  /**
   * Whether it reads the list's filters, view, search and trash mode.
   */
  sync: boolean
  /**
   * The extension element that renders it.
   */
  element?: string
}
/**
 * `GET /schema`: the panel as this actor sees it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Manifest".
 */
export interface Manifest {
  /**
   * Panel day used to resolve the published relative conditions.
   */
  today?: string
  panel: Panel
  actor: Actor
  /**
   * The identity this manifest was built for (its `ETag` varies with it).
   */
  identity: string
  /**
   * Where the actor stands under tenancy (`null` without tenancy).
   */
  tenancy: Tenancy | null
  assistant?: AssistantManifest
  /**
   * The resources the actor may list.
   */
  resources: ResourceSchema[]
  /**
   * The widgets the actor may see.
   */
  widgets: WidgetEntry[]
  dashboard: DashboardManifest
  /**
   * The navigation links the actor may follow.
   */
  nav: NavItem[]
  /**
   * The pages the actor may see.
   */
  pages: PageManifest[]
  /**
   * The route map for API clients.
   */
  endpoints?: Endpoint[]
  conventions?: Conventions
}
/**
 * The manifest's `panel`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Panel".
 */
export interface Panel {
  /**
   * The panel's id.
   */
  id: string
  /**
   * Its name.
   */
  name: string
  /**
   * Its brand.
   */
  brand: string
  /**
   * Whether a requester may decide their own approval.
   */
  allow_self_approval: boolean
  limits: Limits
  /**
   * The panel's IANA time zone.
   */
  timezone: string
  /**
   * The group order of the menu.
   */
  menu_order: string[]
  /**
   * Whether the panel may hold approvals (configuration only).
   */
  has_approvals: boolean
  /**
   * Whether the panel shows a banner.
   */
  has_banner: boolean
  navigation?: NavStyle
  /**
   * Each group the viewer's manifest names, with its key.
   */
  group_keys: {
    [k: string]: string
  }
  /**
   * The shell elements this viewer mounts, in order (absent when none).
   */
  shell_elements?: string[]
}
/**
 * Where the actor stands under tenancy.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Tenancy".
 */
export interface Tenancy {
  /**
   * Whether the actor is bound to one tenant (`false`: exempt).
   */
  bound: boolean
  /**
   * The tenant, when there is one.
   */
  tenant: string | null
}
/**
 * One resource as the actor sees it.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceSchema".
 */
export interface ResourceSchema {
  evaluation?: Evaluation
  /**
   * The default sort (`column` or `-column`).
   */
  default_sort: string | null
  /**
   * The list's reorder column and partition, when the actor may reorder it.
   */
  reorder?: ReorderHints | null
  /**
   * The page sizes the list offers.
   */
  per_page_options: number[]
  /**
   * The navigation group.
   */
  group: string | null
  /**
   * Whether it is in the navigation.
   */
  in_navigation: boolean
  /**
   * Whether global search covers it.
   */
  global_search: boolean
  /**
   * Whether its create and edit forms offer "Preview changes".
   */
  preview_changes: boolean
  /**
   * The readable field shown under a record's title.
   */
  subtitle_field: string | null
  abilities: ResourceAbilities
  /**
   * The related lists of its record page.
   */
  related: RelatedView[]
  /**
   * The slugs whose rows its views display.
   */
  depends_on: string[]
  /**
   * Its metric strip.
   */
  metrics: MetricSummary[]
  /**
   * The slug.
   */
  slug: string
  /**
   * The singular label.
   */
  label: string
  /**
   * The plural label.
   */
  plural_label: string
  /**
   * The key field.
   */
  id_field: string
  /**
   * The icon.
   */
  icon: string | null
  /**
   * The readable field that titles a record.
   */
  title_field: string | null
  capabilities: StoreCapabilities
  /**
   * Whether a create takes an `Idempotency-Key` (its store writes the record and the key's
   * claim in one transaction); left out when it doesn't.
   */
  create_idempotency?: boolean
  /**
   * Its readable fields, each a JSON Schema with `x-admin` hints.
   */
  fields: FieldSchema[]
  /**
   * The actions the actor may run.
   */
  actions: ActionEntry[]
  /**
   * State changes available through these actions, grouped by field.
   */
  transitions?: TransitionGraph[]
  layout: FormLayout
  screens?: ResourceScreens
  /**
   * The record widgets.
   */
  record_widgets: RecordWidgetEntry[]
  /**
   * The record links whose columns the actor reads.
   */
  record_links: RecordLinkEntry[]
  /**
   * The widgets above the list.
   */
  list_widgets: ListWidgetEntry[]
  /**
   * The list's query parameters beyond the common ones, for this actor (`null`: none).
   */
  list_query: ListQuery | null
  /**
   * The list's columns, when declared (readable ones only).
   */
  list_columns: string[] | null
  /**
   * The places each row shows as buttons beside its menu, in order, among those this viewer
   * gets. Each lists a row action's name, a row record link's name, `@edit` or `@view`, or
   * alternatives of which a row shows the first that applies.
   */
  row_buttons: string[][]
  row_button_look: RowButtonLook
  totals: TotalsManifest
  paging?: Paging
  /**
   * The most rows an agent's or a service's export returns.
   */
  export_limit: number | null
  /**
   * Whether the rows the actor sees depend on more than their roles.
   */
  scope_dynamic: boolean
  /**
   * The named filters the actor may use.
   */
  filters: NamedFilter[]
  /**
   * The filters the list keeps beside its search, in order: filterable fields and named filters
   * the actor may use (at most three).
   */
  quick_filters: string[]
  /**
   * The groupings the actor may ask of the list (`group_by`), each date with its units.
   */
  group_by?: GroupOption[]
  /**
   * The views the actor may open.
   */
  views: ViewEntry[]
  /**
   * The navigation badge.
   */
  badge: ResourceBadge | null
  /**
   * The list's address with the actor's default view and filters.
   */
  home: string
  /**
   * Its weight inside its navigation group (absent: `0`).
   */
  nav_order?: number
  view_as?: ViewAs
  /**
   * The soft-delete column, when the resource has one and the actor reads it.
   */
  soft_delete_field?: string
}
/**
 * What a reorderable list orders by, for an actor who may move its rows.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ReorderHints".
 */
export interface ReorderHints {
  /**
   * The position column.
   */
  column: string
  /**
   * The column that partitions the order; moves stay among rows with one value of it.
   */
  within: string | null
}
/**
 * What the actor may do with a resource: its records' abilities, and the aggregates it may ask
 * for.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceAbilities".
 */
export interface ResourceAbilities {
  /**
   * Open a record.
   */
  get: boolean
  /**
   * Create records.
   */
  create: boolean
  /**
   * Update records.
   */
  update: boolean
  /**
   * Delete records.
   */
  delete: boolean
  /**
   * Deleting moves records to trash.
   */
  soft_delete: boolean
  /**
   * Start a new record from a copy.
   */
  duplicate: boolean
  /**
   * The aggregates the actor may ask for (absent when Explore isn't offered to them).
   */
  explore?: ExploreAbility | null
}
/**
 * A related list as an actor sees it (`backroom::security::enforce::RelatedView`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelatedView".
 */
export interface RelatedView {
  /**
   * The tab key.
   */
  key: string
  kind: RelatedKind
  /**
   * For `many`, the relation's field name.
   */
  relation?: string
  /**
   * The child resource's slug.
   */
  resource: string
  /**
   * The child's field that points at the parent.
   */
  field: string
  /**
   * The tab's label.
   */
  label: string
  /**
   * The declared columns the viewer reads, or `null`.
   */
  columns: string[] | null
  /**
   * For a latest panel, the child-list query with `{key}` for the parent's key.
   */
  query_template?: string
  /**
   * The child list's query for this tab, with `{key}` for the parent's key.
   * Omitted when the child list can't express the tab's rows for this actor.
   */
  view_all?: string | null
  /**
   * The tab's id on the tab route.
   */
  tab?: string
  /**
   * Whether the SPA reads it through the tab route (present only when it does).
   */
  via_tab?: boolean
  /**
   * A latest panel's sort (`-column`).
   */
  sort?: string
  /**
   * A through tab's intermediate resource's slug.
   */
  through?: string
}
/**
 * A resource strip's metric (`backroom::widget::strip_metric`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "MetricSummary".
 */
export interface MetricSummary {
  /**
   * The metric's name.
   */
  name: string
  /**
   * Its label.
   */
  label: string
  kind: MetricKind
  shape: Shape
  span: Span
  /**
   * The rows it spans.
   */
  rows: number
  /**
   * Its refresh interval in seconds.
   */
  poll: number | null
  /**
   * The ranges it offers.
   */
  ranges: Range[]
  range: Range
  /**
   * Whether it reads the list's filters, view, search and trash mode.
   */
  sync: boolean
}
/**
 * What a store supports (`backroom::resource::StoreCapabilities`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "StoreCapabilities".
 */
export interface StoreCapabilities {
  /**
   * No writes at all.
   */
  read_only: boolean
  /**
   * Supports `create`.
   */
  create: boolean
  /**
   * Supports `update`.
   */
  update: boolean
  /**
   * Supports `delete`.
   */
  delete: boolean
  /**
   * Honors a sort.
   */
  sortable: boolean
  /**
   * Honors a filter.
   */
  filterable: boolean
  /**
   * Honors a search.
   */
  searchable: boolean
  /**
   * Honors pagination.
   */
  paginate: boolean
  /**
   * Supports `count`.
   */
  count: boolean
  /**
   * Supports aggregates and buckets.
   */
  aggregate: boolean
  /**
   * Lists the keys of every matching row.
   */
  list_keys: boolean
}
/**
 * The available actions that move a field.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TransitionGraph".
 */
export interface TransitionGraph {
  /**
   * The field the actions move.
   */
  column: string
  /**
   * The moves available to this viewer.
   */
  edges: TransitionEdge[]
}
/**
 * Actor endpoints refer to the requester's user key, including a delegated user's key.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TransitionEdge".
 */
export interface TransitionEdge {
  /**
   * The bound action.
   */
  action: string
  /**
   * Literal sources, including null for an empty field.
   */
  from: unknown[]
  /**
   * Also accepts the requester’s user key.
   */
  from_actor?: boolean
  /**
   * The destination, null for either an empty field or an actor destination.
   */
  to: unknown
  /**
   * The destination is the requester’s user key.
   */
  to_actor?: boolean
}
/**
 * A resource's custom bodies an actor gets: the element that draws its list, record page, create
 * or edit form, with the fields it may see.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceScreens".
 */
export interface ResourceScreens {
  index?: IndexScreenEntry
  detail?: DetailScreenEntry
  create?: FormScreenEntry
  edit?: FormScreenEntry
}
/**
 * A record widget (`backroom::record_widget::manifest`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RecordWidgetEntry".
 */
export interface RecordWidgetEntry {
  /**
   * The widget's id.
   */
  id: string
  /**
   * Its title.
   */
  title: string
  shape: Shape
  span: Span
  /**
   * The rows it spans.
   */
  rows: number
  /**
   * Its refresh interval in seconds.
   */
  poll: number | null
  /**
   * The ranges it offers.
   */
  ranges: Range[]
  /**
   * The default range.
   */
  range: Range | null
  /**
   * The extension element that renders it.
   */
  element?: string
}
/**
 * A record link (`backroom::link::record_links_manifest`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RecordLinkEntry".
 */
export interface RecordLinkEntry {
  /**
   * The link's name.
   */
  name: string
  /**
   * Its label.
   */
  label: string
  /**
   * Where it shows.
   */
  placement: LinkPlacement[]
  /**
   * Whether it is the record's primary link.
   */
  primary: boolean
}
/**
 * How a list counts its rows (`backroom::resource::Totals::manifest`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TotalsManifest".
 */
export interface TotalsManifest {
  mode: TotalsMode
  /**
   * The cap of `up_to`.
   */
  cap: number | null
}
/**
 * A named filter (`backroom::filters::manifest_keys`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "NamedFilter".
 */
export interface NamedFilter {
  /**
   * The filter's name.
   */
  name: string
  /**
   * Its label.
   */
  label: string
  /**
   * Its help text.
   */
  help: string | null
  /**
   * The schema of its value.
   */
  input_schema: {
    [k: string]: unknown
  }
  options?: Dynamic
}
/**
 * A view of a resource's list.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ViewEntry".
 */
export interface ViewEntry {
  /**
   * The view's name.
   */
  name: string
  /**
   * Its label.
   */
  label: string
  /**
   * Its help text.
   */
  help: string | null
  /**
   * Its badge's tone.
   */
  badge: Tone | null
  /**
   * Whether the SPA shows its count.
   */
  count: boolean
  /**
   * Built per viewer (present only when it is).
   */
  per_viewer?: boolean
  /**
   * The columns the list shows while this view is active (readable ones only).
   */
  list_columns?: string[] | null
}
/**
 * A resource's navigation badge.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceBadge".
 */
export interface ResourceBadge {
  tone: Tone
  /**
   * The view it counts, or `null` for the whole list.
   */
  view: string | null
}
/**
 * The user resource's "View as".
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ViewAs".
 */
export interface ViewAs {
  /**
   * Whether changes are off while viewing as someone.
   */
  read_only: boolean
}
/**
 * A widget the actor may see.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "WidgetEntry".
 */
export interface WidgetEntry {
  /**
   * The widget's id.
   */
  id: string
  /**
   * Its title.
   */
  title: string
}
/**
 * A navigation link (`backroom::link::NavLink::for_viewer`, plus its key).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "NavItem".
 */
export interface NavItem {
  /**
   * Its label.
   */
  label: string
  /**
   * Its group.
   */
  group: string | null
  /**
   * Its icon.
   */
  icon: string | null
  /**
   * An absolute path or URL.
   */
  href: string
  /**
   * Whether it leaves the app.
   */
  external: boolean
  /**
   * The panel-relative SPA route.
   */
  spa: string | null
  /**
   * Whether it opens in a new tab.
   */
  new_tab: boolean
  /**
   * Its weight inside its navigation group (absent: `0`).
   */
  nav_order?: number
  /**
   * Its declaration index, the same for every viewer.
   */
  key: string
}
/**
 * A page the actor may see (`backroom::pages::manifest`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PageManifest".
 */
export interface PageManifest {
  /**
   * The page's id.
   */
  id: string
  /**
   * Its title.
   */
  title: string
  /**
   * Its navigation group.
   */
  group: string | null
  /**
   * Its icon.
   */
  icon: string | null
  /**
   * Whether it is in the navigation.
   */
  nav: boolean
  /**
   * The grid's columns.
   */
  columns: number
  /**
   * Its boards' filters the actor may use.
   */
  filters: BoardFilterEntry[]
  /**
   * Its header actions.
   */
  actions: HeaderAction[]
  /**
   * The sections outside tabs.
   */
  sections: PageSection[]
  /**
   * Its weight inside its navigation group (absent: `0`).
   */
  nav_order?: number
  /**
   * Whether it has a navigation badge (present only when it has).
   */
  badge?: boolean
  /**
   * The extension element that renders its body.
   */
  element?: string
  /**
   * The tabs with a visible section, absent when none.
   */
  tabs?: PageTab[]
}
/**
 * A record section.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RecordSection".
 */
export interface RecordSection {
  /**
   * Always `record`.
   */
  kind: 'record'
  /**
   * The section's id.
   */
  section: string
  /**
   * Its title.
   */
  title: string
  /**
   * The resource's slug.
   */
  resource: string
  /**
   * The record's readable fields, without the key.
   */
  fields: FieldSchema[]
  layout: FormLayout
  /**
   * The schema of an update, or `null` when the actor may not update.
   */
  update_schema: {
    [k: string]: unknown
  } | null
  abilities: SectionAbilities
}
/**
 * A written section's abilities.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SectionAbilities".
 */
export interface SectionAbilities {
  /**
   * Whether the viewer may update the record.
   */
  update: boolean
}
/**
 * A page's tab.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PageTab".
 */
export interface PageTab {
  /**
   * The tab's id.
   */
  id: string
  /**
   * Its label.
   */
  label: string
  /**
   * Its sections.
   */
  sections: PageSection[]
}
/**
 * A notice marked read (`backroom::notify::Marked`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Marked".
 */
export interface Marked {
  /**
   * The notice.
   */
  id: string
  /**
   * Always `true`.
   */
  read: boolean
  /**
   * Its run, for run notices the reader may see.
   */
  run_id: string | null
}
/**
 * `POST /notifications/{id}/read`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "MarkedReply".
 */
export interface MarkedReply {
  data: Marked
}
/**
 * The new token's record.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "MintedToken".
 */
export interface MintedToken {
  token: TokenRecord
}
/**
 * A token as listed (`backroom::security::tokens::TokenRecord`): never its secret or hash.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TokenRecord".
 */
export interface TokenRecord {
  /**
   * Token ID.
   */
  id: string
  /**
   * Display name.
   */
  name: string
  /**
   * The actor it authenticates as.
   */
  actor_id: string
  actor_kind: ActorKind
  /**
   * Its role ceiling.
   */
  roles: string[]
  /**
   * Whether it is read-only.
   */
  read_only: boolean
  access_mode: AccessMode
  /**
   * The person a delegated token acts for.
   */
  on_behalf_of: string | null
  /**
   * The first characters of the raw token.
   */
  token_prefix: string
  /**
   * Expiry.
   */
  expires_at: string | null
  /**
   * Last successful use.
   */
  last_used_at: string | null
  /**
   * Revocation time.
   */
  revoked_at: string | null
  /**
   * Who minted it.
   */
  created_by_id: string
  /**
   * When it was minted.
   */
  created_at: string
  /**
   * An agent's or service's claims (`null` when the stored set is unreadable). The claim
   * language is the app's own.
   */
  claims: Claims | null
  /**
   * The stored claims don't decode or break a limit.
   */
  claims_invalid: boolean
  /**
   * The stored access mode doesn't decode, or needs an owner the token doesn't have.
   */
  mode_invalid: boolean
  /**
   * The OAuth client that minted it.
   */
  oauth_client_id: string | null
  /**
   * That client's name, when listed.
   */
  oauth_client_name: string | null
  /**
   * The resource an OAuth token is bound to (`mcp` or `api`).
   */
  oauth_resource: string | null
  /**
   * Its tripped circuit breaker (`null` when it isn't tripped).
   */
  tripped: TrippedSummary | null
  /**
   * Whether the caller may clear its trip.
   */
  can_clear_trip: boolean
  /**
   * Whether it is the panel assistant's, which backroom makes and keeps itself.
   */
  managed: boolean
}
/**
 * `POST /notifications`: the new notice's ID.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "NoticeCreated".
 */
export interface NoticeCreated {
  data: NoticeId
}
/**
 * A notice's ID.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "NoticeId".
 */
export interface NoticeId {
  /**
   * The ID.
   */
  id: string
}
/**
 * `GET /notifications`: a page of the caller's notices, newest first, with their senders' names.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "NoticePage".
 */
export interface NoticePage {
  /**
   * The notices.
   */
  data: NoticeView[]
  /**
   * Whether older notices follow.
   */
  has_more: boolean
  actors: ActorNames
}
/**
 * One notice as a recipient sees it (`backroom::notify::NoticeView`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "NoticeView".
 */
export interface NoticeView {
  /**
   * ID.
   */
  id: string
  /**
   * Title.
   */
  title: string
  /**
   * Plain text.
   */
  body: string | null
  /**
   * A kernel notice's title as keyed clauses (`null` for app notices and older rows).
   */
  title_i18n: MessageRef[] | null
  /**
   * The body's clauses, likewise.
   */
  body_i18n: MessageRef[] | null
  tone: Tone
  /**
   * Its link, when this recipient may follow it.
   */
  link: WireLink | null
  /**
   * The record it is about, when it links one this recipient may see; given on a panel without a web path too, where `link` is `null`.
   */
  target: NoticeTarget | null
  /**
   * The run it is about, when this recipient may see the run.
   */
  run_id: string | null
  /**
   * The approval a decision notice is about, when this recipient may see it.
   */
  approval_id: string | null
  /**
   * The bot that sent it (`null` for the app or the system).
   */
  sender: Sender | null
  /**
   * Whether this recipient read it.
   */
  read: boolean
  /**
   * When it was sent.
   */
  created_at: string
}
/**
 * The record a notice is about (`backroom::notify::NoticeTarget`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "NoticeTarget".
 */
export interface NoticeTarget {
  /**
   * The resource's slug.
   */
  resource: string
  /**
   * The record's key.
   */
  id: string
}
/**
 * Who sent a notice (`backroom::notify::Sender`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "Sender".
 */
export interface Sender {
  kind: ActorKind
  /**
   * The sender's actor ID.
   */
  id: string
}
/**
 * OAuth consent's own `400` (`backroom::oauth::authorize`'s `bad_request`): never a redirect.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OAuthBadRequest".
 */
export interface OAuthBadRequest {
  error: OAuthBadRequestDetail
}
/**
 * The inside of [`OAuthBadRequest`].
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OAuthBadRequestDetail".
 */
export interface OAuthBadRequestDetail {
  /**
   * The code (`oauth_invalid_client`, ..).
   */
  code: string
  /**
   * The message, in English.
   */
  message: string
  /**
   * The request's trace ID.
   */
  trace_id: string
  /**
   * The message's catalog key, when it has one.
   */
  key?: string
  /**
   * The key's parameters.
   */
  params?: {
    [k: string]: unknown
  }
}
/**
 * The client of a consent request.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OAuthClient".
 */
export interface OAuthClient {
  /**
   * Its id.
   */
  id: string
  /**
   * Its name.
   */
  name: string
  kind: OAuthClientKind
}
/**
 * What the consent page shows (`backroom::oauth::authorize`'s `show`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OAuthConsent".
 */
export interface OAuthConsent {
  client: OAuthClient
  /**
   * The redirect's host, as the page shows it.
   */
  redirect_host: string
  /**
   * Whether the redirect goes to this machine.
   */
  loopback: boolean
  resource_kind: OAuthResource
  requested_mode: AccessMode
  max_mode: AccessMode
  /**
   * The modes the person may pick.
   */
  modes: AccessMode[]
  /**
   * The longest lifetime, in seconds.
   */
  max_ttl_seconds: number
  /**
   * The lifetime picked at first, in seconds.
   */
  default_ttl_seconds: number
  /**
   * The person's live OAuth tokens.
   */
  active_count: number
  /**
   * The most live OAuth tokens per person.
   */
  max_per_user: number
  /**
   * The panel's brand.
   */
  brand: string
  /**
   * The client's redirect, carrying `error=access_denied`.
   */
  cancel_redirect: string
}
/**
 * Where the consent page sends the person next: the client's redirect, with a code or an error.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OAuthRedirect".
 */
export interface OAuthRedirect {
  /**
   * The URL to follow.
   */
  redirect: string
}
/**
 * An OAuth consent refusal (`backroom::oauth::authorize`'s `refused`): the envelope, plus where
 * the page sends the client to say the request was denied.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "OAuthRefusal".
 */
export interface OAuthRefusal {
  error: ErrorDetail
  /**
   * The client's redirect, carrying `error=access_denied`.
   */
  cancel_redirect: string
}
/**
 * An action a page offers, with the resource it belongs to (`page.{page}` for the page's own).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PageIndexAction".
 */
export interface PageIndexAction {
  /**
   * The slug its route takes.
   */
  resource: string
  /**
   * The action's name.
   */
  action: string
}
/**
 * One page of the index.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "PageIndexEntry".
 */
export interface PageIndexEntry {
  /**
   * The page's id.
   */
  id: string
  /**
   * Its title.
   */
  title: string
  /**
   * Its navigation group.
   */
  group: string | null
  /**
   * The ids of its tabs.
   */
  tabs: string[]
  /**
   * The actions it offers the actor: in its header, then in its sections.
   */
  actions: PageIndexAction[]
  /**
   * The ids of its record sections.
   */
  sections: string[]
}
/**
 * What "read all" did (`backroom::notify::ReadAll`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ReadAll".
 */
export interface ReadAll {
  /**
   * How many notices it marked.
   */
  marked: number
  /**
   * The runs of the notices it marked.
   */
  run_ids: string[]
}
/**
 * `POST /notifications/read-all`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ReadAllReply".
 */
export interface ReadAllReply {
  data: ReadAll
}
/**
 * A record's pending requests (`?with=pending`), as the approvals list answers them.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RecordPending".
 */
export interface RecordPending {
  /**
   * The requests.
   */
  data: ApprovalView[]
  actors?: ActorNames
}
/**
 * `GET /resources/{slug}/records/{id}`: one record (`backroom::enforce::RecordResponse`), with its
 * pending requests on `?with=pending`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RecordReply".
 */
export interface RecordReply {
  /**
   * The record, projected for the actor.
   */
  data: {
    [k: string]: unknown
  }
  /**
   * Relation labels, by field and key.
   */
  labels: {
    [k: string]: {
      [k: string]: unknown
    }
  }
  /**
   * The record's version for the actor.
   */
  version: string
  /**
   * The actions the actor may run on it, each with why it can't (`null` when it can).
   */
  actions: {
    [k: string]: string | null
  }
  /**
   * The record is in trash (sent only when it is).
   */
  trashed?: true
  /**
   * On a resource with field links, the links the viewer may follow.
   */
  links?: {
    [k: string]: {
      [k: string]: WireLink
    }
  }
  /**
   * The per-viewer relation affordances, by many field.
   */
  relations?: {
    [k: string]: RelationAffordance
  }
  /**
   * The many fields with more than `max_items` visible keys.
   */
  truncated?: string[]
  /**
   * On the user resource, whether the viewer may view the panel as this person.
   */
  can_impersonate?: boolean
  /**
   * On the user resource, the other panels the viewer may view as this person.
   */
  view_as_in?: ViewAsPanel[]
  /**
   * The record's inline child rows, by inline field the actor reads.
   */
  inline?: {
    [k: string]: InlineRows
  }
  pending?: RecordPending
}
/**
 * What the viewer may do with one many relation of a record (`backroom::relations::affordances`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationAffordance".
 */
export interface RelationAffordance {
  /**
   * Whether the viewer may replace the whole set (a field-mode many field).
   */
  can_edit: boolean
  /**
   * Whether the viewer may attach keys.
   */
  can_attach: boolean
  /**
   * Whether the viewer may detach keys.
   */
  can_detach: boolean
  /**
   * The approval rule that holds the viewer's changes, if one does.
   */
  approval: RelationApproval | null
  /**
   * With `can_edit`: the attached keys the viewer may pick, ordered by key.
   */
  selected?: RecordKey[]
  /**
   * With `can_edit`: whether more keys are attached than `selected` holds.
   */
  selected_truncated?: boolean
}
/**
 * The approval rule on a relation.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationApproval".
 */
export interface RelationApproval {
  /**
   * The roles that may decide.
   */
  by: string[]
  /**
   * How long a request waits, in seconds.
   */
  ttl_seconds: number
}
/**
 * A panel the viewer may view as this person (`backroom::view_as::view_as_in`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ViewAsPanel".
 */
export interface ViewAsPanel {
  /**
   * The panel's id.
   */
  panel: string
  /**
   * Its brand.
   */
  name: string
  /**
   * Its web path.
   */
  url: string
  /**
   * How long a session lasts, in minutes.
   */
  minutes: number
}
/**
 * `GET /resources/{slug}/records/{id}/relations/{relation}`: a page of a many relation as its target lists it
 * (`backroom::relations::RelatedPage`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelatedPage".
 */
export interface RelatedPage {
  /**
   * The rows, projected for the actor.
   */
  data: {
    [k: string]: unknown
  }[]
  /**
   * 1-based page.
   */
  page: number
  /**
   * Rows per page.
   */
  per_page: number
  /**
   * Total matching rows, capped by the resource's totals, or `null`.
   */
  total: number | null
  /**
   * Whether rows follow this page.
   */
  has_more: boolean
  /**
   * Whether `has_more` is exact.
   */
  has_more_exact: boolean
  /**
   * Whether `total` is exact.
   */
  total_exact: boolean
  /**
   * On a read with trash, the keys of the rows in trash.
   */
  trashed?: unknown[]
  /**
   * By row key, the actions the actor may run on that row, each with why it can't (`null` when it can).
   */
  row_actions?: {
    [k: string]: {
      [k: string]: string | null
    }
  }
  /**
   * On a resource with field links, the links the viewer may follow.
   */
  links?: {
    [k: string]: {
      [k: string]: WireLink
    }
  }
  /**
   * By row key, the many fields with more than `max_items` visible keys.
   */
  truncated?: {
    [k: string]: string[]
  }
  /**
   * On the user resource, the row keys the viewer may view the panel as.
   */
  impersonatable?: string[]
  /**
   * By row key, the tone of each row a declared row tone matches.
   */
  tones?: {
    [k: string]: RowTone
  }
  /**
   * With `group_by`: the page's runs of rows with the same key, each with its count and
   * summaries over the whole list when the total is exact.
   */
  groups?: ListGroups | null
  /**
   * The target's relation labels for the page's rows.
   */
  labels: {
    [k: string]: {
      [k: string]: unknown
    }
  }
  /**
   * By target key, the relation's pivot columns of that link.
   */
  pivot: {
    [k: string]: {
      [k: string]: unknown
    }
  }
  /**
   * The parent's affordances for the relation.
   */
  relations: {
    [k: string]: RelationAffordance
  }
}
/**
 * One relation-picker option (`backroom::security::enforce::RelationOption`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationOption".
 */
export interface RelationOption {
  /**
   * The target's key, in its JSON type.
   */
  value: unknown
  /**
   * The target's display field, in its JSON type.
   */
  label: unknown
}
/**
 * `GET /resources/{slug}/options`: a relation picker's options.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RelationOptions".
 */
export interface RelationOptions {
  /**
   * The options.
   */
  data: RelationOption[]
}
/**
 * What a move did: the moved row's new version (`None` once the actor can't read it), its
 * position, whether anything was written, and how many other rows were renumbered. It is also
 * the reply of `PATCH /resources/{slug}/reorder`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ReorderReply".
 */
export interface ReorderReply {
  /**
   * The moved row's key.
   */
  id: string
  /**
   * Its version after the move, as the actor reads it.
   */
  version: string | null
  /**
   * Its position.
   */
  position: number
  /**
   * `false` when the row already sat there and nothing was written.
   */
  moved: boolean
  /**
   * How many other rows the move renumbered.
   */
  renumbered: number
}
/**
 * A field's change in a resource dry run.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceFieldChange".
 */
export interface ResourceFieldChange {
  /**
   * The field.
   */
  field: string
  /**
   * Its stored value (absent on create), or `[changed]` for a write-only field.
   */
  before?: unknown
  /**
   * Its new value, or `[changed]` for a write-only field.
   */
  after: unknown
  /**
   * Who wrote the value: the server, or the resource's `before_save` (absent when the body
   * did).
   */
  origin?: ChangeOrigin | null
}
/**
 * A many field's change in a resource dry run, echoed as submitted (`null` for a side not sent).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceRelationChange".
 */
export interface ResourceRelationChange {
  /**
   * The many field.
   */
  field: string
  /**
   * The keys to attach.
   */
  add: SubmittedKey[] | null
  /**
   * The keys to detach.
   */
  remove: SubmittedKey[] | null
}
/**
 * An inline field's change in a resource dry run: its row counts and its rows.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceInlineChange".
 */
export interface ResourceInlineChange {
  /**
   * The inline field.
   */
  field: string
  /**
   * The rows it would create.
   */
  create: number
  /**
   * The rows it would update.
   */
  update: number
  /**
   * The rows it would delete (`0` when the actor can't read the parent: that answer echoes only
   * the rows the body sent, and nothing of the stored set).
   */
  delete: number
  /**
   * Each created and updated row in body order, then each deleted row in key order.
   */
  rows: ResourceInlineRow[]
  /**
   * The relation titles of the keys the rows' changes show, by field and key (absent when
   * none).
   */
  labels?: {
    [k: string]: {
      [k: string]: unknown
    }
  } | null
}
/**
 * One child row of an inline change in a resource dry run.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceInlineRow".
 */
export interface ResourceInlineRow {
  change: InlineRowChange
  /**
   * The row's index in the body's `rows` (absent on a deleted row).
   */
  index?: number | null
  /**
   * The stored row's key (absent on a created row).
   */
  id?: string | null
  /**
   * The row's changes the actor may read (absent on a deleted row).
   */
  changes?: ResourceFieldChange[] | null
  /**
   * How many of the row's written fields the actor may not read, changed or not (absent on a
   * deleted row).
   */
  changes_hidden?: number | null
}
/**
 * A CRUD dry run's answer (`backroom::security::dry_run::DryRun`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceDryRun".
 */
export interface ResourceDryRun {
  /**
   * Always `dry_run`.
   */
  status: 'dry_run'
  op: DryOp
  /**
   * What would change: `{ field, before?, after, origin? }`, `{ field, add, remove }` or an inline field's rows.
   */
  changes: ResourceDryChange[]
  /**
   * How many written fields the actor may not read, changed or not.
   */
  changes_hidden: number
  /**
   * For a delete: whether the record would move to trash.
   */
  trashes?: boolean
  /**
   * Whether the real call would wait for the owner's confirmation.
   */
  confirmation: boolean
  refused?: DryRefusal
  /**
   * The message the real call's refusal would carry, beside `refused`.
   */
  refusal_message?: string
  /**
   * The relation titles of the keys the changes show, by field and key, for the rows the actor
   * may list (as a record reply has them). Only the HTTP routes look them up, and never for a
   * row the actor can't read.
   */
  labels?: {
    [k: string]: {
      [k: string]: unknown
    }
  }
}
/**
 * One resource of the index.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ResourceIndexEntry".
 */
export interface ResourceIndexEntry {
  /**
   * The slug.
   */
  slug: string
  /**
   * The singular label.
   */
  label: string
  /**
   * The plural label.
   */
  plural_label: string
  /**
   * The navigation group.
   */
  group: string | null
  abilities: IndexAbilities
  /**
   * The names of the actions the actor may run.
   */
  actions: string[]
  /**
   * The names of its views.
   */
  views: string[]
  /**
   * The names of its metrics.
   */
  metrics: string[]
}
/**
 * `POST /runs/{id}/cancel` (`202`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunCancelled".
 */
export interface RunCancelled {
  data: RunView
}
/**
 * `GET /runs/{id}`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunOne".
 */
export interface RunOne {
  data: RunView
  actors: ActorNames
}
/**
 * The receipt of a queued action (HTTP `202`, `backroom::runs::RunReceipt`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunReceipt".
 */
export interface RunReceipt {
  status: RunReceiptStatus
  /**
   * The run's ID.
   */
  run_id: string
  /**
   * When the run was queued.
   */
  queued_at: string
  run?: RunView
}
/**
 * `GET /runs`: a page of runs, newest first, with their actors' names.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "RunsPage".
 */
export interface RunsPage {
  /**
   * The runs.
   */
  data: RunView[]
  /**
   * The page.
   */
  page: number
  /**
   * Rows per page.
   */
  per_page: number
  /**
   * Whether another page follows.
   */
  has_more: boolean
  actors: ActorNames
}
/**
 * A committed write whose record the actor may no longer read: exactly
 * `{ "saved": true, "id": null, "data": null }`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SavedWithoutData".
 */
export interface SavedWithoutData {
  /**
   * Always `true`.
   */
  saved: true
  /**
   * Always `null`.
   */
  id: null
  /**
   * Always `null`.
   */
  data: null
}
/**
 * `GET /schema/index`: the panel as this actor sees it, by name.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SchemaIndex".
 */
export interface SchemaIndex {
  panel: Panel
  actor: Actor
  /**
   * The identity this index was built for (its `ETag` varies with it).
   */
  identity: string
  /**
   * Where the actor stands under tenancy (`null` without tenancy).
   */
  tenancy: Tenancy | null
  /**
   * The resources the actor may list.
   */
  resources: ResourceIndexEntry[]
  /**
   * The pages the actor may see.
   */
  pages: PageIndexEntry[]
  /**
   * The widgets the actor may see.
   */
  widgets: WidgetEntry[]
  schema_paths: SchemaPaths
}
/**
 * Where each part of the schema is.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SchemaPaths".
 */
export interface SchemaPaths {
  /**
   * This index.
   */
  index: string
  /**
   * One resource, whole.
   */
  resource: string
  /**
   * One page, whole.
   */
  page: string
  /**
   * The whole schema, with the route map (`endpoints`) and the `conventions` its routes share.
   */
  full: string
}
/**
 * One global search hit (`backroom::security::enforce::SearchHit`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SearchHit".
 */
export interface SearchHit {
  /**
   * The resource's slug.
   */
  resource: string
  /**
   * The record's key, in its JSON type.
   */
  id: unknown
  /**
   * The title field's value (the key when the title isn't readable).
   */
  title: unknown
  /**
   * The subtitle field's value, `null` when it isn't readable.
   */
  subtitle: unknown
}
/**
 * `GET /search`: global search's hits.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SearchReply".
 */
export interface SearchReply {
  /**
   * The hits, in manifest order.
   */
  data: SearchHit[]
}
/**
 * `GET /pages/{page}/sections/{section}`: the record's `GET` without its key and links, with the
 * section's opaque version (`backroom::pages`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SectionReply".
 */
export interface SectionReply {
  /**
   * The record without its key, projected for the actor.
   */
  data: {
    [k: string]: unknown
  }
  /**
   * Relation labels, by field and key.
   */
  labels: {
    [k: string]: {
      [k: string]: unknown
    }
  }
  /**
   * The section's version.
   */
  version: string
  /**
   * Whether the viewer may edit the section.
   */
  editable: boolean
  /**
   * The per-viewer relation affordances, by many field.
   */
  relations?: {
    [k: string]: RelationAffordance
  }
  /**
   * The many fields with more than `max_items` visible keys.
   */
  truncated?: string[]
}
/**
 * `PATCH /pages/{page}/sections/{section}`: the section as written, and whether the viewer may
 * update it still.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SectionWritten".
 */
export interface SectionWritten {
  /**
   * The record without its key, projected for the actor.
   */
  data: {
    [k: string]: unknown
  }
  /**
   * Relation labels, by field and key.
   */
  labels: {
    [k: string]: {
      [k: string]: unknown
    }
  }
  /**
   * The section's version.
   */
  version: string
  /**
   * Whether the viewer may edit the section.
   */
  editable: boolean
  /**
   * The per-viewer relation affordances, by many field.
   */
  relations?: {
    [k: string]: RelationAffordance
  }
  /**
   * The many fields with more than `max_items` visible keys.
   */
  truncated?: string[]
  abilities: SectionAbilities
}
/**
 * One subject's decision on each surface.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SurfaceRow".
 */
export interface SurfaceRow {
  subject: ExplainSubject
  /**
   * One cell per surface, in the report's `surfaces` order.
   */
  cells: SurfaceCell[]
}
/**
 * The decisions about one actor that differ across the surfaces.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "SurfacesReport".
 */
export interface SurfacesReport {
  /**
   * The report's format version.
   */
  version: number
  /**
   * The resource's slug.
   */
  resource: string
  actor: ExplainActor
  /**
   * The record key the per-record decisions were checked against.
   */
  record?: string | null
  /**
   * Whether the record was looked up in the trash (sent only when it was).
   */
  trashed?: boolean
  /**
   * The surfaces, in the order of each row's cells.
   */
  surfaces: Surface[]
  /**
   * The subjects whose decisions differ.
   */
  rows: SurfaceRow[]
}
/**
 * `GET /tokens`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TokenList".
 */
export interface TokenList {
  /**
   * The tokens the caller may see.
   */
  data: TokenRecord[]
  actors: ActorNames
}
/**
 * `POST /tokens` (`201`): the new token, and its secret, shown once.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TokenMinted".
 */
export interface TokenMinted {
  data: MintedToken
  reveal: TokenReveal
}
/**
 * A minted token's secret.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TokenReveal".
 */
export interface TokenReveal {
  /**
   * What it is.
   */
  label: string
  /**
   * The raw token.
   */
  value: string
  /**
   * A warning about what the token can't do here: on a panel without a web path, the
   * requests of a delegated `standard` token that need its owner's confirmation
   * are refused.
   */
  note?: string
}
/**
 * `POST /tokens/{id}/restore`: the assistant's token, on again.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TokenRestored".
 */
export interface TokenRestored {
  data: TokenRecord
}
/**
 * `DELETE /tokens/{id}`: the revoked token.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TokenRevoked".
 */
export interface TokenRevoked {
  data: TokenRecord
}
/**
 * `POST /tokens/{id}/clear-trip`: the token, its trip cleared.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "TokenTripCleared".
 */
export interface TokenTripCleared {
  data: TokenRecord
}
/**
 * `POST /uploads`: a published upload (`backroom::files::ingest::UploadReceipt`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "UploadReceipt".
 */
export interface UploadReceipt {
  /**
   * The single-use token, `upl_` and 43 base64url characters.
   */
  upload: string
  /**
   * The client's name for the file, cleaned.
   */
  name: string
  /**
   * The recorded type.
   */
  type: string
  /**
   * Bytes.
   */
  size: number
  /**
   * When the token expires unused.
   */
  expires_at: string
}
/**
 * The upload route's own `413` for a form past its cap (`backroom::files::upload`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "UploadTooLarge".
 */
export interface UploadTooLarge {
  error: UploadTooLargeDetail
}
/**
 * The inside of [`UploadTooLarge`].
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "UploadTooLargeDetail".
 */
export interface UploadTooLargeDetail {
  /**
   * Always `too_large`.
   */
  code: 'too_large'
  /**
   * The message, in English.
   */
  message: string
  /**
   * Always `error.upload_too_large`.
   */
  key: 'error.upload_too_large'
  /**
   * The key's parameters: none.
   */
  params: {}
  /**
   * The request's trace ID.
   */
  trace_id: string
}
/**
 * One view's count (`backroom::filters::ViewCount`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ViewCount".
 */
export interface ViewCount {
  /**
   * The view.
   */
  name: string
  /**
   * Its count, or `null` when the view or the resource doesn't count.
   */
  count: number | null
  /**
   * Whether `count` is exact.
   */
  exact: boolean
}
/**
 * `GET /resources/{slug}/views`: each available view's count.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "ViewCounts".
 */
export interface ViewCounts {
  /**
   * The counts, one per view.
   */
  data: ViewCount[]
}
/**
 * `GET /approvals/waiting`.
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "WaitingCount".
 */
export interface WaitingCount {
  /**
   * The pending requests the caller could decide.
   */
  count: number
}
/**
 * A created or updated record and its new version (`backroom::enforce::Written`).
 *
 * This interface was referenced by `BackroomWire`'s JSON-Schema
 * via the `definition` "WrittenRecord".
 */
export interface WrittenRecord {
  /**
   * The record, projected for the actor.
   */
  data: {
    [k: string]: unknown
  }
  /**
   * The record's version for the actor.
   */
  version: string
  /**
   * Relation labels for `data`.
   */
  labels?: {
    [k: string]: {
      [k: string]: unknown
    }
  }
  /**
   * The per-viewer relation affordances, by many field.
   */
  relations?: {
    [k: string]: RelationAffordance
  }
  /**
   * The many fields with more than `max_items` visible keys.
   */
  truncated?: string[]
  /**
   * The written record's links (`{}` when none qualifies).
   */
  links: {
    [k: string]: {
      [k: string]: WireLink
    }
  }
  /**
   * The record's inline child rows, by inline field the actor reads.
   */
  inline?: {
    [k: string]: InlineRows
  }
}
