// Type-level checks that the SPA still sends everything ABI 1 promises. Type-checked with the SPA
// (`tsc -p .`) and imported by nothing, so it never ships. Plain assignment misses three kinds of
// drift: an optional promised key that disappears (at any depth), a narrowed callback parameter,
// and an incomplete runtime name list. Each assertion below fails `tsc` when one happens.
import type * as Abi from './abi'
import type { CORE_MEMBERS, DISPLAY_CONTEXT, DISPLAY_HOST, DISPLAY_PROPS, EXTENDED_MEMBERS, FORM_CONTEXT, FORM_FIELD, FORM_MEMBERS, FORM_PROPS, SCREEN_CONTEXT, SCREEN_DETAIL, SCREEN_MOVE, SCREEN_PAGE, SCREEN_PROPS, SCREEN_RECORD, SCREEN_ROW, SEAM_CONTEXT, SEAM_PROPS } from './abiLists'
import type { displayHost, displayProps } from './display'
import type { ActorNames, ApiErrorBody, BoardFilterDef, DashboardItem, JsonSchema, Labels, PageManifest, PageRecord, RecordResponse, RecordTitles, Row, SavedWithoutData, UploadReceipt, WidgetData, WireLink } from '../api/types'
import type { BoardValues } from '../lib/boardFilters'
import type { HostOutcome } from './modals'
import type { ItemFeed, PageActionDescriptor, SectionFeed, itemFeed, sectionFeed } from '../pages/Page'
import type { refreshFailure, widgetMeta } from '../components/cards'

type Assert<T extends true> = T

/** `T`'s named keys, without index signatures. */
type KnownKeys<T> = keyof { [K in keyof T as string extends K ? never : number extends K ? never : symbol extends K ? never : K]: T[K] }
/** `T`'s required named keys. */
type RequiredKeys<T> = { [K in KnownKeys<T>]-?: object extends Pick<T, K> ? never : K }[KnownKeys<T>]
type None<T> = [T] extends [never] ? true : false
type All<T> = [T] extends [true] ? true : false

/** `Spa`'s value for `K` fits the ABI's: as it is for a required key, without `undefined` for an optional one. */
type Fits<Spa, Promised, K extends keyof Spa & keyof Promised> = K extends RequiredKeys<Promised>
  ? Required<Spa>[K] extends Required<Promised>[K]
    ? true
    : false
  : Exclude<Spa[K], undefined> extends Exclude<Promised[K], undefined>
    ? true
    : false

/**
 * Every key the ABI names exists on the SPA's type (optional ones too), a key the ABI requires is
 * required there, and each keeps a type the ABI's accepts.
 */
export type Covers<Spa, Promised> =
  None<Exclude<KnownKeys<Promised>, KnownKeys<Spa>>> extends true
    ? None<Exclude<RequiredKeys<Promised>, RequiredKeys<Spa>>> extends true
      ? All<{ [K in KnownKeys<Promised> & KnownKeys<Spa>]-?: Fits<Spa, Promised, K> }[KnownKeys<Promised> & KnownKeys<Spa>]>
      : false
    : false

type UnionToIntersection<U> = (U extends unknown ? (value: U) => void : never) extends (value: infer I) => void ? I : never
type IsUnion<T> = [T] extends [UnionToIntersection<T>] ? false : true
/** Where the recursion stops: values, functions and the browser's own objects (their types are shared). */
type Stop = string | number | boolean | bigint | symbol | null | undefined | ((...args: never[]) => unknown) | Element | CSSStyleSheet | Response | File | CustomEvent

/**
 * `Covers`, then into each promised key's value: objects (optional ones in their `Required` form),
 * array elements and record values. A union of object types isn't split blindly: each discriminated
 * union is asserted per variant below.
 */
export type DeepCovers<Spa, Promised, Depth extends unknown[] = []> = unknown extends Promised
  ? true
  : Depth['length'] extends 6
    ? true
    : DeepObject<NonNullable<Spa>, NonNullable<Promised>, [...Depth, unknown]>
