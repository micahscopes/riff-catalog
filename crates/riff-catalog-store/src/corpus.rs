//! The JSONL corpus: one file per admitted batch, one per stored recipe
//! declaration, plus claims/attestations files. Every line is one
//! self-contained record.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context, Result};
use riff_catalog_claims::{
    Attestation, CLAIMS_SCHEMA_VERSION, Check, Claim, ContentAlgorithm, Link, PredicateMatch,
    Subject,
};
use riff_catalog_core::{
    Digest, Dimension, Graph, GraphHashes, GraphKey, JointDigest, PolicyId, RecipeDecl, Status,
    facet_is_exact,
};
use serde::{Deserialize, Serialize};

use crate::blobs;
use crate::declarations::Declarations;
use crate::subject_index::SubjectIndex;

/// Cheaply decide whether a raw JSONL line is a `Graph` record without parsing
/// it. `Record` is internally tagged (`#[serde(tag = "record")]`) and written
/// compactly, so the tag is the first field on every line. We look only at the
/// start of the line, keeping this O(1) regardless of the graph payload's size
/// (a single graph line can be hundreds of MB), and so that no other record,
/// whatever JSON an extension record holds, is taken for a graph.
fn bytes_start_graph_record(bytes: &[u8]) -> bool {
    bytes.starts_with(b"{\"record\":\"graph\"")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "record", rename_all = "snake_case")]
pub enum Record {
    Artifact {
        artifact_id: String,
        owner: String,
        origin: String,
        label: Option<String>,
    },
    Graph {
        artifact_id: String,
        unit: String,
        level: String,
        name: String,
        status: Status,
        graph_key: GraphKey,
        graph: Graph,
    },
    Digest {
        artifact_id: String,
        owner: String,
        unit: String,
        level: String,
        name: String,
        status: Status,
        mode: String,
        policy_id: PolicyId,
        digests: BTreeMap<Dimension, Digest>,
        /// The bare shape: nodes and edges with no facts.
        shape: Digest,
        /// Pairs of dimensions whose stored digests cannot simply be combined
        /// for this unit (`GraphHashes::mixed_pairs`).
        mixed_pairs: u32,
        /// Joint digests for the dimension sets `mixed_pairs` flags, keyed by
        /// the dimension names joined with `+`. Empty for nearly every unit.
        joint: BTreeMap<String, Digest>,
        /// Where the stored addresses are exact (`GraphHashes::shape_discrete` and
        /// its kin). Omitted when nothing is claimed, and a row written without it
        /// claims nothing.
        #[serde(default, skip_serializing_if = "Exactness::is_empty")]
        exactness: Exactness,
        node_count: usize,
    },
    Claim {
        claim: Claim,
        left_display: String,
        right_display: String,
    },
    Attestation {
        attestation: Attestation,
        subject_display: String,
    },
    /// A directed link between two subjects; never closed, never gating.
    Link {
        link: Link,
        left_display: String,
        right_display: String,
    },
    /// A later check of an earlier claim, attestation or link.
    Check { check: Check },
    /// The declaration the corpus's units of one recipe were admitted under.
    Declaration { declaration: RecipeDecl },
    /// A record of a tool's own, kept beside the ones above. Core stores and
    /// returns it ([`Corpus::extensions`]) and never reads inside `data`. It
    /// never enters a digest, an id, a query result or the subject index. It
    /// is written and replaced with the batch it is written in, like any
    /// other record.
    Extension {
        /// A versioned name chosen by the tool, such as `acme.timing/1`.
        kind: String,
        /// The batch the record belongs to, when the tool wants that tie.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact_id: Option<String>,
        data: serde_json::Value,
    },
}

/// One extension record as read back: see [`Record::Extension`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionRecord {
    pub kind: String,
    pub artifact_id: Option<String>,
    pub data: serde_json::Value,
}

/// An extension kind must be a name: not empty, no control characters.
fn check_extension_kind(kind: &str) -> Result<()> {
    if kind.is_empty() {
        anyhow::bail!("an extension record kind must not be empty");
    }
    if kind.chars().any(char::is_control) {
        anyhow::bail!("an extension record kind must not contain control characters: {kind:?}");
    }
    Ok(())
}

/// The record kinds an older tool wrote that no tool reads any more, with what
/// to tell the reader. A line of one is refused where records are read in
/// full, never reinterpreted.
const RETIRED_KINDS: [(&str, &str); 1] = [(
    "observation",
    "an older riff-catalog-lab tool wrote it, and core no longer has this record kind (a tool now keeps such \
     records as extension records)",
)];

