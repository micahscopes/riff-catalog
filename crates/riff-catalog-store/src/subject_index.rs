//! An in-memory index from subject id to what the corpus's records say about
//! it: the attestations about it and the links from and to it. Built from the
//! records the corpus loads; never written, so it cannot disagree with the
//! files except by being older (see `Corpus::subject_index`).

use std::collections::BTreeMap;

use riff_catalog_claims::{Attestation, Link, PredicateMatch};
use riff_catalog_core::Digest;

use crate::corpus::Record;

/// The records about one subject, each set keyed by record id so that a record
/// appended twice is one record and results come out in id order.
#[derive(Default)]
struct SubjectEntry {
    attestations: BTreeMap<Digest, Attestation>,
    from: BTreeMap<Digest, Link>,
    to: BTreeMap<Digest, Link>,
}

#[derive(Default)]
pub(crate) struct SubjectIndex {
    subjects: BTreeMap<Digest, SubjectEntry>,
}

impl SubjectIndex {
    pub(crate) fn build(records: impl IntoIterator<Item = Record>) -> Self {
        let mut index = Self::default();
        for record in records {
            match record {
                Record::Attestation { attestation, .. } => {
                    let subject = attestation.subject.subject_id();
                    index
                        .subjects
                        .entry(subject)
                        .or_default()
                        .attestations
                        .insert(attestation.attestation_id(), attestation);
                }
                Record::Link { link, .. } => {
                    let id = link.link_id();
                    let (left, right) = (link.left.subject_id(), link.right.subject_id());
                    index
                        .subjects
                        .entry(right)
                        .or_default()
                        .to
                        .insert(id, link.clone());
                    index.subjects.entry(left).or_default().from.insert(id, link);
                }
                _ => {}
            }
        }
        index
    }

    pub(crate) fn attestations_about(&self, subject: &Digest) -> Vec<Attestation> {
        self.subjects
            .get(subject)
            .map(|entry| entry.attestations.values().cloned().collect())
            .unwrap_or_default()
    }

    pub(crate) fn links_from(&self, subject: &Digest, wanted: &PredicateMatch) -> Vec<Link> {
        self.subjects
            .get(subject)
            .map(|entry| matching(&entry.from, wanted))
            .unwrap_or_default()
    }

    pub(crate) fn links_to(&self, subject: &Digest, wanted: &PredicateMatch) -> Vec<Link> {
        self.subjects
            .get(subject)
            .map(|entry| matching(&entry.to, wanted))
            .unwrap_or_default()
    }
}

fn matching(links: &BTreeMap<Digest, Link>, wanted: &PredicateMatch) -> Vec<Link> {
    links
        .values()
        .filter(|link| wanted.matches(&link.relation))
        .cloned()
        .collect()
}
