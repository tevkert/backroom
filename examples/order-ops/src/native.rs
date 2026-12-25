//! Native-screen browser fixtures. Keep them outside the showcase's discovery tree.
use crate::models::{Order, Status};
use backroom::prelude::*;
use laravel::{
    console::clap,
    model::{BelongsTo, create, model},
    time::Timestamp,
};

pub(crate) fn panel(panel: BackroomPanel) -> BackroomPanel {
    panel.discover(module_path!()).dashboard(|d| {
        d.resource_list(
            ResourceList::new("flagged", "suppliers")
                .label("Flagged suppliers")
                .view("flagged")
                .per_page(5),
        )
    })
}

#[model]
#[derive(Admin)]
pub struct Supplier {
    pub id: i64,
    pub name: String,
    pub account_number: i64,
    pub flagged: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
#[derive(Admin)]
pub struct SupplierContact {
    pub id: i64,
    pub supplier_id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[belongs_to]
    pub supplier: BelongsTo<Supplier>,
}

#[backroom::resource]
impl ModelResource for Supplier {
    fn options(o: &mut Options<Self>) {
        o.title(Supplier::name)
            .search((Supplier::name,))
            .per_page([10, 25])
            .quick_filters(Supplier::flagged)
            .default_sort(Supplier::name, Direction::Asc);
        o.related(SupplierContact::supplier_id)
            .label("Contacts")
            .name("contacts");
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(Supplier::name)
            .required(true)
            .write_roles(["admin"])
            .sortable(true)
            .filterable(true)
            .rules(rules![min_length(1)]);
        f.field(Supplier::flagged).write_roles(["admin"]).filterable(true);
        f.panel("Account", |f| {
            f.field(Supplier::account_number).write_roles(["admin"]).sortable(true);
        })
        .collapsed();
    }
    fn views() -> Views<Self> {
        views![
            View::new("flagged", "Flagged")
                .filter(field(Supplier::flagged).eq(true))
                .list_columns((Supplier::name, Supplier::account_number))
        ]
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
    fn actions() -> Actions<Self> {
        actions![mark_reviewed]
    }
    async fn validate(_ctx: &AdminContext, write: &Write<'_, Self>) -> backroom::Result<()> {
        if let Some(number) = write.get(Supplier::account_number)
            && let Some(other) = Supplier::query()
                .filter(Supplier::account_number.eq(number))
                .first()
                .await?
            && Some(other.id) != write.old(Supplier::id)
        {
            return Err(BackroomError::invalid_field(
                "account_number",
                "Another supplier has this account number.",
            ));
        }
        Ok(())
    }
}

/// Clear the flag after reviewing the selected suppliers.
#[backroom::action(mutating, roles("admin"), show(row, bulk, view("flagged")))]
async fn mark_reviewed(suppliers: Targets<Supplier>) -> backroom::Result<ActionResponse> {
    let count = Supplier::query()
        .filter(Supplier::id.is_in(suppliers.keys()))
        .update()
        .flagged(false)
        .await?;
    Ok(ActionResponse::updated(count, suppliers.len() as u64))
}

#[backroom::resource]
impl ModelResource for SupplierContact {
    fn options(o: &mut Options<Self>) {
        o.title(SupplierContact::name).search((SupplierContact::name,));
    }
    fn fields(f: &mut Fields<Self>) {
        f.field(SupplierContact::name).sortable(true);
        f.field(SupplierContact::supplier_id).filterable(true);
    }
    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}

/// Seed the isolated native browser workflows after the normal showcase seed.
#[derive(clap::Parser)]
#[command(name = "order-ops:native-fixtures")]
pub(crate) struct Fixtures;

#[laravel::console::command]
impl Fixtures {
    async fn handle(self) -> laravel::Result<()> {
        for i in 1_i64..=30 {
            let account_number = if i <= 5 {
                9_007_199_254_740_993 + (i - 1) * 4
            } else {
                1000 + i
            };
            let supplier = create!(Supplier {
                name: format!("Supplier {i:02}"),
                account_number,
                flagged: i % 2 == 0
            })
            .await?;
            if i == 6 || i == 7 {
                for n in 1..=14 {
                    create!(SupplierContact {
                        supplier_id: supplier.id,
                        name: format!("Contact {n:02}")
                    })
                    .await?;
                }
            }
        }
        let sample = Order::query()
            .filter(Order::number.eq("OP-1001"))
            .first()
            .await?
            .ok_or_else(|| laravel::Error::msg("Seed the showcase orders first."))?;
        for seq in [2001_i64, 2002] {
            create!(Order {
                seq,
                number: format!("OP-{seq}"),
                customer: sample.customer.clone(),
                reference: None::<String>,
                product_id: sample.product_id,
                quantity: sample.quantity,
                warehouse: sample.warehouse.clone(),
                status: Status::Confirmed,
                placed_on: sample.placed_on,
                total_cents: sample.total_cents,
            })
            .await?;
        }
        Ok(())
    }
}
