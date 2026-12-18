use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use riff_catalog_core::Digest;
use riff_catalog_core::meta::MetaRecord;

use crate::CLAIMS_SCHEMA_VERSION;
use crate::check::CheckTarget;
use crate::claim::Witness;
use crate::scope::{Basis, Predicate, Scope, Verdict};
use crate::subject::Subject;
use crate::support::Evidence;

/// `left` is related to `right` by `relation`, within `scope`, on `basis`.
///
/// Directed: a link from B to A is a different record. Never closed: links do
/// not merge classes and do not filter queries (invariant L2). Symmetry,
/// transitivity and composition of relations are declared by whoever reads
/// the links, not by this crate (invariant L3). `note` is display-only and
/// excluded from [`Link::link_id`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub schema_version: u32,
    pub relation: Predicate,
    pub left: Subject,
    pub right: Subject,
    pub scope: Scope,
    pub verdict: Verdict,
    pub basis: Basis,
    pub witness: Witness,
    /// Display only; excluded from the id.
    pub note: Option<String>,
}

impl Link {
    pub fn new(
        relation: Predicate,
        left: Subject,
        right: Subject,
        scope: Scope,
        verdict: Verdict,
        basis: Basis,
        witness: Witness,
    ) -> Self {
        Self {
            schema_version: CLAIMS_SCHEMA_VERSION,
            relation,
            left,
            right,
            scope,
            verdict,
            basis,
            witness,
            note: None,
        }
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// What the support rule reads of this link, for a reader that reports on
    /// links (a status). The rule reads the link's relation as its predicate.
    /// No query gate calls this: links never filter (invariant L2). The caller
    /// says whether it counts a subject of this link as exact.
    pub fn evidence(&self, subject_exact: bool) -> Evidence<'_> {
        Evidence {
            kind: CheckTarget::Link,
            id: self.link_id(),
            predicate: &self.relation,
            scope: &self.scope,
            verdict: self.verdict,
            basis: self.basis,
            subject_exact,
        }
    }

    /// `meta("riffcat.link") u32(version) predicate(relation) digest(left id)
    /// digest(right id) scope verdict basis witness`
    pub fn link_id(&self) -> Digest {
        let mut record = MetaRecord::new("riffcat.link");
        record.push_u32(self.schema_version);
        self.relation.push_into(&mut record);
        record
            .push_digest(&self.left.subject_id())
            .push_digest(&self.right.subject_id());
        self.scope.push_into(&mut record);
        record
            .push_str(self.verdict.as_str())
            .push_str(self.basis.as_str());
        self.witness.push_into(&mut record);
        record.finish()
    }
}

/// Deduplicating set of links, keyed by link id. Holds no closure: reading a
/// set never merges two subjects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSet {
    links: BTreeMap<Digest, Link>,
}

impl LinkSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns false if an identical link (same id) was already present.
    pub fn insert(&mut self, link: Link) -> bool {
        self.links.insert(link.link_id(), link).is_none()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Digest, &Link)> {
        self.links.iter()
    }

    pub fn len(&self) -> usize {
        self.links.len()
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }

    pub fn get(&self, link_id: &Digest) -> Option<&Link> {
        self.links.get(link_id)
    }

    /// Links whose left subject has this subject id (outgoing).
    pub fn from_subject(&self, subject_id: &Digest) -> Vec<(&Digest, &Link)> {
        self.links
            .iter()
            .filter(|(_, link)| link.left.subject_id() == *subject_id)
            .collect()
    }

    /// Links whose right subject has this subject id (incoming).
    pub fn to_subject(&self, subject_id: &Digest) -> Vec<(&Digest, &Link)> {
        self.links
            .iter()
            .filter(|(_, link)| link.right.subject_id() == *subject_id)
            .collect()
    }
}
