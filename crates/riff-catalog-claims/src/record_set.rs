use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use riff_catalog_core::Digest;

/// A record that is named by a digest of its own content, such as a claim id,
/// an attestation id or a link id.
pub trait Identified {
    fn record_id(&self) -> Digest;
}

/// Deduplicating set of records, keyed by record id. Iterates in id order.
///
/// [`crate::ClaimSet`], [`crate::AttestationSet`] and [`crate::LinkSet`] are
/// this set at one record type each, with the readers that belong to that type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RecordSet<R> {
    records: BTreeMap<Digest, R>,
}

impl<R> Default for RecordSet<R> {
    fn default() -> Self {
        Self {
            records: BTreeMap::new(),
        }
    }
}

impl<R: Identified> RecordSet<R> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns false if an identical record (same id) was already present.
    pub fn insert(&mut self, record: R) -> bool {
        self.records.insert(record.record_id(), record).is_none()
    }
}

impl<R> RecordSet<R> {
    pub fn iter(&self) -> impl Iterator<Item = (&Digest, &R)> {
        self.records.iter()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn get(&self, record_id: &Digest) -> Option<&R> {
        self.records.get(record_id)
    }
}
