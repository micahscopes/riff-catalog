//! In-memory indexes over digest results. Flat entry records on purpose:
//! one entry per JSONL line round-trips through serde with no custom format.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::CatalogError;
use crate::hash::DigestResult;
use crate::key::GraphKey;
use crate::reference::Facet;
use crate::text::Digest;

/// facet-address digest → graphs, under one facet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FacetIndex {
    pub facet: Facet,
    pub entries: Vec<FacetIndexEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FacetIndexEntry {
    pub address: Digest,
    pub graphs: Vec<GraphKey>,
}

impl FacetIndex {
    pub fn from_results(
        facet: Facet,
        results: impl IntoIterator<Item = DigestResult>,
    ) -> Result<Self, CatalogError> {
        let mut by_address = BTreeMap::<Digest, Vec<GraphKey>>::new();
        for result in results {
            let address = result.hashes.facet_address(&facet)?;
            by_address
                .entry(address.address_digest())
                .or_default()
                .push(result.request.graph.clone());
        }
        let entries = by_address
            .into_iter()
            .map(|(address, mut graphs)| {
                graphs.sort_by_key(GraphKey::canonical_key);
                graphs.dedup();
                FacetIndexEntry { address, graphs }
            })
            .collect();
        Ok(Self { facet, entries })
    }

    pub fn bucket(&self, address: &Digest) -> &[GraphKey] {
        self.entries
            .iter()
            .find(|entry| &entry.address == address)
            .map_or(&[], |entry| entry.graphs.as_slice())
    }

    pub fn buckets(&self) -> impl Iterator<Item = &FacetIndexEntry> {
        self.entries.iter()
    }
}