/// For a line that did not parse as a current record: the retired kind it
/// names, if it is one.
fn retired_line(line: &str) -> Option<&'static (&'static str, &'static str)> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let tag = value.get("record")?.as_str()?;
    RETIRED_KINDS.iter().find(|(kind, _)| *kind == tag)
}

fn retired_kind_error(path: &Path, line_no: usize, (kind, why): &(&str, &str)) -> anyhow::Error {
    anyhow::anyhow!("{}:{line_no}: {kind} record: {why}; ingest the corpus again", path.display())
}

/// The record kinds read under [`CLAIMS_SCHEMA_VERSION`] only: a line of
/// another version has no scope, basis or verdict to read, so it is refused
/// where claims are read, never reinterpreted.
const CLAIMS_KINDS: [&str; 4] = ["claim", "attestation", "link", "check"];

impl Record {
    /// For a claims-family record, its kind and its schema version.
    fn claims_family(&self) -> Option<(&'static str, u32)> {
        match self {
            Record::Claim { claim, .. } => Some(("claim", claim.schema_version)),
            Record::Attestation { attestation, .. } => {
                Some(("attestation", attestation.schema_version))
            }
            Record::Link { link, .. } => Some(("link", link.schema_version)),
            Record::Check { check, .. } => Some(("check", check.schema_version)),
            _ => None,
        }
    }
}

/// For a line that did not parse as a current record: the claims-family kind
/// it names and the schema version it carries, if it is one.
fn claims_family_line(line: &str) -> Option<(&'static str, Option<u64>)> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let kind = *CLAIMS_KINDS
        .iter()
        .find(|kind| value.get("record").and_then(|tag| tag.as_str()) == Some(**kind))?;
    let version = value
        .get(kind)
        .and_then(|record| record.get("schema_version"))
        .and_then(|version| version.as_u64());
    Some((kind, version))
}

fn stale_claims_line(
    path: &Path,
    line_no: usize,
    kind: &str,
    version: Option<u64>,
) -> anyhow::Error {
    let found = version.map_or("no schema_version".to_string(), |version| {
        format!("schema_version {version}")
    });
    anyhow::anyhow!(
        "{}:{line_no}: {kind} record has {found}, this tool reads schema_version {CLAIMS_SCHEMA_VERSION}; \
         re-assert from receipts",
        path.display()
    )
}

/// Whether a read of the corpus interprets the claims-family lines. A read
/// that only needs digest rows or declarations skips them, so a corpus that
/// holds records of another version still answers digest queries.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClaimsLines {
    Read,
    Skip,
}

