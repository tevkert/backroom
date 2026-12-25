//! Bounded evidence in the sealed check. Physical chunks can split and retry, so
//! commitments use logical record numbers and never depend on worker timing.
use super::{
    ImportConfig,
    binding::Declaration,
    mapping::{Fields, Slot},
    request::{self, Ticket},
    source::hex,
};
use crate::{
    AdminContext, PanelRuntime,
    context::{BackroomError, BackroomResult},
    resource::ErasedResource,
    wire::imports::{ImportLookup, ImportMapping, ImportReport},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

// A JSONL object can omit a refused binding entirely, or use its raw
// counterpart instead. Freeze refusals by canonical name, alias use and
// whether the cell was filled (an empty create key has its own slot).
// Arbitrary unknown keys must never grow this set.
type Refusals = BTreeMap<String, u8>;

// Use one bit per spelling and occupancy pair, storing the name only once.
fn refusal_bit(alias: bool, filled: bool) -> u8 {
    1 << (2 * u8::from(alias) + u8::from(filled))
}

#[derive(Default)]
pub(super) struct Bindings {
    refused: Refusals,
    pub mappings: Vec<ImportMapping>,
    pub truncated: bool,
    used: BTreeSet<usize>,
    hash: Sha256,
    bytes: usize,
    seen: BTreeSet<String>,
}

impl Bindings {
    pub fn note(&mut self, fields: &Fields<'_>, key: &str, slot: &Slot, filled: bool) -> BackroomResult<()> {
        let name = fields.renamed(key);
        let dest = fields.destination(name);
        let index = fields.config.binding(name);
        if fields.config.mapped() {
            if matches!(slot, Slot::Refused(_)) && (fields.field(name).is_some() || index.is_some()) {
                *self.refused.entry(name.to_owned()).or_default() |= refusal_bit(fields.alias(key), filled);
            }
            let kind = match slot {
                Slot::Field { .. } => "write",
                Slot::Match { .. } => "match",
                Slot::Key { writes: true } => "key_write",
                Slot::Key { writes: false } => "key",
                Slot::Version => "version",
                Slot::Ignored(_) => "ignored",
                Slot::Refused(_) => "refused",
            };
            let encoded = serde_json::to_vec(&(key, name, dest, index, kind))?;
            self.hash.update((encoded.len() as u64).to_le_bytes());
            self.hash.update(encoded);
            if let Some(i) = index
                && matches!(slot, Slot::Field { .. })
            {
                self.used.insert(i);
            }
        }
        if matches!(slot, Slot::Ignored(_) | Slot::Refused(_))
            || !(fields.readable.contains(dest) || matches!(slot, Slot::Version))
            || self.seen.contains(key)
        {
            return Ok(());
        }
        if self.mappings.len() >= 256 || self.bytes + key.len() + dest.len() > 16 * 1024 {
            self.truncated = true;
            return Ok(());
        }
        let pair = ImportMapping {
            header: key.to_owned(),
            field: dest.to_owned(),
            lookup: index.map(|i| fields.config.resolvers[i].lookup.clone()),
        };
        self.bytes += serde_json::to_vec(&pair)?.len();
        if self.bytes > 16 * 1024 {
            self.truncated = true;
            return Ok(());
        }
        self.seen.insert(key.to_owned());
        self.mappings.push(pair);
        Ok(())
    }

    pub fn has_lookups(&self) -> bool {
        !self.used.is_empty()
    }

    fn digest(&self, ticket: &Ticket) -> BackroomResult<String> {
        Ok(hash(&serde_json::to_vec(&(
            1,
            hex(&self.hash.clone().finalize()),
            &ticket.file.sha256,
            ticket.format,
            ticket.mode,
            &ticket.delimiter,
            &ticket.match_on,
            &ticket.columns,
            &ticket.written,
            &ticket.writes,
        ))?))
    }

    pub fn matches(&self, ticket: &Ticket) -> BackroomResult<bool> {
        match &ticket.mapping {
            Some(m) => Ok(m.bindings == self.digest(ticket)? && m.used == self.used),
            None => Ok(true),
        }
    }

    pub fn seal(
        &self,
        ctx: &AdminContext,
        fields: &Fields<'_>,
        report: &ImportReport,
        blocks: String,
    ) -> BackroomResult<()> {
        let handle = ctx.run_handle().ok_or_else(malformed)?;
        let stored = handle.check_input.as_deref().ok_or_else(malformed)?;
        let mut input: serde_json::Value = serde_json::from_str(stored)?;
        let (mut ticket, _) = request::checked_ticket(fields.config, report.clone(), stored)?;
        let (declarations, signature) = declarations(fields.rt, fields.res, fields.config).ok_or_else(malformed)?;
        let evidence = Evidence {
            declarations,
            signature,
            used: self.used.clone(),
            refused: self.refused.clone(),
            bindings: self.digest(&ticket)?,
            blocks,
        };
        evidence.validate(report.rows)?;
        input["import_mapping"] = serde_json::to_value(&evidence)?;
        ticket.mapping = Some(evidence);
        let sealed = serde_json::to_string(&input)?;
        check_size(&ticket, handle.run_id(), &sealed)?;
        handle.sealed_check.set(sealed).map_err(|_| malformed())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Evidence {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    refused: Refusals,
    declarations: Vec<Declaration>,
    signature: String,
    used: BTreeSet<usize>,
    bindings: String,
    pub blocks: String,
}

pub(super) fn malformed() -> BackroomError {
    BackroomError::Internal("Invalid sealed import evidence".to_owned())
}

fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn declarations(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    config: &ImportConfig,
) -> Option<(Vec<Declaration>, String)> {
    let declarations: Vec<_> = config
        .resolvers
        .iter()
        .map(|r| r.declaration(res, r.target(rt, res)?))
        .collect::<Option<_>>()?;
    let signature = hash(
        &serde_json::to_vec(&(
            1,
            res.store().table_identity(),
            res.id_field(),
            &config.aliases,
            &declarations,
        ))
        .ok()?,
    );
    Some((declarations, signature))
}

pub(super) fn unchanged(
    rt: &PanelRuntime,
    res: &dyn ErasedResource,
    config: &ImportConfig,
    stored: Option<&Evidence>,
) -> bool {
    match stored {
        None => !config.mapped(),
        Some(m) => {
            config.mapped()
                && declarations(rt, res, config).is_some_and(|(d, h)| d == m.declarations && h == m.signature)
        }
    }
}

const BUDGET: usize = 16 * 1024;
const MAX_BLOCKS: u64 = 256;

pub(super) fn fits<'a>(declarations: &[Declaration], names: impl Iterator<Item = &'a str>) -> bool {
    // Every known JSONL name can be refused, in all four combinations.
    // Unknown names stay outside the ticket even in a very wide file.
    let largest = Evidence {
        refused: names.map(|name| (name.to_owned(), 15)).collect(),
        declarations: declarations.to_vec(),
        signature: "0".repeat(64),
        bindings: "0".repeat(64),
        used: (0..declarations.len()).collect(),
        blocks: "0".repeat(if declarations.is_empty() { 0 } else { 8192 }),
    };
    serde_json::to_vec(&largest).is_ok_and(|bytes| bytes.len() <= BUDGET)
}

pub(super) fn check_size(ticket: &Ticket, id: &str, sealed: &str) -> BackroomResult<()> {
    if let Some(m) = &ticket.mapping {
        m.validate(ticket.rows)?;
        if sealed.len() > super::RESULT_MAX
            || serde_json::to_vec(m)?.len() > BUDGET
            || serde_json::to_vec(&request::stored_input(id, ticket))?.len() > super::RESULT_MAX
        {
            return Err(BackroomError::invalid(crate::i18n::msg!("import.mapping_too_large")));
        }
    }
    Ok(())
}

impl Evidence {
    pub fn refused(&self, name: &str, alias: bool, filled: bool) -> bool {
        self.refused
            .get(name)
            .is_some_and(|bits| bits & refusal_bit(alias, filled) != 0)
    }

    pub fn lookups(&self) -> impl Iterator<Item = ImportLookup> + '_ {
        self.used
            .iter()
            .filter_map(|&i| self.declarations.get(i))
            .map(|d| ImportLookup {
                field: d.fk.clone(),
                lookup: d.lookup.clone(),
            })
    }

    pub fn validate(&self, n: u64) -> BackroomResult<()> {
        let count = if self.used.is_empty() { 0 } else { n.div_ceil(width(n)) };
        if self.refused.values().any(|bits| !(1..=15).contains(bits))
            || self.used.iter().any(|&i| i >= self.declarations.len())
            || self.blocks.len() as u64 != count * 32
            || self.blocks.bytes().any(|v| !v.is_ascii_hexdigit())
            || [&self.bindings, &self.signature]
                .into_iter()
                .any(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(malformed());
        }
        Ok(())
    }
}

fn width(n: u64) -> u64 {
    n.div_ceil(MAX_BLOCKS).max(1)
}

pub(super) struct Blocks {
    width: u64,
    total: u64,
    next: u64,
    hash: Sha256,
    sealed: String,
}

impl Blocks {
    pub fn new(total: u64) -> Self {
        Self {
            width: width(total),
            total,
            next: 0,
            hash: Sha256::new(),
            sealed: String::new(),
        }
    }
    pub fn push(&mut self, digest: &[u8; 16]) {
        let pos = self.next % self.width;
        if pos == 0 {
            self.hash.update((self.next / self.width).to_le_bytes());
            self.hash.update((self.total - self.next).min(self.width).to_le_bytes());
        }
        self.hash.update(digest);
        self.next += 1;
        if pos + 1 == self.width || self.next == self.total {
            self.sealed.push_str(&hex(&self.hash.finalize_reset()[..16]));
        }
    }
    pub fn finish(self) -> String {
        self.sealed
    }
}

use super::{
    pass::{Rows, Scan},
    resolve,
    rows::{self, Built},
    source::Copy as FileCopy,
};
use crate::files::ingest::no_temp_file;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

/// Reconstruct individual expected digests from the checked file. A digest is
/// usable only if the entire logical block matches what the check sealed.
pub(super) struct Verified {
    spool: tokio::io::BufReader<tokio::fs::File>,
    valid: Vec<bool>,
    width: u64,
}

pub(super) enum Verification {
    Complete(Option<Verified>),
    TimedOut,
}

impl Verified {
    pub async fn read(
        ctx: &AdminContext,
        fields: &Fields<'_>,
        ticket: &Ticket,
        scan: &Scan,
        copy: &mut FileCopy,
    ) -> BackroomResult<Verification> {
        let Some(evidence) = &ticket.mapping else {
            return Ok(Verification::Complete(None));
        };
        evidence.validate(ticket.rows)?;
        if !scan.bindings.has_lookups() {
            return Ok(Verification::Complete(None));
        }
        let file = tokio::task::spawn_blocking(tempfile::tempfile)
            .await
            .map_err(|e| BackroomError::Internal(e.to_string()))?
            .map_err(no_temp_file)?;
        let mut spool = tokio::fs::File::from_std(file);
        let mut blocks = Blocks::new(ticket.rows);
        let mut reader = Rows::of(copy, ticket.format, ticket.delimiter_byte()).await?;
        let progress = crate::action::progress_from(ctx)?;
        loop {
            let chunk = reader
                .chunk(
                    fields,
                    scan.header.as_ref(),
                    fields.config.chunk,
                    super::caps().chunk_bytes,
                )
                .await?;
            if chunk.is_empty() {
                break;
            }
            let ready: Vec<_> = chunk
                .iter()
                .filter_map(|b| {
                    if let Built::Ready(r) = b {
                        Some(r.as_ref())
                    } else {
                        None
                    }
                })
                .collect();
            let found = if fields.config.resolvers.iter().any(|r| {
                fields
                    .field(&r.fk)
                    .and_then(crate::relations::writable::parent)
                    .is_some()
            }) {
                rows::lookup(fields.res, ctx, fields, &ready, 2 * fields.config.chunk + 1).await?
            } else {
                Default::default()
            };
            let mut resolved = resolve::batch(ctx, fields, &ready, &found).await?;
            let mut bytes = Vec::with_capacity(chunk.len() * 16);
            for row in &chunk {
                let n = match row {
                    Built::Ready(r) => r.row,
                    Built::Failed(f) => f.error.row,
                    Built::Skip => continue,
                };
                let digest = resolved.remove(&n).unwrap_or_default().digest(
                    &ticket.file.sha256,
                    n,
                    matches!(row, Built::Failed(_)),
                )?;
                blocks.push(&digest);
                bytes.extend_from_slice(&digest);
            }
            spool.write_all(&bytes).await.map_err(no_temp_file)?;
            progress.checkpoint().await?;
            if let Some(h) = ctx.run_handle()
                && h.deadline().is_some_and(|at| std::time::Instant::now() >= at)
            {
                return Ok(Verification::TimedOut);
            }
        }
        spool.flush().await.map_err(no_temp_file)?;
        spool.rewind().await.map_err(no_temp_file)?;
        if blocks.next != ticket.rows {
            return Err(malformed());
        }
        let actual = blocks.finish();
        let valid = actual
            .as_bytes()
            .as_chunks::<32>()
            .0
            .iter()
            .zip(evidence.blocks.as_bytes().as_chunks::<32>().0.iter())
            .map(|(a, b)| a == b)
            .collect();
        Ok(Verification::Complete(Some(Self {
            spool: tokio::io::BufReader::new(spool),
            valid,
            width: width(ticket.rows),
        })))
    }

    pub async fn attach(&mut self, built: &mut Built) -> BackroomResult<()> {
        let mut expected = [0; 16];
        self.spool.read_exact(&mut expected).await.map_err(no_temp_file)?;
        if let Built::Ready(row) = built {
            let valid = *self
                .valid
                .get(((row.row - 1) / self.width) as usize)
                .ok_or_else(malformed)?;
            row.expected = Some(if valid { Ok(expected) } else { Err(()) });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_binding_budget() {
        let names = (0..256)
            .map(|i| format!("long_unreadable_field_name_{i:03}"))
            .collect::<Vec<_>>();
        let decl: Declaration = serde_json::from_value(serde_json::json!({
            "fk":"city_id","lookup":"name","key":"id","target":"cities","table":"db:cities","types":["Integer","String"]
        }))
        .unwrap();
        let declarations = [decl];
        assert!(fits(&declarations, names.iter().take(150).map(String::as_str)));
        assert!(!fits(&declarations, names.iter().map(String::as_str)));
        assert!(fits(&[], names.iter().map(String::as_str)));
        let mut mask = 0;
        for alias in [false, true] {
            for filled in [false, true] {
                let bit = refusal_bit(alias, filled);
                assert_eq!(mask & bit, 0);
                mask |= bit;
            }
        }
        assert_eq!(mask, 15);
    }

    #[test]
    fn bounded_evidence() {
        assert_eq!(width(1_000_000), 3907);
        for n in 1_u64..=1_000_000 {
            assert!(n.div_ceil(width(n)) <= MAX_BLOCKS);
        }
        let mut blocks = Blocks::new(768);
        for _ in 0..768 {
            blocks.push(&[0; 16]);
        }
        let mut stored:Evidence=serde_json::from_value(serde_json::json!({
            "declarations":[{"fk":"city_id","lookup":"name","key":"id","target":"cities","table":"db:cities","types":["Integer","String"]}],
            "used":[0],"bindings":"0".repeat(64),"signature":"1".repeat(64),"blocks":blocks.finish()
        })).unwrap();
        assert!(fits(&stored.declarations, std::iter::empty()));
        assert_eq!(stored.blocks.len(), 8192);
        assert!(serde_json::to_vec(&stored).unwrap().len() < BUDGET);
        stored.validate(768).unwrap();
        stored.validate(1_000_000).unwrap();
        stored.blocks.pop();
        assert!(matches!(stored.validate(768), Err(BackroomError::Internal(_))));
        stored.blocks.push('!');
        assert!(stored.validate(768).is_err());
        stored.declarations[0].target = "a".repeat(BUDGET);
        assert!(!fits(&stored.declarations, std::iter::empty()));
    }
}
