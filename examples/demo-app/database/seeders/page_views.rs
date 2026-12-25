use laravel::db::{Values, seeder};
use laravel::time::{Timestamp, ToSpan};

/// How many page views the seeder writes unless `DEMO_PAGE_VIEWS` says otherwise.
pub const PAGE_VIEWS: u64 = 300_000;

/// The 30 days the views are spread over, in seconds.
const WINDOW_SECS: u64 = 2_592_000;

/// Rows per insert: six binds each, well under every driver's bind limit.
const BATCH: u64 = 2_000;

/// About 300,000 page views over the last 30 days, in batched typed inserts that every driver
/// takes. `database` and the walkthrough call it; `essentials` doesn't, so other tests
/// stay fast. `DEMO_LATENCY` slows it like the demo's other big reads.
#[seeder(without_events)]
pub async fn page_views() -> laravel::Result<()> {
    crate::latency::pause(500).await;
    let now = laravel::now().timestamp();
    let total = laravel::config().section::<crate::latency::Demo>().page_views;
    let mut start = 1;
    while start <= total {
        let end = (start + BATCH - 1).min(total);
        let rows = (start..=end)
            .map(|i| view(i, total, now))
            .collect::<laravel::Result<Vec<_>>>()?;
        laravel::db::table("page_views").insert(rows).await?;
        start = end + 1;
    }
    Ok(())
}

/// Where views come from: more hosts than the referrer split shows, so it has an `Other`.
const REFERRERS: [&str; 8] = [
    "https://search.example.com/",
    "https://news.example.org/",
    "https://social.example.net/",
    "https://mail.example.com/",
    "https://blog.example.org/",
    "https://forum.example.net/",
    "https://partner.example.com/",
    "https://ads.example.org/",
];

/// How long before now view `i` of `total` was: 9 seconds apart at the usual number, and further
/// apart for fewer, so any number covers the whole window.
fn seconds_ago(i: u64, total: u64) -> u64 {
    (i * 9 * PAGE_VIEWS / total) % WINDOW_SECS
}

/// Page view `i` of `total`: a path, a referrer on two views in three (none on the third), an error
/// status now and then, and a time spread over the 30 days before `now`.
fn view(i: u64, total: u64, now: Timestamp) -> laravel::Result<Values> {
    let path = match i % 5 {
        0 => "/".to_owned(),
        1 => "/products".to_owned(),
        2 => format!("/products/{}", i % 150 + 1),
        3 => "/cart".to_owned(),
        _ => format!("/blog/{}", i % 40 + 1),
    };
    let status: i32 = match i {
        _ if i.is_multiple_of(97) => 500,
        _ if i.is_multiple_of(23) => 404,
        _ => 200,
    };
    let seconds_ago = i64::try_from(seconds_ago(i, total))?;
    Ok(Values::new()
        .set("path", path)
        .set(
            "referrer",
            // Skewed, so the top five differ by size: host `k` takes views `i/3 % 36` in its band.
            (!i.is_multiple_of(3)).then(|| {
                let band = (i / 3) % 36;
                let host = [8, 7, 6, 5, 4, 3, 2, 1]
                    .iter()
                    .scan(0, |end, width| {
                        *end += width;
                        Some(*end)
                    })
                    .position(|end| band < end)
                    .unwrap_or(0);
                REFERRERS[host].to_owned()
            }),
        )
        .set("status", status)
        .set("duration_ms", i32::try_from(20 + (i * 37) % 900)?)
        .set(
            "user_id",
            i.is_multiple_of(4).then(|| i64::try_from(i % 30 + 1)).transpose()?,
        )
        .set("created_at", now.checked_sub(seconds_ago.seconds())?))
}

#[cfg(test)]
mod tests {
    use super::{PAGE_VIEWS, WINDOW_SECS, seconds_ago};

    #[test]
    fn the_usual_number_keeps_its_times() {
        for i in [1, 2, 287_999, 288_000, PAGE_VIEWS] {
            assert_eq!(seconds_ago(i, PAGE_VIEWS), (i * 9) % 2_592_000, "{i}");
        }
    }

    #[test]
    fn fewer_views_still_cover_every_day() {
        for total in [1_000, 30_000, PAGE_VIEWS] {
            let mut days = [0_u64; 30];
            for i in 1..=total {
                days[usize::try_from(seconds_ago(i, total) / (WINDOW_SECS / 30)).expect("a day")] += 1;
            }
            let share = total / 30;
            assert!(days.iter().all(|views| *views >= share * 9 / 10), "{total}: {days:?}");
        }
    }
}