// `Depth` ends the walk through recursive shapes (a schema's `items` is a schema).
type DeepObject<Spa, Promised, Depth extends unknown[]> = [Promised] extends [Stop]
  ? true
  : IsUnion<Promised> extends true
    ? true
    : Promised extends readonly (infer P)[]
      ? Spa extends readonly (infer S)[]
        ? DeepCovers<S, P, Depth>
        : false
      : Covers<Spa, Promised> extends true
        ? All<
            | { [K in KnownKeys<Promised> & KnownKeys<Spa>]-?: DeepCovers<Required<Spa>[K], Required<Promised>[K], Depth> }[KnownKeys<Promised> & KnownKeys<Spa>]
            | (string extends keyof Promised ? (string extends keyof Spa ? DeepCovers<Spa[string & keyof Spa], Promised[string & keyof Promised], Depth> : true) : true)
          >
        : false

/** `List` holds every key of `T` and nothing else. */
export type Exhaustive<T, List extends readonly unknown[]> = None<Exclude<keyof T, List[number]>> extends true ? None<Exclude<List[number], keyof T>> : false

// The runtime lists.
export type CheckHostMembers = Assert<Exhaustive<Abi.FieldHostV1, [...typeof CORE_MEMBERS, ...typeof EXTENDED_MEMBERS]>>
export type CheckMembersApart = Assert<None<(typeof CORE_MEMBERS)[number] & (typeof EXTENDED_MEMBERS)[number]>>
type SeamList<S extends Abi.Seam> = Exclude<keyof Abi.SeamProps[S], 'context' | 'host'>
type ContextList<S extends Abi.Seam> = Exclude<keyof Abi.SeamProps[S]['context'], keyof Abi.CommonContext>
export type CheckSeamProps = Assert<All<{ [S in Abi.Seam]: Exhaustive<Record<SeamList<S>, true>, typeof SEAM_PROPS[S]> }[Abi.Seam]>>
export type CheckDisplayProps = Assert<Exhaustive<Record<Exclude<keyof Abi.DisplayElementProps, 'context' | 'host'>, true>, typeof DISPLAY_PROPS>>
export type CheckDisplayContext = Assert<Exhaustive<Record<Exclude<keyof Abi.DisplayContext, keyof Abi.CommonContext>, true>, typeof DISPLAY_CONTEXT>>
export type CheckDisplayHostList = Assert<Exhaustive<Abi.DisplayHostV1, typeof DISPLAY_HOST>>
// The display host is a strict subset of the full host: the same members, with the same types.
export type CheckDisplayHostCore = Assert<None<Exclude<(typeof DISPLAY_HOST)[number], (typeof CORE_MEMBERS)[number]>>>
export type CheckDisplayHostSubset = Assert<Abi.BackroomHostV1 extends Abi.DisplayHostV1 ? true : false>
export type CheckSeamContext = Assert<All<{ [S in Abi.Seam]: Exhaustive<Record<ContextList<S>, true>, typeof SEAM_CONTEXT[S]> }[Abi.Seam]>>
export type CheckFormProps = Assert<Exhaustive<Record<Exclude<keyof Abi.FormElementProps, 'context' | 'host'>, true>, typeof FORM_PROPS>>
export type CheckFormContext = Assert<Exhaustive<Record<Exclude<keyof Abi.FormContext, keyof Abi.CommonContext>, true>, typeof FORM_CONTEXT>>
export type CheckFormMembers = Assert<Exhaustive<Abi.FormBindingV1, typeof FORM_MEMBERS>>
export type CheckFormField = Assert<Exhaustive<Abi.FormFieldState, typeof FORM_FIELD>>
// A form element's host is the full host: its reads go through `host.api`.
export type CheckFormHost = Assert<Abi.FormElementProps['host'] extends Abi.BackroomHostV1 ? (Abi.BackroomHostV1 extends Abi.FormElementProps['host'] ? true : false) : false>
// `options` answers the edit refusals that apply to a read, and `failed`; never `busy` or `lossy`.
export type CheckOptionsCodes = Assert<Exhaustive<Record<Extract<Abi.FormOptionsReply, { ok: false }>['code'], true>, ['stale', 'unavailable', 'read_only', 'not_writable', 'invalid_value', 'failed']>>
export type CheckOptionsWithinRefusals = Assert<None<Exclude<Extract<Abi.FormOptionsReply, { ok: false }>['code'], Abi.FormRefusalCode | 'failed'>>>

