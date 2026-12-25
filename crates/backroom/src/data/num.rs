//! Numbers on widgets: `Num`, its exact sums and changes, and how a number reads (`Format`).

use super::*;

/// How a number reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Format {
    /// A plain number; `unit` is a suffix such as "kg".
    Number {
        /// Fraction digits to show (`None`: as many as the value has).
        decimals: Option<u8>,
        /// A suffix such as "kg".
        unit: Option<String>,
    },
    /// Money in `code` (ISO 4217). With `minor_units`, the integer counts cents: 1234 means 12.34.
    Currency {
        /// The ISO 4217 code, such as "EUR".
        code: String,
        /// Whether the value counts the currency's minor units.
        minor_units: bool,
    },
    /// A ratio: 0.25 reads as 25 %.
    Percent {
        /// Fraction digits to show.
        decimals: Option<u8>,
    },
    /// A length of time in `unit`s.
    Duration {
        /// The unit the value counts.
        unit: TimeUnit,
    },
    /// A count of bytes in IEC units: `1.5 KiB`, `3.2 GiB`.
    Bytes {
        /// Fraction digits to show (`None`: 1, or 0 below 1 KiB).
        decimals: Option<u8>,
    },
    /// A short count: `1.2K`, `3.4M`, `5B`, `7.1T`.
    Compact {
        /// Fraction digits at most (`None`: 1); trailing zeros are dropped.
        decimals: Option<u8>,
    },
}

/// The unit a [`Format::Duration`] counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TimeUnit {
    /// Seconds.
    Seconds,
    /// Milliseconds.
    Milliseconds,
}

impl Format {
    /// A plain number with as many fraction digits as it has.
    pub const fn number() -> Self {
        Self::Number {
            decimals: None,
            unit: None,
        }
    }

    /// A whole count.
    pub const fn count() -> Self {
        Self::Number {
            decimals: Some(0),
            unit: None,
        }
    }

    /// Money in `code` (major units; see [`minor_units`](Self::minor_units)).
    pub fn currency(code: impl Into<String>) -> Self {
        Self::Currency {
            code: code.into(),
            minor_units: false,
        }
    }

    /// A ratio shown in percent.
    pub const fn percent() -> Self {
        Self::Percent { decimals: None }
    }

    /// Seconds.
    pub const fn seconds() -> Self {
        Self::Duration {
            unit: TimeUnit::Seconds,
        }
    }

    /// Milliseconds.
    pub const fn milliseconds() -> Self {
        Self::Duration {
            unit: TimeUnit::Milliseconds,
        }
    }

    /// A count of bytes in IEC units.
    pub const fn bytes() -> Self {
        Self::Bytes { decimals: None }
    }

    /// A short count, such as `1.2K` or `3.4M`.
    pub const fn compact() -> Self {
        Self::Compact { decimals: None }
    }

    /// For money: the value counts minor units (cents).
    #[must_use]
    pub fn minor_units(self) -> Self {
        match self {
            Self::Currency { code, .. } => Self::Currency {
                code,
                minor_units: true,
            },
            other => other,
        }
    }

    /// For numbers, percentages, bytes and compact counts: the fraction digits to show.
    #[must_use]
    pub fn decimals(self, digits: u8) -> Self {
        match self {
            Self::Number { unit, .. } => Self::Number {
                decimals: Some(digits),
                unit,
            },
            Self::Percent { .. } => Self::Percent { decimals: Some(digits) },
            Self::Bytes { .. } => Self::Bytes { decimals: Some(digits) },
            Self::Compact { .. } => Self::Compact { decimals: Some(digits) },
            other => other,
        }
    }

    /// For numbers: a suffix such as "kg".
    #[must_use]
    pub fn unit(self, unit: impl Into<String>) -> Self {
        match self {
            Self::Number { decimals, .. } => Self::Number {
                decimals,
                unit: Some(unit.into()),
            },
            other => other,
        }
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        match self {
            Self::Currency { code, .. } if !(code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_uppercase())) => {
                Err(format!("the currency code `{code}` isn't three uppercase letters"))
            }
            _ => Ok(()),
        }
    }
}

/// A number on the wire: a JSON integer, a finite JSON float, or an exact decimal string (as
/// Decimal fields are).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
#[non_exhaustive]
pub enum Num {
    /// An integer.
    Int(i64),
    /// A float (rounded operations only); never NaN or infinite.
    Float(f64),
    /// An exact decimal or a big integer, as digits: `-?\d+(\.\d+)?`.
    Decimal(String),
}

