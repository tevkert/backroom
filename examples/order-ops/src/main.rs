use std::process::ExitCode;

fn main() -> ExitCode {
    let mode = std::env::var("ORDER_OPS_EXTENSIONS").ok();
    match order_ops::Extensions::from_env(mode.as_deref()) {
        Ok(extensions) => {
            order_ops::app::configure_mode(extensions, std::env::var("ORDER_OPS_NATIVE").as_deref() == Ok("1")).run()
        }
        Err(problem) => {
            eprintln!("order-ops: {problem}");
            ExitCode::FAILURE
        }
    }
}
