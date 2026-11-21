use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use riff_catalog_core::Digest;
use riff_catalog_core::meta::MetaRecord;

use crate::CLAIMS_SCHEMA_VERSION;
use crate::claim::Witness;
use crate::scope::{Acceptance, Basis, Predicate, Scope, Verdict};
use crate::subject::Subject;

/// A unary, witnessed property of one subject:
/// `subject attests property P, within scope, on basis, witnessed by W` — the
/// gating direction of invariant I13, and a link with one end. Structural
/// hashing cannot see "verified-total" or "memory-safe"; attestations carry
/// such guarantees, and guarantee-bearing queries exclude whatever lacks them.
/// A refuted attestation never permits anything (invariant L6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attestation {
    pub schema_version: u32,
    pub subject: Subject,
    pub property: Predicate,
    pub scope: Scope,
    pub verdict: Verdict,
    pub basis: Basis,
    pub witness: Witness,
    /// Display-only; excluded from the id.
    pub note: Option<String>,
}

impl Attestation {
    pub fn new(
        subject: Subject,
        property: Predicate,
        scope: Scope,
        verdict: Verdict,
        basis: Basis,
        witness: Witness,
    ) -> Self {
        Self {
            schema_version: CLAIMS_SCHEMA_VERSION,
            subject,
            property,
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

    /// `meta("riffcat.attestation") u32(version) digest(subject id)
    /// predicate(property) scope verdict basis witness`
    pub fn attestation_id(&self) -> Digest {
        let mut record = MetaRecord::new("riffcat.attestation");
        record
            .push_u32(self.schema_version)
            .push_digest(&self.subject.subject_id());
        self.property.push_into(&mut record);
        self.scope.push_into(&mut record);
        record
            .push_str(self.verdict.as_str())
            .push_str(self.basis.as_str());
        self.witness.push_into(&mut record);
        record.finish()
    }
}

/// Deduplicating set of attestations, keyed by attestation id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttestationSet {
    attestations: BTreeMap<Digest, Attestation>,
}

impl AttestationSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, attestation: Attestation) -> bool {
        self.attestations
            .insert(attestation.attestation_id(), attestation)
            .is_none()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Digest, &Attestation)> {
        self.attestations.iter()
    }

    pub fn len(&self) -> usize {
        self.attestations.len()
    }

    pub fn is_empty(&self) -> bool {
        self.attestations.is_empty()
    }

    /// Subject ids (`Subject::subject_id`) attested with a property of this
    /// name, among the attestations `accept` counts.
    pub fn subjects_with(&self, property: &str, accept: &Acceptance) -> BTreeSet<Digest> {
        self.attestations
            .values()
            .filter(|attestation| {
                attestation.property.name.as_str() == property
                    && accept.accepts(&attestation.scope, attestation.verdict, attestation.basis)
            })
            .map(|attestation| attestation.subject.subject_id())
            .collect()
    }

    /// The gate: does this subject carry the property, on evidence `accept`
    /// counts? `subject` is a subject id.
    pub fn permits(&self, property: &str, subject: &Digest, accept: &Acceptance) -> bool {
        self.attestations.values().any(|attestation| {
            attestation.property.name.as_str() == property
                && attestation.subject.subject_id() == *subject
                && accept.accepts(&attestation.scope, attestation.verdict, attestation.basis)
        })
    }
}
