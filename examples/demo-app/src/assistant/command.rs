//! `demo:agent`: runs one of the agents and shows what it did.

use backroom::ai::Stopped;
use laravel::console::{Console, command};

use super::scripted::{Answered, Scripted};
use super::{Story, prepare, sign_in};

/// Lets an AI agent work in the panel for a person, with a scripted model: `articles` (the default)
/// or `refunds`. It ends where a person has to decide.
#[command("demo:agent")]
pub async fn run_agent(
    /// What the agent does: `articles` or `refunds`.
    story: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let name = story.as_deref().unwrap_or(Story::Articles.name());
    let Some(story) = Story::ALL.into_iter().find(|story| story.name() == name) else {
        let known = Story::ALL.map(Story::name).join("`, `");
        return Err(laravel::Error::msg(format!(
            "There's no story `{name}`: choose one of `{known}`."
        )));
    };
    let bot = sign_in(story).await?;
    console.info(format!("{} works with the panel's tools.", bot.actor().id));
    let (prompt, run) = prepare(&bot, story, laravel::ai::custom_provider(Scripted::of(story))).await?;
    let reply = prompt.await?;
    for result in reply.steps.iter().flat_map(|step| &step.tool_results) {
        let answered = Answered::from(result);
        console.line(format!("  {}: {}", answered.tool, answered.ending()));
        if let Some(message) = answered.answer["error"]["message"].as_str() {
            console.line(format!("    {message}"));
        }
    }
    let panel = backroom::panel().await?;
    let approvals = format!(
        "{}{}/approvals",
        laravel::config().app.url.trim_end_matches('/'),
        panel.web_path().unwrap_or_default().trim_end_matches('/')
    );
    for request in run.pending_approvals() {
        let who = if request.confirm_by.is_some() {
            "The person it works for confirms"
        } else {
            "An admin decides"
        };
        console.line(format!("{who}: {approvals}/{}", request.approval_id));
    }
    match run.stopped() {
        Some(Stopped::PendingApproval) => {}
        Some(why) => console.warn(format!("The run ended early: {why:?}")),
        None => console.line(reply.text),
    }
    Ok(())
}
