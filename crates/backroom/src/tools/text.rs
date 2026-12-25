//! The text summaries a tool answers with besides its structured value.

use super::*;

/// `100000` → `100,000`.
pub(crate) fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// A completed outcome's text when it carries a `view` or a secret: the message, the view's plain
/// rendering, and where the secret is. `None` otherwise (the structured value is the text).
pub(crate) fn outcome_text(outcome: &Value) -> Option<String> {
    let view = outcome.get("view").filter(|view| !view.is_null());
    let reveal = outcome.get("reveal").filter(|reveal| !reveal.is_null());
    let rejected = outcome["outcomes"]["rejected"]
        .as_array()
        .filter(|rejected| !rejected.is_empty());
    if view.is_none() && reveal.is_none() && rejected.is_none() {
        return None;
    }
    let mut lines = Vec::new();
    if let Some(message) = outcome["message"].as_str() {
        lines.push(message.to_owned());
    }
    if let Some(rejected) = rejected {
        let completed = outcome["outcomes"]["completed"].as_u64().unwrap_or(0);
        let reasons: Vec<String> = rejected
            .iter()
            .map(|target| {
                let id = target["id"].as_str().unwrap_or_default();
                match target["reason"].as_str() {
                    Some(reason) => format!("#{id} {reason}"),
                    None => format!("#{id} {}", target["reason_code"].as_str().unwrap_or_default()),
                }
            })
            .collect();
        lines.push(format!(
            "Skipped {} of {}: {}",
            rejected.len(),
            completed + rejected.len() as u64,
            reasons.join("; ")
        ));
    }
    if let Some(view) = view {
        lines.push(view_text(view));
    }
    if let Some(reveal) = reveal {
        lines.push(format!(
            "{}: shown once in `reveal.value`; it can't be shown again.",
            reveal["label"].as_str().unwrap_or("Secret")
        ));
    }
    if !outcome["result"].is_null() {
        lines.push(format!("Result: {}", outcome["result"]));
    }
    Some(lines.join("\n"))
}

