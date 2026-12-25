use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};

use super::*;

fn counted(bytes: &[u8]) -> Counter {
    let mut counter = Counter::new(u64::MAX);
    counter.feed(bytes);
    counter
}

fn count(text: &str) -> u64 {
    counted(text.as_bytes()).count()
}

fn gives_up(text: &[u8]) -> bool {
    counted(text).passed()
}

#[test]
fn counts_every_value_once() {
    assert_eq!(count(""), 0);
    assert_eq!(count("0"), 1);
    assert_eq!(count("[]"), 1);
    assert_eq!(count("{}"), 1);
    assert_eq!(count("[1,2,3]"), 4);
    // Repeated members count each time; keys never.
    assert_eq!(count(r#"{"a":1,"a":2}"#), 3);
    assert_eq!(count(r#"{"aaaa":{"bbbb":{}}}"#), 3);
    // Punctuation inside strings is the string's.
    assert_eq!(count(r#"{"[{,:":"],}\"{"}"#), 2);
    assert_eq!(
        count(r#"[123456789012345678901234567890, -0.5e+10, true, false, null, "  ", ""]"#),
        8
    );
    assert_eq!(count(r#" { "a" : [ { } , [ ] ] } "#), 4);
}

#[test]
fn the_byte_classes_are_serde_jsons() {
    // Given up: not JSON, as serde_json refuses it.
    for text in [
        &b"+1"[..],
        b"01",
        b"[1,]",
        br#"{"a"}"#,
        b"tru ",
        b"[1 2]",
        b"[\"a\x01\"]",
        b"[\"\x1f\"]",
        b"\x0c[1]",
        b"\xef\xbb\xbf[1]",
        br#"["\x"]"#,
        br#"["\u12g4"]"#,
        b"1 2",
    ] {
        assert!(gives_up(text), "{}", String::from_utf8_lossy(text));
        assert!(serde_json::from_slice::<Value>(text).is_err());
    }
    // Accepted, as serde_json accepts it: `0x7F` is no control byte.
    for text in [
        &b"[\"a\x7fb\"]"[..],
        b"-0",
        b"1E+2",
        br#""\u00e9""#,
        br#""\ud83d\ude00""#,
        b" [ 1 ] \r\n\t",
    ] {
        let counter = counted(text);
        assert!(counter.accepts(), "{}", String::from_utf8_lossy(text));
        assert!(serde_json::from_slice::<Value>(text).is_ok());
    }
}

#[test]
fn stops_at_the_first_value_past_the_budget() {
    let mut counter = Counter::new(3);
    counter.feed(b"[1,2");
    assert!(!counter.exceeded());
    counter.feed(b",3]");
    assert!(counter.exceeded());
    // At the budget is fine.
    let mut counter = Counter::new(4);
    counter.feed(b"[1,2,3]");
    assert!(!counter.exceeded());
    assert!(counter.accepts());
}

#[test]
fn chunks_split_anywhere_count_alike() {
    let text = br#"{"a":[1,22,-3.5e1,"x\"y\u00e9",true,null,{"b":{}}],"c":"\\"}"#;
    let whole = counted(text).count();
    for split in 0..text.len() {
        let mut counter = Counter::new(u64::MAX);
        counter.feed(&text[..split]);
        counter.feed(&text[split..]);
        assert_eq!(counter.count(), whole, "split at {split}");
        assert!(counter.accepts(), "split at {split}");
    }
}

#[test]
fn the_length_bound_holds() {
    for text in ["0", "[0]", "[0,0]", "[[],[]]", r#"{"":0}"#, "[[[[]]]]", "[0,0,0,0,0]"] {
        assert!(count(text) <= most_values(text.len() as u64), "{text}");
    }
    // Cut short with containers open: each open one saves a closing byte.
    let open = "[".repeat(256);
    assert!(count(&open) <= most_values(256));
    assert_eq!(count(&open), most_values(256));
    // 200 open arrays and 99,801 zeros: 100,001 values in 199,801 bytes, so never skipped.
    let deep = format!("{}{}", "[".repeat(200), vec!["0"; 99_801].join(","));
    assert_eq!(deep.len(), 199_801);
    assert_eq!(count(&deep), 100_001);
    assert!(most_values(deep.len() as u64) > MAX_JSON_VALUES);
    // The densest complete body the bound lets through unread is under the budget.
    let skipped = format!("[{}]", vec!["0"; 99_871].join(","));
    assert_eq!(skipped.len(), 199_743);
    assert!(most_values(skipped.len() as u64) <= MAX_JSON_VALUES);
    assert!(most_values(199_745) > MAX_JSON_VALUES);
}

/// A body already read past the budget fails on its first poll, and records why.
#[test]
fn a_refusing_body_records_values_when_first_read() {
    let stopped = Stopped::default();
    let mut body = refusing_body(&stopped);
    assert_eq!(stopped.why(), None, "nothing is recorded before a read");
    let waker = std::task::Waker::noop();
    let mut cx = Context::from_waker(waker);
    let polled = Pin::new(&mut body).poll_frame(&mut cx);
    assert!(matches!(polled, Poll::Ready(Some(Err(_)))));
    assert_eq!(stopped.why(), Some(Why::Values));
}

#[test]
fn the_first_reason_stays() {
    let stopped = Stopped::default();
    assert_eq!(stopped.why(), None);
    stopped.set(Why::Values);
    stopped.set(Why::Bytes);
    assert_eq!(stopped.why(), Some(Why::Values));
    let stopped = Stopped::default();
    stopped.set(Why::Bytes);
    stopped.set(Why::Values);
    assert_eq!(stopped.why(), Some(Why::Bytes));
}

#[test]
fn the_session_guard_matches_on_segment_boundaries() {
    let prefixes = ["/admin/api/v2".to_owned(), "/api/v2".to_owned()];
    assert!(under_any(&prefixes, "/admin/api/v2"));
    assert!(under_any(&prefixes, "/admin/api/v2/resources/{slug}"));
    assert!(under_any(&prefixes, "/api/v2/schema"));
    assert!(!under_any(&prefixes, "/admin/api/v2x"));
    assert!(!under_any(&prefixes, "/admin/api/v1/schema"));
    assert!(!under_any(&prefixes, "/admin"));
    // Backroom's own handlers, wherever an app mounts them; never another crate's.
    assert!(is_backrooms("backroom::http::api::update"));
    assert!(!is_backrooms("backroom_demo::http::update"));
    assert!(!is_backrooms("app::backroom::update"));
}

/// A body whose frames come from a list; it panics if polled after it ran out, so a guard that
/// polls again after giving up fails the test.
struct Frames(std::collections::VecDeque<Bytes>, bool);

impl HttpBody for Frames {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, Self::Error>>> {
        assert!(!self.1, "polled after the end");
        match self.0.pop_front() {
            Some(bytes) => Poll::Ready(Some(Ok(http_body::Frame::data(bytes)))),
            None => {
                self.1 = true;
                Poll::Ready(None)
            }
        }
    }
}

#[test]
fn a_guarded_body_fails_once_and_never_polls_again() {
    let dense = format!("[{}]", vec!["0"; 100_000].join(","));
    let frames = dense
        .as_bytes()
        .chunks(4096)
        .map(Bytes::copy_from_slice)
        .collect::<std::collections::VecDeque<_>>();
    let stopped = Stopped::default();
    let mut body = Guarded {
        inner: Some(Body::new(Frames(frames, false))),
        counter: Counter::new(MAX_JSON_VALUES),
        stopped: stopped.clone(),
    };
    let waker = std::task::Waker::noop();
    let mut cx = Context::from_waker(waker);
    let mut errors = 0;
    for _ in 0..200 {
        match Pin::new(&mut body).poll_frame(&mut cx) {
            Poll::Ready(Some(Ok(_))) => {}
            Poll::Ready(Some(Err(_))) => errors += 1,
            Poll::Ready(None) => break,
            Poll::Pending => unreachable!(),
        }
    }
    assert_eq!(stopped.why(), Some(Why::Values));
    // Every poll after the excess fails again, without touching the inner body.
    assert!(errors > 1);
}

// --- serde_json, both ways ------------------------------------------------------------------------

/// Every value serde_json visits, duplicates included.
struct SerdeCount<'a>(&'a mut u64);

impl<'de> DeserializeSeed<'de> for SerdeCount<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for SerdeCount<'_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("JSON")
    }
    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        *self.0 += 1;
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        *self.0 += 1;
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        *self.0 += 1;
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        *self.0 += 1;
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        *self.0 += 1;
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        *self.0 += 1;
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        *self.0 += 1;
        while seq.next_element_seed(SerdeCount(&mut *self.0))?.is_some() {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        *self.0 += 1;
        while map.next_key::<serde::de::IgnoredAny>()?.is_some() {
            map.next_value_seed(SerdeCount(&mut *self.0))?;
        }
        Ok(())
    }
}

fn serde_count(bytes: &[u8]) -> Result<u64, serde_json::Error> {
    let mut n = 0;
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    SerdeCount(&mut n).deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(n)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).unwrap_or(0)
    }
}

fn random_value(rng: &mut Rng, depth: u32) -> Value {
    match rng.below(if depth > 4 { 6 } else { 9 }) {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2 => json!(rng.next().cast_signed()),
        3 => json!(rng.next()),
        4 => json!((rng.next() >> 11) as f64 / 7.0e3),
        5 => {
            let pool = [
                "",
                " ",
                "\"",
                "\\",
                "[{,:",
                "é",
                "\u{1F600}",
                "\n\t",
                "\u{0}",
                "\u{7f}",
                "  trim  ",
            ];
            Value::String(pool[rng.below(pool.len())].repeat(1 + rng.below(3)))
        }
        6 | 7 => Value::Array((0..rng.below(5)).map(|_| random_value(rng, depth + 1)).collect()),
        _ => Value::Object(
            (0..rng.below(5))
                .map(|i| {
                    let key = ["a", "b", "", "\"k", "a"][(i + rng.below(5)) % 5];
                    (key.to_owned(), random_value(rng, depth + 1))
                })
                .collect(),
        ),
    }
}

/// A printed value with whitespace around its punctuation, sometimes a duplicated member.
fn decorated(rng: &mut Rng) -> Vec<u8> {
    let printed = serde_json::to_string(&random_value(rng, 0)).unwrap_or_default();
    let mut out = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for byte in printed.bytes() {
        out.push(byte);
        if in_string {
            match (escaped, byte) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
        } else if byte == b'"' {
            in_string = true;
        } else if matches!(byte, b',' | b':' | b'[' | b'{') && rng.below(3) == 0 {
            out.extend_from_slice([&b" "[..], b"\n", b"\t", b"\r\n  "][rng.below(4)]);
        }
    }
    if out.first() == Some(&b'{') && out.len() > 2 && rng.below(4) == 0 {
        out.splice(1..1, br#""dup":0,"dup":[1,2],"#.iter().copied());
    }
    out
}

/// Edits `bytes` with bytes from JSON's alphabet and its near misses: inserted, deleted, replaced
/// or cut short.
fn mangled(rng: &mut Rng, mut bytes: Vec<u8>) -> Vec<u8> {
    const POOL: &[u8] = b"[]{}\",:0123456789-+.eEtrufalsn \\x\n\t\r\x0c\x7f\x00\x1f\xef\xbb\xbf\xff/ud8";
    for _ in 0..=rng.below(3) {
        let at = rng.below(bytes.len() + 1);
        let byte = POOL[rng.below(POOL.len())];
        match rng.below(4) {
            0 => bytes.insert(at, byte),
            1 if at < bytes.len() => {
                bytes.remove(at);
            }
            2 => bytes.truncate(at),
            _ if at < bytes.len() => bytes[at] = byte,
            _ => {}
        }
    }
    bytes
}

/// What serde_json refuses that the counter may accept: it doesn't check UTF-8, number range,
/// surrogate pairs or nesting past 128 (the parsers refuse those, and the counter counted every
/// value before them).
fn lax(bytes: &[u8], error: &serde_json::Error) -> bool {
    let text = error.to_string();
    std::str::from_utf8(bytes).is_err()
        || text.contains("number out of range")
        || text.contains("surrogate")
        || text.contains("unicode code point")
        || text.contains("hex escape")
        || text.contains("recursion limit")
}

#[test]
fn agrees_with_serde_json_both_ways() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let (mut valid, mut refused) = (0, 0);
    for case in 0..20_000 {
        let mut bytes = decorated(&mut rng);
        if case % 2 == 1 {
            bytes = mangled(&mut rng, bytes);
        }
        match case % 41 {
            0 => bytes = br#"["\ud800","#.iter().chain(&bytes).chain(b"]").copied().collect(),
            1 => bytes = format!("[1e{}]", 300 + rng.below(200)).into_bytes(),
            2 => {
                let depth = 120 + rng.below(140);
                bytes = [vec![b'['; depth], vec![b']'; depth]].concat();
            }
            _ => {}
        }
        let mine = counted(&bytes);
        match serde_count(&bytes) {
            Ok(n) => {
                valid += 1;
                assert!(
                    mine.accepts(),
                    "accepted by serde: {:?}",
                    String::from_utf8_lossy(&bytes)
                );
                assert_eq!(mine.count(), n, "{:?}", String::from_utf8_lossy(&bytes));
            }
            Err(error) => {
                refused += 1;
                assert!(
                    !mine.accepts() || lax(&bytes, &error),
                    "refused by serde ({error}): {:?}",
                    String::from_utf8_lossy(&bytes)
                );
            }
        }
        // Where a chunk boundary falls never changes the count.
        let at = rng.below(bytes.len() + 1);
        let mut split = Counter::new(u64::MAX);
        split.feed(&bytes[..at]);
        split.feed(&bytes[at..]);
        assert_eq!(split.count(), mine.count());
        assert_eq!(split.accepts(), mine.accepts());
    }
    assert!(valid > 5_000 && refused > 5_000, "{valid} valid, {refused} refused");
}

#[test]
fn gives_up_only_where_serde_json_refuses() {
    const ALPHABET: &[u8] = b"[]{}\",:0123456789-+.eEtrufalsn \\x\n";
    let mut rng = Rng(42);
    for _ in 0..50_000 {
        let bytes: Vec<u8> = (0..1 + rng.below(12))
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        if gives_up(&bytes) {
            assert!(serde_count(&bytes).is_err(), "{:?}", String::from_utf8_lossy(&bytes));
        }
    }
}
