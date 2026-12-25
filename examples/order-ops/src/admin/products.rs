//! Products: admins set prices; sales keep the stock up to date and read the prices; everyone
//! else reads products without their prices.

use backroom::prelude::*;

use crate::models::Product;

#[backroom::resource]
impl ModelResource for Product {
    fn options(o: &mut Options<Self>) {
        o.icon("box")
            .title(Product::name)
            .search((Product::sku, Product::name))
            .default_sort(Product::sku, Direction::Asc);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(Product::sku)
            .label("SKU")
            .write_roles(["admin"])
            .sortable(true)
            .filterable(true);
        f.field(Product::name).write_roles(["admin"]);
        // The pricing group (one element edits the three, with a "% off" between the prices)
        // beside the stock, side by side once the row is wide enough.
        f.row(|row| {
            row.stack(2, |f| {
                f.group("pricing", |f| {
                    f.field(Product::price)
                        .currency("EUR")
                        .read_roles(["admin", "sales"])
                        .write_roles(["admin"])
                        .rules(rules![min(0)]);
                    f.field(Product::sale_price)
                        .label("Sale price")
                        .currency("EUR")
                        .read_roles(["admin", "sales"])
                        .write_roles(["admin"])
                        .rules(rules![min(0)]);
                    f.field(Product::sale_ends_on)
                        .label("Sale ends on")
                        .read_roles(["admin", "sales"])
                        .write_roles(["admin"])
                        .hide_on_index();
                })
                .form_element("ops-pricing");
            });
            row.stack(1, |f| {
                f.panel("Inventory", |f| {
                    f.field(Product::stock)
                        .write_roles(["admin", "sales"])
                        .rules(rules![min(0)]);
                })
                .columns(1);
            });
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
            .allow(["sales"], Ops::READ | Ops::UPDATE)
            .allow(["supervisor", "dispatcher"], Ops::READ)
    }
}
