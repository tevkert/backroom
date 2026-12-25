//! Categories: their fields are inferred from the model (`#[derive(Admin)]`); admins get full
//! CRUD. This file adds its relation fields: the category's products as a tab (the inverse,
//! read-only side of `category_product`; products are the writable side), how many products it
//! holds, and how many of those are on sale. Ops people and the pricing role (`pricing-bot`) read
//! categories, which they need to place products in them: an agent can link a product only to a
//! category it can list and open, and whose key it can read.
//! Categories also keep a hand-picked order: the list sorts by `position`, and admins move rows by
//! their handle (or `PATCH /resources/categories/reorder`, MCP `categories_reorder`).

use backroom::prelude::*;

use crate::models::{Category, Product};

#[backroom::resource]
impl ModelResource for Category {
    fn options(o: &mut Options<Self>) {
        o.reorderable(Category::position)
            .default_sort(Category::position, Direction::Asc);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Category::id);
        f.field(Category::name);
        f.many(Category::products).as_tab().read_only();
        // The tab's field is named after the relation (`products`), so the count takes another name.
        f.count("product_count", Category::products)
            .label("Products")
            .help("The products you can see.")
            .show_on_index();
        f.count("featured_products", Category::products)
            .label("On sale")
            .help("The products you can see that are on sale.")
            .filter(field(Product::active).eq(true))
            .show_on_index();
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops", "pricing"], Ops::READ)
    }
}
