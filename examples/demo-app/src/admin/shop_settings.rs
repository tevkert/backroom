//! The shop's settings: one row, edited on the Shop settings page (`Page::settings`) and
//! off the sidebar as a resource. Admins change it; ops people see it read-only. The logo is a
//! public image.

use backroom::prelude::*;

use crate::models::ShopSettings;

#[backroom::resource]
impl ModelResource for ShopSettings {
    fn options(o: &mut Options<Self>) {
        o.label("Shop settings")
            .plural_label("Shop settings")
            .slug("shop-settings")
            .icon("settings")
            .title(ShopSettings::shop_name)
            .navigation(false);
    }

    fn fields(f: &mut Fields<Self>) {
        f.panel("Store", |f| {
            f.field(ShopSettings::shop_name)
                .label("Shop name")
                .rules(rules![max_length(80)]);
            f.field(ShopSettings::support_email)
                .label("Support email")
                .email()
                .rules(rules![email]);
            f.field(ShopSettings::logo)
                .label("Logo")
                .image()
                .disk("public")
                .public()
                .directory("brand");
        });
        f.panel("Checkout", |f| {
            f.field(ShopSettings::currency)
                .rules(rules![min_length(3), max_length(3)]);
            f.field(ShopSettings::maintenance)
                .label("Maintenance mode")
                .help("Checkout is closed while this is on.");
            f.field(ShopSettings::checkout_note).label("Checkout note");
        });
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::READ)
    }
}
