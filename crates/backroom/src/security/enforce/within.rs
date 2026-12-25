//! The `within` filter operator: a period relative to today on the panel's clock, such as
//! `filter[placed_on][within]=7d`. A saved link or view that says "the last 7 days" stays true the
//! next day, which an absolute `gte` can't.

use jiff::ToSpan;
use jiff::civil::Date;

use crate::metric::{MAX_DAYS, Range};

/// The operand pattern a `within` takes, published in MCP's filter schemas.
pub(crate) const WITHIN_PATTERN: &str = "^(today|yesterday|mtd|qtd|ytd|last_month|[1-9][0-9]{0,2}d)$";

/// A `within` operand. Kept apart from the metric `Range` so the periods only a filter takes
/// (`yesterday`, `last_month`) don't widen every match over metric ranges, and so `all` (which
/// filters nothing) is never a filter operand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Within {
    /// A metric range that ends today: `today`, `Nd`, `mtd`, `qtd`, `ytd`.
    Range(Range),
    /// The day before today.
    Yesterday,
    /// The whole calendar month before this one.
    LastMonth,
}

impl Within {
    /// Parses a canonical token. `Nd` takes 1 to 730 written without leading zeros and with a
    /// lowercase `d`, so one period has one spelling in links and saved views.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "today" => Some(Self::Range(Range::Today)),
            "yesterday" => Some(Self::Yesterday),
            "mtd" => Some(Self::Range(Range::Mtd)),
            "qtd" => Some(Self::Range(Range::Qtd)),
            "ytd" => Some(Self::Range(Range::Ytd)),
            "last_month" => Some(Self::LastMonth),
            other => {
                let digits = other.strip_suffix('d')?;
                if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                let days = digits.parse::<u16>().ok()?;
                (1..=MAX_DAYS).contains(&days).then_some(Self::Range(Range::Days(days)))
            }
        }
    }

    /// `[start, end)` in whole days, for `today` on the panel's clock.
    pub(crate) fn period(self, today: Date) -> Option<(Date, Date)> {
        match self {
            Self::Range(range) => range.current(today),
            Self::Yesterday => Some((today.yesterday().ok()?, today)),
            Self::LastMonth => {
                let end = today.first_of_month();
                Some((end.checked_sub(1.month()).ok()?, end))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn parses_canonical_tokens_only() {
        for (text, expected) in [
            ("today", Within::Range(Range::Today)),
            ("yesterday", Within::Yesterday),
            ("1d", Within::Range(Range::Days(1))),
            ("7d", Within::Range(Range::Days(7))),
            ("30d", Within::Range(Range::Days(30))),
            ("730d", Within::Range(Range::Days(730))),
            ("mtd", Within::Range(Range::Mtd)),
            ("qtd", Within::Range(Range::Qtd)),
            ("ytd", Within::Range(Range::Ytd)),
            ("last_month", Within::LastMonth),
        ] {
            assert_eq!(Within::parse(text), Some(expected), "{text}");
        }
        for text in [
            "all",
            "0d",
            "731d",
            "07d",
            "7D",
            "",
            " 7d",
            "7d ",
            "-1d",
            "+7d",
            "d",
            "1000d",
            "7",
            "last_week",
            "Today",
            "7dd",
            "7 d",
            "٧d",
        ] {
            assert_eq!(Within::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn periods_are_half_open_days() {
        let today = date(2026, 12, 9);
        let period = |text: &str| Within::parse(text).and_then(|within| within.period(today));
        assert_eq!(period("today"), Some((today, date(2026, 12, 10))));
        assert_eq!(period("yesterday"), Some((date(2026, 12, 8), today)));
        assert_eq!(period("7d"), Some((date(2026, 12, 3), date(2026, 12, 10))));
        assert_eq!(period("mtd"), Some((date(2026, 12, 1), date(2026, 12, 10))));
        assert_eq!(period("qtd"), Some((date(2026, 10, 1), date(2026, 12, 10))));
        assert_eq!(period("ytd"), Some((date(2026, 1, 1), date(2026, 12, 10))));
        assert_eq!(period("last_month"), Some((date(2026, 11, 1), date(2026, 12, 1))));
    }

    #[test]
    fn periods_at_calendar_edges() {
        let at = |today: Date, text: &str| Within::parse(text).and_then(|within| within.period(today));
        // New Year's Day: yesterday and last month are in the previous year.
        let new_year = date(2027, 1, 1);
        assert_eq!(at(new_year, "yesterday"), Some((date(2026, 12, 31), new_year)));
        assert_eq!(at(new_year, "last_month"), Some((date(2026, 12, 1), new_year)));
        assert_eq!(at(new_year, "ytd"), Some((new_year, date(2027, 1, 2))));
        // The first of a month: month to date is that one day.
        assert_eq!(at(date(2026, 3, 1), "mtd"), Some((date(2026, 3, 1), date(2026, 3, 2))));
        assert_eq!(
            at(date(2026, 3, 1), "last_month"),
            Some((date(2026, 2, 1), date(2026, 3, 1)))
        );
        // A leap day: the quarter started on 1 January, and February had 29 days.
        let leap = date(2028, 2, 29);
        assert_eq!(at(leap, "qtd"), Some((date(2028, 1, 1), date(2028, 3, 1))));
        assert_eq!(
            at(date(2028, 3, 1), "last_month"),
            Some((date(2028, 2, 1), date(2028, 3, 1)))
        );
        assert_eq!(at(date(2028, 3, 1), "yesterday"), Some((leap, date(2028, 3, 1))));
    }
}
