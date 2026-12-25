//! Written and recorded passing before the board-universe refactor (pages own
//! their boards): the dashboard manifest, `/widgets` and the MCP `widgets` catalog for a person and
//! an agent, pinned as snapshots. They must stay identical after it.

use crate::common;

use backroom::prelude::*;
use laravel::model::{create, model};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

const API: &str = "/api/admin/v2";

#[model(table = "m17_products")]
#[derive(Admin)]
pub struct Product {
    pub id: i64,
    pub name: String,
    pub status: String,
}

#[backroom::resource]
impl ModelResource for Product {
    fn fields(f: &mut Fields<Self>) {
        f.field(Product::id);
        f.field(Product::name);
        f.field(Product::status).filterable(true);
    }

    fn metrics() -> Metrics<Self> {
        metrics![Metric::count("Products").on_dashboard()]
    }

    fn policy() -> Policy<Self> {
        Policy::admins().allow(["ops"], Ops::READ)
    }
}

/// Counts the active products.
#[backroom::widget(roles("admin", "ops"), reads(Product::status))]
async fn pin_count(ctx: &AdminContext, q: WidgetQuery) -> backroom::Result<ValueCard> {
    Ok(ValueCard::count(
        q.data::<Product>(ctx)
            .count(Some(field(Product::status).eq("active")))
            .await?,
    ))
}

/// A fixed table for admins.
#[backroom::widget(roles("admin"), size(2, 2))]
async fn pin_table(_: &AdminContext, _: WidgetQuery) -> backroom::Result<TableData> {
    Ok(TableData::new().text("Name").rows([cells![Some("Mug")]]))
}

fn panel() -> BackroomPanel {
    common::panel()
        .discover(module_path!())
        .widget(pin_count)
        .dashboard(|d| d.columns(3).widget(pin_table).span(2).governance().rest())
}

fn app() -> Application {
    common::configure_with(panel()).create()
}

/// `value` without its `computed_at` members (the only time-dependent ones).
fn stable(mut value: Value) -> Value {
    match &mut value {
        Value::Object(object) => {
            object.remove("computed_at");
            for member in object.values_mut() {
                *member = stable(member.take());
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                *item = stable(item.take());
            }
        }
        _ => {}
    }
    value
}

async fn snapshot(app: &Application, raw: &str, agent: &str) -> Value {
    let schema = app.get(format!("{API}/schema")).token(raw).await;
    schema.assert_ok();
    let widgets = app.get(format!("{API}/widgets")).token(raw).await;
    let tools = common::mcp_tools(app, agent).await;
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "widgets")
        .map(|tool| json!({ "description": tool["description"], "input": tool["inputSchema"] }))
        .unwrap_or(Value::Null);
    json!({
        "dashboard": schema.json()["dashboard"],
        "widgets": { "status": widgets.status().as_u16(), "body": stable(widgets.json()) },
        "mcp": tool,
    })
}

async fn seed(app: &Application) {
    for (name, status) in [("Mug", "active"), ("Pot", "active"), ("Pan", "retired")] {
        let (name, status) = (name.to_owned(), status.to_owned());
        app.scope(async move || {
            create!(Product {
                name: name.as_str(),
                status: status.as_str(),
            })
            .await
        })
        .await
        .expect("product created");
    }
}

#[laravel::test(app = app)]
async fn the_dashboard_is_pinned(app: Application) {
    seed(&app).await;
    let admin = common::token(&app, "user:admin", ActorKind::Human, &["admin"]).await;
    let admin_agent = common::agent_of(&app, &admin).await;
    let agent = common::token(&app, "agent:ops", ActorKind::Agent, &["ops"]).await;
    let got = json!({
        "admin": snapshot(&app, &admin, &admin_agent).await,
        "agent": snapshot(&app, &agent, &agent).await,
    });
    let expected: Value = serde_json::from_str(PINNED).expect("the pinned snapshot parses");
    assert_eq!(got, expected, "\n{}", serde_json::to_string(&got).unwrap_or_default());
}

