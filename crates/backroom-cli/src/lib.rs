//! The universal remote CLI for backroom admin panels, as the `backroom` executable and as a
//! library for a CLI under another name.
//!
//! The CLI talks to a panel's Bearer-only API (`/api/admin/v2`) with a scoped `bkrm_…` token.
//! Output is a table on a terminal and JSON otherwise (or with `--json`). Install it with
//! `cargo install backroom-cli` and run `backroom --help`.
//!
//! A team that ships the CLI to its own customers can build it under its own name with
//! [`Brand`]; nothing else in this crate is public.

mod brand;
mod cache;
mod client;
mod config;
mod oauth;

use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::parser::ValueSource;
use clap::{ArgMatches, Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use comfy_table::{ContentArrangement, Table, presets::UTF8_FULL_CONDENSED};
use serde_json::{Map, Value, json};

use crate::cache::CachedSchema;
use crate::client::{ApiError, Client, Conditional, segment};
use crate::config::{Config, Profile};

/// Prints a line on stdout, as `println!` does, except that a reader that went away (`backroom
/// schema | head`) ends the command quietly instead of panicking.
macro_rules! outln {
    ($($arg:tt)*) => {
        $crate::write_stdout(&format!($($arg)*))
    };
}

/// [`outln!`]'s write: a closed pipe exits 0, any other write error exits 1.
fn write_stdout(text: &str) {
    use std::io::Write as _;
    let mut out = std::io::stdout().lock();
    if let Err(error) = writeln!(out, "{text}").and_then(|()| out.flush()) {
        if error.kind() == std::io::ErrorKind::BrokenPipe {
            std::process::exit(0);
        }
        eprintln!("error: can't write the output: {error}");
        std::process::exit(1);
    }
}

mod actions;
mod cli;
mod files;
mod import;
mod manifest;
mod page;
mod paths;
mod profile;
mod remote;
mod render;
mod runs;
mod tokens;

pub use brand::Brand;

use actions::*;
use cli::*;
use files::*;
use import::*;
use page::*;
use profile::*;
use remote::*;
use render::*;
use runs::*;
use tokens::*;

/// The command line. Help text says `{bin}` and `{env_prefix}` where the CLI's own name goes, and
/// [`branded`] names the command and binds the global options to the brand's variables.
#[derive(Parser)]
#[command(
    version,
    about,
    after_help = "Output: a table on a terminal, JSON when stdout isn't one (or with `--json`). An \
                  API error prints as `{\"error\": {\"code\", \"message\", \"status\", ..}}` in JSON.\n\
                  Exit codes: 0 done; 1 an error (not found, invalid input, a conflict, the network); 3 \
                  refused (401/403, or a `--dry-run` whose `refused` says the real call would be); 4 a \
                  run with failed or skipped targets (`--wait`); 5 a run or request that ended badly; 6 a \
                  request waiting for a person's approval or confirmation (`run`, `delete`, `restore`, \
                  `attach` and `detach` alike).\n\
                  Start with `{bin} schema --index` to see what there is, then `{bin} schema \
                  <resource|page.<id>>` for what you may read, filter and run there. Bare `{bin} schema` \
                  prints everything at once, which is long."
)]
struct Cli {
    /// The profile to use (default: the current one).
    #[arg(long, global = true)]
    profile: Option<String>,
    /// Use this panel URL instead of a profile's.
    #[arg(long, global = true, hide_env_values = true)]
    url: Option<String>,
    /// Use this token instead of a profile's.
    #[arg(long, global = true, hide_env_values = true)]
    token: Option<String>,
    /// The panel's Bearer API (default: `{origin}/api/admin/v2`, or a profile's saved base); must
    /// be on the panel URL's origin.
    #[arg(long, global = true, hide_env_values = true)]
    api_base: Option<String>,
    /// Print JSON (automatic when stdout isn't a terminal).
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

/// `backroom run`'s arguments.
#[derive(Args)]
struct RunArgs {
    resource: String,
    action: String,
    /// A target record (repeatable).
    #[arg(long = "target", conflicts_with_all = ["all", "target_query"])]
    targets: Vec<String>,
    /// Every record matching `-q`, `--filter` and `--view` (actions that run on all matching
    /// records).
    #[arg(long)]
    all: bool,
    /// Free-text search (with `--all`).
    #[arg(short, long, requires = "all")]
    q: Option<String>,
    /// `field=value` or `field[op]=value` (repeatable; with `--all`).
    #[arg(long = "filter", requires = "all")]
    filters: Vec<String>,
    /// A preset view (with `--all`).
    #[arg(long, requires = "all")]
    view: Option<String>,
    /// The whole list query as JSON, or `@file` (`{ q, filters, view, inputs }`).
    #[arg(long, conflicts_with = "all")]
    target_query: Option<String>,
    /// `ID=VERSION`: the `version` of target `ID` as you read it (from `get` or `list
    /// --versions`); the action refuses (409 `stale_context`) if it changed since (repeatable).
    #[arg(long = "expect-version", value_name = "ID=VERSION", conflicts_with_all = ["all", "target_query"])]
    expect_versions: Vec<String>,
    /// Makes the request idempotent (one is made up for actions that show a secret).
    #[arg(long)]
    idempotency_key: Option<String>,
    /// Why you ask, shown to whoever approves. Not kept when it runs at once.
    #[arg(long)]
    reason: Option<String>,
    /// Say what it would do (targets, approval, planned changes), without doing it.
    #[arg(long, conflicts_with = "wait")]
    dry_run: bool,
    /// Follow a queued run to its end, printing one JSON line per change (NDJSON; the last line
    /// is the final run). Each line is the bare run object (`{"id", "status", "progress", …}`),
    /// not the `{"data": {…}}` envelope `runs get` answers without `--wait`. Exits 0 when it
    /// succeeded, 4 when it succeeded but failed or skipped some targets, 5 when it failed, was
    /// denied, went stale or was cancelled, and 6 at once for a request waiting for approval.
    #[arg(long)]
    wait: bool,
    /// `INPUT=PATH`: upload a file for one of the action's file inputs and send its token
    /// (repeatable; repeat it for a list input, in order). A dry run uploads too.
    #[arg(long = "file", value_name = "INPUT=PATH")]
    files: Vec<String>,
    #[command(flatten)]
    input: InputArgs,
}

#[derive(Args)]
struct InputArgs {
    /// Read the JSON body from a file (`-` for stdin). `run`, and a command given `--file`, reads
    /// stdin only with `-`; any other takes a piped body as it is.
    #[arg(long, conflicts_with = "data")]
    input: Option<String>,
    /// The JSON body inline.
    #[arg(long)]
    data: Option<String>,
}

/// A command failure: a message and an exit code.
struct Failure {
    message: String,
    body: Option<Value>,
    /// What to try, on stderr whatever stdout holds, so a script still reads the server's own body.
    hint: Option<&'static str>,
    code: u8,
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self {
            message,
            body: None,
            hint: None,
            code: 1,
        }
    }
}

