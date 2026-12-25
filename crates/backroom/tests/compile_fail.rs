//! Misuse of `#[derive(Admin)]`, resource files, and `#[backroom::action]` fails to compile with
//! a clear message.
//!
//! Kept as its own integration test target (outside `tests/it/`) so `scripts/test-db.sh` does not
//! run database-independent `trybuild` checks twice in parallel on PostgreSQL and MySQL.

#[test]
fn misuse_fails_to_compile() {
    trybuild::TestCases::new().compile_fail("tests/ui/*.rs");
}
