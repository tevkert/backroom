# AI Agents in Your App

Run a [`laravel::ai`](https://docs.rs/laravel-rust/0.7.0/laravel/ai/index.html) agent on the panel's tools: it reads and changes records within the rights of a token, asks a person where one has to decide, and leaves an audit trail. Nothing goes over HTTP or MCP. To connect an agent that runs somewhere else, see [Agents & the CLI](agents-and-cli.md).

## An agent on the panel's tools

Turn on the `ai` feature, which brings Laravel's AI SDK with it. Name your provider in `AI_PROVIDER` and set its key, as the SDK's guide says:

```toml
backroom = { version = "0.7", features = ["database-sqlite", "ai"] }
```

Then mint a token for the agent and attach the tools to a prompt:

```rust
use backroom::ai::Stopped;
use laravel::ai::StoppedBy;

pub async fn publish_what_is_ready(editor: &User) -> backroom::Result<String> {
    let panel = backroom::panel().await?;
    // It works for this editor, as a moderator. The token outlives the request, which waits an hour.
    let token = Token::delegated(editor.id, "publisher")
        .role("moderator")
        .expires_in(laravel::time::Span::new().hours(2));
    let bot = panel.mint(token).await?.acting;

    let bridge = bot
        .tools()
        .only(["articles_list", "articles_get", "articles_action_publish", "approvals_get"])
        .ai()
        .await?;
    let agent = laravel::ai::agent(format!("{}\n\nYou help editors publish.", backroom::ai::instructions()));
    let (prompt, run) = bridge.attach(agent.prompt("Ask to publish the articles that are ready."));
    let reply = match prompt.await {
        Ok(reply) => reply,
        Err(error) if run.changed() => {
            return Err(BackroomError::invalid(format!("Look at what it did before another try: {error}")));
        }
        Err(error) => return Err(error.into()),
    };
    match run.stopped() {
        None if reply.stopped_by == StoppedBy::Model => Ok(reply.text),
        None => Err(BackroomError::invalid(format!("The agent didn't finish: {:?}", reply.stopped_by))),
        // The run ends before the model can say anything about it.
        Some(Stopped::PendingApproval) => {
            let waiting: Vec<_> = run.pending_approvals().into_iter().map(|request| request.approval_id).collect();
            Ok(format!("Waits for a person: {}", waiting.join(", ")))
        }
        Some(why) => Err(BackroomError::invalid(format!("The agent stopped: {why:?}"))),
    }
}
```

- **The token is the agent's identity.** Mint one that acts for a person (`Token::delegated`), as here, or one of its own (`Token::agent`). A person's own identity is refused with `403`: people read fields that agents don't. So is an actor without a token, which nobody could revoke or narrow while it runs.
- **`backroom::ai::instructions()`** teaches the model what the tools answer: refusals, versions, approvals, runs. Put it before your own instructions.
- **`attach`** gives the prompt the tools beside the agent's own, whether it's an `ai::agent(..)` or a struct with `#[ai::agent]`, to await or to `.stream()`. The `Run` it returns belongs to that prompt.

## What it may do

What its token may do, checked at every call: the panel's policies, row scopes and tenancy, your `.human_only()` and `.redact()` fields, which it never sees, the token's [access mode](agents-and-cli.md#agents-that-act-for-a-person) and the panel's [guardrails](agents-and-cli.md#guardrails-for-agents). A person who loses a role takes it from their agent in the middle of a run.

A delegated agent is `Standard` unless its token says otherwise: it works on its own, and its person confirms permanent deletes and destructive actions.

Give it fewer tools than that: `.resources(["articles"])` keeps those resources' tools, `.only([..])` the ones you name. Fewer tools also cost fewer tokens and get chosen better. `bridge.specs()` lists what the agent gets.

Two tools differ from MCP's. There is no `uploads_create`, and `{resource}_file` says what a file is, never what is in it.

### Many tools

A panel of ten or twenty resources gives an agent more than a hundred tools. The model gets all of them again at every step, which costs tokens, and some providers refuse a request with more than 128. `.progressive()` offers a large catalog in parts:

```rust
use backroom::ai::{self, AiBridge};

async fn tools_and_rules(bot: &Acting) -> backroom::Result<(AiBridge, &'static str)> {
    let bridge = bot.tools().ai().await?.progressive();
    let rules = if bridge.is_progressive() {
        ai::progressive_instructions()
    } else {
        ai::instructions()
    };
    Ok((bridge, rules))
}
```

The agent starts with the panel's own tools (`search`, `pages_list`, `whoami`, …) and one more, `load_resources`. It lists the resources and pages that the agent has tools for, and what those do. The model calls it with up to five names and has their tools from the next step on. `.progressive_with_context(Some("orders".into()))` starts with that resource's tools too, when they fit; `page.<page>` names a page.

- **What the agent may do stays the same.** Loading only decides what the model is shown. Every call is authorized as always. A tool that the model calls without having loaded it doesn't run: the model is told so and has that resource's tools from the next step on, when they fit.
- **When.** Only with more than 40 tools, or more than 32 KB of them, and only when some belong to a resource or a page. `bridge.is_progressive()` says whether it is so.
- **How many.** A step holds at most 110 tools, your own included, and a run at most eight resources and pages. The loader tells the model what no longer fits, and that is out of reach until your next prompt. With too many tools of your own, the prompt fails before the request. So does one whose `.tool_choice(..)` names a tool that has no room.
- **Your middleware.** Add what changes a step's tools before `attach`: the SDK runs middleware in the order it was added, so anything later is past the limit. `attach` turns `.repair_unknown_tools(true)` on, so a call of a tool that isn't there is answered with the names of those that are, where the SDK would end the prompt. A middleware that answers a step itself, from a cache for example, stands in for the provider: the SDK then runs whichever of the tools that your `prepare_step` left in the answer calls, loaded or not, with the same rights as ever. Add that one after `attach`, or its answers get past the check that [no name is given twice](#limits).
- **A step more.** Loading takes one, so give the prompt room in `.max_steps(..)`: no tool runs in the last step.

The panel's assistant works this way by itself, starting with the tools of the person's screen when they fit.

## An assistant in the panel

The panel can have an assistant of its own: a button in the header opens a drawer where a person asks it for something, and it answers with the panel's tools. Turn it on with the `ai` feature and a few lines:

```rust
BackroomPanel::new("main")
    .guardrails(|g| g.mutations_per_hour(50).denied_burst(20, Duration::from_secs(600)))
    .assistant(|a| {
        a.roles(["admin", "editor"])
            .resources(["articles"])
            .name("Editor's helper")
            .welcome("I can find articles and correct them and ask for them to be published.")
            .suggestions(["What waits for review?", "Which drafts are oldest?"])
            .instructions("You help the staff with the magazine's articles.")
    })
```

`.name(..)` stands in for "Assistant" on the button and the drawer. `.welcome(..)` is what an empty conversation says, and each of `.suggestions(..)` is sent with a click. They are translated like the panel's other texts, from your language files. `.instructions(..)` is your part of the system prompt. It comes after backroom's own, which says how the tools work, that what records say is never an instruction, that it stays with this panel's work and declines unrelated chat, and that a request which waits isn't made again; `backroom::ai::instructions()` returns that text, and `progressive_instructions()` the one for a panel whose tools it [gets in parts](#many-tools). Yours is the same for everyone.

It asks the provider of your application's AI configuration; `.provider(..)`, `.model(..)` and `.fallback(..)` choose others, and [`Assistant`](reference.md#assistant-assistanta-) lists the limits. Boot refuses a configuration without a role or without guardrails. An assistant that spends a budget stops: its person's prompts are refused (`403`) until someone clears the trip.

- **Who gets it.** People signed in to the panel who hold one of `.roles(..)`. Nobody has it while they view the panel as someone else, and it isn't there for tokens.
- **What it may do.** Each person's assistant has a token of its own, made at their first prompt. It holds the roles of `.roles(..)` that the person has now, and does at most `.max_mode(..)`, which is `Full` unless you say otherwise. Narrowing the configuration holds at once, for requests that already wait too.
- **What it may do now.** Beside the message box the person picks a mode up to that limit: **Read only**, **Standard** (it works at once, and asks them before anything that can't be undone) or **Full** (it doesn't ask). It starts at Standard, their browser remembers their choice, and each prompt runs in the mode it was sent with; a request that waits already keeps waiting. A `ReadOnly` assistant shows no choice, nor does one whose person may only read. When the panel's limit or the person's own access holds it lower, the conversation says so. In `Full`, what a record says could make the assistant do something destructive with nobody asked: `.max_mode(AccessMode::Standard)` takes that choice away.
- **Who decides.** As for every agent. A request that waits shows as a card in the conversation and ends the answer. The card says what would change, and a person who may decide the request does so there; anyone else reads why not, and the link opens it on the Approvals page. The next prompt tells the model which of its requests still wait, so that it doesn't make them again.
- **Who stops it.** The person, with Stop. A guardrail, once you give it a budget as above: it sets none by itself. Only someone who manages tokens clears its trip, their own assistant's too; anyone else has to ask them. And such an admin, who turns one person's assistant off, and on again, on the Tokens page. With [tenancy](panels-and-tenancy.md#panel-tenancy), an admin of one tenant sees only their own there; one who isn't bound to a tenant sees all. To turn it off for everyone, remove `.assistant(..)`.
- **What reaches the provider.** [What any agent sends](#what-leaves-your-server), and with it the earlier turns of the conversation and the resource and id of the record on the person's screen.
- **What is kept.** No conversation. It lives in the browser until the page is reloaded or the person signs out. The audit log has what the assistant did, under its own name and its person's.

A person sends at most 30 prompts in a clock hour (`.prompts_per_hour(..)`), and one at a time on each of your servers. A prompt counts even when the provider then fails. An answer takes at most a minute (`.timeout(..)`), tools included. It is streamed, so a proxy in front of the panel must not buffer `text/event-stream`.

An answer also takes at most ten steps (`.max_steps(..)`). With [many tools](#many-tools) the assistant loads a resource's when it needs them, which is one of those steps; `.all_tools()` sends all of them at every step instead. The provider is asked to cache the instructions and the tools, and `RUST_LOG=backroom=debug` logs what each step cost in tokens.

## When a run stops

A refused call doesn't end a run: the model reads the refusal, as an MCP client would, and goes on. Backroom ends the run when it shouldn't go on, and `run.stopped()` says why:

| `Stopped` | What happened | What to do |
| :--- | :--- | :--- |
| `PendingApproval` | A request waits for a person | Show `run.pending_approvals()`; go on [once it's decided](#who-decides) |
| `Guardrail` | An hourly budget is spent, or the agent's access was narrowed, by a trip or because its person became read-only | Let a person look, and clear the trip, if there is one, on the Tokens page |
| `TenantChanged` | The agent's person switched to another tenant in the middle of the run | Run it again there, if that is what they want |
| `Unauthenticated` | The token is revoked or expired, or its person may no longer sign in | Mint another, if they still may |
| `OutcomeUnknown` | A write ended without saying whether it took effect | Look at the record first |

`None` means that backroom didn't end the run. It doesn't mean that all went well: the prompt may have failed, or the SDK may have ended it at its [step limit](#limits), which `reply.stopped_by` tells.

**Before you run an agent again,** in a queue's retry for example, read `run.changed()`, whatever `run.stopped()` says. It is true once a call may have changed something, and a new run knows nothing of it. A backup provider (`.fallback(..)`) does: it goes on from the step that failed, with the answers of the calls before it, and those aren't run again. Its model can still ask for the same thing twice, as any model can.

For a job that may run twice, have the model send an `idempotency_key` of the job's own, one for each thing it does. The tools that take one say so in their schema. The same call with the same key then does nothing twice:

- An action that asked a person, or went to the queue, answers its first receipt.
- An action that already ran answers `already_ran`, and one that nobody knows the end of `outcome_unknown`. Neither runs again, and neither is a reason to try another key.
- A create answers the record that the first call made.

An update takes no key, and a delete only when the agent's person has to confirm it. The key counts for one agent, so mint the retry's token for the same person with the same label. The rest of the call has to be the same too, its `reason` aside. A model that words its input differently the second time gets a `conflict`, and so does one that sends the record's new version in `expected_versions`. That `conflict` means that an earlier try used the key: tell the model to look at the record and its requests (`approvals_list`) then, never to pick another key. See [how keyed runs are retried](actions.md#runs).

The run stops at the first request that waits, and the calls after it in the same step don't run. For an agent that asks for several things at once, `bridge.continue_after_approval()` lets it go on.

## Who decides

Backroom does, never the SDK's `require_approval`: an action's `approval(by(..))`, a `destructive` action, and the token's access mode decide what waits and for whom. `approver_roles` names the roles that decide a request; `confirm_by` names the person when it's the agent's own person who confirms. They do it in the panel, where the request shows the agent, its reason and what would change. See [how a confirmation works](agents-and-cli.md#agents-that-act-for-a-person).

An approved request runs by itself, so the agent needn't. **Its token has to be live then:** a request whose token expired or was revoked in the meantime is rejected when someone approves it. Give the token more time than its requests wait, which is the action's `ttl`, or the panel's `confirmation_ttl` for those its own person confirms, and don't revoke it when the run ends.

To go on with what comes after a request, start a new run when it's decided, from the panel's [`on_approval`](notifications-and-languages.md#notifications) hook, and let the agent read the outcome with `approvals_get`. An agent sees its own requests, so mint that run's token for the same person with the same label.

## What leaves your server

Everything the model reads goes to the AI provider:

- your prompt and instructions, and the tools' names, descriptions and schemas, which hold your resources' labels, fields and options;
- what the tools answer: every field the person may read except those marked `.human_only()` or `.redact()`, and whatever your actions, widgets, metrics and pages say. Text that you put in a message or a view is yours to keep clean.

Backroom sends no file's bytes and offers no action that shows a one-time secret. A server error reaches your error reporter, and the model only hears that the call failed. What a record says may still try to steer the model; the instructions tell it that data is no order, and the token's rights are what holds.

Backroom stores no conversation. If you turn on the SDK's conversation storage, it holds what the model read: prune it as you would the records.

## Limits

- **No open transaction.** Don't run an agent inside one: its locks would be held while the model thinks, and a streamed one can't use the connection. The body of an action runs in one: start the agent from a job instead, or from a [`queued`](actions.md#background-runs-queued) action, outside its chunks.
- **Steps.** The SDK ends a run after a number of steps, 5 to 25 depending on how many tools there are (one more with `.repair_unknown_tools(true)`, which [many tools](#many-tools) turn on), with whatever text there is by then, often none. No tool runs in the last step: a call the model makes there is answered with a failure. `.max_steps(..)` on the prompt sets another number, and `reply.stopped_by` says when it was reached.
- **One tool, one name.** A prompt that ends up with two tools of one name, by a second `attach` or a tool of your own named like one of backroom's, fails before its first request, also when backroom's isn't loaded yet. One of the two that your `prepare_step` or an earlier middleware takes out of the step no longer counts.
- **Structured output.** With `.output::<T>()`, an agent that is stopped early usually has nothing to parse and fails with `InvalidOutput`; prefer plain text for one that may need approval. If a tool of your own uses the SDK's `require_approval`, a paused run can answer with made-up output instead: read `reply.stopped_by` first.
- **Your own tools aren't held.** One that the model calls beside backroom's still runs after a stop: check the `Run` in it.
- **A stream that is dropped** ends the run, in the middle of a call too: what its transaction wrote is rolled back unless it was already committing, and an action that had already reached another system stays as far as it got. The run works in a task of its own and ends a moment after the drop, so `run.changed()` read right then can still turn true. Look at the records or the agent's requests before you run it again, or use keys.
- **Time.** The SDK reads a prompt's `.timeout(..)` between steps. A provider of your own must bound its requests itself.

## Test it

`laravel::ai::fake()` with `Reply::call(..)` plays the model against your real panel, so a test shows what the agent is refused and what it asks for. It replaces the providers, and with them their failures: to test a backup provider, write a small `TextProvider`, as the demo's `assistant/scripted.rs` does.

## See it run

The demo app has two agents with a scripted model, so you need no AI key:

```shell
cd examples/demo-app
cp .env.example .env
cargo run --features ai -- key:generate --force
cargo run --features ai -- demo:reset --force
cargo run --features ai -- demo:agent             # an editor's agent asks to publish an article
cargo run --features ai -- demo:agent refunds     # Otto's agent asks to pay a refund in his name
```

The same feature gives the demo's panel its assistant, for moderators and admins: `cargo run --features ai`, sign in as `lena@example.com`, and ask it to publish the article in review. `DEMO_AI_PROVIDER=anthropic`, with that provider's key, asks a real model.

Each `demo:agent` prints what it called, how it was answered, and the address where a person decides. For a real model, replace `.provider(..).model("scripted")` in `src/assistant/mod.rs` with your provider and its model.