impl From<ApiError> for Failure {
    fn from(error: ApiError) -> Self {
        Self {
            message: if error.status == 0 {
                error.message
            } else {
                let mut message = format!("{} ({})", error.message, error.status);
                // Nested problems print by path (`variants[3].sku: …`), in place of their
                // field's generated summary line; the field's own messages (a cap, uniqueness) stay
                let paths: Vec<&Value> = error.body["error"]["paths"].as_array().into_iter().flatten().collect();
                let nested = |field: &str| paths.iter().any(|path| path["field"] == field);
                if let Some(fields) = error.body["error"]["fields"].as_object() {
                    for (field, messages) in fields {
                        for line in messages.as_array().into_iter().flatten().filter_map(Value::as_str) {
                            if nested(field) && is_problems_summary(line) {
                                continue;
                            }
                            message.push_str(&format!("\n  {field}: {line}"));
                        }
                    }
                }
                for path in paths {
                    let line = path["message"].as_str().unwrap_or_default();
                    message.push_str(&format!("\n  {}: {line}", path_text(path)));
                }
                // The targets an action couldn't run on, each with why, and the ones that changed
                // since their versions were read.
                for target in error.body["error"]["rejected"].as_array().into_iter().flatten() {
                    let reason = target["reason"].as_str().or(target["reason_code"].as_str());
                    message.push_str(&format!(
                        "\n  #{}: {}",
                        key_text(&target["id"]),
                        reason.unwrap_or_default()
                    ));
                }
                let stale: Vec<String> = error.body["error"]["stale"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|key| format!("#{}", key_text(key)))
                    .collect();
                if !stale.is_empty() {
                    message.push_str(&format!("\n  changed since read: {}", stale.join(", ")));
                }
                message
            },
            body: (!error.body.is_null()).then(|| {
                // The HTTP status beside the code, so a script tells a 409 from a 422.
                let mut body = error.body.clone();
                if error.status != 0
                    && let Some(object) = body.get_mut("error").and_then(Value::as_object_mut)
                {
                    object.entry("status").or_insert_with(|| json!(error.status));
                }
                body
            }),
            hint: None,
            code: if error.status == 401 || error.status == 403 {
                EXIT_REFUSED
            } else {
                1
            },
        }
    }
}

