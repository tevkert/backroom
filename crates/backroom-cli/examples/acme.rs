//! A CLI for Acme's panel under Acme's own name: `acme login`, `acme schema`, `ACME_TOKEN` and
//! `~/.config/acme`. Build it as its own crate's `src/main.rs`, with `backroom-cli` as its one
//! dependency.

fn main() -> std::process::ExitCode {
    backroom_cli::Brand::new("acme")
        .display_name("Acme")
        .version(env!("CARGO_PKG_VERSION"))
        .default_url("https://portal.example.com/admin")
        .run()
}
