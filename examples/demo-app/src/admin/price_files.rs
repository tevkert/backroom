//! Price lists as files. A price list is a CSV of `sku,price` lines (a header line is
//! skipped), sent as it is or inside a ZIP. The ZIP is read here by hand (stored and deflated
//! entries, its first `.csv`), so the demo needs no zip crate; a real app would use one.

use std::io::Read;

use backroom::prelude::*;
use laravel::numeric::Decimal;

use crate::models::Product;

/// The largest CSV a price list may unpack to.
const MAX_CSV: u64 = 5 * MiB;

/// A price list upload: a CSV, or a ZIP holding one, up to 5 MiB.
pub fn price_list() -> ActionUpload {
    ActionUpload::new([Accept::text(["csv"]), Accept::ZIP]).max_size(5 * MiB)
}

/// One line of a price list.
pub struct PriceLine {
    pub sku: String,
    pub price: Decimal,
}

/// What a price list holds: its lines, and the lines it couldn't read (1-based).
pub struct PriceList {
    pub lines: Vec<PriceLine>,
    pub unreadable: Vec<usize>,
}

/// Reads `file` (a CSV, or the first CSV in a ZIP) while its action runs.
pub async fn read(ctx: &AdminContext, file: &Upload) -> backroom::Result<PriceList> {
    let text = if file.content_type() == "application/zip" {
        // A ZIP is read from its end (its central directory). This demo copies it to a temporary
        // file and reads that whole (at most 5 MiB); a large archive would seek in the file.
        let mut zip = Vec::new();
        file.temp_file(ctx)
            .await?
            .read_to_end(&mut zip)
            .map_err(|error| BackroomError::Internal(error.to_string()))?;
        first_csv(&zip).ok_or_else(|| BackroomError::invalid_field("file", "The ZIP holds no readable .csv file."))?
    } else {
        file.bytes(ctx).await?.to_vec()
    };
    let text = String::from_utf8(text)
        .map_err(|_| BackroomError::invalid_field("file", "The price list isn't UTF-8 text."))?;
    Ok(parse(&text))
}

/// The `sku,price` lines of `text`; a first line that doesn't parse is a header.
fn parse(text: &str) -> PriceList {
    let mut list = PriceList {
        lines: Vec::new(),
        unreadable: Vec::new(),
    };
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parsed = line.split_once(',').and_then(|(sku, price)| {
            let price: Decimal = price.trim().parse().ok().filter(|price| *price >= Decimal::default())?;
            Some(PriceLine {
                sku: sku.trim().to_owned(),
                price,
            })
        });
        match parsed {
            Some(line) => list.lines.push(line),
            None if index == 0 => {}
            None => list.unreadable.push(index + 1),
        }
    }
    list
}

/// Sets each listed product's price: how many changed, and the SKUs no product has.
pub async fn apply(list: &PriceList) -> backroom::Result<(u64, Vec<String>)> {
    let mut changed = 0;
    let mut unknown = Vec::new();
    for line in &list.lines {
        let updated = Product::query()
            .filter(Product::sku.eq(line.sku.clone()))
            .update()
            .price(line.price.clone())
            .await?;
        if updated == 0 {
            unknown.push(line.sku.clone());
        }
        changed += updated;
    }
    Ok((changed, unknown))
}

/// `count` and `one` or `many`: `1 price`, `2 prices`.
pub fn counted(count: impl Into<u64>, one: &str, many: &str) -> String {
    let count = count.into();
    format!("{count} {}", if count == 1 { one } else { many })
}

fn u16_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)).ok()
}

/// The first `.csv` entry of `zip`, unpacked (at most `MAX_CSV` bytes); `None` when there's none.
fn first_csv(zip: &[u8]) -> Option<Vec<u8>> {
    // The end of central directory record: the last `PK\x05\x06` (22 bytes, plus its comment).
    let end = zip.windows(4).rposition(|window| window == b"PK\x05\x06")?;
    let entries = u16_at(zip, end + 10)?;
    let mut at = u32_at(zip, end + 16)?;
    for _ in 0..entries {
        if zip.get(at..at + 4)? != b"PK\x01\x02" {
            return None;
        }
        let method = u16_at(zip, at + 10)?;
        let packed = u32_at(zip, at + 20)?;
        let (name_len, extra_len, comment_len) = (u16_at(zip, at + 28)?, u16_at(zip, at + 30)?, u16_at(zip, at + 32)?);
        let local = u32_at(zip, at + 42)?;
        let name = String::from_utf8_lossy(zip.get(at + 46..at + 46 + name_len)?).to_lowercase();
        at += 46 + name_len + extra_len + comment_len;
        if !name.ends_with(".csv") || name.contains("__macosx/") {
            continue;
        }
        if zip.get(local..local + 4)? != b"PK\x03\x04" {
            return None;
        }
        let start = local + 30 + u16_at(zip, local + 26)? + u16_at(zip, local + 28)?;
        let data = zip.get(start..start.checked_add(packed)?)?;
        let mut out = Vec::new();
        match method {
            0 => out.extend_from_slice(data),
            8 => {
                flate2::read::DeflateDecoder::new(data)
                    .take(MAX_CSV + 1)
                    .read_to_end(&mut out)
                    .ok()?;
            }
            _ => return None,
        }
        return (out.len() as u64 <= MAX_CSV).then_some(out);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_zip_written_by_the_workbook_writer_reads_back() {
        let zip = super::super::xlsx::zip(&[("prices.csv", b"sku,price\nMUG-1,12.50\n".to_vec())]);
        assert_eq!(first_csv(&zip).unwrap(), b"sku,price\nMUG-1,12.50\n");
        let list = parse("sku,price\nMUG-1,12.50\nbad\n");
        assert_eq!(list.lines.len(), 1);
        assert_eq!(list.unreadable, [3]);
    }

    #[test]
    fn a_price_below_zero_is_not_a_price() {
        let list = parse("sku,price\nMUG-1,-9.00\nMUG-2,0\n");
        assert_eq!(list.unreadable, [2]);
        assert_eq!(list.lines.len(), 1);
    }
}
