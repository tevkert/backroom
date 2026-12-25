// backroom:extension --types products --panel main (ABI 1). Managed: each run rewrites it;
// `--check` compares. From the panel's declarations for every role: at runtime a viewer gets
// these names or fewer, and only the live form says what is writable now.
import type { DetailScreenProps, FormElementProps, FormElementSpec, ScreenSpec } from "/vendor/backroom/kit/v1/kit.js"

/** Every value a list row or record of `products` can carry, by field (a viewer may get fewer). */
export type Values = {
  /** "On sale". */
  readonly "active": boolean
  /** "Attributes". */
  readonly "attributes": unknown
  /** "Categories". Write: admin, ops, pricing. */
  readonly "categories": readonly (number | string | { readonly digits: string })[]
  /** "Sold on". */
  readonly "channels": readonly ("marketplace" | "store" | "web" | "wholesale")[]
  /** "Color". */
  readonly "color": null | string
  /** "Unit cost". Read: admin. Write: admin. */
  readonly "cost_cents": number | { readonly digits: string }
  /** "Created at". */
  readonly "created_at": string
  /** "Deleted at". */
  readonly "deleted_at": null | string
  /** "Description". */
  readonly "description": null | string
  /** "Discontinued". */
  readonly "discontinued_on": null | string
  /** "Flags". */
  readonly "flags": unknown
  /** "Id". */
  readonly "id": number | { readonly digits: string }
  /** "Image". Write: admin, ops, pricing. */
  readonly "image": unknown
  /** "Labels". */
  readonly "labels": readonly string[]
  /** "Launch date". */
  readonly "launch_on": null | string
  /** "Manual size". */
  readonly "manual_bytes": null | number | { readonly digits: string }
  /** "My unpaid orders". */
  readonly "my_open_orders": number | { readonly digits: string }
  /** "Name". */
  readonly "name": string
  /** "Next delivery". */
  readonly "next_delivery_at": null | string
  /** "Shop page". */
  readonly "page_url": null | string
  /** "Photo". */
  readonly "photo_url": null | string
  /** "Price". Write: admin. */
  readonly "price": string
  /** "Daily restock cutoff". */
  readonly "restock_cutoff": null | string
  /** "Sale price". Write: admin. */
  readonly "sale_price": null | string
  /** "SKU". */
  readonly "sku": string
  /** "Specifications". */
  readonly "specs": unknown
  /** "Stock". Write: admin, ops. */
  readonly "stock": number | { readonly digits: string }
  /** "Stock status". */
  readonly "stock_status": string
  /** "Supplier country". */
  readonly "supplier_country": null | string
  /** "Supplier". */
  readonly "supplier_id": null | number | string | { readonly digits: string }
  /** "Supplier reference". */
  readonly "supplier_ref": null | string
  /** "Updated at". */
  readonly "updated_at": string
  /** "Variants". */
  readonly "variants": readonly unknown[]
  /** "Views". */
  readonly "views": number | { readonly digits: string }
  /** "Weight (kg)". */
  readonly "weight_kg": null | number
}

/** Actions a list row can offer (moves), by name. */
export type RowAction = "put_on_sale" | "reprice" | "rescrape" | "restock" | "take_off_sale"
/** Actions a record can offer, by name. */
export type DetailAction = "put_on_sale" | "reparse" | "reprice" | "rescrape" | "switch_supplier" | "take_off_sale"

/** The detail screen `catalog-product-sheet`: every readable field (a viewer sees these or fewer). */
export type DetailValues = Pick<Values, "active" | "attributes" | "categories" | "channels" | "color" | "cost_cents" | "created_at" | "deleted_at" | "description" | "discontinued_on" | "flags" | "id" | "image" | "labels" | "launch_on" | "manual_bytes" | "my_open_orders" | "name" | "next_delivery_at" | "page_url" | "photo_url" | "price" | "restock_cutoff" | "sale_price" | "sku" | "specs" | "stock" | "stock_status" | "supplier_country" | "supplier_id" | "supplier_ref" | "updated_at" | "variants" | "views" | "weight_kg">
export type Detail = DetailScreenProps<DetailValues, DetailAction>
export type DetailSpec<P extends object = Record<never, never>> = ScreenSpec<"detail", P, DetailValues, DetailAction>

/** Form elements, by panel or group: each member's value as `form.set` takes it. */
export type BindingFields = {
  /** Panel "Pricing", element `demo-pricing`. */
  readonly "Pricing": {
    /** "Price". Write: admin. */
    readonly "price": string
    /** "Sale price". Write: admin. */
    readonly "sale_price": null | string
  }
}
export type Bindings = {
  readonly "Pricing": FormElementProps<BindingFields["Pricing"]>
}
export type BindingSpecs<P extends object = Record<never, never>> = {
  readonly "Pricing": FormElementSpec<P, BindingFields["Pricing"]>
}