/// A record key as typed: a string bare, anything else as JSON.
fn key_text(key: &Value) -> String {
    match key {
        Value::String(key) => key.clone(),
        other => other.to_string(),
    }
}

/// The summary the kernel puts in `fields` for a field with nested problems: "1 problem in this
/// field." or "N problems in this field.".
fn is_problems_summary(line: &str) -> bool {
    let count = line
        .strip_suffix(" problems in this field.")
        .or_else(|| line.strip_suffix(" problem in this field."));
    count.is_some_and(|count| !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit()))
}

/// `backroom attach` / `backroom detach`.
#[derive(Args)]
struct RelationArgs {
    resource: String,
    /// The record's key.
    id: String,
    /// The many field.
    relation: String,
    /// 1–100 keys of the related records.
    #[arg(required = true, num_args = 1..=100)]
    ids: Vec<String>,
    /// Makes the request idempotent: a change that waits for approval replays its answer.
    #[arg(long)]
    idempotency_key: Option<String>,
    /// Why you ask, shown to whoever approves. Not kept when it runs at once.
    #[arg(long)]
    reason: Option<String>,
    /// Say what it would do, without doing it.
    #[arg(long)]
    dry_run: bool,
}

/// What a command leaves to print, and its exit code.
struct Reply {
    value: Option<Value>,
    code: u8,
    /// Which `view` prints as a card on a terminal: only action-run and run-detail replies have one.
    cards: Cards,
}

impl Reply {
    fn cards(self, cards: Cards) -> Self {
        Self { cards, ..self }
    }
}

impl From<Option<Value>> for Reply {
    fn from(value: Option<Value>) -> Self {
        Self {
            value,
            code: 0,
            cards: Cards::None,
        }
    }
}

/// A command line the CLI can't act on (clap's own code for a usage error).
const EXIT_USAGE: u8 = 2;

/// A usage error: `message`, exit 2.
fn usage(message: String) -> Failure {
    Failure {
        message,
        body: None,
        hint: None,
        code: EXIT_USAGE,
    }
}

/// Whether the global argument `id`'s value came from its environment variable rather than the
/// command line, at the top level or in the subcommand it was given after.
fn from_env(matches: &ArgMatches, id: &str) -> bool {
    let from_env = |matches: &ArgMatches| {
        matches!(
            matches.try_get_raw(id).ok().flatten().and(matches.value_source(id)),
            Some(ValueSource::EnvVariable)
        )
    };
    from_env(matches) || matches.subcommand().is_some_and(|(_, sub)| from_env(sub))
}

/// Where the global overrides came from, for messages that name the flag or the variable.
#[derive(Clone, Copy)]
struct Sources {
    /// `--api-base` came from `{PREFIX}_API_BASE`.
    base_from_env: bool,
    /// `--url` came from `{PREFIX}_URL`.
    url_from_env: bool,
    /// `login`'s own `--url` holds `{PREFIX}_URL`'s value: clap copies a global option's value
    /// from its variable into a subcommand's option of the same name when the command line gave
    /// none.
    login_url_from_env: bool,
}

/// A refusal (`401`/`403`), or a dry run that says the real call would be refused.
const EXIT_REFUSED: u8 = 3;
/// A run with failed or skipped targets, a run (or request) that ended badly, and a request
/// waiting for a person's approval or confirmation.
const EXIT_PARTIAL: u8 = 4;
const EXIT_ENDED_BADLY: u8 = 5;
const EXIT_PENDING: u8 = 6;

