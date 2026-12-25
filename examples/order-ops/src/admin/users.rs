//! The people, for admins only: everyone else meets them by name.

use backroom::prelude::*;

use crate::models::User;

#[backroom::resource]
impl ModelResource for User {
    fn options(o: &mut Options<Self>) {
        o.navigation(false).title(User::name);
    }

    fn fields(f: &mut Fields<Self>) {
        f.field(User::name);
        f.field(User::email).email();
        f.field(User::role);
    }

    fn policy() -> Policy<Self> {
        Policy::admins()
    }
}