impl Serialize for Num {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Int(value) => serializer.serialize_i64(*value),
            Self::Float(value) => serializer.serialize_f64(*value),
            Self::Decimal(text) => serializer.serialize_str(text),
        }
    }
}

impl JsonSchema for Num {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Num".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A number: a JSON integer, a finite JSON number, or an exact decimal string such as \"12.50\" (big integers and decimals are strings so no digit is lost).",
            "anyOf": [
                { "type": "integer" },
                { "type": "number" },
                { "type": "string", "pattern": "^-?[0-9]+(\\.[0-9]+)?$" }
            ]
        })
    }
}

macro_rules! num_from_int {
    ($($kind:ty),*) => {
        $(impl From<$kind> for Num {
            fn from(value: $kind) -> Self {
                Self::Int(i64::from(value))
            }
        })*
    };
}

num_from_int!(i64, i32, u32, i16, u16, i8, u8);

impl From<u64> for Num {
    fn from(value: u64) -> Self {
        i64::try_from(value).map_or_else(|_| Self::Decimal(value.to_string()), Self::Int)
    }
}

impl From<usize> for Num {
    fn from(value: usize) -> Self {
        Self::from(value as u64)
    }
}

impl From<isize> for Num {
    fn from(value: isize) -> Self {
        i64::try_from(value).map_or_else(|_| Self::Decimal(value.to_string()), Self::Int)
    }
}

impl From<u128> for Num {
    fn from(value: u128) -> Self {
        i64::try_from(value).map_or_else(|_| Self::Decimal(value.to_string()), Self::Int)
    }
}

impl From<i128> for Num {
    fn from(value: i128) -> Self {
        i64::try_from(value).map_or_else(|_| Self::Decimal(value.to_string()), Self::Int)
    }
}

impl From<f64> for Num {
    fn from(value: f64) -> Self {
        Self::Float(value)
    }
}

/// Through its shortest decimal reading, so `0.1_f32` is `0.1`, not `0.10000000149011612`.
impl From<f32> for Num {
    fn from(value: f32) -> Self {
        Self::Float(value.to_string().parse().unwrap_or(f64::from(value)))
    }
}

impl From<laravel::numeric::Decimal> for Num {
    fn from(value: laravel::numeric::Decimal) -> Self {
        Self::Decimal(value.to_string())
    }
}

impl From<&laravel::numeric::Decimal> for Num {
    fn from(value: &laravel::numeric::Decimal) -> Self {
        Self::Decimal(value.to_string())
    }
}

/// Whether `text` is `-?\d+(\.\d+)?`.
fn is_decimal(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = match digits.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (digits, None),
    };
    let all_digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    all_digits(whole) && fraction.is_none_or(all_digits)
}

impl Num {
    /// An optional value as an optional number, for the arguments that take `impl Into<Option<Num>>`
    /// (a card's value, a chart's values): `ValueCard::new(Num::maybe(total), ..)` with `total` an
    /// `Option<i64>`, `Option<f64>` or `Option<Decimal>`. A plain value needs no help: pass it
    /// as `Num::from(total)`.
    pub fn maybe<T: Into<Self>>(value: Option<T>) -> Option<Self> {
        value.map(Into::into)
    }

