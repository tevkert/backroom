//! A branded CLI as a team would ship it.

fn main() -> std::process::ExitCode {
    backroom_cli::Brand::new("acme")
        .display_name("Acme")
        .version("1.2.3")
        .run()
}
