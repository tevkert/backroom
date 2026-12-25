//! `backroom` itself, built through the library as the `backroom` binary is.

fn main() -> std::process::ExitCode {
    backroom_cli::Brand::backroom().run()
}
