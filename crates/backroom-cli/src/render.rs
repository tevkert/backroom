//! Terminal output: tables, cards and items.

use super::*;

pub(crate) fn print(value: &Value, json: bool, cards: Cards) {
    if json {
        outln!("{}", serde_json::to_string_pretty(value).unwrap_or_default());
    } else {
        outln!("{}", render_as(value, cards));
    }
}

/// Which structured `view` of a reply prints as a card below its table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cards {
    /// None: every field is a cell (records, approvals, pages, anything else).
    None,
    /// An action-run reply: the outcome's own top-level `view`.
    Outcome,
    /// A run: its stored result's `result.view`.
    Run,
}

/// [`render_as`] with no cards: any `view` field is data and prints as a cell.
#[cfg(test)]
fn render(value: &Value) -> String {
    render_as(value, Cards::None)
}

/// A terminal rendering: widget and metric items as cards, pages and arrays as tables, objects
/// as key/value tables; the structured `view` that `cards` names prints as its card below.
pub(crate) fn render_as(value: &Value, cards: Cards) -> String {
    if let Some(items) = items_of(value) {
        return items
            .iter()
            .map(|item| render_item(item))
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    let rows = match value {
        Value::Array(rows) => Some(rows),
        Value::Object(object) if object.get("data").is_some_and(Value::is_array) => object["data"].as_array(),
        _ => None,
    };
    if let Some(rows) = rows {
        let mut columns: Vec<String> = Vec::new();
        for row in rows {
            for key in row.as_object().into_iter().flat_map(Map::keys) {
                if !columns.contains(key) {
                    columns.push(key.clone());
                }
            }
        }
        // Row tones: a trailing `Tone` column with each toned row's label.
        let tones = value
            .get("tones")
            .and_then(Value::as_object)
            .filter(|tones| !tones.is_empty());
        let key_field = value.get("key_field").and_then(Value::as_str).unwrap_or("id");
        let mut header = columns.clone();
        if tones.is_some() {
            header.push("Tone".to_owned());
        }
        // Group headers: one line before each run of a grouped page.
        let mut runs: std::collections::BTreeMap<usize, String> = std::collections::BTreeMap::new();
        if let Some(groups) = value.get("groups") {
            let by = groups["by"].as_str().unwrap_or_default();
            for group in groups["items"].as_array().into_iter().flatten() {
                let from = group["from"].as_u64().and_then(|from| usize::try_from(from).ok());
                let label = match &group["key"] {
                    Value::Null => "Empty".to_owned(),
                    key => labelled(value, by, key),
                };
                let line = match group["count"].as_u64() {
                    Some(count) => format!("── {label} · {} ──", thousands(count)),
                    None => format!("── {label} ──"),
                };
                if let Some(from) = from {
                    runs.insert(from, line);
                }
            }
        }
        let mut table = new_table();
        table.set_header(header.clone());
        for (index, row) in rows.iter().enumerate() {
            if let Some(line) = runs.get(&index) {
                let mut cells = vec![line.clone()];
                cells.resize(header.len(), String::new());
                table.add_row(cells);
            }
            let mut cells: Vec<String> = columns
                .iter()
                .map(|column| labelled(value, column, &row[column]))
                .collect();
            if let Some(tones) = tones {
                let key = match &row[key_field] {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                cells.push(
                    tones
                        .get(&key)
                        .and_then(|tone| tone["label"].as_str())
                        .unwrap_or_default()
                        .to_owned(),
                );
            }
            table.add_row(cells);
        }
        let mut out = table.to_string();
        let more = if value["has_more"] == true { ", more" } else { "" };
        match value.get("total").and_then(Value::as_u64) {
            Some(total) if value["total_exact"] == false => {
                out.push_str(&format!(
                    "\n{} of {}+ (page {}{more})",
                    rows.len(),
                    thousands(total),
                    value["page"]
                ));
            }
            Some(total) => out.push_str(&format!("\n{} of {total} (page {})", rows.len(), value["page"])),
            None if value.get("page").is_some() && value.get("has_more").is_some() => {
                out.push_str(&format!("\n{} (page {}{more})", rows.len(), value["page"]));
            }
            None => {}
        }
        if let Some(cursor) = value.get("next_cursor").and_then(Value::as_str) {
            out.push_str(&format!("\nnext: --cursor {cursor}"));
        }
        out.push_str(&summaries_block(value));
        return out;
    }
    let object = match value {
        Value::Object(object) if object.get("data").is_some_and(Value::is_object) => object["data"].as_object(),
        Value::Object(object) => Some(object),
        _ => None,
    };
    match object {
        Some(object) => {
            let mut table = new_table();
            // The structured `view` of an action-run reply (the outcome's own) or of a run (its
            // stored `result`'s) prints as its card below the table, not as a JSON cell. Every
            // other `view`, a record's column or an action's own `result` data, is a cell.
            let mut views = Vec::new();
            for (key, field) in object {
                if cards == Cards::Outcome && key == "view" && field.is_object() {
                    views.push(field);
                    continue;
                }
                // An action's `open` link prints as its address.
                let shown = match field.get("href").and_then(Value::as_str) {
                    Some(href) if key == "open" => href.to_owned(),
                    _ if cards == Cards::Outcome && key == "outcomes" && field.is_object() => outcomes_text(field),
                    _ if cards == Cards::Run && key == "result" && field["view"].is_object() => {
                        views.push(&field["view"]);
                        let mut rest = field.clone();
                        if let Some(rest) = rest.as_object_mut() {
                            rest.remove("view");
                        }
                        cell(&rest)
                    }
                    _ => labelled(value, key, field),
                };
                table.add_row([key.clone(), shown]);
            }
            // Each inline field's rows as one summary line (`--format json` prints them).
            for (name, set) in value.get("inline").and_then(Value::as_object).into_iter().flatten() {
                let count = set["rows"].as_array().map_or(0, Vec::len);
                let mut line = if count == 1 {
                    "1 row".to_owned()
                } else {
                    format!("{count} rows")
                };
                if set["locked"] == true {
                    line.push_str(" (locked)");
                }
                table.add_row([name.clone(), line]);
            }
            let mut out = match value.get("version").and_then(Value::as_str) {
                Some(version) => format!("{table}\nversion {version}"),
                None => table.to_string(),
            };
            for view in views {
                let mut item = view.clone();
                item["title"] = "view".into();
                out.push_str(&format!("\n{}", render_item(&item)));
            }
            out.push_str(&links_block(value));
            out.push_str(&widgets_block(value));
            out
        }
        None => cell(value),
    }
}

/// A list's column summaries (`--summaries`) as `\nSum total  1,234` lines; empty without them.
fn summaries_block(value: &Value) -> String {
    let Some(summaries) = value.get("summaries").and_then(Value::as_object) else {
        return String::new();
    };
    if summaries.is_empty() {
        return "\nTotals: not computed (the total isn't exact)".to_owned();
    }
    let mut out = String::new();
    for (field, summary) in summaries {
        let op = match summary["op"].as_str().unwrap_or_default() {
            "sum" => "Sum",
            "avg" => "Avg",
            "count" => "Count",
            "min" => "Min",
            "max" => "Max",
            other => other,
        };
        out.push_str(&format!("\n{op} {field}  {}", cell(&summary["value"])));
    }
    out
}

/// What an action that skips what it can't run did, in a line: `8 done, 2 skipped: #17 Already
/// published.; #18 Not found, or not in your scope.`.
fn outcomes_text(outcomes: &Value) -> String {
    let done = outcomes["completed"].as_u64().unwrap_or_default();
    let rejected = outcomes["rejected"].as_array().map(Vec::as_slice).unwrap_or_default();
    if rejected.is_empty() {
        return format!("{done} done");
    }
    let reasons: Vec<String> = rejected
        .iter()
        .map(|target| {
            let id = match &target["id"] {
                Value::String(id) => id.clone(),
                other => other.to_string(),
            };
            match target["reason"].as_str().or(target["reason_code"].as_str()) {
                Some(reason) => format!("#{id} {reason}"),
                None => format!("#{id}"),
            }
        })
        .collect();
    let more = if outcomes["truncated"] == true { "; …" } else { "" };
    format!("{done} done, {} skipped: {}{more}", rejected.len(), reasons.join("; "))
}

/// A record's widgets (`get --widgets`) as `\nWidgets\n` and one card each; empty
/// without the key.
fn widgets_block(value: &Value) -> String {
    let Some(items) = value.get("widgets").and_then(Value::as_array) else {
        return String::new();
    };
    if items.is_empty() {
        return "\nWidgets\n(none you may see)".to_owned();
    }
    let cards: Vec<String> = items.iter().map(render_item).collect();
    format!("\nWidgets\n{}", cards.join("\n\n"))
}

/// Gives each `@name` record link in `response`'s `links` the label `res` (the
/// manifest's resource) lists in `record_links`; links it doesn't list stay as they are.
pub(crate) fn label_record_links(response: &mut Value, res: &Value) {
    let labels: Map<String, Value> = res["record_links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|link| Some((format!("@{}", link["name"].as_str()?), link.get("label")?.clone())))
        .collect();
    let Some(records) = response.get_mut("links").and_then(Value::as_object_mut) else {
        return;
    };
    for links in records.values_mut().filter_map(Value::as_object_mut) {
        for (slot, link) in links.iter_mut() {
            if let (Some(label), Some(link)) = (labels.get(slot), link.as_object_mut()) {
                link.insert("label".to_owned(), label.clone());
            }
        }
    }
}

/// A record's links (`links: { key: { field or @name: { href, external } } }`) as `\nLinks\n` and
/// one `field  href` line each (` (external)` for links off the panel's site); a record link's
/// line is `@name (label)  href` when it has a label. Empty without links.
fn links_block(value: &Value) -> String {
    let lines: Vec<String> = value
        .get("links")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::values)
        .filter_map(Value::as_object)
        .flatten()
        .filter_map(|(field, link)| {
            let href = link["href"].as_str()?;
            let external = if link["external"] == true { " (external)" } else { "" };
            let label = link["label"]
                .as_str()
                .map(|label| format!(" ({label})"))
                .unwrap_or_default();
            Some(format!("{field}{label}  {href}{external}"))
        })
        .collect();
    if lines.is_empty() {
        String::new()
    } else {
        format!("\nLinks\n{}", lines.join("\n"))
    }
}

/// Whether `value` is an item envelope (`{"data": item}`) or a list of them.
fn is_item(value: &Value) -> bool {
    matches!(value.get("kind").and_then(Value::as_str), Some("widget" | "metric"))
        && value.get("computed_at").is_some()
        && (value.get("data").is_some() || value.get("error").is_some())
}

fn items_of(value: &Value) -> Option<Vec<&Value>> {
    match value.get("data")? {
        Value::Array(items) if !items.is_empty() && items.iter().all(is_item) => Some(items.iter().collect()),
        item if is_item(item) => Some(vec![item]),
        _ => None,
    }
}

/// One item: `title  value  change`, `title  value / target  (pct %)`, a chart as a table of
/// categories × series (and a `Total` column when the chart sends each category's total), a
/// table, key-value pairs, or `title  error: message  (trace …)`. The title carries the range and
/// the resolved period with the panel clock it's on: `Revenue (7d, 2026-03-04..2026-03-10
/// Europe/Amsterdam)`.
fn render_item(item: &Value) -> String {
    let title = item["title"].as_str().unwrap_or_default();
    let period = &item["period"];
    let period = match (period["start"].as_str(), period["end"].as_str()) {
        (Some(start), Some(end)) => Some(format!(
            "{start}..{end} {}",
            period["timezone"].as_str().unwrap_or("UTC")
        )),
        _ => None,
    };
    let title = match (item["range"].as_str(), period) {
        (Some(range), Some(period)) => format!("{title} ({range}, {period})"),
        (Some(range), None) => format!("{title} ({range})"),
        (None, Some(period)) => format!("{title} ({period})"),
        (None, None) => title.to_owned(),
    };
    if let Some(error) = item.get("error") {
        let trace = error["trace_id"]
            .as_str()
            .map(|trace| format!("  (trace {trace})"))
            .unwrap_or_default();
        return format!(
            "{title}  error: {}{trace}",
            error["message"].as_str().unwrap_or_default()
        );
    }
    let data = &item["data"];
    let format = &data["format"];
    match data["kind"].as_str() {
        Some("value") => {
            let mut line = format!("{title}  {}", formatted(&data["value"], format));
            if let Some(change) = data["compare"]["change"].as_f64() {
                let sign = if change >= 0.0 { "+" } else { "" };
                let label = data["compare"]["label"].as_str().unwrap_or_default();
                line.push_str(&format!("  {sign}{change:.1} % {label}"));
            }
            line
        }
        Some("progress") => {
            let value = &data["value"];
            let target = &data["target"];
            let percent = match (number(value), number(target)) {
                (Some(value), Some(target)) if target != 0.0 => format!("  ({:.0} %)", value / target * 100.0),
                _ => String::new(),
            };
            format!(
                "{title}  {} / {}{percent}",
                formatted(value, format),
                formatted(target, format)
            )
        }
        // A scatter: up to 20 points as `label: (x, y)`, then how many more there are.
        Some("chart") if data["x"]["type"] == "number" => {
            let mut lines = vec![title];
            let mut shown = 0;
            let mut more = 0;
            for series in data["series"].as_array().into_iter().flatten() {
                for point in series["points"].as_array().into_iter().flatten() {
                    if shown == 20 {
                        more += 1;
                        continue;
                    }
                    let label = point["label"]
                        .as_str()
                        .or_else(|| series["label"].as_str())
                        .unwrap_or_default();
                    lines.push(format!(
                        "{label}: ({}, {})",
                        formatted(&point["x"], &data["x_format"]),
                        formatted(&point["y"], format)
                    ));
                    shown += 1;
                }
            }
            if more > 0 {
                lines.push(format!("… and {more} more"));
            }
            lines.join("\n")
        }
        Some("chart") => {
            let mut table = new_table();
            let series = data["series"].as_array().cloned().unwrap_or_default();
            let compare = data["compare"]["values"].as_array();
            let mut header = vec![String::new()];
            header.extend(
                series
                    .iter()
                    .map(|series| series["label"].as_str().unwrap_or_default().to_owned()),
            );
            if compare.is_some() {
                header.push(data["compare"]["label"].as_str().unwrap_or("Previous").to_owned());
            }
            // Each category's total over every series, hidden ones included.
            let totals = data["totals"].as_array();
            if totals.is_some() {
                header.push("Total".to_owned());
            }
            table.set_header(header);
            for (index, category) in data["categories"].as_array().into_iter().flatten().enumerate() {
                let mut row = vec![cell(category)];
                row.extend(series.iter().map(|series| formatted(&series["values"][index], format)));
                if let Some(values) = compare {
                    row.push(formatted(values.get(index).unwrap_or(&Value::Null), format));
                }
                if let Some(totals) = totals {
                    row.push(formatted(totals.get(index).unwrap_or(&Value::Null), format));
                }
                table.add_row(row);
            }
            // An average trend's total is its average.
            let name = if data["total_kind"] == "average" {
                "avg"
            } else {
                "total"
            };
            let total = data
                .get("total")
                .filter(|total| !total.is_null())
                .map(|total| format!("\n{name} {}", formatted(total, format)))
                .unwrap_or_default();
            format!("{title}\n{table}{total}")
        }
        Some("table") => {
            let mut table = new_table();
            let columns = data["columns"].as_array().cloned().unwrap_or_default();
            table.set_header(
                columns
                    .iter()
                    .map(|column| column["label"].as_str().unwrap_or_default().to_owned()),
            );
            let text = |row: &Value| -> Vec<String> {
                columns
                    .iter()
                    .enumerate()
                    .map(|(index, column)| {
                        let value = &row[index];
                        match column["cell"]["type"].as_str() {
                            Some("number") => formatted(value, &column["cell"]["format"]),
                            Some("actor") if value.is_object() => value["id"].as_str().unwrap_or_default().to_owned(),
                            Some("record") => {
                                let resource = column["cell"]["resource"].as_str().unwrap_or_default();
                                item["records"][resource][cell(value)]["title"]
                                    .as_str()
                                    .map_or_else(|| cell(value), str::to_owned)
                            }
                            // A link prints as its label and target.
                            Some("link") if value.is_object() => {
                                let label = value["label"].as_str().unwrap_or_default();
                                let href = value["href"].as_str().unwrap_or_default();
                                if label.is_empty() || label == href {
                                    href.to_owned()
                                } else {
                                    format!("{label} ({href})")
                                }
                            }
                            _ => cell(value),
                        }
                    })
                    .collect()
            };
            for row in data["rows"].as_array().into_iter().flatten() {
                table.add_row(text(row));
            }
            // The totals are the last row, after a rule.
            if let Some(totals) = data.get("totals").filter(|totals| totals.is_array()) {
                table.add_row(columns.iter().map(|_| "─".repeat(3)));
                let mut cells = text(totals);
                // An empty first total names the row, as the SPA's footer does.
                if totals[0].is_null() && !cells.is_empty() {
                    cells[0] = "Total".to_owned();
                }
                table.add_row(cells);
            }
            format!("{title}\n{table}")
        }
        Some("key_value") => {
            let mut table = new_table();
            // A code entry prints as a block below the table, as it is.
            let mut code = String::new();
            for entry in data["entries"].as_array().into_iter().flatten() {
                let label = entry["label"].as_str().unwrap_or_default();
                if entry["code"] == true {
                    code.push_str(&format!(
                        "\n{label}:\n{}\n",
                        entry["value"].as_str().unwrap_or_default()
                    ));
                    continue;
                }
                let value = if entry["format"].is_object() {
                    formatted(&entry["value"], &entry["format"])
                } else {
                    cell(&entry["value"])
                };
                table.add_row([label.to_owned(), value]);
            }
            format!("{title}\n{table}{code}")
        }
        _ => format!("{title}  {}", cell(data)),
    }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// The minor-unit digits of an ISO 4217 currency (2 unless listed).
fn minor_digits(code: &str) -> usize {
    match code {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX" | "VND" | "VUV"
        | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        _ => 2,
    }
}

/// Moves the decimal point of a digit string `places` to the left (`1234`, 2 → `12.34`).
fn shift_left(text: &str, places: usize) -> String {
    if places == 0 {
        return text.to_owned();
    }
    let (sign, digits) = text.strip_prefix('-').map_or(("", text), |rest| ("-", rest));
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let padded = format!("{whole:0>width$}", width = places + 1);
    let (head, tail) = padded.split_at(padded.len() - places);
    let head = head.trim_start_matches('0');
    let head = if head.is_empty() { "0" } else { head };
    format!("{sign}{head}.{tail}{fraction}")
}

/// Moves the decimal point `places` to the right (`0.255`, 2 → `25.5`).
fn shift_right(text: &str, places: usize) -> String {
    let (sign, digits) = text.strip_prefix('-').map_or(("", text), |rest| ("-", rest));
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let fraction = format!("{fraction:0<places$}");
    let (moved, rest) = fraction.split_at(places);
    let whole = format!("{whole}{moved}");
    let whole = whole.trim_start_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    if rest.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{rest}")
    }
}

/// A number read as its format, exactly and without locale, in major units (the same rules as
/// the server's `data::plain`): `90071992547409.93 EUR`, `25 %`, `12 kg`, `90 s`. `null` is `—`.
fn formatted(value: &Value, format: &Value) -> String {
    let (exact, float) = match value {
        Value::Null => return "—".to_owned(),
        Value::Number(number) if number.is_f64() => (None, number.as_f64()),
        Value::Number(number) => (Some(number.to_string()), None),
        Value::String(text) => (Some(text.clone()), None),
        other => return cell(other),
    };
    let decimals = |fallback: usize| {
        format["decimals"]
            .as_u64()
            .and_then(|digits| usize::try_from(digits).ok())
            .unwrap_or(fallback)
    };
    match format["type"].as_str() {
        Some("currency") => {
            let code = format["code"].as_str().unwrap_or_default();
            let minor = format["minor_units"] == true;
            let text = match (exact, float) {
                (Some(digits), _) if minor => shift_left(&digits, minor_digits(code)),
                (Some(digits), _) => digits,
                (None, Some(float)) if minor => {
                    let divisor = 10_f64.powi(i32::try_from(minor_digits(code)).unwrap_or(2));
                    format!("{:.prec$}", float / divisor, prec = minor_digits(code))
                }
                (None, float) => format!("{:.prec$}", float.unwrap_or_default(), prec = minor_digits(code)),
            };
            format!("{text} {code}")
        }
        Some("percent") => {
            let text = match (exact, float) {
                (Some(digits), _) => shift_right(&digits, 2),
                (None, float) => format!("{:.prec$}", float.unwrap_or_default() * 100.0, prec = decimals(2)),
            };
            format!("{text} %")
        }
        Some("bytes") => {
            const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
            let magnitude = exact
                .as_deref()
                .and_then(|digits| digits.parse::<f64>().ok())
                .or(float)
                .unwrap_or_default()
                .abs();
            let mut power = 0_u32;
            while power < 5 && magnitude >= 1024_f64.powi(i32::try_from(power + 1).unwrap_or(0)) {
                power += 1;
            }
            let text_at = |power: u32| {
                let places = format["decimals"]
                    .as_u64()
                    .map_or(u32::from(power > 0), |d| u32::try_from(d).unwrap_or(0));
                scaled_down(exact.as_deref(), float, 1_i128 << (10 * power), places)
            };
            let mut text = text_at(power);
            let whole = text.trim_start_matches('-').split('.').next().unwrap_or_default();
            if power < 5 && whole.parse::<u128>().is_ok_and(|whole| whole >= 1024) {
                power += 1;
                text = text_at(power);
            }
            format!("{text} {}", UNITS[power as usize])
        }
        Some("compact") => {
            const UNITS: [&str; 5] = ["", "K", "M", "B", "T"];
            let magnitude = exact
                .as_deref()
                .and_then(|digits| digits.parse::<f64>().ok())
                .or(float)
                .unwrap_or_default()
                .abs();
            let mut power = 0_u32;
            while power < 4 && magnitude >= 1000_f64.powi(i32::try_from(power + 1).unwrap_or(0)) {
                power += 1;
            }
            if power == 0 {
                return exact.unwrap_or_else(|| format!("{:.2}", float.unwrap_or_default()));
            }
            let places = format["decimals"].as_u64().map_or(1, |d| u32::try_from(d).unwrap_or(1));
            let text_at = |power: u32| {
                let text = scaled_down(exact.as_deref(), float, 10_i128.pow(3 * power), places);
                if text.contains('.') {
                    text.trim_end_matches('0').trim_end_matches('.').to_owned()
                } else {
                    text
                }
            };
            let mut text = text_at(power);
            let whole = text.trim_start_matches('-').split('.').next().unwrap_or_default();
            if power < 4 && whole.len() > 3 {
                power += 1;
                text = text_at(power);
            }
            format!("{text}{}", UNITS[power as usize])
        }
        Some("duration") => {
            let unit = if format["unit"] == "milliseconds" { "ms" } else { "s" };
            let text = exact.unwrap_or_else(|| format!("{:.1}", float.unwrap_or_default()));
            format!("{text} {unit}")
        }
        _ => {
            let text = exact.unwrap_or_else(|| format!("{:.prec$}", float.unwrap_or_default(), prec = decimals(2)));
            match format["unit"].as_str() {
                Some(unit) => format!("{text} {unit}"),
                None => text,
            }
        }
    }
}

/// `exact` (digits) or `float` divided by `divisor`, rounded half away from zero to `places`
/// fraction digits: exact for digits, as the server's `data::plain` (`bytes`, `compact`).
fn scaled_down(exact: Option<&str>, float: Option<f64>, divisor: i128, places: u32) -> String {
    let exact_text = exact.and_then(|digits| {
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let scale = u32::try_from(fraction.len()).ok()?;
        let digits: i128 = format!("{whole}{fraction}").parse().ok()?;
        let numerator = digits.checked_mul(10_i128.checked_pow(places)?)?;
        let denominator = divisor.checked_mul(10_i128.checked_pow(scale)?)?;
        let (quotient, remainder) = (numerator.abs() / denominator, numerator.abs() % denominator);
        let rounded = if remainder.checked_mul(2)? >= denominator {
            quotient + 1
        } else {
            quotient
        };
        let text = format!("{rounded:0>width$}", width = places as usize + 1);
        let (head, tail) = text.split_at(text.len() - places as usize);
        let sign = if numerator < 0 && rounded != 0 { "-" } else { "" };
        Some(if places == 0 {
            format!("{sign}{head}")
        } else {
            format!("{sign}{head}.{tail}")
        })
    });
    exact_text.unwrap_or_else(|| {
        let value = float
            .or_else(|| exact.and_then(|digits| digits.parse().ok()))
            .unwrap_or_default();
        #[expect(clippy::cast_precision_loss, reason = "a float value is already rounded")]
        let divisor = divisor as f64;
        format!("{:.prec$}", value / divisor, prec = places as usize)
    })
}

fn new_table() -> Table {
    let mut table = Table::new();
    table
        .load_style(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic);
    table
}

/// A relation's label from the response's `labels` map in place of its id, else the plain cell.
fn labelled(response: &Value, column: &str, value: &Value) -> String {
    let id = match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    };
    id.and_then(|id| response.get("labels")?.get(column)?.get(&id).map(cell))
        .unwrap_or_else(|| cell(value))
}

pub(crate) fn cell(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(text) => text.clone(),
        Value::Object(object) if is_file_value(object) => file_cell(object),
        other => other.to_string(),
    }
}

