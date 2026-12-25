# Notifications & Languages

The bell and the hooks behind it, and the panel in another language.

## Notifications

People get a bell with their own finished runs (counts only) and whatever the app sends:

```rust
Notice::new("Import finished")
    .body("1,204 rows imported.")
    .tone(Tone::Positive)
    .link(Link::list::<Order>(field(Order::status).eq(OrderStatus::Pending)))
    .to_roles(["ops"]) // and/or .to_user(user.id)
    .send()
    .await?;
```

A notice from the app is the app's words to the recipients it chose, so don't put data in it a recipient may not see (record and list links are still checked for each recipient). Agents and services send notices only when the panel opts them in, `.agent_notifications(|n| n.from(["moderator"]).to(["admin"]).per_hour(20))`: then they have the MCP `notify` tool, `POST /notifications`, `backroom notify` and `acting.notify(..)`. Their sends are audited and rate-limited, go only to the `to` roles, and link only records and lists the sender can see. The bell shows the last 30 days; `backroom:prune --notification-days 30` (the default) deletes older notices and their read receipts.

**Approval notices.** A request writes one notice to its approver roles ("Publish on Articles is waiting for approval", linking the Waiting view; never record titles, input or the requester), coalesced per requester, action, approver roles and clock hour, so a bot asking fifty times an hour is one notice (the nav badge still counts every request). Each way a request ends writes one notice to a human requester: approved and ran, approved for the background (the run's own notice follows), rejected, approved but no longer theirs to run, stale, failed, or expired. It opens the request for readers who may still see it. Agents and services get none, and taking a request back sends none.

To mail people, or post to chat, register a hook. It runs after each event commits, on its own task with the app's context; its error or panic is logged and never fails the request. Delivery is best effort: an event is lost if the process stops between the commit and the hook.

```rust
BackroomPanel::new("admin").on_approval(|event: ApprovalEvent| async move {
    match event.kind {
        // Requests go to the people holding an approver role (the app knows who they are).
        ApprovalEventKind::Requested if !event.coalesced => mail::approvers(&event.approver_roles, &event).await,
        ApprovalEventKind::Requested => Ok(()),
        // Whoever took a request back knows.
        ApprovalEventKind::Withdrawn => Ok(()),
        // The rest go to the requester.
        _ => mail::requester(&event.requester_id, &event).await,
    }
})
```

The event names the approval, resource, action and its label, the requester and the approver roles, and nothing more: look the approval up for the rest.

## Languages

The panel is English out of the box. Another language is Laravel's own language file, `lang/ru.json`: the same file translates your pages, your mail, Laravel's validation messages and the panel. backroom ships the panel's own text in Russian; for another language you translate that too.

```rust
BackroomPanel::new("demo")
    .language("ru")            // repeatable; `lang/ru.json`, or `pt_BR` for `lang/pt_BR.json`
    .default_locale("en")      // optional: without it, `APP_LOCALE` when the panel offers it, else English
    .locale_from(User::locale) // optional: an `Option<String>` column per person
```

```json
{
    "Products": "Товары",
    ":count products": {
        "one": ":count товар",
        "few": ":count товара",
        "many": ":count товаров",
        "other": ":count товара"
    },
    "The :attribute field is required.": "Поле :attribute нужно заполнить.",
    "backroom.error.not_found": "Такой записи нет."
}
```

- **Your text** is looked up by its English: labels, help, option labels, action descriptions, refusals. Nothing in your resources changes, and `lang::get!("Products")` in your own code finds the same entry.
- **After a number** ("3 товара") the panel uses `:count` and the resource's plural label in lower case, the key `lang::choice!(n, ":count product", ":count products")` has. Each form starts with `:count`.
- **backroom's text** has keys that start with `backroom.`, since one English word can need two translations ("Order" the purchase, "Order" the sort). An entry in your file wins over the Russian backroom ships. `backroom.language.name` is the language's name in the menu; set `backroom.language.lowercase_labels` to `"false"` where nouns keep their capital inside a sentence. In these texts only the placeholders the English has are filled in, in lower case (`:count`, not `:Count`).
- **Starting a language or adding what is missing.** `cargo run -- backroom:lang:export ru` adds to `lang/ru.json` every text your panel declares that has no translation yet, empty, as `lang:publish` does for Laravel's messages; the two can share the file. For a language backroom doesn't ship, it adds backroom's text too, in English: write `{}` to the file first, so that the panel boots. It never changes a translation that is there, so run it again after an upgrade. `--all` adds the shipped text, to reword it. `--out` writes to another file, which gets only what the panel's files lack.
- **Checking it.** `backroom:lang:check` reports missing and unknown keys, placeholder mismatches, plurals missing a form the language needs, and declared texts with no translation. `--strict` fails on anything missing, for CI. A file Laravel can't read fails boot, and so does a language with no translations at all. A language with backroom's text but no file of yours boots with a warning: the binary may be running without its `lang` directory.
- **The translations are public.** The browser gets every text of the language's file, also those of your other pages, from an address that asks for no sign-in and that caches may keep. Put nothing in `lang` that mustn't be read.
- **A single binary.** Files are read from the app's `lang` directory when it starts. To embed them, give the same directory to both: `.translations(laravel::embed!("lang"))` on the panel, and Laravel's `Registrar::translations` for your own text. A `lang` directory on the server still wins.
- **Regional languages.** `pt_BR` takes what it lacks from `pt`. An entry is taken whole: plural forms aren't mixed from both.
- **Who sees which language.** The person's pick in the Account menu wins, then `.locale_from`, then the browser's `Accept-Language`, then the default. Agents, tokens, MCP and the CLI always get English, and backroom's own text in the audit log stays English. `AdminContext::locale()` gives the resolved tag (`pt-BR`) to your own code.
- **Your code speaks it too.** In a panel request, `lang::get!`, `lang::choice!`, Laravel's messages, and the mail and jobs you send are in the viewer's language; a queued run, an approved action, delete or relation change is in the language of whoever asked for it, `on_approval` hooks of an approved request included. Name the reader's language for mail to someone else (`.locale("ru")`). For a token Laravel's language is `en`, as for someone who reads the panel in English; if you set `APP_FALLBACK_LOCALE` to another language, `lang::get!` uses that where `lang/en.json` has no entry, as everywhere in Laravel. `backroom::Acting` leaves the language of your own code alone, and a queued action it starts keeps that language.
- **Widgets in the viewer's language.** `#[backroom::widget(localized)]` marks a widget that writes its data in the viewer's language: `ctx.t("Open tasks")` looks the English up in the language's file, and `q.range().map(|range| range.compare_label_for(ctx))` gives backroom's own "vs previous 30 days" with its plural forms. The envelope says `localized: true`, and the SPA shows the data as sent. Its cache is per catalog. Tokens, MCP and the CLI still get English.
- **Errors.** Every message backroom sends carries a `key` and `params` beside its English `message` (`field_keys` for field errors), and the panel shows it translated. An app's own refusal or validation message is looked up by its English.

The demo registers Russian; sign in as `mia@example.com` to see it, or pick it in the Account menu.