/// Recorded before the refactor; later the dashboard added `filters`, `cache_secs`, `stats`, `cached` and the
/// `widgets` tool's `filters` and `fresh` arguments; later the tool's `format` argument and the
/// note that an item's `kind` tells a widget from a metric; later the admin's tool became their agent's,
/// which leaves out the widgets that don't declare what they read.
const PINNED: &str = r#"{
  "admin": {
    "dashboard": {
      "columns": 3,
      "flow": "dense",
      "poll": null,
      "filters": [],
      "items": [
        {
          "id": "pin-table",
          "kind": "widget",
          "title": "Pin table",
          "shape": "table",
          "span": 2,
          "rows": 2,
          "poll": null,
          "ranges": [],
          "range": null,
          "filters": [],
          "cache_secs": null,
          "stats": null
        },
        {
          "id": "governance:waiting",
          "kind": "governance",
          "tile": "waiting",
          "title": "Waiting for you",
          "span": 1,
          "rows": 1,
          "poll": null
        },
        {
          "id": "governance:agent_actions",
          "kind": "governance",
          "tile": "agent_actions",
          "title": "Agent actions (24 h)",
          "span": 1,
          "rows": 1,
          "poll": null
        },
        {
          "id": "governance:refused",
          "kind": "governance",
          "tile": "refused",
          "title": "Refused (24 h)",
          "span": 1,
          "rows": 1,
          "poll": null
        },
        {
          "id": "governance:active_tokens",
          "kind": "governance",
          "tile": "active_tokens",
          "title": "Active tokens",
          "span": 1,
          "rows": 1,
          "poll": null
        },
        {
          "id": "pending-approvals",
          "kind": "widget",
          "title": "Pending approvals",
          "shape": "value",
          "span": 1,
          "rows": 1,
          "poll": null,
          "ranges": [],
          "range": null,
          "filters": [],
          "cache_secs": null,
          "stats": null
        },
        {
          "id": "pin-count",
          "kind": "widget",
          "title": "Pin count",
          "shape": "value",
          "span": 1,
          "rows": 1,
          "poll": null,
          "ranges": [],
          "range": null,
          "filters": [],
          "cache_secs": null,
          "stats": null
        },
        {
          "id": "metric:products:products",
          "kind": "metric",
          "resource": "products",
          "metric": "products",
          "title": "Products",
          "shape": "value",
          "span": 1,
          "rows": 1,
          "poll": null,
          "ranges": [
            "all"
          ],
          "range": "all",
          "filters": [],
          "cache_secs": null,
          "stats": null
        }
      ]
    },
    "widgets": {
      "status": 200,
      "body": {
        "data": [
          {
            "id": "pin-table",
            "kind": "widget",
            "title": "Pin table",
            "resource": null,
            "metric": null,
            "range": null,
            "ranges": [],
            "data": {
              "kind": "table",
              "columns": [
                {
                  "key": "name",
                  "label": "Name",
                  "cell": {
                    "type": "text"
                  }
                }
              ],
              "rows": [
                [
                  "Mug"
                ]
              ],
              "empty_text": null
            },
            "cached": false
          },
          {
            "id": "pending-approvals",
            "kind": "widget",
            "title": "Pending approvals",
            "resource": null,
            "metric": null,
            "range": null,
            "ranges": [],
            "data": {
              "kind": "value",
              "value": 0,
              "format": {
                "type": "number",
                "decimals": 0,
                "unit": null
              },
              "label": "Pending",
              "tone": "neutral",
              "compare": null,
              "spark": null,
              "polarity": "higher_is_better"
            },
            "cached": false
          },
          {
            "id": "pin-count",
            "kind": "widget",
            "title": "Pin count",
            "resource": null,
            "metric": null,
            "range": null,
            "ranges": [],
            "data": {
              "kind": "value",
              "value": 2,
              "format": {
                "type": "number",
                "decimals": 0,
                "unit": null
              },
              "label": null,
              "tone": null,
              "compare": null,
              "spark": null,
              "polarity": "higher_is_better"
            },
            "cached": false
          },
          {
            "id": "metric:products:products",
            "kind": "metric",
            "title": "Products",
            "resource": "products",
            "metric": "products",
            "range": "all",
            "ranges": [
              "all"
            ],
            "data": {
              "kind": "value",
              "value": 3,
              "format": {
                "type": "number",
                "decimals": 0,
                "unit": null
              },
              "label": null,
              "tone": null,
              "compare": null,
              "spark": null,
              "polarity": "higher_is_better"
            },
            "cached": false
          }
        ]
      }
    },
    "mcp": {
      "description": "Read dashboard widgets and metrics you may see, each as typed, exact data (big integers and exact decimals are strings; computed averages may be numbers); an item's `kind` is `widget` or `metric`. Items:\npin-count: Pin count — Counts the active products.\nmetric:products:products: Products — a metric of Products (ranges all)",
      "input": {
        "type": "object",
        "properties": {
          "ids": {
            "type": "array",
            "items": {
              "type": "string"
            },
            "minItems": 1,
            "description": "Some items (all you may see when absent)."
          },
          "range": {
            "type": "string",
            "description": "One of an item's ranges, such as `today`, `7d`, `30d`, `mtd`, `qtd` or `ytd`; items that don't offer it use their default. An item bound to the dates filter reads `filters` instead."
          },
          "filters": {
            "type": "object",
            "additionalProperties": {
              "anyOf": [
                {
                  "type": "string"
                },
                {
                  "type": "array",
                  "items": {
                    "type": "string"
                  }
                },
                {
                  "type": "null"
                }
              ]
            },
            "description": "Board filter values by name, flat (not `{\"status\": {\"in\": ..}}` as list filters take them): a dates filter takes `today`, `7d`, `30d`, `90d`, `mtd`, `qtd`, `ytd`, any `<n>d`, or `YYYY-MM-DD..YYYY-MM-DD`; a select an option value (an array for a multiple select). Absent uses the default; `null`, `\"\"` or `[]` clears it."
          },
          "fresh": {
            "type": "boolean",
            "description": "Recompute a cached item (only with exactly one item)."
          },
          "format": {
            "enum": ["json", "csv"],
            "description": "`csv`: one table item (alone in `ids`) whose data has `export_csv`, also as CSV text in `csv`."
          }
        },
        "additionalProperties": false
      }
    }
  },
  "agent": {
    "dashboard": {
      "columns": 3,
      "flow": "dense",
      "poll": null,
      "filters": [],
      "items": [
        {
          "id": "pin-count",
          "kind": "widget",
          "title": "Pin count",
          "shape": "value",
          "span": 1,
          "rows": 1,
          "poll": null,
          "ranges": [],
          "range": null,
          "filters": [],
          "cache_secs": null,
          "stats": null
        },
        {
          "id": "metric:products:products",
          "kind": "metric",
          "resource": "products",
          "metric": "products",
          "title": "Products",
          "shape": "value",
          "span": 1,
          "rows": 1,
          "poll": null,
          "ranges": [
            "all"
          ],
          "range": "all",
          "filters": [],
          "cache_secs": null,
          "stats": null
        }
      ]
    },
    "widgets": {
      "status": 200,
      "body": {
        "data": [
          {
            "id": "pin-count",
            "kind": "widget",
            "title": "Pin count",
            "resource": null,
            "metric": null,
            "range": null,
            "ranges": [],
            "data": {
              "kind": "value",
              "value": 2,
              "format": {
                "type": "number",
                "decimals": 0,
                "unit": null
              },
              "label": null,
              "tone": null,
              "compare": null,
              "spark": null,
              "polarity": "higher_is_better"
            },
            "cached": false
          },
          {
            "id": "metric:products:products",
            "kind": "metric",
            "title": "Products",
            "resource": "products",
            "metric": "products",
            "range": "all",
            "ranges": [
              "all"
            ],
            "data": {
              "kind": "value",
              "value": 3,
              "format": {
                "type": "number",
                "decimals": 0,
                "unit": null
              },
              "label": null,
              "tone": null,
              "compare": null,
              "spark": null,
              "polarity": "higher_is_better"
            },
            "cached": false
          }
        ]
      }
    },
    "mcp": {
      "description": "Read dashboard widgets and metrics you may see, each as typed, exact data (big integers and exact decimals are strings; computed averages may be numbers); an item's `kind` is `widget` or `metric`. Items:\npin-count: Pin count — Counts the active products.\nmetric:products:products: Products — a metric of Products (ranges all)",
      "input": {
        "type": "object",
        "properties": {
          "ids": {
            "type": "array",
            "items": {
              "type": "string"
            },
            "minItems": 1,
            "description": "Some items (all you may see when absent)."
          },
          "range": {
            "type": "string",
            "description": "One of an item's ranges, such as `today`, `7d`, `30d`, `mtd`, `qtd` or `ytd`; items that don't offer it use their default. An item bound to the dates filter reads `filters` instead."
          },
          "filters": {
            "type": "object",
            "additionalProperties": {
              "anyOf": [
                {
                  "type": "string"
                },
                {
                  "type": "array",
                  "items": {
                    "type": "string"
                  }
                },
                {
                  "type": "null"
                }
              ]
            },
            "description": "Board filter values by name, flat (not `{\"status\": {\"in\": ..}}` as list filters take them): a dates filter takes `today`, `7d`, `30d`, `90d`, `mtd`, `qtd`, `ytd`, any `<n>d`, or `YYYY-MM-DD..YYYY-MM-DD`; a select an option value (an array for a multiple select). Absent uses the default; `null`, `\"\"` or `[]` clears it."
          },
          "fresh": {
            "type": "boolean",
            "description": "Recompute a cached item (only with exactly one item)."
          },
          "format": {
            "enum": ["json", "csv"],
            "description": "`csv`: one table item (alone in `ids`) whose data has `export_csv`, also as CSV text in `csv`."
          }
        },
        "additionalProperties": false
      }
    }
  }
}"#;