    /// A JSON integer, float, or decimal string as a number; `None` for anything else (`null`
    /// included).
    pub fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::Number(number) => {
                if let Some(int) = number.as_i64() {
                    Some(Self::Int(int))
                } else if let Some(unsigned) = number.as_u64() {
                    Some(Self::from(unsigned))
                } else {
                    number.as_f64().filter(|float| float.is_finite()).map(Self::Float)
                }
            }
            Value::String(text) if is_decimal(text) => Some(Self::Decimal(text.clone())),
            _ => None,
        }
    }

    /// Why the number can't go on the wire: a non-finite float, or a decimal string outside the
    /// grammar.
    ///
    /// # Errors
    ///
    /// The reason.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Float(value) if !value.is_finite() => Err("a number isn't finite".to_owned()),
            Self::Decimal(text) if !is_decimal(text) => Err(format!("`{text}` isn't a decimal number")),
            _ => Ok(()),
        }
    }

    /// The number as a float, for geometry and rounded operations.
    pub fn as_f64(&self) -> f64 {
        match self {
            #[expect(clippy::cast_precision_loss, reason = "geometry only")]
            Self::Int(value) => *value as f64,
            Self::Float(value) => *value,
            Self::Decimal(text) => text.parse().unwrap_or(0.0),
        }
    }

    /// The exact value scaled to an integer: `(digits, scale)`, so `12.50` is `(1250, 2)`.
    /// `None` for floats and for decimals beyond `i128`.
    fn scaled(&self) -> Option<(i128, u32)> {
        match self {
            Self::Int(value) => Some((i128::from(*value), 0)),
            Self::Float(_) => None,
            Self::Decimal(text) => {
                let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
                let scale = u32::try_from(fraction.len()).ok()?;
                let digits: i128 = format!("{whole}{fraction}").parse().ok()?;
                Some((digits, scale))
            }
        }
    }

    /// Whether the number is zero.
    pub fn is_zero(&self) -> bool {
        match self {
            Self::Int(value) => *value == 0,
            Self::Float(value) => *value == 0.0,
            Self::Decimal(text) => text.bytes().all(|byte| matches!(byte, b'0' | b'-' | b'.')),
        }
    }

    /// Whether the number is below zero.
    pub fn is_negative(&self) -> bool {
        match self {
            Self::Int(value) => *value < 0,
            Self::Float(value) => *value < 0.0,
            Self::Decimal(text) => text.starts_with('-') && !self.is_zero(),
        }
    }

    /// Orders two numbers: exactly when both are integers or decimals, whatever their size (by
    /// their digits, so nothing overflows and nothing past 2^53 rounds), and by
    /// [`f64::total_cmp`] when either is a float (a valid float is never NaN, so the order is
    /// total).
    pub(crate) fn cmp_exact(&self, other: &Self) -> std::cmp::Ordering {
        if matches!(self, Self::Float(_)) || matches!(other, Self::Float(_)) {
            return self.as_f64().total_cmp(&other.as_f64());
        }
        let (a, b) = (self.digits(), other.digits());
        let (a_negative, a_whole, a_fraction) = split_digits(&a);
        let (b_negative, b_whole, b_fraction) = split_digits(&b);
        let magnitude = || {
            a_whole
                .len()
                .cmp(&b_whole.len())
                .then_with(|| a_whole.cmp(b_whole))
                .then_with(|| a_fraction.cmp(b_fraction))
        };
        match (a_negative, b_negative) {
            (false, true) => std::cmp::Ordering::Greater,
            (true, false) => std::cmp::Ordering::Less,
            (false, false) => magnitude(),
            (true, true) => magnitude().reverse(),
        }
    }

    /// `self + other`: exact for integers and decimals (an error past `i128`), rounded when either
    /// is a float.
    pub(crate) fn exact_add(&self, other: &Self) -> Result<Self, String> {
        if matches!(self, Self::Float(_)) || matches!(other, Self::Float(_)) {
            return Ok(Self::Float(self.as_f64() + other.as_f64()));
        }
        exact_sum(self, other).ok_or_else(|| "The sum is too large to show exactly.".to_owned())
    }

    /// The exact digits, without any formatting: `-1234.5`.
    fn digits(&self) -> String {
        match self {
            Self::Int(value) => value.to_string(),
            Self::Float(value) => value.to_string(),
            Self::Decimal(text) => text.clone(),
        }
    }
}

/// An exact number's digits as its sign, whole digits without leading zeros and fraction digits
/// without trailing zeros, so two magnitudes compare by length and then digit by digit. Zero is
/// never negative (`-0.00` is zero).
fn split_digits(text: &str) -> (bool, &str, &str) {
    let (negative, digits) = text.strip_prefix('-').map_or((false, text), |rest| (true, rest));
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let (whole, fraction) = (whole.trim_start_matches('0'), fraction.trim_end_matches('0'));
    (negative && !(whole.is_empty() && fraction.is_empty()), whole, fraction)
}

/// The exact sum of `a` and `b` (integers and decimals); `None` for floats or past `i128`.
pub(crate) fn exact_sum(a: &Num, b: &Num) -> Option<Num> {
    let (a_digits, a_scale) = a.scaled()?;
    let (b_digits, b_scale) = b.scaled()?;
    let scale = a_scale.max(b_scale);
    let a_digits = a_digits.checked_mul(10_i128.checked_pow(scale - a_scale)?)?;
    let b_digits = b_digits.checked_mul(10_i128.checked_pow(scale - b_scale)?)?;
    let sum = a_digits.checked_add(b_digits)?;
    Some(from_scaled(
        sum,
        scale,
        matches!(a, Num::Decimal(_)) || matches!(b, Num::Decimal(_)),
    ))
}