/// What a stored digest row says about where its addresses are exact, kept
/// beside the digests and never hashed. A row written before these existed
/// reads as claiming nothing, which is safe: no address is claimed exact
/// without them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exactness {
    /// `GraphHashes::shape_discrete`: the bare-shape colouring gives every node
    /// a colour of its own, so every address of the unit is exact.
    #[serde(default, skip_serializing_if = "is_false")]
    pub shape_discrete: bool,
    /// `GraphHashes::graph_discrete`: the dimensions whose whole-graph
    /// colouring gives every node a colour of its own.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub graph_discrete: BTreeSet<Dimension>,
    /// The keys, as in the row's `joint` map, of the joint digests whose
    /// colouring gives every node a colour of its own (`JointDigest::discrete`).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub joint_discrete: BTreeSet<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl Exactness {
    /// The bits of one hashing run and of its joint passes.
    pub fn of(hashes: &GraphHashes, joint: &BTreeMap<String, JointDigest>) -> Self {
        Self {
            shape_discrete: hashes.shape_discrete,
            graph_discrete: hashes.graph_discrete.clone(),
            joint_discrete: joint
                .iter()
                .filter(|(_, pass)| pass.discrete)
                .map(|(key, _)| key.clone())
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether the address at these dimensions is exact; see
    /// `GraphHashes::facet_exact` for what that means. `mixed_pairs` is the
    /// row's mask. The dimensions must be ones the row has.
    pub fn facet_exact(&self, mixed_pairs: u32, dimensions: &BTreeSet<Dimension>) -> bool {
        facet_is_exact(mixed_pairs, self.shape_discrete, &self.graph_discrete, &self.joint_discrete, dimensions)
    }

    /// The joint digests of a row, split from their bits: the map the row
    /// keeps, and its [`Exactness`] beside the hashes'.
    pub fn split(
        hashes: &GraphHashes,
        passes: BTreeMap<String, JointDigest>,
    ) -> (BTreeMap<String, Digest>, Self) {
        let exactness = Self::of(hashes, &passes);
        (passes.into_iter().map(|(key, pass)| (key, pass.digest)).collect(), exactness)
    }
}

/// A digest row as used by every query command.
#[derive(Clone, Debug)]
#[allow(dead_code)] // unit/level/mode are part of the row schema even where unread
pub struct DigestRow {
    pub artifact_id: String,
    pub owner: String,
    pub unit: String,
    pub level: String,
    pub name: String,
    pub status: Status,
    pub mode: String,
    pub policy_id: PolicyId,
    pub digests: BTreeMap<Dimension, Digest>,
    pub mixed_pairs: u32,
    pub joint: BTreeMap<String, Digest>,
    /// Where the stored addresses are exact; see [`Exactness`]. Empty for a row
    /// written without it.
    pub exactness: Exactness,
}

/// A persisted graph plus the corpus coordinates that identify it.
#[derive(Clone, Debug)]
pub struct GraphRow {
    pub artifact_id: String,
    pub unit: String,
    pub name: String,
    pub status: Status,
    pub graph_key: GraphKey,
    pub graph: Graph,
}

pub struct Corpus {
    pub dir: PathBuf,
    declarations: Declarations,
    /// The subject index, built on first use and dropped by every write made
    /// through this corpus. Behind a mutex because `append` takes `&self`.
    index: Mutex<Option<Arc<SubjectIndex>>>,
}

/// A short, human-readable name for a subject, for the display fields of a
/// stored link.
pub fn subject_label(subject: &Subject) -> String {
    match subject {
        Subject::Address(_) => format!("address {}", subject.subject_id().display_short()),
        Subject::Content { algorithm, media, digest } => {
            format!("{} {media} {}", algorithm.as_str(), digest.display_short())
        }
        Subject::Fragment { kind, digest, .. } => {
            format!("fragment {} {}", kind.as_str(), digest.display_short())
        }
    }
}

/// The file a recipe's declaration is stored in.
fn declaration_stem(recipe: &str) -> String {
    format!("declaration-{}", file_safe(recipe))
}

/// A file-name-safe rendering of a label, made unique by a short hash of the
/// label itself so that two labels never share a file.
pub fn file_safe(label: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let readable: String =
        label.chars().take(80).map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect();
    format!("{readable}-{}", &hex::encode(Sha256::digest(label.as_bytes()))[..10])
}

impl Corpus {
    /// Open a corpus directory, creating it when absent, and read the
    /// declarations stored in it.
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)
            .with_context(|| format!("creating corpus dir {}", dir.display()))?;
        let mut corpus = Self {
            dir: dir.to_path_buf(),
            declarations: Declarations::default(),
            index: Mutex::new(None),
        };
        for record in corpus.read_records(ClaimsLines::Skip)? {
            if let Record::Declaration { declaration } = record {
                corpus.declarations.declare(declaration)?;
            }
        }
        Ok(corpus)
    }

    /// The declarations this corpus admits units under.
    pub fn declarations(&self) -> &Declarations {
        &self.declarations
    }

    /// Declare a recipe. A declaration that differs from the one the corpus
    /// already holds units under is refused: those units were checked and
    /// hashed under the stored one.
    pub fn declare(&mut self, decl: RecipeDecl) -> Result<()> {
        let recipe = decl.recipe.as_str().to_string();
        self.declarations
            .declare(decl)
            .with_context(|| format!("corpus {} was built under another declaration of {recipe}", self.dir.display()))
    }

    /// Append records (claims/attestations: genuinely accumulating logs).
    pub fn append(&self, file_stem: &str, records: &[Record]) -> Result<()> {
        self.write(file_stem, records, true)
    }

    /// Replace an artifact's records wholesale: re-ingesting the same
    /// artifact is idempotent instead of doubling every digest row and
    /// skewing bucket/overlap statistics (external review pass 2, P2).
    pub fn replace(&self, file_stem: &str, records: &[Record]) -> Result<()> {
        self.write(file_stem, records, false)
    }

    /// Append links to the `links` file, the one the claims commands and the
    /// tests read them from. The display fields are generated from the
    /// subjects; a caller that has better names writes `Record::Link` through
    /// [`Corpus::append`].
    pub fn append_links(&self, links: &[Link]) -> Result<()> {
        if links.is_empty() {
            return Ok(());
        }
        let records: Vec<Record> = links
            .iter()
            .map(|link| Record::Link {
                link: link.clone(),
                left_display: subject_label(&link.left),
                right_display: subject_label(&link.right),
            })
            .collect();
        self.append("links", &records)
    }

    /// Store `bytes` under `blobs/<algorithm>/<hex>` and return their digest.
    /// Bytes already stored are not rewritten.
    pub fn put_blob(&self, algorithm: ContentAlgorithm, bytes: &[u8]) -> Result<Digest> {
        blobs::put_blob(&self.dir, algorithm, bytes)
    }

    /// The bytes stored under `digest`, `None` when there is no such blob, and
    /// an error when the file is unreadable or its bytes do not hash to its
    /// name.
    pub fn get_blob(&self, algorithm: ContentAlgorithm, digest: &Digest) -> Result<Option<Vec<u8>>> {
        blobs::get_blob(&self.dir, algorithm, digest)
    }

    /// The subject index: built from the records on first use, kept until this
    /// corpus writes again. A record written by another process, or by hand,
    /// after the index was built is not seen until a new `Corpus` is opened.
    fn subject_index(&self) -> Result<Arc<SubjectIndex>> {
        // The lock is held while building, so a write that follows (and then
        // drops the index) cannot be undone by a build that read older files.
        let mut slot = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = slot.as_ref() {
            return Ok(Arc::clone(index));
        }
        let index = Arc::new(SubjectIndex::build(self.load_non_graph_records()?));
        *slot = Some(Arc::clone(&index));
        Ok(index)
    }

    fn drop_subject_index(&self) {
        *self.index.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The links whose left subject has this subject id and whose relation
    /// `wanted` matches, in link id order.
    pub fn links_from(&self, subject_id: &Digest, wanted: &PredicateMatch) -> Result<Vec<Link>> {
        Ok(self.subject_index()?.links_from(subject_id, wanted))
    }

    /// The links whose right subject has this subject id and whose relation
    /// `wanted` matches, in link id order.
    pub fn links_to(&self, subject_id: &Digest, wanted: &PredicateMatch) -> Result<Vec<Link>> {
        Ok(self.subject_index()?.links_to(subject_id, wanted))
    }

    /// The attestations about this subject id, in attestation id order.
    pub fn attestations_about(&self, subject_id: &Digest) -> Result<Vec<Attestation>> {
        Ok(self.subject_index()?.attestations_about(subject_id))
    }

    fn write(&self, file_stem: &str, records: &[Record], append: bool) -> Result<()> {
        // Whatever the outcome, the files may have changed.
        let written = self.write_records(file_stem, records, append);
        self.drop_subject_index();
        written
    }

    fn write_records(&self, file_stem: &str, records: &[Record], append: bool) -> Result<()> {
        for record in records {
            if let Record::Extension { kind, .. } = record {
                check_extension_kind(kind)?;
            }
        }
        // Store the declaration of every recipe these records hold units of,
        // before the units themselves.
        let recipes: std::collections::BTreeSet<&str> = records
            .iter()
            .filter_map(|record| match record {
                Record::Graph { level, .. } => Some(level.as_str()),
                _ => None,
            })
            .collect();
        for recipe in recipes {
            let Some(declaration) = self.declarations.get(recipe) else { continue };
            let path = self.dir.join(format!("{}.jsonl", declaration_stem(recipe)));
            if !path.exists() {
                self.write_file(&path, &[Record::Declaration { declaration: declaration.clone() }], false)?;
            }
        }
        self.write_file(&self.dir.join(format!("{file_stem}.jsonl")), records, append)
    }

    /// Write one file. A replacement is written beside the file and renamed
    /// over it, so a failure leaves the earlier contents in place.
    fn write_file(&self, path: &Path, records: &[Record], append: bool) -> Result<()> {
        let target = if append { path.to_path_buf() } else { path.with_extension("jsonl.tmp") };
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(append)
            .write(true)
            .truncate(!append)
            .open(&target)
            .with_context(|| format!("opening {}", target.display()))?;
        let mut writer = BufWriter::new(file);
        for record in records {
            serde_json::to_writer(&mut writer, record)?;
            writer.write_all(b"\n")?;
        }
        writer
            .flush()
            .with_context(|| format!("flushing {}", target.display()))?;
        drop(writer);
        if !append {
            std::fs::rename(&target, path).with_context(|| format!("replacing {}", path.display()))?;
        }
        Ok(())
    }

    /// Load every record except `Graph`. Digest/claim/attestation queries never
    /// read the graph payloads, which dominate the corpus on disk (hundreds of
    /// MB), so skipping them before JSON parsing turns a multi-second full-corpus
    /// load into a cheap one. (Graph records are still persisted by `ingest`;
    /// add a graph-aware loader if a graph-level query ever needs them.)
    ///
    /// Refuses a claim, attestation, link or check whose schema version is not
    /// [`CLAIMS_SCHEMA_VERSION`], naming the file and line.
    pub fn load_non_graph_records(&self) -> Result<Vec<Record>> {
        self.read_records(ClaimsLines::Read)
    }

    fn read_records(&self, claims: ClaimsLines) -> Result<Vec<Record>> {
        let mut records = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Ok(records);
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            let file = std::fs::File::open(&path)?;
            let mut reader = BufReader::new(file);
            let mut line_no = 0usize;
            loop {
                let prefix = reader.fill_buf()?;
                if prefix.is_empty() {
                    break;
                }
                line_no += 1;
                if bytes_start_graph_record(prefix) {
                    // Graph records can be close to a gigabyte because JSONL
                    // stores one graph on one line. Discard the line directly
                    // from the buffered reader instead of allocating it merely
                    // to discover the tag and skip it.
                    loop {
                        let available = reader.fill_buf()?;
                        if available.is_empty() {
                            break;
                        }
                        match available.iter().position(|byte| *byte == b'\n') {
                            Some(end) => {
                                reader.consume(end + 1);
                                break;
                            }
                            None => {
                                let length = available.len();
                                reader.consume(length);
                            }
                        }
                    }
                    continue;
                }
                let mut line = String::new();
                reader.read_line(&mut line)?;
                if line.trim().is_empty() {
                    continue;
                }
                let record = match serde_json::from_str::<Record>(&line) {
                    Ok(record) => record,
                    Err(error) => match claims_family_line(&line) {
                        // Another version does not parse as the current types;
                        // say that, not which field is missing.
                        Some((kind, version))
                            if version != Some(u64::from(CLAIMS_SCHEMA_VERSION)) =>
                        {
                            if claims == ClaimsLines::Skip {
                                continue;
                            }
                            return Err(stale_claims_line(&path, line_no, kind, version));
                        }
                        // A malformed current line is for the claims readers to report.
                        Some(_) if claims == ClaimsLines::Skip => continue,
                        _ => {
                            // A kind no tool reads any more is a format change,
                            // not a malformed line; a digest-only read goes on.
                            if let Some(retired) = retired_line(&line) {
                                if claims == ClaimsLines::Skip {
                                    continue;
                                }
                                return Err(retired_kind_error(&path, line_no, retired));
                            }
                            return Err(error).with_context(|| {
                                format!("parsing {}:{}", path.display(), line_no)
                            });
                        }
                    },
                };
                if let Some((kind, version)) = record.claims_family() {
                    if claims == ClaimsLines::Skip {
                        continue;
                    }
                    if version != CLAIMS_SCHEMA_VERSION {
                        return Err(stale_claims_line(
                            &path,
                            line_no,
                            kind,
                            Some(u64::from(version)),
                        ));
                    }
                }
                records.push(record);
            }
        }
        Ok(records)
    }

    /// The extension records of this kind, in the order the corpus's files
    /// and the records in them are read. Core does not look inside `data`.
    /// Refuses a corpus holding a record of a retired kind, or a claims-family
    /// line of another schema version, like [`Corpus::load_non_graph_records`].
    pub fn extensions(&self, kind: &str) -> Result<Vec<ExtensionRecord>> {
        check_extension_kind(kind)?;
        Ok(self
            .load_non_graph_records()?
            .into_iter()
            .filter_map(|record| match record {
                Record::Extension { kind: record_kind, artifact_id, data } if record_kind == kind => {
                    Some(ExtensionRecord { kind: record_kind, artifact_id, data })
                }
                _ => None,
            })
            .collect())
    }

    pub fn digest_rows(&self, unit: &str, mode: &str) -> Result<Vec<DigestRow>> {
        self.digest_rows_filtered(Some(unit), Some(mode))
    }

    /// Stream graph records matching one lowering level and selector. Graph
    /// records can be very large, so this reads one JSONL record at a time.
    pub fn graph_rows(
        &self,
        level: &str,
        selector: &str,
        unit: Option<&str>,
        name: Option<&str>,
    ) -> Result<Vec<GraphRow>> {
        self.graph_rows_where(level, unit, name, |row| matches_graph_selector(row, selector))
    }

    /// Like [`Corpus::graph_rows`], keeping the graph records `keep` accepts
    /// instead of those a selector matches.
    pub fn graph_rows_where(
        &self,
        level: &str,
        unit: Option<&str>,
        name: Option<&str>,
        keep: impl Fn(&GraphRow) -> bool,
    ) -> Result<Vec<GraphRow>> {
        let mut rows = Vec::new();
        let level_marker = format!("\"level\":{}", serde_json::to_string(level)?);
        let unit_marker = unit
            .map(serde_json::to_string)
            .transpose()?
            .map(|unit| format!("\"unit\":{unit}"));
        let name_marker = name
            .map(serde_json::to_string)
            .transpose()?
            .map(|name| format!("\"name\":{name}"));
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Ok(rows);
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_none_or(|extension| extension != "jsonl")
            {
                continue;
            }
            let file = std::fs::File::open(&path)
                .with_context(|| format!("opening {}", path.display()))?;
            for (line_no, line) in BufReader::new(file).lines().enumerate() {
                let line =
                    line.with_context(|| format!("reading {}:{}", path.display(), line_no + 1))?;
                if line.trim().is_empty()
                    || !bytes_start_graph_record(line.as_bytes())
                    || !line.contains(&level_marker)
                    || unit_marker
                        .as_ref()
                        .is_some_and(|marker| !line.contains(marker))
                    || name_marker
                        .as_ref()
                        .is_some_and(|marker| !line.contains(marker))
                {
                    continue;
                }
                let record: Record = serde_json::from_str(&line)
                    .with_context(|| format!("parsing {}:{}", path.display(), line_no + 1))?;
                let Record::Graph {
                    artifact_id,
                    unit: row_unit,
                    level: row_level,
                    name: row_name,
                    status,
                    graph_key,
                    graph,
                } = record
                else {
                    continue;
                };
                if row_level != level
                    || unit.is_some_and(|unit| row_unit != unit)
                    || name.is_some_and(|name| row_name != name)
                {
                    continue;
                }
                let row = GraphRow {
                    artifact_id,
                    unit: row_unit,
                    name: row_name,
                    status,
                    graph_key,
                    graph,
                };
                if keep(&row) {
                    rows.push(row);
                }
            }
        }
        rows.sort_by(|left, right| {
            left.artifact_id
                .cmp(&right.artifact_id)
                .then_with(|| left.unit.cmp(&right.unit))
                .then_with(|| left.name.cmp(&right.name))
                .then_with(|| left.graph_key.cmp(&right.graph_key))
        });
        Ok(rows)
    }

    /// Digest rows with optional unit/mode filters (`None` = all). The
    /// unfiltered form feeds `root`, which commits to the whole corpus.
    pub fn digest_rows_filtered(
        &self,
        unit: Option<&str>,
        mode: Option<&str>,
    ) -> Result<Vec<DigestRow>> {
        Ok(self
            .read_records(ClaimsLines::Skip)?
            .into_iter()
            .filter_map(|record| match record {
                Record::Digest {
                    artifact_id,
                    owner,
                    unit: row_unit,
                    level,
                    name,
                    status,
                    mode: row_mode,
                    policy_id,
                    digests,
                    mixed_pairs,
                    joint,
                    exactness,
                    ..
                } if unit.is_none_or(|unit| row_unit == unit)
                    && mode.is_none_or(|mode| row_mode == mode) =>
                {
                    Some(DigestRow {
                        artifact_id,
                        owner,
                        unit: row_unit,
                        level,
                        name,
                        status,
                        mode: row_mode,
                        policy_id,
                        digests,
                        mixed_pairs,
                        joint,
                        exactness,
                    })
                }
                _ => None,
            })
            .collect())
    }

    /// Every claim; refuses a corpus holding a claims-family line of another
    /// schema version (see [`Corpus::load_non_graph_records`]).
    pub fn claims(&self) -> Result<Vec<Claim>> {
        Ok(self
            .load_non_graph_records()?
            .into_iter()
            .filter_map(|record| match record {
                Record::Claim { claim, .. } => Some(claim),
                _ => None,
            })
            .collect())
    }

    pub fn attestations(&self) -> Result<Vec<Attestation>> {
        Ok(self
            .load_non_graph_records()?
            .into_iter()
            .filter_map(|record| match record {
                Record::Attestation { attestation, .. } => Some(attestation),
                _ => None,
            })
            .collect())
    }

    pub fn links(&self) -> Result<Vec<Link>> {
        Ok(self
            .load_non_graph_records()?
            .into_iter()
            .filter_map(|record| match record {
                Record::Link { link, .. } => Some(link),
                _ => None,
            })
            .collect())
    }

    pub fn checks(&self) -> Result<Vec<Check>> {
        Ok(self
            .load_non_graph_records()?
            .into_iter()
            .filter_map(|record| match record {
                Record::Check { check } => Some(check),
                _ => None,
            })
            .collect())
    }
}

