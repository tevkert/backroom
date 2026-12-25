//! `manifest.panel.shell_elements` and the shell tags never reach MCP: not in
//! `tools/list`, `pages_list`, `pages_get` or `widgets`, for a person's agent or one of nobody's.

use crate::common;
use crate::m33_shell_elements;

use backroom::prelude::*;
use laravel::testing::prelude::*;

#[laravel::test(app = m33_shell_elements::app)]
async fn mcp_never_mentions_a_shell_element(app: Application) {
    let admin = common::token(&app, "user:m33-mcp", ActorKind::Human, &["admin", "ops"]).await;
    let bot = common::token(&app, "agent:m33-mcp", ActorKind::Agent, &["admin", "ops"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    for raw in [&admin_agent, &bot] {
        common::assert_mcp_never_mentions(
            &app,
            raw,
            &common::Mentions {
                keys: vec!["shell_elements".to_owned()],
                strings: ["a-tour", "a-inbox", "b-ops"].map(str::to_owned).to_vec(),
                calls: Vec::new(),
                min_pages: 1,
            },
        )
        .await;
    }
}
