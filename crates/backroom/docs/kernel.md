# The Kernel from Rust

Acting through backroom's checks from your own code, calling the agent tools in-process, and replacing the parts underneath.

## Use the kernel from code

Seeders, jobs, and tests act through the same checks, audit rows, and approvals as the API:

```rust
let panel = backroom::panel().await?;
let ada = panel.user(1).await?.via(Surface::Web);
let bot = panel.mint(Token::agent("moderator-agent").role("moderator")).await?.acting.via(Surface::Mcp);
bot.update(&draft).set(Article::body, "Edited for clarity.").send().await?;
let receipt = bot.run(publish, &draft, NoInput {}).await?.pending()?;
ada.approve(&receipt, Some("Looks good.")).await?;
```

`panel.user(id)` acts as a session user, re-resolved through the actor resolver before every call; `panel.mint(..)` mints a token (recorded as `system`) and acts as its live identity, so a revoked or expired token gets `401`; `panel.acting_as(actor)` trusts an actor your code built. Calls are recorded on the `app` surface unless `.via(..)` says otherwise. Bots ask for approvals only with a live token. With the `testing` feature, `backroom::testing::travel_to(at, fut)` and `travel(span, fut)` move backroom's clock (audit rows, approvals, tokens, soft deletes) inside `fut`; work spawned from it and your models' own timestamps keep laravel's clock. The clock is task-local, so nothing outside `fut` (another request, an MCP call, another process) can move it. The demo enables `testing` in its normal dependencies because its seeder backdates activity; the clock ships in the demo binary but no route or command reaches it. Apps should enable `testing` under `[dev-dependencies]`. `backroom::{approvals, enforce, tokens, audit}` stay public as the lower level.

## Agent tools in-process

The tools MCP offers an actor are a plain Rust API too (`backroom::tools`), for a job or a model your app runs itself, with no HTTP:

```rust
let bot = panel.mint(Token::agent("digest").role("editor")).await?.acting;
let tools = bot.tools().resources(["articles"]).read_only();
let specs = tools.list().await?;          // Vec<ToolSpec>: name, title, description, input/output schemas, hints
let out = tools.call("articles_list", json!({ "filters": { "status": { "eq": "draft" } } })).await?;
```

`list` and `call` go through the same checks, audit rows and answers as MCP (`out.value` is MCP's structured content, `out.text` its summary, `out.content` a file read's bytes), and each re-resolves the actor first, so a revoked token gets `401`. Two filters choose what you hand over:

- **`.read_only()`** leaves out every tool that writes or defers: create, update, delete, restore, attach, detach, actions that write, are queued or need approval, `pages_update`, `uploads_create`, `notify`, `approvals_withdraw` and `runs_cancel`. The kernel checks it again where it decides an action's approval and queueing. The actor is unchanged, so a read it may not make is still `403`.
- **`.resources([..])`** offers those resources' tools, narrows `search`, `metrics`, approvals, runs, the audit log and uploads to them (checked before any work), and leaves out `widgets`, the page tools and `notify`. Called again, it narrows within the first choice.
- **`.only([..])`** keeps exactly the tools you name (`.only(["articles_list", "articles_get"])`), with no companion added: a queued action answers a `run_id` that only `runs_get` follows, and an approval-gated one a `pending_approval` that only `approvals_get` follows, so name those too. A name that is no tool, `.only([])`, and a choice `.resources(..)` leaves empty are `422`; a named tool the actor isn't offered is left out, like any other. Called again, it narrows within the first choice. It chooses tools, not data: an offered `search`, `approvals_list` or `audit_list` still reads every resource unless `.resources(..)` narrows it.

A tool left out answers `404`, as an unknown one. Narrowing chooses tools; it isn't a data boundary: a tool you offer still shows what the actor may see, related records included. To limit data, give the token fewer roles. `Toolset::new(&runtime, &ctx)` is the lower level: it trusts the context you give it and never re-resolves the actor.

To run a `laravel::ai` agent on these tools, let `.ai()` connect them: see [AI Agents in Your App](ai.md).

## Full control

The traits underneath are public: implement `Resource` with a `ModelStore` or your own `ResourceStore`, and `Action` for actions, then register them with `.resource(..)`. An explicitly registered resource wins a slug collision with a discovered one. `examples/demo-app/src/admin/` shows both styles: `articles.rs` is a resource file, and `health.rs` is a hand-written resource over a non-database store.

A custom store builds what it returns with constructors (`StoreCapabilities::default().read_only(true)`, `ListPage::new(rows, page, per_page, total)`, `Sort::desc("placed_on")`): backroom's public structs and enums are `#[non_exhaustive]`, so a later release can add a field or a variant without breaking your build. The same goes for matching: a store receives the policy's clause for the actor as `scope: Option<FilterExpr>` (and `ListQuery::filter` is one), and a translator needs a `_` arm. **That arm must refuse, never drop the predicate or allow:** a predicate a later release adds would otherwise let rows through the scope. Return `BackroomError::Unsupported`, as the demo's health store does:

```rust
/// Whether `row` is inside `scope`, the policy's clause for the actor. Equality, membership and
/// their combinations translate; anything else refuses, because dropping a predicate this store
/// doesn't know would let rows through the scope.
pub fn in_scope(scope: &FilterExpr, row: &Value) -> Result<bool, BackroomError> {
    Ok(match scope {
        FilterExpr::Eq { col, val } => same(&row[col], val)?,
        // As SQL's `<>` (or `IS NOT NULL` against null): a row whose column is null is outside.
        FilterExpr::Ne { col, val } => !same(&row[col], val)? && !row[col].is_null(),
        FilterExpr::In { col, vals } => {
            for val in vals {
                if same(&row[col], val)? {
                    return Ok(true);
                }
            }
            false
        }
        FilterExpr::And(parts) => {
            for part in parts {
                if !in_scope(part, row)? {
                    return Ok(false);
                }
            }
            true
        }
        FilterExpr::Or(parts) => {
            for part in parts {
                if in_scope(part, row)? {
                    return Ok(true);
                }
            }
            false
        }
        // Ranges, SQL, relations, and whatever a later release adds: refuse, never allow.
        _ => return Err(BackroomError::Unsupported("this scope")),
    })
}

fn same(value: &Value, wanted: &FilterValue) -> Result<bool, BackroomError> {
    Ok(match wanted {
        FilterValue::Null => value.is_null(),
        FilterValue::Bool(wanted) => value.as_bool() == Some(*wanted),
        FilterValue::Int(wanted) => value.as_i64() == Some(*wanted),
        FilterValue::Str(wanted) => value.as_str() == Some(wanted.as_str()),
        _ => return Err(BackroomError::Unsupported("this scope")),
    })
}
```

The same rule holds for a policy that matches `Op` or `GroupKey`: a `_` arm returns an error (or `Access::Deny`), never `Access::Allow`.

Kernel calls (`enforce::*`, `approvals::*`, `tokens::*`) return `backroom::Result`, and `BackroomError` converts into `laravel::Error` with `?`, keeping its status (a refusal stays a `403`, a validation error a `422`), so seeders and console commands call them directly.
