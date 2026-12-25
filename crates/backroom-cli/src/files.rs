//! Files on the command line: uploads, downloads and `--since`.

use super::*;

/// `body` with each `--file FIELD=PATH` uploaded and set to `{ "upload": token }`. Every flag is
/// checked (its form, its file, a field not already in `body`) before the first upload.
pub(crate) fn with_files(client: &Client, resource: &str, body: Value, files: &[String]) -> Result<Value, Failure> {
    let (mut body, pairs) = file_pairs(body, files)?;
    for (field, path) in pairs {
        let receipt = client.upload(resource, field, path)?;
        let upload = receipt["upload"]
            .as_str()
            .ok_or_else(|| "the server's reply has no upload token".to_owned())?;
        body[field] = json!({ "upload": upload });
    }
    Ok(body)
}

/// A dry run's `--file`s, checked and not uploaded: `would upload <name>` for each.
pub(crate) fn files_unsent(body: Value, files: &[String]) -> Result<(Value, Vec<String>), Failure> {
    let (body, pairs) = file_pairs(body, files)?;
    let would = pairs
        .iter()
        .map(|(field, path)| {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            format!("would upload {name} ({field})")
        })
        .collect();
    Ok((body, would))
}

/// `--file` flags, each a field and its path.
type FilePairs<'a> = Vec<(&'a str, &'a Path)>;

/// The `--file FIELD=PATH` flags, checked: each field once and not in the body, each path a file.
fn file_pairs(body: Value, files: &[String]) -> Result<(Value, FilePairs<'_>), Failure> {
    let mut pairs: Vec<(&str, &Path)> = Vec::new();
    for flag in files {
        let Some((field, path)) = flag
            .split_once('=')
            .filter(|(field, path)| !field.is_empty() && !path.is_empty())
        else {
            return Err(format!("`--file` takes FIELD=PATH; got `{flag}`").into());
        };
        if body.get(field).is_some() || pairs.iter().any(|(seen, _)| *seen == field) {
            return Err(format!("`{field}` is given more than once").into());
        }
        let path = Path::new(path);
        if !path.is_file() {
            return Err(format!("can't read {}: not a file", path.display()).into());
        }
        pairs.push((field, path));
    }
    Ok((body, pairs))
}

/// The file name to write a download under: the server's `Content-Disposition` name
/// (`filename*` first), cut to its last path component, without control characters or leading
/// dots; `download` when nothing is left.
pub(crate) fn download_name(disposition: Option<&str>) -> String {
    let params = disposition.map(disposition_params).unwrap_or_default();
    let extended = params
        .iter()
        .find(|(name, _)| name == "filename*")
        .and_then(|(_, value)| extended_value(value));
    let plain = || {
        params
            .iter()
            .find(|(name, _)| name == "filename")
            .map(|(_, value)| value.clone())
    };
    let name = extended.or_else(plain).unwrap_or_default();
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim().trim_start_matches('.').trim();
    if clean.is_empty() {
        "download".to_owned()
    } else {
        clean.to_owned()
    }
}

/// A `Content-Disposition` header's parameters, names lowercased, quoted values unescaped.
fn disposition_params(header: &str) -> Vec<(String, String)> {
    let mut params = Vec::new();
    let mut chars = header.chars().peekable();
    // The disposition type.
    for c in chars.by_ref() {
        if c == ';' {
            break;
        }
    }
    loop {
        let mut name = String::new();
        while let Some(&c) = chars.peek() {
            if c == '=' || c == ';' {
                break;
            }
            name.push(c);
            chars.next();
        }
        match chars.next() {
            Some('=') => {}
            Some(_) => continue,
            None => break,
        }
        while chars.peek() == Some(&' ') {
            chars.next();
        }
        let mut value = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => value.extend(chars.next()),
                    '"' => break,
                    c => value.push(c),
                }
            }
            for c in chars.by_ref() {
                if c == ';' {
                    break;
                }
            }
        } else {
            for c in chars.by_ref() {
                if c == ';' {
                    break;
                }
                value.push(c);
            }
            value = value.trim().to_owned();
        }
        params.push((name.trim().to_ascii_lowercase(), value));
    }
    params
}

/// An RFC 8187 `UTF-8''…` value, percent-decoded; another charset is ignored.
fn extended_value(value: &str) -> Option<String> {
    let (charset, rest) = value.split_once('\'')?;
    let (_, encoded) = rest.split_once('\'')?;
    if !charset.eq_ignore_ascii_case("utf-8") {
        return None;
    }
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes
            .get(index + 1..index + 3)
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[index], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                index += 3;
            }
            (byte, _) => {
                out.push(byte);
                index += 1;
            }
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// `--since 24h` as an RFC 3339 `from`: minutes (`m`), hours (`h`), or days (`d`) ago.
pub(crate) fn since_to_from(since: &str) -> Result<String, String> {
    let invalid = || format!("`--since` takes a number and a unit, such as `30m`, `24h`, or `7d`; got `{since}`");
    // The unit is the last character, which need not be one byte long.
    let (split, unit) = since.char_indices().last().ok_or_else(invalid)?;
    let number = &since[..split];
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    let number: i64 = number.parse().map_err(|_| invalid())?;
    let unit_seconds = match unit {
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return Err(invalid()),
    };
    let seconds = number.checked_mul(unit_seconds).ok_or_else(invalid)?;
    let from = jiff::Timestamp::now()
        .checked_sub(jiff::SignedDuration::from_secs(seconds))
        .map_err(|error| error.to_string())?;
    Ok(from.to_string())
}