// Files on the command line.

/// A file field's read value: `name`, `type` and `version` strings and a `size`.
fn is_file_value(object: &Map<String, Value>) -> bool {
    ["name", "type", "version"]
        .iter()
        .all(|key| object.get(*key).is_some_and(Value::is_string))
        && object.get("size").is_some_and(|size| size.is_u64() || size.is_null())
}

/// `name (size, type)`; the version and any `url` stay in `--json`.
fn file_cell(object: &Map<String, Value>) -> String {
    let size = object["size"]
        .as_u64()
        .map_or_else(|| "size unknown".to_owned(), |size| format!("{size} bytes"));
    format!(
        "{} ({size}, {})",
        object["name"].as_str().unwrap_or_default(),
        object["type"].as_str().unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scatter prints up to 20 points with their labels, then how many more there are.
    #[test]
    fn a_scatter_prints_its_first_points() {
        let mut points: Vec<Value> = (0..21).map(|x| json!({ "x": x, "y": 2 })).collect();
        points[0] = json!({ "x": 0, "y": 2, "label": "Blue mug" });
        let item = json!({
            "id": "spread", "kind": "widget", "title": "Price × margin",
            "data": {
                "kind": "chart", "chart": "scatter", "x": { "type": "number" },
                "format": { "type": "number" }, "categories": [],
                "series": [{ "key": "s1", "label": "Mugs", "values": [], "points": points }],
            },
        });
        let text = render_item(&item);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Price × margin");
        assert_eq!(lines[1], "Blue mug: (0, 2)");
        assert_eq!(lines[2], "Mugs: (1, 2)");
        assert_eq!(lines.last(), Some(&"… and 1 more"), "{text}");
        assert_eq!(lines.len(), 22, "{text}");
    }

    /// A page with a cursor for the next one says how to ask for it.
    #[test]
    fn a_list_footer_names_the_next_cursor() {
        let page = json!({
            "data": [{ "id": 1, "title": "Hello" }],
            "page": 2, "per_page": 1, "total": null, "has_more": true, "next_cursor": "AbC-_9",
        });
        let text = render(&page);
        assert!(text.ends_with("\n1 (page 2, more)\nnext: --cursor AbC-_9"), "{text}");
        let last = json!({ "data": [{ "id": 1 }], "page": 3, "per_page": 1, "total": null, "has_more": false });
        assert!(!render(&last).contains("--cursor"));
    }

    /// An average trend's total prints as its average.
    #[test]
    fn an_average_total_prints_as_avg() {
        let chart = |kind: Value| {
            json!({
                "id": "basket", "kind": "metric", "title": "Basket size",
                "data": {
                    "kind": "chart", "chart": "area", "x": { "type": "category" },
                    "format": { "type": "number" }, "categories": ["a"],
                    "series": [{ "key": "s1", "label": "Basket", "values": [2] }],
                    "total": 2.5, "total_kind": kind,
                },
            })
        };
        let text = render_item(&chart(json!("average")));
        assert!(text.ends_with("\navg 2.50"), "{text}");
        let text = render_item(&chart(Value::Null));
        assert!(text.ends_with("\ntotal 2.50"), "{text}");
    }

    // A period prints with its panel clock, and a chart's totals as a column.
    #[test]
    fn items_print_their_period_zone_and_chart_totals() {
        let item = json!({
            "id": "status_days", "kind": "widget", "title": "Status by day", "range": "7d",
            "period": { "start": "2026-03-04", "end": "2026-03-05", "timezone": "Europe/Amsterdam" },
            "computed_at": "2026-03-10T12:00:00Z",
            "data": {
                "kind": "chart", "chart": "bar", "stacked": true, "total_line": true,
                "format": { "type": "number", "decimals": 0 },
                "categories": ["2026-03-04", "2026-03-05"],
                "series": [{ "label": "Paid", "values": [2, 3] }],
                "totals": [5, null],
            },
        });
        let text = render_item(&item);
        let first = text.lines().next().unwrap_or_default();
        assert_eq!(
            first, "Status by day (7d, 2026-03-04..2026-03-05 Europe/Amsterdam)",
            "{text}"
        );
        assert!(text.contains("Total"), "{text}");
        let rows: Vec<Vec<&str>> = text
            .lines()
            .filter(|line| line.contains("2026-03-0"))
            .skip(1)
            .map(|line| {
                line.split_whitespace()
                    .filter(|cell| !cell.chars().all(|c| "│┆|".contains(c)))
                    .collect()
            })
            .collect();
        assert_eq!(
            rows,
            [vec!["2026-03-04", "2", "5"], vec!["2026-03-05", "3", "—"]],
            "{text}"
        );
        let bare = json!({ "title": "Today", "range": null, "period": {
            "start": "2026-03-10", "end": "2026-03-10", "timezone": "Asia/Tokyo" },
            "data": { "kind": "value", "value": 3, "format": { "type": "number" } } });
        assert_eq!(render_item(&bare), "Today (2026-03-10..2026-03-10 Asia/Tokyo)  3");
    }

    #[test]
    fn group_lines_show_an_enums_option_titles() {
        let fields = vec![json!({
            "type": "string",
            "oneOf": [{ "const": "new", "title": "New" }, { "const": "shipped", "title": "Shipped" }],
            "x-admin": { "name": "status", "kind": "enum" },
        })];
        let page = json!({
            "data": [{ "status": "shipped" }, { "status": "new" }],
            "page": 1, "per_page": 25, "total": 2, "has_more": false,
            "groups": { "by": "status", "unit": null, "descending": false, "items": [
                { "key": "shipped", "from": 0, "len": 1, "count": 1 },
                { "key": "new", "from": 1, "len": 1, "count": 1 },
            ] },
        });
        let out = render(&relabel(page, &fields));
        assert!(
            out.contains("── Shipped · 1 ──") && out.contains("── New · 1 ──"),
            "{out}"
        );
        assert!(!out.contains("shipped") && !out.contains("── new"), "{out}");
    }

    /// A field's display element is the SPA's: a list or record prints the same with and without it.
    #[test]
    fn a_display_element_changes_no_output() {
        let fields = |display: bool| {
            let mut status = json!({
                "type": "string",
                "oneOf": [{ "const": "new", "title": "New" }, { "const": "shipped", "title": "Shipped" }],
                "x-admin": { "name": "status", "kind": "enum" },
            });
            let mut progress = json!({ "x-admin": { "name": "progress", "kind": "raw_json", "computed": true } });
            if display {
                status["x-admin"]["display_element"] = json!({ "tag": "shop-status" });
                progress["x-admin"]["display_element"] =
                    json!({ "tag": "shop-progress", "min_width": 11.0, "grow": 2.0 });
            }
            vec![status, progress]
        };
        let page = json!({
            "data": [
                { "id": 1, "status": "shipped", "progress": { "stage": "shipped", "tracking": "1Z99" } },
                { "id": 2, "status": "new", "progress": null },
            ],
            "page": 1, "per_page": 25, "total": 2, "has_more": false,
        });
        let record = json!({ "data": { "id": 1, "status": "shipped", "progress": { "stage": "shipped" } } });
        for response in [page, record] {
            let printed = |display: bool| {
                let fields = fields(display);
                let mut response = response.clone();
                label_record_links(
                    &mut response,
                    &json!({ "slug": "orders", "id_field": "id", "fields": fields }),
                );
                let relabelled = relabel(response, &fields);
                (render(&relabelled), relabelled)
            };
            let (with, with_json) = printed(true);
            let (without, without_json) = printed(false);
            assert_eq!(with_json, without_json);
            assert_eq!(with, without);
            assert!(with.contains("Shipped") && !with.contains("shop-"), "{with}");
        }
    }

    // Only `tags` and `multi_select` cells join, with option titles.
    #[test]
    fn tags_and_multi_select_cells_join_and_other_arrays_stay() {
        let fields = vec![
            json!({ "type": "array", "items": { "type": "string" }, "x-admin": { "name": "labels", "kind": "tags" } }),
            json!({
                "type": "array",
                "items": { "oneOf": [{ "const": "web", "title": "Web shop" }, { "const": "marketplace", "title": "Marketplace" }] },
                "x-admin": { "name": "channels", "kind": "multi_select" },
            }),
            json!({ "x-admin": { "name": "tags", "kind": "many" } }),
            json!({ "x-admin": { "name": "specs", "kind": "raw_json" } }),
            json!({ "x-admin": { "name": "sizes", "kind": "raw_json" } }),
        ];
        let page = json!({ "data": [{
            "labels": ["a", "b"],
            "channels": ["web", "marketplace"],
            "tags": [1, 2],
            "specs": [],
            "sizes": [1, 2],
        }] });
        let row = &relabel(page, &fields)["data"][0];
        assert_eq!(row["labels"], "a, b");
        assert_eq!(row["channels"], "Web shop, Marketplace");
        assert_eq!(row["tags"], json!([1, 2]));
        assert_eq!(row["specs"], json!([]));
        assert_eq!(row["sizes"], json!([1, 2]));
    }

    // Nested problems print by path in place of their field's summary,
    // and a condition's message prints on its field.
    #[test]
    fn nested_problems_print_by_path_in_place_of_their_summary() {
        let failure = Failure::from(ApiError {
            status: 422,
            message: "The given data was invalid.".to_owned(),
            body: json!({ "error": {
                "code": "validation_failed",
                "message": "The given data was invalid.",
                "fields": {
                    "variants": ["1 problem in this field."],
                    "attributes": ["1 problem in this field."],
                    "gift_message": ["Only used when Gift is Yes."],
                },
                "paths": [
                    { "field": "variants", "path": [3, "sku"], "message": "Too long: at most 64 characters." },
                    { "field": "attributes", "path": ["a.b"], "message": "Too long: at most 200 characters." },
                ],
            } }),
        });
        assert_eq!(
            failure.message,
            "The given data was invalid. (422)\n  gift_message: Only used when Gift is Yes.\n  \
             variants[3].sku: Too long: at most 64 characters.\n  attributes[\"a.b\"]: Too long: at most 200 \
             characters."
        );
    }

    // A field with nested problems keeps its own messages (a cap, uniqueness);
    // only the generated "N problem(s) in this field." summary gives way to the paths.
    #[test]
    fn a_nested_field_keeps_its_own_messages() {
        let failure = Failure::from(ApiError {
            status: 422,
            message: "The given data was invalid.".to_owned(),
            body: json!({ "error": {
                "code": "validation_failed",
                "message": "The given data was invalid.",
                // In key order, as the kernel's `BTreeMap` sends them (and whether or not the
                // workspace's `preserve_order` reaches this crate).
                "fields": {
                    "tags": ["Each item must be unique.", "1 problem in this field."],
                    "variants": ["Too many items: at most 20.", "1 problem in this field."],
                },
                "paths": [
                    { "field": "variants", "path": [3, "sku"], "message": "Too long: at most 64 characters." },
                    { "field": "tags", "path": [1], "message": "Too short: at least 1 character." },
                ],
            } }),
        });
        assert_eq!(
            failure.message,
            "The given data was invalid. (422)\n  tags: Each item must be unique.\n  variants: Too many items: at \
             most 20.\n  variants[3].sku: Too long: at most 64 characters.\n  tags[1]: Too short: at least 1 \
             character."
        );
    }

    #[test]
    fn nested_paths_print_like_code() {
        assert_eq!(
            path_text(&json!({ "field": "variants", "path": [3, "sku"] })),
            "variants[3].sku"
        );
        assert_eq!(
            path_text(&json!({ "field": "attributes", "path": ["a.b"] })),
            "attributes[\"a.b\"]"
        );
    }

    #[test]
    fn a_relation_dry_run_reads_as_lines() {
        let reply = json!({
            "status": "dry_run",
            "approval": { "by": ["admin"], "ttl_seconds": 3600 },
            "changes": [{ "id": "7", "relations": { "categories": {
                "attach": [{ "id": 3, "title": "Mugs" }, { "id": 9 }],
                "detach": [],
                "unchanged": 1
            } } }]
        });
        assert_eq!(
            relation_dry_text(&reply, "categories").as_deref(),
            Some("Would attach: Mugs (3), 9\nWould detach: none\nUnchanged: 1\nApproval: needed (admin)")
        );
        let none = json!({ "status": "dry_run", "approval": null, "changes": [{ "id": "7", "relations": {
            "categories": { "attach": [], "detach": [{ "id": "a", "title": "Cups" }], "unchanged": 0 }
        } }] });
        assert_eq!(
            relation_dry_text(&none, "categories").as_deref(),
            Some("Would attach: none\nWould detach: Cups (a)\nUnchanged: 0\nApproval: none")
        );
        assert_eq!(relation_dry_text(&json!({ "status": "dry_run" }), "categories"), None);
    }

    #[test]
    fn relation_keys_go_out_as_the_literal_strings() {
        assert_eq!(
            relation_ids(&["3".into(), "x".into(), "-2".into(), "001".into()]),
            json!(["3", "x", "-2", "001"])
        );
    }

    #[test]
    fn since_takes_a_whole_number_and_a_unit() {
        assert!(since_to_from("30m").is_ok());
        assert!(since_to_from("7d").is_ok());
        for bad in [
            "",
            "m",
            "-5m",
            "+5m",
            "5",
            "5w",
            "5é",
            "é",
            "1.5h",
            "99999999999999999d",
        ] {
            let error = since_to_from(bad).expect_err(bad);
            assert!(error.contains("`--since` takes"), "{bad}: {error}");
        }
    }

    #[test]
    fn an_open_link_prints_its_address() {
        let outcome = json!({ "status": "completed", "open": { "href": "/admin/resources/orders/records/7", "external": false } });
        assert!(
            render(&outcome).contains("/admin/resources/orders/records/7"),
            "{}",
            render(&outcome)
        );
        assert!(!render(&outcome).contains("external"), "{}", render(&outcome));
    }

    #[test]
    fn a_record_with_links_ends_with_a_links_block() {
        let record = json!({
            "data": { "id": 7, "number": "A-7", "customer_id": 3 },
            "labels": {},
            "version": "3f2a",
            "links": { "7": {
                "number": { "href": "https://shop.example.com/orders/A-7", "external": true, "spa": null },
                "customer_id": { "href": "/admin/resources/customers/records/3", "external": false, "spa": "/resources/customers/records/3" }
            } }
        });
        let out = render(&record);
        let block = out.split_once("\nLinks\n").map(|(_, block)| block).unwrap_or_default();
        assert!(
            block.contains("number  https://shop.example.com/orders/A-7 (external)"),
            "{out}"
        );
        assert!(
            block.contains("customer_id  /admin/resources/customers/records/3")
                && !block.contains("customers/records/3 (external)"),
            "{out}"
        );
        assert!(out.contains("version 3f2a"), "{out}");
        for empty in [
            json!({ "data": { "id": 7 }, "links": {} }),
            json!({ "data": { "id": 7 }, "links": { "7": {} } }),
            json!({ "data": { "id": 7 } }),
        ] {
            assert!(!render(&empty).contains("Links"), "{}", render(&empty));
        }
    }

    /// The Links block lists `@name` record links with their manifest labels.
    #[test]
    fn record_links_print_with_their_labels() {
        let mut record = json!({
            "data": { "id": 7, "sku": "MUG-1" },
            "version": "3f2a",
            "links": { "7": {
                "@view_in_shop": { "href": "https://shop.example.com/p/MUG-1", "external": true, "spa": null },
                "@team": { "href": "/admin/resources/gadgets?filter[team][eq]=ops", "external": false, "spa": "/resources/gadgets?filter[team][eq]=ops" },
                "@unlisted": { "href": "https://elsewhere.example.com", "external": true, "spa": null }
            } }
        });
        let resource = json!({
            "slug": "gadgets",
            "record_links": [
                { "name": "view_in_shop", "label": "View in shop", "placement": ["row", "detail"], "primary": true },
                { "name": "team", "label": "Team gadgets", "placement": ["detail"], "primary": false }
            ]
        });
        label_record_links(&mut record, &resource);
        let out = render(&record);
        let block = out.split_once("\nLinks\n").map(|(_, block)| block).unwrap_or_default();
        assert!(
            block.contains("@view_in_shop (View in shop)  https://shop.example.com/p/MUG-1 (external)"),
            "{out}"
        );
        assert!(
            block.contains("@team (Team gadgets)  /admin/resources/gadgets?filter[team][eq]=ops"),
            "{out}"
        );
        // A link the manifest doesn't label prints by its name alone.
        assert!(
            block.contains("@unlisted  https://elsewhere.example.com (external)"),
            "{out}"
        );
    }

    /// A table's totals print as its last row, after a rule; a link as its label
    /// and target.
    #[test]
    fn a_table_prints_its_totals_last_and_links_with_their_target() {
        let record = json!({
            "data": { "id": 7 },
            "widgets": [{
                "id": "orders", "kind": "widget", "title": "Orders", "range": null, "ranges": [],
                "data": { "kind": "table", "columns": [
                    { "key": "day", "label": "Day", "cell": { "type": "text" } },
                    { "key": "site", "label": "Site", "cell": { "type": "link" } },
                    { "key": "amount", "label": "Amount", "cell": { "type": "number", "format": { "type": "number" } } }
                ], "rows": [
                    ["Mon", { "label": "Docs", "href": "https://example.com/docs" }, 3],
                    ["Tue", null, 4]
                ], "totals": [null, null, 7] }
            }]
        });
        let out = render(&record);
        assert!(out.contains("Docs (https://example.com/docs)"), "{out}");
        let total = out.find("Total").expect("a totals row");
        assert!(out.find("Tue").is_some_and(|tue| tue < total), "{out}");
        let rule = out[..total]
            .lines()
            .rev()
            .find(|line| line.contains('─'))
            .unwrap_or_default();
        assert!(
            out[..total]
                .lines()
                .rev()
                .nth(1)
                .is_some_and(|line| line.contains("│ ───")),
            "the row right before the totals is the rule ({rule}): {out}"
        );
        assert!(out[total..].contains('7'), "{out}");
    }

    /// A code entry prints below the table, line by line.
    #[test]
    fn a_code_entry_prints_as_a_block() {
        let record = json!({
            "data": { "id": 7 },
            "widgets": [{
                "id": "build", "kind": "widget", "title": "Build", "range": null, "ranges": [],
                "data": { "kind": "key_value", "entries": [
                    { "label": "Version", "value": "1.2", "format": null, "tone": null },
                    { "label": "Config", "value": "[server]\nport = 8080", "format": null, "tone": null, "code": true }
                ] }
            }]
        });
        let out = render(&record);
        assert!(out.contains("Config:\n[server]\nport = 8080\n"), "{out}");
        assert!(out.contains("Version"), "{out}");
    }

    /// `get --widgets` ends with a Widgets block of the record's cards.
    #[test]
    fn a_record_with_widgets_ends_with_a_widgets_block() {
        let record = json!({
            "data": { "id": 7, "name": "Mug" },
            "version": "3f2a",
            "widgets": [{
                "id": "stock", "kind": "widget", "title": "Stock status", "range": "30d", "ranges": ["30d"],
                "data": { "kind": "key_value", "entries": [{ "label": "In stock", "value": 7, "format": null, "tone": null }] }
            }]
        });
        let out = render(&record);
        let block = out
            .split_once("\nWidgets\n")
            .map(|(_, block)| block)
            .unwrap_or_default();
        assert!(
            block.contains("Stock status (30d)") && block.contains("In stock"),
            "{out}"
        );
        let none = render(&json!({ "data": { "id": 7 }, "widgets": [] }));
        assert!(none.ends_with("\nWidgets\n(none you may see)"), "{none}");
        assert!(!render(&json!({ "data": { "id": 7 } })).contains("Widgets"));
    }

    #[test]
    fn a_record_table_ends_with_its_version() {
        let record = json!({ "data": { "id": 1, "title": "Hello" }, "labels": {}, "version": "3f2a" });
        assert!(render(&record).ends_with("\nversion 3f2a"), "{}", render(&record));
        assert!(!render(&json!({ "data": { "id": 1 } })).contains("version"));
    }

    #[test]
    fn inline_rows_print_as_one_line_each() {
        let record = json!({
            "data": { "id": 1 },
            "version": "3f2a",
            "inline": {
                "lines": { "rows": [{ "id": 1 }, { "id": 2 }, { "id": 3 }], "version": "a" },
                "notes": { "rows": [{ "id": 4 }], "version": "b", "locked": true },
            },
        });
        let out = render(&record);
        assert!(out.contains("lines") && out.contains("3 rows"), "{out}");
        assert!(out.contains("1 row (locked)"), "{out}");
    }

    #[test]
    fn pages_render_as_tables_with_a_total() {
        let page =
            json!({ "data": [{ "id": 1, "title": "Hello" }, { "id": 2, "title": null }], "page": 1, "total": 2 });
        let out = render(&page);
        assert!(
            out.contains("id") && out.contains("title") && out.contains("Hello") && out.contains('—'),
            "{out}"
        );
        assert!(out.contains("2 of 2 (page 1)"));
        let record = render(&json!({ "data": { "id": 7, "status": "draft" } }));
        assert!(record.contains("status") && record.contains("draft"), "{record}");
        let labelled = render(&json!({
            "data": [{ "id": 1, "author_id": 3 }],
            "labels": { "author_id": { "3": "Jane Doe" } },
            "page": 1,
            "total": 1
        }));
        assert!(labelled.contains("Jane Doe"), "{labelled}");
    }

    #[test]
    fn approval_tables_leave_out_the_presentation_fields() {
        let row = json!({ "id": "a1", "status": "pending", "diff_preview": { "targets": [], "changes_hidden": 2 },
            "provenance": { "surface": "mcp" }, "decision": { "can_decide": true },
            "decided_by_id": null, "decision_kind": null, "target_ids_truncated": true,
            "target_query_hidden": false, "run": { "id": "r9", "status": "running", "progress": null } });
        let out = render(&without_presentation(json!({ "data": [row.clone()], "actors": {} })));
        assert!(out.contains("diff_preview") && out.contains("status"), "{out}");
        assert!(out.contains("r9 (running)"), "the run sidecar reads id (status): {out}");
        for key in [
            "provenance",
            "decision",
            "decided_by_id",
            "decision_kind",
            "changes_hidden",
            "target_ids_truncated",
            "target_query_hidden",
            "progress",
        ] {
            assert!(!out.contains(key), "{key}: {out}");
        }
        let one = render(&without_presentation(json!({ "data": row })));
        assert!(!one.contains("provenance") && one.contains("diff_preview"), "{one}");
        // Whoever approves here is told that a record isn't as it was, and only then.
        let changed = json!([{ "id": "7", "fields": ["title", "status"] }, { "id": "9", "fields": ["title"] }]);
        for (changed, expected) in [(changed, true), (json!([]), false), (Value::Null, false)] {
            let row = json!({ "id": "a1", "status": "pending", "changed_since": changed });
            let one = render(&without_presentation(json!({ "data": row })));
            assert_eq!(one.contains("changed_since"), expected, "{one}");
            assert_eq!(one.contains("7: title, status; 9: title"), expected, "{one}");
        }
    }

    #[test]
    fn capped_totals_read_as_at_least() {
        let page = json!({ "data": [{ "id": 1 }], "page": 1, "total": 10000, "total_exact": false, "has_more": true });
        assert!(
            render(&page).ends_with("1 of 10,000+ (page 1, more)"),
            "{}",
            render(&page)
        );
        let uncounted = json!({ "data": [{ "id": 1 }], "page": 2, "total": null, "has_more": false });
        assert!(render(&uncounted).ends_with("1 (page 2)"), "{}", render(&uncounted));
    }

    #[test]
    fn filters_map_to_the_api_query_syntax() {
        assert_eq!(filter_key("status"), "filter[status]");
        assert_eq!(filter_key("status[ne]"), "filter[status][ne]");
        // A many field's `has` / `has_none` keys travel in the list encoding.
        assert_eq!(
            filter_query(&["tags[has]=3,7".to_owned()]),
            Ok(vec![("filter[tags][has]".to_owned(), "3,7".to_owned())])
        );
    }

    #[test]
    fn numbers_format_exactly_in_major_units() {
        let euros = json!({ "type": "currency", "code": "EUR", "minor_units": true });
        let yen = json!({ "type": "currency", "code": "JPY", "minor_units": true });
        assert_eq!(
            formatted(&json!(1500.4), &yen),
            "1500 JPY",
            "an average in yen has no decimals"
        );
        let dinar = json!({ "type": "currency", "code": "KWD", "minor_units": false });
        assert_eq!(formatted(&json!(1.5), &dinar), "1.500 KWD");
        assert_eq!(
            formatted(&json!(9_007_199_254_740_993_i64), &euros),
            "90071992547409.93 EUR"
        );
        assert_eq!(
            formatted(&json!("123456789012345678901234567890"), &euros),
            "1234567890123456789012345678.90 EUR"
        );
        assert_eq!(formatted(&json!(-5), &euros), "-0.05 EUR");
        assert_eq!(
            formatted(&json!("0.255"), &json!({ "type": "percent", "decimals": null })),
            "25.5 %"
        );
        assert_eq!(
            formatted(&json!(12), &json!({ "type": "number", "decimals": 0, "unit": "kg" })),
            "12 kg"
        );
        assert_eq!(
            formatted(&json!(1.5), &json!({ "type": "number", "decimals": 1, "unit": null })),
            "1.5"
        );
        assert_eq!(formatted(&Value::Null, &euros), "—");
    }

    #[test]
    fn items_render_as_cards() {
        let euros = json!({ "type": "currency", "code": "EUR", "minor_units": true });
        let value = json!({ "data": [
            { "id": "metric:orders:revenue", "kind": "metric", "title": "Revenue", "range": "30d", "ranges": ["30d"], "computed_at": "2026-12-03T10:00:00Z",
              "data": { "kind": "value", "value": 123_456, "format": euros, "compare": { "label": "vs previous 30 days", "change": 12.34 } } },
            { "id": "goal", "kind": "widget", "title": "Goal", "range": null, "ranges": [], "computed_at": "2026-12-03T10:00:00Z",
              "data": { "kind": "progress", "value": 75, "target": 150, "format": { "type": "number", "decimals": 0, "unit": null } } },
            { "id": "slow", "kind": "widget", "title": "Slow report", "range": null, "ranges": [], "computed_at": "2026-12-03T10:00:00Z",
              "error": { "code": "internal_error", "message": "Server error.", "trace_id": "t-1" } },
            { "id": "chart", "kind": "widget", "title": "By status", "range": null, "ranges": [], "computed_at": "2026-12-03T10:00:00Z",
              "data": { "kind": "chart", "categories": ["Paid", "Refunded"], "format": euros, "total": 300,
                        "series": [{ "label": "Revenue", "values": [100, 200] }] } }
        ] });
        let text = render(&value);
        assert!(
            text.contains("Revenue (30d)  1234.56 EUR  +12.3 % vs previous 30 days"),
            "{text}"
        );
        assert!(text.contains("Goal  75 / 150  (50 %)"), "{text}");
        assert!(
            text.contains("Slow report  error: Server error.  (trace t-1)"),
            "{text}"
        );
        assert!(
            text.contains("Refunded") && text.contains("2.00 EUR") && text.contains("total 3.00 EUR"),
            "{text}"
        );
        let one = json!({ "data": value["data"][0] });
        assert!(render(&one).starts_with("Revenue (30d)"));
    }

    #[test]
    fn an_action_view_and_a_run_result_view_render_as_cards() {
        let view = json!({
            "data": { "kind": "table", "columns": [
                { "label": "Product", "cell": { "type": "record", "resource": "products" } },
                { "label": "Price", "cell": { "type": "number", "format": { "type": "number", "decimals": 0, "unit": "kg" } } },
            ], "rows": [[7, 12]] },
            "records": { "products": { "7": { "title": "Blue mug", "link": true } } },
        });
        let outcome = json!({ "status": "completed", "message": "Checked.", "view": view });
        let text = render_as(&outcome, Cards::Outcome);
        assert!(!text.contains("\"kind\""), "the view is not a JSON cell: {text}");
        assert!(
            text.contains("Checked.") && text.contains("Blue mug") && text.contains("12 kg"),
            "{text}"
        );

        let run = json!({ "data": { "id": "r1", "status": "succeeded",
            "result": { "message": "Rescraped 3 of 3 products.", "view": view } } });
        let text = render_as(&run, Cards::Run);
        assert!(
            !text.contains("\"kind\""),
            "the result's view is not a JSON cell: {text}"
        );
        assert!(
            text.contains("Rescraped 3 of 3 products.") && text.contains("Blue mug"),
            "{text}"
        );
        let followed = render_as(&run["data"], Cards::Run);
        assert!(
            !followed.contains("\"kind\"") && followed.contains("Blue mug"),
            "{followed}"
        );
    }

    #[test]
    fn a_records_view_field_renders_as_a_cell() {
        let record = json!({ "data": { "id": 7, "view": { "kind": "grid", "rows": 2 },
            "result": { "view": { "kind": "list" } } } });
        let text = render(&record);
        assert!(
            text.contains(r#"{"kind":"grid","rows":2}"#),
            "a record's `view` column is a cell: {text}"
        );
        assert!(
            text.contains(r#"{"view":{"kind":"list"}}"#),
            "a record's `result` column keeps its `view`: {text}"
        );
    }

    #[test]
    fn an_action_results_own_view_is_not_stripped() {
        let outcome = json!({ "status": "completed", "message": "Saved.",
            "result": { "view": { "chosen": "grid" } }, "view": null });
        let text = render_as(&outcome, Cards::Outcome);
        assert!(
            text.contains(r#"{"view":{"chosen":"grid"}}"#),
            "the action's own data keeps its `view`: {text}"
        );
    }

    // `get` prints a file value as `name (size, type)`.
    #[test]
    fn a_file_value_prints_its_name_size_and_type() {
        let record = json!({ "data": { "id": 1, "image": { "name": "Mug.png", "type": "image/png", "size": 1536,
            "version": "0123456789abcdef", "url": "https://cdn.test/x.png" },
            "manual": { "name": "Manual.bin", "type": "application/octet-stream", "size": null,
            "version": "fedcba9876543210" } } });
        let text = render(&record);
        assert!(text.contains("Mug.png (1536 bytes, image/png)"), "{text}");
        assert!(
            text.contains("Manual.bin (size unknown, application/octet-stream)"),
            "{text}"
        );
        assert!(!text.contains("0123456789abcdef"), "{text}");
    }

    // A server name becomes one safe component of the destination's directory.
    #[test]
    fn a_server_file_name_is_sanitized() {
        let name = |header: &str| download_name(Some(header));
        assert_eq!(name(r#"attachment; filename="Mug.png""#), "Mug.png");
        assert_eq!(
            name(r#"attachment; filename="_.png"; filename*=UTF-8''%D0%9C%D1%8B.png"#),
            "Мы.png"
        );
        assert_eq!(name("attachment; filename*=UTF-8''..%2F..%2Fevil.png"), "evil.png");
        assert_eq!(name(r#"attachment; filename="..\\a\\b.txt""#), "b.txt");
        assert_eq!(name(r#"inline; filename="..""#), "download");
        assert_eq!(name(r#"attachment; filename=".hidden""#), "hidden");
        assert_eq!(name("attachment; filename*=UTF-8''a%00b%0A.txt"), "ab.txt");
        assert_eq!(download_name(None), "download");
    }

    #[test]
    fn an_action_that_skipped_targets_says_how_many_and_why() {
        let outcome = json!({ "status": "completed", "message": null, "outcomes": {
            "completed": 8, "failed": [], "not_attempted": [], "truncated": false,
            "rejected": [{ "id": "17", "reason_code": "refused", "reason": "Already published." }, { "id": 18, "reason_code": "out_of_scope", "reason": null }] } });
        let text = render_as(&outcome, Cards::Outcome);
        assert!(
            text.contains("8 done, 2 skipped: #17 Already published.; #18 out_of_scope"),
            "{text}"
        );
        let none = json!({ "status": "completed", "outcomes": { "completed": 3, "rejected": [], "failed": [], "not_attempted": [], "truncated": false } });
        assert!(render_as(&none, Cards::Outcome).contains("3 done"));
    }

    #[test]
    fn a_grouped_page_prints_tones_group_lines_and_totals() {
        // Each row's keys in sorted order: the columns follow the first row's keys, and the
        // workspace build keeps insertion order (serde_json's `preserve_order`) where this crate
        // alone sorts them.
        let page = json!({
            "data": [
                { "customer_id": 7, "id": 1, "title": "Anvil" },
                { "customer_id": 7, "id": 2, "title": "Bolt" },
                { "customer_id": null, "id": 3, "title": "Cog" },
            ],
            "page": 1, "per_page": 25, "total": 3, "has_more": false,
            "labels": { "customer_id": { "7": "Ann" } },
            "tones": { "2": { "tone": "warning", "label": "Overdue" } },
            "groups": {
                "by": "customer_id", "unit": null, "descending": false,
                "items": [
                    { "key": 7, "from": 0, "len": 2, "count": 1234 },
                    { "key": null, "from": 2, "len": 1, "count": null },
                ],
            },
            "summaries": { "total": { "op": "sum", "value": "12.50" } },
        });
        let out = render(&page);
        assert_eq!(
            out,
            "\
┌───────────────────┬────┬───────┬─────────┐
│ customer_id       ┆ id ┆ title ┆ Tone    │
╞═══════════════════╪════╪═══════╪═════════╡
│ ── Ann · 1,234 ── ┆    ┆       ┆         │
│ Ann               ┆ 1  ┆ Anvil ┆         │
│ Ann               ┆ 2  ┆ Bolt  ┆ Overdue │
│ ── Empty ──       ┆    ┆       ┆         │
│ —                 ┆ 3  ┆ Cog   ┆         │
└───────────────────┴────┴───────┴─────────┘
3 of 3 (page 1)
Sum total  12.50"
        );
        // Totals that weren't computed say why.
        let mut inexact = page;
        inexact["summaries"] = json!({});
        assert!(render(&inexact).ends_with("\nTotals: not computed (the total isn't exact)"));
    }

    #[test]
    fn a_refusal_lists_each_skipped_target_and_what_changed() {
        let refused = Failure::from(crate::client::ApiError {
            status: 403,
            message: "Ship can't run on any of these records.".into(),
            body: json!({ "error": { "code": "nothing_runnable", "rejected": [
                { "id": "17", "reason_code": "refused", "reason": "Already shipped." },
                { "id": 18, "reason_code": "out_of_scope", "reason": null }] } }),
        });
        assert_eq!(
            refused.message,
            "Ship can't run on any of these records. (403)\n  #17: Already shipped.\n  #18: out_of_scope"
        );
        let stale = Failure::from(crate::client::ApiError {
            status: 409,
            message: "These records changed since you read them.".into(),
            body: json!({ "error": { "code": "stale_context", "stale": ["17", 19] } }),
        });
        assert_eq!(
            stale.message,
            "These records changed since you read them. (409)\n  changed since read: #17, #19"
        );
    }
}
