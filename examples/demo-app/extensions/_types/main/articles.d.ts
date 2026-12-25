// backroom:extension --types articles --panel main (ABI 1). Managed: each run rewrites it;
// `--check` compares. From the panel's declarations for every role: at runtime a viewer gets
// these names or fewer, and only the live form says what is writable now.
import type { IndexScreenProps, ScreenSpec } from "/vendor/backroom/kit/v1/kit.js"

/** Every value a list row or record of `articles` can carry, by field (a viewer may get fewer). */
export type Values = {
  /** "Author's email". Read: admin. */
  readonly "author_email": null | string
  /** "Author". */
  readonly "author_id": null | number | string | { readonly digits: string }
  /** "Body". */
  readonly "body": string
  /** "Created at". */
  readonly "created_at": string
  /** "Featured". */
  readonly "featured_since": null | string
  /** "Id". */
  readonly "id": number | { readonly digits: string }
  /** "Internal notes". Read: admin. */
  readonly "internal_notes": null | string
  /** "Last edited by". */
  readonly "last_edited_by": null | string
  /** "Published at". */
  readonly "published_at": null | string
  /** "See also". */
  readonly "related_articles": readonly (number | string | { readonly digits: string })[]
  /** "Review note". Only used when Status is Awaiting review. Required then. */
  readonly "review_note": null | string
  /** "SEO". */
  readonly "seo": unknown
  /** "Slug". */
  readonly "slug": string
  /** "Status". Write: admin. */
  readonly "status": "draft" | "in_review" | "published"
  /** "Tags". */
  readonly "tags": readonly (number | string | { readonly digits: string })[]
  /** "Title". */
  readonly "title": string
  /** "Updated at". */
  readonly "updated_at": string
}

/** Actions a list row can offer (moves), by name. */
export type RowAction = "publish"
/** Actions a record can offer, by name. */
export type DetailAction = "publish" | "reply"

/** The index screen `demo-articles-board`: the fields it draws. */
export type IndexValues = Pick<Values, "author_email" | "author_id" | "published_at" | "status" | "title">
export type Index = IndexScreenProps<IndexValues, RowAction>
export type IndexSpec<P extends object = Record<never, never>> = ScreenSpec<"index", P, IndexValues, RowAction>