/// The exit code a reply sets by itself, whichever command sent it: an approval receipt exits as
/// its request stands (waiting 6, done 0, ended badly 5), so a delete waiting for the owner's
/// confirmation and an action waiting for an approver exit alike; a dry run whose `refused`
/// names a refusal exits as that refusal would (3). `None` for any other reply.
fn reply_code(reply: &Value) -> Option<u8> {
    if reply["status"] == "dry_run" {
        return reply["refused"].is_string().then_some(EXIT_REFUSED);
    }
    reply.get("approval_id")?;
    Some(match reply["status"].as_str() {
        Some("pending_approval") => EXIT_PENDING,
        // An approved request handed off to a run: started, as a queued action is.
        Some("executed" | "approved") => 0,
        _ => EXIT_ENDED_BADLY,
    })
}

/// The command line of `brand`: its name, summary and version, its environment variables, and
/// `{bin}` and `{env_prefix}` filled in through every command's and argument's help.
fn branded(brand: &Brand) -> clap::Command {
    let mut command = fill_help(Cli::command(), brand).name(brand.bin().to_owned());
    // A branded CLI's usage names it whatever its executable is called; `backroom`'s names the
    // executable as it was run (a renamed copy or a symlink), as it always has.
    if !brand.is_stock() {
        command = command.bin_name(brand.bin().to_owned());
    }
    if let Some(summary) = brand.summary() {
        command = command.about(summary).long_about(None);
    }
    if let Some(version) = brand.version_text() {
        command = command.version(version.to_owned());
    }
    for (id, suffix) in [
        ("profile", "PROFILE"),
        ("url", "URL"),
        ("token", "TOKEN"),
        ("api_base", "API_BASE"),
    ] {
        command = command.mut_arg(id, |arg| arg.env(brand.env(suffix)));
    }
    // `login --url` reads no environment variable (it names the panel to save); a default panel
    // URL makes it optional.
    let required = brand.default_panel().is_none();
    command.mut_subcommand("login", |login| login.mut_arg("url", |url| url.required(required)))
}

/// `command` and its subcommands with `{bin}` and `{env_prefix}` filled in through their help.
/// Text without a placeholder is left as it is.
fn fill_help(command: clap::Command, brand: &Brand) -> clap::Command {
    let fill = |text: Option<&clap::builder::StyledStr>| {
        text.map(ToString::to_string)
            .filter(|text| text.contains("{bin}") || text.contains("{env_prefix}"))
            .map(|text| brand.fill(&text))
    };
    let mut command = command;
    if let Some(text) = fill(command.get_about()) {
        command = command.about(text);
    }
    if let Some(text) = fill(command.get_long_about()) {
        command = command.long_about(text);
    }
    if let Some(text) = fill(command.get_before_help()) {
        command = command.before_help(text);
    }
    if let Some(text) = fill(command.get_before_long_help()) {
        command = command.before_long_help(text);
    }
    if let Some(text) = fill(command.get_after_help()) {
        command = command.after_help(text);
    }
    if let Some(text) = fill(command.get_after_long_help()) {
        command = command.after_long_help(text);
    }
    command
        .mut_args(|arg| {
            let mut arg = arg;
            if let Some(text) = fill(arg.get_help()) {
                arg = arg.help(text);
            }
            if let Some(text) = fill(arg.get_long_help()) {
                arg = arg.long_help(text);
            }
            arg
        })
        .mut_subcommands(|sub| fill_help(sub, brand))
}

/// [`Brand::run`].
fn main_with(brand: &Brand) -> ExitCode {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let matches = branded(brand).get_matches();
    let sources = Sources {
        base_from_env: from_env(&matches, "api_base"),
        url_from_env: from_env(&matches, "url"),
        login_url_from_env: matches
            .subcommand_matches("login")
            .is_some_and(|login| login.value_source("url") == Some(ValueSource::EnvVariable)),
    };
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit());
    let json = cli.json || !std::io::stdout().is_terminal();
    match run(brand, cli, json, sources) {
        Ok(Reply { value, code, cards }) => {
            if let Some(value) = value {
                print(&value, json, cards);
            }
            ExitCode::from(code)
        }
        Err(failure) => {
            match (&failure.body, json) {
                (Some(body), true) => outln!("{}", serde_json::to_string_pretty(body).unwrap_or_default()),
                _ => eprintln!("error: {}", failure.message),
            }
            if let Some(hint) = &failure.hint {
                eprintln!("hint: {hint}");
            }
            ExitCode::from(failure.code)
        }
    }
}