export type CheckScreenContext = Assert<Exhaustive<Record<Exclude<keyof Abi.ScreenContext, keyof Abi.CommonContext>, true>, typeof SCREEN_CONTEXT>>
export type CheckIndexProps = Assert<Exhaustive<Record<Exclude<keyof Abi.IndexScreenProps, 'context' | 'host'>, true>, typeof SCREEN_PROPS.index>>
export type CheckDetailProps = Assert<Exhaustive<Record<Exclude<keyof Abi.DetailScreenProps, 'context' | 'host'>, true>, typeof SCREEN_PROPS.detail>>
export type CheckScreenPage = Assert<Exhaustive<Abi.ScreenPage, typeof SCREEN_PAGE>>
export type CheckScreenRow = Assert<Exhaustive<Abi.ScreenRow, typeof SCREEN_ROW>>
export type CheckScreenMove = Assert<Exhaustive<Abi.ScreenMove, typeof SCREEN_MOVE>>
export type CheckScreenDetail = Assert<Exhaustive<Abi.ScreenDetail, typeof SCREEN_DETAIL>>
export type CheckScreenRecord = Assert<Exhaustive<Abi.ScreenRecord, typeof SCREEN_RECORD>>
// A form screen is a form element: the composer runs unchanged as a group's element or a screen.
export type CheckFormScreen = Assert<Abi.FormScreenProps extends Abi.FormElementProps ? (Abi.FormElementProps extends Abi.FormScreenProps ? true : false) : false>
// A refused move answers the dialog slot's and the session's refusals and `stale`; a failure carries its message.
export type CheckMoveRefusals = Assert<Exhaustive<Record<Extract<Abi.MoveResult, { kind: 'refused' }>['code'], true>, ['stale', 'unavailable', 'read_only', 'busy']>>
export type CheckMoveKinds = Assert<Exhaustive<Record<Abi.MoveResult['kind'], true>, ['done', 'cancelled', 'refused', 'failed']>>

// The payloads.
export type CheckSchema = Assert<DeepCovers<JsonSchema, Abi.JsonSchema>>
export type CheckAdminHints = Assert<DeepCovers<NonNullable<JsonSchema['x-admin']>, Abi.AdminHints>>
export type CheckLabels = Assert<DeepCovers<Labels, Abi.Labels>>
export type CheckRow = Assert<DeepCovers<Row, Abi.Row>>
export type CheckError = Assert<DeepCovers<ApiErrorBody, Abi.ApiErrorBody>>
export type CheckActors = Assert<DeepCovers<ActorNames, Abi.ActorNames>>
export type CheckTitles = Assert<DeepCovers<RecordTitles, Abi.RecordTitles>>
export type CheckBoardValues = Assert<DeepCovers<BoardValues, Abi.BoardValues>>
export type CheckRecordReply = Assert<DeepCovers<RecordResponse, Abi.RecordReply>>
export type CheckSavedWithoutData = Assert<DeepCovers<SavedWithoutData, Abi.SavedWithoutData>>
export type CheckUpload = Assert<DeepCovers<UploadReceipt, Abi.UploadReceipt>>
export type CheckOutcome = Assert<DeepCovers<HostOutcome, Abi.HostActionOutcome>>
export type CheckLink = Assert<DeepCovers<WireLink, Abi.WireLink>>
export type CheckItem = Assert<DeepCovers<DashboardItem, Abi.DashboardItem>>
export type CheckPageRecord = Assert<DeepCovers<PageRecord, Abi.PageRecord>>
export type CheckPage = Assert<DeepCovers<PageManifest, Abi.PageManifest>>
export type CheckPageTabs = Assert<DeepCovers<NonNullable<PageManifest['tabs']>[number], NonNullable<Abi.PageManifest['tabs']>[number]>>
export type CheckPageFilters = Assert<DeepCovers<BoardFilterDef, Abi.BoardFilter>>

