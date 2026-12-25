//! `backroom`: the universal remote CLI for backroom admin panels.

fn main() -> std::process::ExitCode {
    backroom_cli::Brand::backroom().run()
}