/// Selector: case-sensitive substring over owner, name, and artifact id.
/// The combined form `owner-part::name-part` requires both to match; a
/// name part starting with `=` is an exact name match.
pub fn matches_selector(row: &DigestRow, selector: &str) -> bool {
    if let Some((owner_part, name_part)) = selector.split_once("::") {
        let name_matches = match name_part.strip_prefix('=') {
            Some(exact) => row.name == exact,
            None => row.name.contains(name_part),
        };
        return row.owner.contains(owner_part) && name_matches;
    }
    row.owner.contains(selector)
        || row.name.contains(selector)
        || row.artifact_id.contains(selector)
}

fn matches_graph_selector(row: &GraphRow, selector: &str) -> bool {
    let owner = row.graph_key.owner.owner();
    if let Some((owner_part, name_part)) = selector.split_once("::") {
        let name_matches = match name_part.strip_prefix('=') {
            Some(exact) => row.name == exact,
            None => row.name.contains(name_part),
        };
        return owner.contains(owner_part) && name_matches;
    }
    owner.contains(selector) || row.name.contains(selector) || row.artifact_id.contains(selector)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(id: &str) -> Record {
        Record::Artifact {
            artifact_id: id.to_owned(),
            owner: format!("owner:{id}"),
            origin: format!("origin:{id}"),
            label: None,
        }
    }

    #[test]
    fn buffered_replace_and_append_are_fully_persisted() {
        let directory =
            std::env::temp_dir().join(format!("riffcat-buffered-corpus-{}", std::process::id()));
        if directory.exists() {
            std::fs::remove_dir_all(&directory).unwrap();
        }
        let corpus = Corpus::open(&directory).unwrap();
        corpus.replace("records", &[artifact("first")]).unwrap();
        corpus.append("records", &[artifact("second")]).unwrap();

        let text = std::fs::read_to_string(directory.join("records.jsonl")).unwrap();
        let records = text
            .lines()
            .map(|line| serde_json::from_str::<Record>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(records.len(), 2);
        assert!(matches!(
            &records[0],
            Record::Artifact { artifact_id, .. } if artifact_id == "first"
        ));
        assert!(matches!(
            &records[1],
            Record::Artifact { artifact_id, .. } if artifact_id == "second"
        ));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn non_graph_reader_stream_discards_large_graph_records() {
        let directory =
            std::env::temp_dir().join(format!("riffcat-streamed-corpus-{}", std::process::id()));
        if directory.exists() {
            std::fs::remove_dir_all(&directory).unwrap();
        }
        let corpus = Corpus::open(&directory).unwrap();
        let path = directory.join("records.jsonl");
        let mut writer = BufWriter::new(std::fs::File::create(&path).unwrap());
        writer
            .write_all(b"{\"record\":\"graph\",\"padding\":\"")
            .unwrap();
        writer.write_all(&vec![b'x'; 1024 * 1024]).unwrap();
        writer.write_all(b"\"}\n").unwrap();
        serde_json::to_writer(&mut writer, &artifact("after-graph")).unwrap();
        writer.write_all(b"\n").unwrap();
        writer.flush().unwrap();

        let records = corpus.load_non_graph_records().unwrap();
        assert_eq!(records.len(), 1);
        assert!(matches!(
            &records[0],
            Record::Artifact { artifact_id, .. } if artifact_id == "after-graph"
        ));
        std::fs::remove_dir_all(directory).unwrap();
    }
}