/// The plain rendering of a projected view (`{ data, records }`): a table as `|`-separated lines
/// (at most 50 rows), labelled values one per line, a card as its value.
pub(crate) fn view_text(view: &Value) -> String {
    let data = &view["data"];
    let number = |value: &Value, format: &Value| -> String {
        match (
            crate::data::Num::from_json(value),
            serde_json::from_value::<crate::data::Format>(format.clone()),
        ) {
            (Some(num), Ok(format)) => crate::data::plain(&num, &format),
            _ => cell_text(value),
        }
    };
    match data["kind"].as_str() {
        Some("table") => {
            let columns = data["columns"].as_array().cloned().unwrap_or_default();
            let rows = data["rows"].as_array().cloned().unwrap_or_default();
            let mut lines = vec![
                columns
                    .iter()
                    .map(|column| column["label"].as_str().unwrap_or_default().to_owned())
                    .collect::<Vec<_>>()
                    .join(" | "),
            ];
            if rows.is_empty() {
                lines.push(data["empty_text"].as_str().unwrap_or("No rows.").to_owned());
            }
            for row in rows.iter().take(50) {
                let cells: Vec<String> = columns
                    .iter()
                    .enumerate()
                    .map(|(index, column)| {
                        let value = &row[index];
                        let cell = &column["cell"];
                        match cell["type"].as_str() {
                            _ if value.is_null() => "—".to_owned(),
                            Some("number") => number(value, &cell["format"]),
                            // A delta reads signed (`+4 %`, `-2.5`).
                            Some("delta") => {
                                let text = number(value, &cell["format"]);
                                let positive = crate::data::Num::from_json(value).is_some_and(|num| num.as_f64() > 0.0);
                                if positive { format!("+{text}") } else { text }
                            }
                            Some("actor") => value["id"].as_str().map_or_else(|| cell_text(value), str::to_owned),
                            Some("record") => {
                                let key = cell_text(value);
                                view["records"][cell["resource"].as_str().unwrap_or_default()][&key]["title"]
                                    .as_str()
                                    .map_or(key, str::to_owned)
                            }
                            _ => cell_text(value),
                        }
                    })
                    .collect();
                lines.push(cells.join(" | "));
            }
            lines.join("\n")
        }
        Some("key_value") => data["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| {
                let value = if entry["format"].is_object() {
                    number(&entry["value"], &entry["format"])
                } else {
                    cell_text(&entry["value"])
                };
                format!("{}: {value}", entry["label"].as_str().unwrap_or_default())
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some("value") => number(&data["value"], &data["format"]),
        // A stats card, one titled value a line.
        Some("stats") => data["stats"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|stat| {
                let card = &stat["card"];
                format!(
                    "{}: {}",
                    stat["title"].as_str().unwrap_or_default(),
                    number(&card["value"], &card["format"])
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some("progress") => format!(
            "{} of {}",
            number(&data["value"], &data["format"]),
            number(&data["target"], &data["format"])
        ),
        Some("chart") if data["x"]["type"] == "number" => {
            let mut lines: Vec<String> = Vec::new();
            for series in data["series"].as_array().into_iter().flatten() {
                for point in series["points"].as_array().into_iter().flatten() {
                    let label = point["label"]
                        .as_str()
                        .or_else(|| series["label"].as_str())
                        .unwrap_or_default();
                    lines.push(format!(
                        "{label}: ({}, {})",
                        number(&point["x"], &data["x_format"]),
                        number(&point["y"], &data["format"])
                    ));
                }
            }
            let more = lines.len().saturating_sub(20);
            lines.truncate(20);
            if more > 0 {
                lines.push(format!("… and {more} more"));
            }
            lines.join("\n")
        }
        Some("chart") => {
            let series = data["series"].as_array().cloned().unwrap_or_default();
            data["categories"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(index, category)| {
                    let values: Vec<String> = series
                        .iter()
                        .map(|series| {
                            format!(
                                "{} {}",
                                series["label"].as_str().unwrap_or_default(),
                                number(&series["values"][index], &data["format"])
                            )
                        })
                        .collect();
                    format!("{}: {}", cell_text(category), values.join(", "))
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
        _ => cell_text(data),
    }
}

pub(crate) fn cell_text(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod m19b_tests {
    use serde_json::json;

    #[test]
    fn delta_cells_read_signed() {
        let view = json!({ "data": {
            "kind": "table",
            "columns": [{ "key": "d", "label": "Change", "cell": { "type": "delta", "format": { "type": "percent" }, "polarity": "higher_is_better" } }],
            "rows": [[0.04], [-0.025], [0]],
        }});
        let text = super::view_text(&view);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[1].starts_with('+'), "{text}");
        assert!(lines[2].starts_with('-'), "{text}");
        assert!(!lines[3].starts_with(['+', '-']), "{text}");
    }

    #[test]
    fn stats_cards_read_as_lines() {
        let view = json!({ "data": { "kind": "stats", "stats": [
            { "title": "Orders", "card": { "value": 12, "format": { "type": "number" } } },
            { "title": "Pending", "card": { "value": null, "format": { "type": "number" } } },
        ]}});
        let text = super::view_text(&view);
        assert!(text.starts_with("Orders: 12\nPending: "), "{text}");
        assert!(!text.contains('{'), "{text}");
    }

    /// A scatter reads as up to 20 points, `label: (x, y)`, then how many more there are.
    #[test]
    fn a_scatter_reads_as_its_first_points() {
        let points: Vec<_> = (0..22).map(|x| json!({ "x": x, "y": 1 })).collect();
        let view = json!({ "data": {
            "kind": "chart", "chart": "scatter", "x": { "type": "number" },
            "format": { "type": "number" }, "categories": [],
            "series": [{ "key": "s1", "label": "Mugs", "values": [], "points": points }],
        }});
        let text = super::view_text(&view);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 21, "{text}");
        assert_eq!(lines[0], "Mugs: (0, 1)");
        assert_eq!(lines[20], "… and 2 more");
    }
}