fn run(brand: &Brand, cli: Cli, json: bool, sources: Sources) -> Result<Reply, Failure> {
    let Sources {
        base_from_env,
        url_from_env,
        login_url_from_env,
    } = sources;
    // An explicit URL and token make a stateless call that reads no profile, so a config file it
    // never reads can't fail it.
    let stateless = cli.url.is_some()
        && cli.token.is_some()
        && !matches!(
            cli.command,
            Command::Login { .. } | Command::Logout { .. } | Command::Profile(_)
        );
    let mut config = if stateless {
        Config::empty(brand)
    } else {
        Config::load(brand)?
    };
    let explicit_json = cli.json;
    match cli.command {
        Command::Login {
            url,
            name,
            token_stdin,
            token_prompt,
            no_browser,
        } => {
            // `login --url`, else the CLI's default panel (clap requires `--url` without one).
            // `login` names the panel to save, so it never takes the URL variable.
            let url = url
                .filter(|_| !login_url_from_env)
                .or_else(|| brand.default_panel().map(str::to_owned))
                .ok_or_else(|| usage("`login` needs `--url <panel url>`".to_owned()))?;
            let base_variable = brand.env("API_BASE");
            // Checked before any input is read: a browser login learns its base from the panel,
            // and a pasted one keeps only a base on the panel's own origin.
            let pasted_base = cli.api_base;
            if let Some(base) = &pasted_base {
                if !(token_stdin || token_prompt) {
                    let source = if base_from_env {
                        base_variable.as_str()
                    } else {
                        "--api-base"
                    };
                    return Err(usage(format!(
                        "`{source}` goes with a pasted token (`--token-stdin` or `--token-prompt`)"
                    )));
                }
                client::check_api_base(base, &url, &base_variable).map_err(usage)?;
            }
            // Only the browser flow makes an OAuth profile.
            let (token, api_base, oauth) = if token_stdin {
                let mut text = String::new();
                std::io::stdin()
                    .read_to_string(&mut text)
                    .map_err(|error| error.to_string())?;
                (text.trim().to_owned(), pasted_base.clone(), false)
            } else if token_prompt {
                let text = rpassword::prompt_password("Token: ").map_err(|error| error.to_string())?;
                (text.trim().to_owned(), pasted_base.clone(), false)
            } else {
                let login = oauth::login(brand, &url, !no_browser)?;
                (login.token, Some(login.api_base), true)
            };
            if !token.starts_with("bkrm_") {
                return Err("tokens start with `bkrm_`".to_owned().into());
            }
            let base = api_base.clone().unwrap_or_else(|| client::api_base(&url));
            let client = Client::checking(brand, &base, &token)?;
            let schema = client.get("/schema", &[])?;
            // A base the panel moved is the one to keep.
            let api_base = client.moved().or(api_base);
            config.profiles.insert(
                name.clone(),
                Profile {
                    url,
                    token,
                    api_base: api_base.clone(),
                    oauth,
                },
            );
            config.current = Some(name.clone());
            config.save()?;
            // An exported variable is never saved without a word, and the word names what was saved.
            if base_from_env && let (Some(given), Some(saved)) = (&pasted_base, &api_base) {
                if given == saved {
                    eprintln!("using API base `{saved}` (from {base_variable}); saved to profile `{name}`");
                } else {
                    eprintln!(
                        "using API base `{saved}` ({base_variable}'s `{given}`, which the panel moved); saved to profile `{name}`"
                    );
                }
            }
            let actor = &schema["actor"];
            Ok(
                Some(json!({ "profile": name, "actor": actor["id"], "kind": actor["kind"], "roles": actor["roles"] }))
                    .into(),
            )
        }
        Command::Logout { name, force } => logout(brand, &mut config, name.or(cli.profile), force).map(Reply::from),
        Command::Profile(command) => profile(command, &mut config).map(Reply::from),
        command => {
            // The profile whose stored base follows the panel when its API moved: never one the
            // command line or the environment overrides.
            let mut stored_in = None;
            let override_base = cli.api_base;
            // With no URL given and no profile to use, the CLI's default panel, if it has one: a
            // token goes there statelessly, and without one the call asks for a login.
            let no_profile = cli.profile.is_none() && config.profile(None).is_none();
            let default_url = brand
                .default_panel()
                .filter(|_| cli.url.is_none() && no_profile)
                .map(str::to_owned);
            let (url, token, base) = match (cli.url.or(default_url), cli.token) {
                (Some(url), Some(token)) => {
                    let base = override_base.clone().unwrap_or_else(|| client::api_base(&url));
                    (url, token, base)
                }
                (url, token) => {
                    let (name, profile) = config.profile(cli.profile.as_deref()).ok_or_else(|| {
                        let bin = brand.bin();
                        if brand.default_panel().is_some() {
                            format!("no profile: run `{bin} login` first")
                        } else {
                            format!("no profile: run `{bin} login --url <panel url>` first")
                        }
                    })?;
                    // A saved token goes only to its own panel. A URL override on another origin
                    // (a stray `{PREFIX}_URL` from a shell or `.envrc` included) needs its own
                    // token, given with it; an explicit token on the profile's own URL is the
                    // caller's choice and stays allowed. Both origins must be known and equal: a
                    // plain-http intranet profile compares by scheme, host and port too.
                    if let (Some(url), None) = (&url, &token)
                        && !client::same_tuple_origin(url, &profile.url)
                    {
                        let source = if url_from_env {
                            brand.env("URL")
                        } else {
                            "--url".to_owned()
                        };
                        return Err(usage(format!(
                            "`{source}` ({url}) isn't on profile `{name}`'s panel ({}), so its saved token \
                             can't go there; pass `--token` (or `{}`) for that panel, or log in \
                             to it with `{} login --url <panel url>`",
                            profile.url,
                            brand.env("TOKEN"),
                            brand.bin()
                        )));
                    }
                    // A profile's `api_base` goes only with its own URL.
                    let base = match (&override_base, &url) {
                        (Some(base), _) => base.clone(),
                        (None, Some(url)) => client::api_base(url),
                        (None, None) => {
                            stored_in = Some(name.to_owned());
                            stored_base(brand, name, profile)?
                                .map_or_else(|| client::api_base(&profile.url), str::to_owned)
                        }
                    };
                    (
                        url.unwrap_or_else(|| profile.url.clone()),
                        token.unwrap_or_else(|| profile.token.clone()),
                        base,
                    )
                }
            };
            if let Some(base) = &override_base {
                client::check_api_base(base, &url, &brand.env("API_BASE")).map_err(usage)?;
            }
            let client = Client::new(brand, &base, &token)?;
            let reply = command_reply(command, &client, &url, &token, json, explicit_json);
            if let (Some(moved), Some(name)) = (client.moved(), stored_in)
                && let Some(profile) = config.profiles.get_mut(&name)
            {
                profile.api_base = Some(moved.clone());
                config.save()?;
                eprintln!("note: the panel's API moved to {moved}; profile `{name}` now uses it");
            }
            reply
        }
    }
}

