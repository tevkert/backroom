# The demo app

`examples/demo-app` is a complete app: articles (a `#[derive(Admin)]` model with a resource file) with tags and "see also" links, categories (inferred fields plus their products), a shop (products, orders, and suppliers covering most field types, every display hint, the list options, and relations: dotted columns, counts, a categories tab, and a latest-order panel on each product's page, which the API also publishes as a query template), users with a write-only password, a login page, actions with and without approval, a non-database health store, and six dashboard widgets with every chart form. Its seeder fills every page in a few seconds: 30 people, 300 articles and about 3,000 orders over the last 90 days, 150 products from 25 suppliers, agent tokens (one revoked), agent edits and refusals, tags and product placements made through the kernel (so they are audited), approvals in every state (one is a request of Otto's agent to take a product out of a category), a finished and a failed background run, and a few notices.

You need Rust 1.99+ and Node 22.12+ (Node only builds the SPA; apps that use the published crate don't need it, and neither does a headless-only app). Without the build, a web panel serves a page that says how to build it, and boot logs a warning.

```shell
cd ui && npm ci && npm run build && cd ..     # builds the SPA into ui/dist and syncs crates/backroom/dist*
cd examples/demo-app
cp .env.example .env
cargo run -- key:generate --force
cargo run -- migrate
cargo run -- db:seed                          # prints moderator-agent's bkrm_… token
cargo run                                     # serves http://127.0.0.1:8000
```

The demo is slow on purpose in places, like a panel over big or slow data: the orders list and its metrics take about 700 ms, products 150 ms, the health store 400 ms, the revenue widget 1.2 s, the slow report 1.5 s (so each dashboard card loads on its own), and the health widget 300 ms (articles stay fast). Set `DEMO_LATENCY=false` in `.env` to make everything fast; tests always run without it.

Product images are public, on laravel's `public` disk (`DEMO_PRIVATE_IMAGES=1` serves them through the authorizing route from `local` instead), and suppliers' contracts are private. The demo also has an Operations page and a Shop settings page (admins edit it, ops see it read-only), two record widgets on each product, and record links ("View in shop" in the record header, "Customer's orders" in each order row).

The shop's actions show background work and richer results: products' **Rescrape** (in the background, slow per product, with a few supplier pages that don't answer), **Reparse** (a parser list computed per person), **Check stock** (a table as the result) and **Reprice** (previews its change); orders' **Archive** (every matching order, up to 1,000) and **Export slowly** (ends with a file); suppliers' **Rotate key** (shows a secret once) and **Reindex** (in the background once an admin approves). The operations page's **Hold all** declares `revision = 2`: its body changed meaning once, so a request still waiting from before ends stale instead of running. The demo runs background actions inline on the `sync` queue, so it needs one process and the run page shows the finished run; for live progress and cancel, use the [database worker](../../crates/backroom/docs/deployment.md#running-a-queue-worker).

`cargo run -- migrate:fresh --seed` starts over (the seeded token changes). For another token, run `cargo run -- backroom:token agent:moderator-agent --role moderator`. The seeded people all use the password `password`: `admin@example.com` and `lena@example.com` are admins, `ops@example.com` is ops (it restocks products and decides price changes), and `mia@example.com` is a moderator who reads the panel in Russian.

Now act as the agent from another terminal, at the repository root:

```shell
cargo install --path crates/backroom-cli      # installs `backroom`
backroom login --url http://127.0.0.1:8000 --token-stdin <<< "bkrm_…"
backroom list articles                                   # only unpublished articles, no internal notes
backroom list articles --per-page 1                      # ends with `next: --cursor …` while more follow
backroom update articles 1 --data '{"status":"published"}'   # refused: only admins write `status`
backroom update articles 1 --data '{"title":"Edited by the agent"}'
backroom run articles publish --target 1 --reason "Proofread."   # → pending_approval
```

Then sign in at <http://127.0.0.1:8000/admin> as `admin@example.com` / `password`. Open **Approvals**, read the agent's reason, review the preview (internal notes are redacted), and click **Approve and run**. The article is published, and **Audit log** shows the agent's request and the admin's approval. (The seeded publish requests wait an hour before they expire; the seeded price change waits a day.)

To see the panel in Russian, open the Account menu (your name at the bottom of the sidebar) and pick **Русский**. The page reloads in Russian: the sidebar's **Товары** (Products) and its count, a list footer with Russian numbers, and plurals such as "3 товара" in a bulk action's summary. Open a product, clear its name and save to see the validation error in Russian. Pick **English** in the same menu to switch back, or **Browser language** to follow the browser. See [Languages](../../crates/backroom/docs/notifications-and-languages.md#languages).

To watch an AI agent ask to publish an article from inside the app, with a scripted model and no API key, turn on the `ai` feature:

```shell
cargo run --features ai -- demo:agent             # Mia's agent asks to publish an article; an admin decides
cargo run --features ai -- demo:agent refunds     # Otto's agent asks to pay a refund; Otto confirms (`ops@example.com`)
```

It prints each call, how it was answered and where a person decides. The code is in [`src/assistant/`](src/assistant/mod.rs), and [AI Agents in Your App](../../crates/backroom/docs/ai.md) explains it.

With the same feature the panel has an assistant: run `cargo run --features ai`, sign in as `lena@example.com` / `password`, open **Assistant** in the header and ask it to publish the article in review. A scripted model answers; `DEMO_AI_PROVIDER=anthropic`, with that provider's key, asks a real one.

The demo also has OAuth on: `backroom login --url http://127.0.0.1:8000` (no token) opens the browser, and after you sign in and click **Allow**, the CLI acts for you as `agent:user:1/oauth.cli`. An MCP client that speaks OAuth connects to `http://127.0.0.1:8000/api/admin/mcp` the same way. See [Connecting apps](../../crates/backroom/docs/agents-and-cli.md#connecting-apps-through-the-browser).

The demo's extensions (`examples/demo-app/extensions/`) are ES modules served as they are committed, with no build step. `demo` adds a stock stepper on each product's stock, a color swatch, an image drop zone that uploads through `host.upload`, quick-pick reasons in the orders' **Hold** dialog, an order status strip on the dashboard and the Operations page, and the **Order workbench** page, whose body is one element built from the page's feeds. To see the built-in fallbacks, block `/vendor/backroom/ext/` in the browser's devtools (Network → Block request URL) and reload: every one of them shows the standard UI.

They are built on backroom's extension kit (`/vendor/backroom/kit/v1/kit.js`). Edit forms preview their saves with **Preview changes**: edit an order's line quantity and preview it to see the total the order's hook derives, marked "Set when saved", and the line as a changed row, before anything is saved.

A tour comes with the `guide` extension (`examples/demo-app/extensions/guide/`), whose shell elements stay on every screen: **Take the tour** (bottom right) steps through the panel by its landmarks: on `main` through the sidebar, on the customer portal (`/portal`, as `sam@example.net`) through the top bar, in English or Russian alike. Signed in as an admin, delete an order in another tab while this one shows it: the inbox (admins only) lists "orders 42 was removed". Sign in to `main` as `ops@example.com`, or view it as Ops, and the inbox goes away, since it follows the roles of the person you see the panel as (the portal has no inbox).

Display elements draw two order values: the **Shipment** column is a computed timeline (`demo-shipment`: placed, paid, shipped, a refund in red) in the orders list, the record, the peek sheet and related tables, and the tracking number reads in groups of four with its carrier (`demo-tracking`) while the edit form keeps its text input.

A product's record page shows Pricing beside Inventory in one row. A form element edits a product's prices: on a product's create or edit form, the "Pricing" panel is `demo-pricing` (`extensions/demo/pricing.js`, a lazy module no other page loads), with a "% off" input between the list price and the sale price that works out the sale price to the cent. "Use standard fields" switches back to backroom's own inputs, keeping what you typed.

Screens replace a resource's whole body, in `extensions/demo/screens.js` (one more lazy module). The articles list opens as a **Board**: lanes for drafts, articles in review and published ones, built from the page's rows, each card with a **Publish** button that opens backroom's own dialog for the version the card shows (a publish waits for an admin's approval). Admins see each author's email on the cards; moderators, who can't read it, get the board without it. "Table" in the list's toolbar switches back. A supplier's Details tab is a **Review**: its details beside its contract, with the PDF linked for admins and the supplier's actions as buttons. On a supplier's create and edit forms, an **Identity** card at the top edits the name, website, contact and country, while the vetting panel and the contract upload stay standard below it.

A product's Details tab is a **Sheet**, a React component written in TypeScript (`examples/react-extension/`, built by esbuild into one module the demo commits as `extensions/catalog/product-sheet.js`, so the demo needs no Node): the product's image, price, stock and its actions as buttons, plus the unit cost for admins only. The sheet's types come from `backroom:extension --types products --panel main` (the demo has several panels), and the demo's plain-JS elements are typed the same way through one JSDoc line each (`extensions/_types/main/`). "Standard" in the toggle above Details shows backroom's own record page, with Pricing beside Inventory; the create and edit forms show that row as before.

`cargo test -p backroom-demo` runs the same walkthrough with MCP in place of the CLI, and checks that the full seed populates every page.
