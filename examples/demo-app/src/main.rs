use std::process::ExitCode;

fn main() -> ExitCode {
    app::admin::mark_started();
    app::configure().run()
}