/// A command that calls the API, on `client`.
fn command_reply(
    command: Command,
    client: &Client,
    url: &str,
    token: &str,
    json: bool,
    explicit_json: bool,
) -> Result<Reply, Failure> {
    match command {
        Command::Run(args) => run_action(args, client, url, token, json, explicit_json),
        Command::Attach(args) => relation_builtin("attach", args, client, json),
        Command::Detach(args) => relation_builtin("detach", args, client, json),
        Command::Runs(command) => runs(command, client, json),
        Command::Import(args) => import(args, client, json),
        Command::Tokens(command) => tokens(command, client, json, explicit_json),
        Command::Upload { resource, field, path } => {
            let receipt = client.upload(&resource, &field, Path::new(&path))?;
            if explicit_json {
                return Ok(Some(receipt).into());
            }
            let upload = receipt["upload"]
                .as_str()
                .ok_or_else(|| "the server's reply has no upload token".to_owned())?;
            outln!("{upload}");
            Ok(None.into())
        }
        command => remote(command, client, url, token, json).map(|value| {
            // A request waiting for a person exits as `--wait` reads one:
            // waiting, done, or ended badly (a replayed key's rejected, expired or stale
            // request).
            let code = value.as_ref().and_then(reply_code);
            let receipt = value.as_ref().is_some_and(|value| value.get("approval_id").is_some());
            let mut reply = Reply::from(value);
            if let Some(code) = code {
                reply.code = code;
            }
            if receipt {
                reply.cards = Cards::Outcome;
            }
            reply
        }),
    }
}

// --- `backroom page` ----------------------------------------------------------------------------

/// `backroom page`'s arguments.
struct PageArgs {
    id: String,
    range: Option<String>,
    filters: Vec<String>,
    section: Option<String>,
    input: InputArgs,
    if_version: Option<String>,
    files: Vec<String>,
}
