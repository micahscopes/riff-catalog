//! The per-node digests `diff --nodes` needs, kept in the corpus directory so
//! that a repeated diff does not hash again.
//!
//! An entry is a pure function of its key: the kind of digests, the hash policy,
//! the content of the stored graph and the set of dimensions. It is the file
//! `node-digests/<hex>` of the corpus directory, where `<hex>` is a digest of
//! the key, and holds the key again, a format version and the value with a
//! digest of its text. An entry is used only when all of that agrees with what
//! is asked for; a missing, unreadable, damaged or stale entry is computed
//! again and written over. A file per key needs no index, so two writers cannot
//! lose each other's entries, and the directory can be deleted at any time.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result};
use riff_catalog_core::meta::MetaRecord;
use riff_catalog_core::{Digest, Dimension, Graph, PolicyId, blake3_content_digest};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::blobs;

/// Bumped when the layout of an entry or of a value changes.
const VERSION: u32 = 1;

/// The directory of entries under the corpus directory.
const DIR: &str = "node-digests";

/// A stored graph, with the digest of its content found when first needed.
pub struct Stored<'a> {
    pub graph: &'a Graph,
    id: OnceCell<Digest>,
}

impl<'a> Stored<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        Self { graph, id: OnceCell::new() }
    }

    /// The digest of the graph's serialized content.
    fn id(&self) -> Result<Digest> {
        if let Some(id) = self.id.get() {
            return Ok(*id);
        }
        let bytes = serde_json::to_vec(self.graph).context("serializing a graph to name its cache entries")?;
        Ok(*self.id.get_or_init(|| blake3_content_digest(&bytes)))
    }
}

/// What an entry is a function of.
#[derive(Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
struct Key {
    /// What the value holds, such as `bound` or `match`.
    kind: String,
    policy: PolicyId,
    graph: Digest,
    dimensions: BTreeSet<Dimension>,
}

impl Key {
    /// The file name: a digest of every field of the key.
    fn name(&self) -> String {
        let mut record = MetaRecord::new("riffcat.node-digests");
        record.push_u32(VERSION).push_str(&self.kind).push_digest(&self.policy).push_digest(&self.graph);
        record.push_u32(self.dimensions.len() as u32);
        for dimension in &self.dimensions {
            record.push_str(dimension.as_str());
        }
        record.finish().to_hex()
    }
}

#[derive(Serialize, serde::Deserialize)]
struct Entry<T> {
    version: u32,
    key: Key,
    /// The digest of the value's serialized text.
    check: Digest,
    value: T,
}

fn check_of<T: Serialize>(value: &T) -> Result<Digest> {
    Ok(blake3_content_digest(&serde_json::to_vec(value)?))
}

/// Where entries are kept: the directory of a corpus, or nowhere.
#[derive(Clone, Copy)]
pub struct NodeCache<'a> {
    dir: Option<&'a Path>,
}

impl<'a> NodeCache<'a> {
    /// Entries under `dir`, a corpus directory.
    pub fn in_corpus(dir: &'a Path) -> Self {
        Self { dir: Some(dir) }
    }

    /// No entries: every value is computed.
    pub fn off() -> Self {
        Self { dir: None }
    }

    /// The value for this key: the entry when it is whole and agrees with the
    /// key and with `valid`, otherwise what `compute` makes, which is then
    /// written as the entry. A failure to write is not an error, since the value
    /// is right and the cache is only a shortcut.
    pub fn fetch<T: Serialize + DeserializeOwned>(
        &self,
        kind: &str,
        policy: PolicyId,
        graph: &Stored<'_>,
        dimensions: &BTreeSet<Dimension>,
        valid: impl Fn(&T) -> bool,
        compute: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let Some(dir) = self.dir else {
            return compute();
        };
        let key = Key { kind: kind.to_string(), policy, graph: graph.id()?, dimensions: dimensions.clone() };
        let name = key.name();
        let path = dir.join(DIR).join(&name);
        if let Some(entry) = std::fs::read(&path).ok().and_then(|bytes| serde_json::from_slice::<Entry<T>>(&bytes).ok())
            && entry.version == VERSION
            && entry.key == key
            && valid(&entry.value)
            && check_of(&entry.value).is_ok_and(|check| check == entry.check)
        {
            return Ok(entry.value);
        }
        let value = compute()?;
        let entry = Entry { version: VERSION, key, check: check_of(&value)?, value: &value };
        let _ = serde_json::to_vec(&entry).map(|bytes| blobs::write_atomic(&path, &name, &bytes));
        Ok(value)
    }
}
