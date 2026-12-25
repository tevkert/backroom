use backroom::prelude::Value;

/// Does nothing.
#[backroom::action(read_only, roles("admin"))]
async fn noop() -> backroom::Result<Value> {
    Ok(Value::Null)
}

fn main() {}