// The widget data, per `kind`, both ways.
type Kind = Abi.WidgetData['kind']
export type CheckKinds = Assert<None<Exclude<WidgetData['kind'], Kind>> extends true ? None<Exclude<Kind, WidgetData['kind']>> : false>
type Variant<K extends Kind> = DeepCovers<Extract<WidgetData, { kind: K }>, Extract<Abi.WidgetData, { kind: K }>>
export type CheckVariants = Assert<All<{ [K in Kind]: Variant<K> }[Kind]>>
type Of<K extends Kind> = Extract<WidgetData, { kind: K }>
type AbiOf<K extends Kind> = Extract<Abi.WidgetData, { kind: K }>
export type CheckKeyValueEntries = Assert<DeepCovers<Of<'key_value'>['entries'][number], AbiOf<'key_value'>['entries'][number]>>
export type CheckChartSeries = Assert<DeepCovers<Of<'chart'>['series'][number], AbiOf<'chart'>['series'][number]>>
export type CheckChartPoints = Assert<DeepCovers<NonNullable<Of<'chart'>['series'][number]['points']>[number], NonNullable<AbiOf<'chart'>['series'][number]['points']>[number]>>
export type CheckTableColumns = Assert<DeepCovers<Of<'table'>['columns'][number], AbiOf<'table'>['columns'][number]>>
export type CheckStatsCards = Assert<DeepCovers<Of<'stats'>['stats'][number]['card'], AbiOf<'stats'>['stats'][number]['card']>>
export type CheckValueCompare = Assert<DeepCovers<Of<'value'>['compare'], AbiOf<'value'>['compare']>>
export type CheckValueSpark = Assert<DeepCovers<Of<'value'>['spark'], AbiOf<'value'>['spark']>>

// The objects the SPA builds itself, by what each builder returns rather than the type it is assigned
// to (which keeps an optional key the builder stopped sending): every promised key, and no other. The
// builders carry no return annotation, so `ReturnType` is the object each one builds.
type Exact<Spa, Promised> = DeepCovers<Spa, Promised> extends true ? None<Exclude<KnownKeys<NonNullable<Spa>>, KnownKeys<NonNullable<Promised>>>> : false
export type CheckRefreshFailure = Assert<Exact<ReturnType<typeof refreshFailure>, Abi.ItemError>>
export type CheckWidgetMeta = Assert<Exact<ReturnType<typeof widgetMeta>, Abi.WidgetMeta>>
export type CheckBuiltItemFeed = Assert<Exact<ReturnType<typeof itemFeed>, Abi.ItemFeed>>
export type CheckBuiltItemError = Assert<Exact<ReturnType<typeof itemFeed>['error'], Abi.ItemError>>
export type CheckBuiltDisplayProps = Assert<Exact<ReturnType<typeof displayProps>, Omit<Abi.DisplayElementProps, 'context' | 'host'>>>
export type CheckBuiltDisplayHost = Assert<Exact<ReturnType<typeof displayHost>, Abi.DisplayHostV1>>
export type CheckBuiltSectionFeed = Assert<Exact<ReturnType<typeof sectionFeed>, Abi.SectionFeed>>

// The page element's feeds.
export type CheckItemFeed = Assert<DeepCovers<ItemFeed, Abi.ItemFeed>>
export type CheckSectionFeed = Assert<DeepCovers<SectionFeed, Abi.SectionFeed>>
export type CheckDescriptor = Assert<DeepCovers<PageActionDescriptor, Abi.PageActionDescriptor>>