/// `digits / 10^scale` as a [`Num`]: an integer when it fits and isn't a decimal, else a string.
pub(crate) fn from_scaled(digits: i128, scale: u32, decimal: bool) -> Num {
    if scale == 0 && !decimal {
        return Num::from(digits);
    }
    let text = digits.unsigned_abs().to_string();
    let scale = scale as usize;
    let padded = format!("{text:0>width$}", width = scale + 1);
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    let sign = if digits < 0 { "-" } else { "" };
    Num::Decimal(if scale == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    })
}

/// The change from `before` to `now`, in percent: the difference in exact arithmetic, then
/// divided as a float. `None` when either side is missing or `before` is zero.
pub fn change(now: Option<&Num>, before: Option<&Num>) -> Option<f64> {
    let (now, before) = (now?, before?);
    if before.is_zero() {
        return None;
    }
    let negated = match before {
        Num::Int(value) => Num::from(-i128::from(*value)),
        Num::Float(value) => Num::Float(-value),
        Num::Decimal(text) => Num::Decimal(text.strip_prefix('-').map_or_else(|| format!("-{text}"), str::to_owned)),
    };
    let difference = exact_sum(now, &negated).map_or_else(|| now.as_f64() - before.as_f64(), |diff| diff.as_f64());
    let result = difference / before.as_f64().abs() * 100.0;
    result.is_finite().then_some(result)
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

/// Moves the decimal point of the digit string `text` `places` to the left (`1234`, 2 → `12.34`).
fn shift_left(text: &str, places: usize) -> String {
    if places == 0 {
        return text.to_owned();
    }
    let (sign, digits) = text.strip_prefix('-').map_or(("", text), |rest| ("-", rest));
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let padded = format!("{whole:0>width$}", width = places + 1);
    let (head, tail) = padded.split_at(padded.len() - places);
    let fraction = format!("{tail}{fraction}");
    let head = head.trim_start_matches('0');
    let head = if head.is_empty() { "0" } else { head };
    format!("{sign}{head}.{fraction}")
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

/// `value` read as `format`, without locale and in major units, exactly: `90071992547409.93 EUR`,
/// `25 %`, `12 kg`, `90 s`. Floats (rounded operations) show at the format's decimals, or two.
pub fn plain(value: &Num, format: &Format) -> String {
    let float_text =
        |decimals: Option<u8>, value: f64| format!("{value:.prec$}", prec = usize::from(decimals.unwrap_or(2)));
    match format {
        Format::Number { decimals, unit } => {
            let text = match value {
                Num::Float(float) => float_text(*decimals, *float),
                exact => exact.digits(),
            };
            match unit {
                Some(unit) => format!("{text} {unit}"),
                None => text,
            }
        }
        Format::Currency { code, minor_units } => {
            let digits = minor_digits(code);
            #[expect(clippy::cast_possible_truncation, reason = "0 to 3 digits")]
            let places = Some(digits as u8);
            let text = match value {
                Num::Float(float) if *minor_units => {
                    #[expect(clippy::cast_possible_truncation, reason = "0 to 3 digits")]
                    let divisor = 10_f64.powi(digits as i32);
                    float_text(places, float / divisor)
                }
                Num::Float(float) => float_text(places, *float),
                exact if *minor_units => shift_left(&exact.digits(), minor_digits(code)),
                exact => exact.digits(),
            };
            format!("{text} {code}")
        }
        Format::Percent { decimals } => {
            let text = match value {
                Num::Float(float) => float_text(*decimals, float * 100.0),
                exact => shift_right(&exact.digits(), 2),
            };
            format!("{text} %")
        }
        Format::Duration { unit } => {
            let text = match value {
                Num::Float(float) => float_text(Some(1), *float),
                exact => exact.digits(),
            };
            let suffix = match unit {
                TimeUnit::Seconds => "s",
                TimeUnit::Milliseconds => "ms",
            };
            format!("{text} {suffix}")
        }
        Format::Bytes { decimals } => {
            const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
            let magnitude = value.as_f64().abs();
            let mut power = 0_u32;
            while power < 5 && magnitude >= 1024_f64.powi(i32::try_from(power + 1).unwrap_or(0)) {
                power += 1;
            }
            let text_at = |power: u32| {
                let places = decimals.unwrap_or(u8::from(power > 0));
                scaled_down(value, Divisor::Binary(power), places).unwrap_or_else(|| {
                    float_text(
                        Some(places),
                        value.as_f64() / 1024_f64.powi(i32::try_from(power).unwrap_or(0)),
                    )
                })
            };
            let mut text = text_at(power);
            // Rounding may reach the next unit: 1 048 575 bytes is `1.0 MiB`, not `1024.0 KiB`.
            let whole = text.trim_start_matches('-').split('.').next().unwrap_or_default();
            if power < 5 && whole.parse::<u128>().is_ok_and(|whole| whole >= 1024) {
                power += 1;
                text = text_at(power);
            }
            format!("{text} {}", UNITS[power as usize])
        }
        Format::Compact { decimals } => {
            const UNITS: [&str; 5] = ["", "K", "M", "B", "T"];
            let places = decimals.unwrap_or(1);
            let magnitude = value.as_f64().abs();
            let mut power = 0_u32;
            while power < 4 && magnitude >= 1000_f64.powi(i32::try_from(power + 1).unwrap_or(0)) {
                power += 1;
            }
            if power == 0 {
                return plain(value, &Format::number());
            }
            // Rounding may reach the next unit: 999 950 is `1M`, not `1000K`.
            let mut text = compact_text(value, power, places);
            if power < 4 && compact_whole_digits(&text) > 3 {
                power += 1;
                text = compact_text(value, power, places);
            }
            format!("{text}{}", UNITS[power as usize])
        }
    }
}

/// What [`scaled_down`] divides by: `1024^n` or `1000^n`.
#[derive(Clone, Copy)]
enum Divisor {
    Binary(u32),
    Decimal(u32),
}

/// `value` divided by `divisor`, rounded half away from zero to `places` fraction digits,
/// exactly: `None` for floats or past `i128`.
fn scaled_down(value: &Num, divisor: Divisor, places: u8) -> Option<String> {
    let (digits, scale) = value.scaled()?;
    let numerator = digits.checked_mul(10_i128.checked_pow(u32::from(places))?)?;
    let denominator = match divisor {
        Divisor::Binary(power) => 1_i128.checked_shl(10 * power)?,
        Divisor::Decimal(power) => 10_i128.checked_pow(3 * power)?,
    }
    .checked_mul(10_i128.checked_pow(scale)?)?;
    let (quotient, remainder) = (numerator.abs() / denominator, numerator.abs() % denominator);
    let rounded = if remainder.checked_mul(2)? >= denominator {
        quotient + 1
    } else {
        quotient
    };
    let signed = if numerator < 0 { -rounded } else { rounded };
    Some(from_scaled(signed, u32::from(places), places > 0).digits())
}

/// A compact count's number at `1000^power`, with trailing fraction zeros dropped.
fn compact_text(value: &Num, power: u32, places: u8) -> String {
    let text = scaled_down(value, Divisor::Decimal(power), places).unwrap_or_else(|| {
        format!(
            "{:.prec$}",
            value.as_f64() / 1000_f64.powi(i32::try_from(power).unwrap_or(0)),
            prec = usize::from(places)
        )
    });
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        text
    }
}

fn compact_whole_digits(text: &str) -> usize {
    let digits = text.trim_start_matches('-');
    digits.split_once('.').map_or(digits, |(whole, _)| whole).len()
}

#[cfg(test)]
mod conversions {
    use super::*;

    /// The conversions apps reach for: every integer width, both floats, decimals, and optional
    /// values through `Num::maybe`, so a card takes them without a hand-written `match`.
    #[test]
    fn plain_and_optional_values_become_numbers() {
        assert_eq!(Num::from(7_isize), Num::Int(7));
        assert_eq!(Num::from(u128::MAX), Num::Decimal(u128::MAX.to_string()));
        assert_eq!(Num::from(12_u128), Num::Int(12));
        assert_eq!(Num::from(0.1_f32), Num::Float(0.1));
        assert_eq!(Num::maybe(Some(3_i64)), Some(Num::Int(3)));
        assert_eq!(Num::maybe(None::<f64>), None);
        let decimal: laravel::numeric::Decimal = "12.50".parse().expect("a decimal");
        assert_eq!(Num::maybe(Some(decimal)), Some(Num::Decimal("12.50".to_owned())));
        // The arguments that take `impl Into<Option<Num>>` accept what `maybe` gives.
        let card = crate::data::ValueCard::new(Num::maybe(Some(5_u32)), Format::number());
        assert_eq!(serde_json::to_value(&card).expect("json")["value"], 5);
    }
}
