use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use riff_catalog_core::Digest;
use riff_catalog_core::meta::MetaRecord;

use crate::CLAIMS_SCHEMA_VERSION;
use crate::check::CheckTarget;
use crate::claim::Witness;
use crate::scope::{Acceptance, Basis, Predicate, Scope, Verdict};
use crate::subject::Subject;
use crate::support::{Evidence, PredicateMatch, RefutedTargets, Support, support};

/// A unary, witnessed property of one subject:
/// `subject attests property P, within scope, on basis, witnessed by W`: the
/// gating direction of invariant I13, and a link with one end. Structural
/// hashing cannot see "verified-total" or "memory-safe"; attestations carry
/// such guarantees, and guarantee-bearing queries exclude whatever lacks them.
/// A refuted attestation never permits anything, and blocks the gate for its
/// subject and property (invariant L6, [`support()`]).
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

    /// What the support rule reads of this attestation. `subject_exact` is
    /// [`Subject::is_exact_given`] for this attestation's subject.
    pub fn evidence(&self, subject_exact: bool) -> Evidence<'_> {
        Evidence {
            kind: CheckTarget::Attestation,
            id: self.attestation_id(),
            predicate: &self.property,
            scope: &self.scope,
            verdict: self.verdict,
            basis: self.basis,
            subject_exact,
        }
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

    /// What the attestations of one subject (`subject` is a subject id) say
    /// about a property, by the rule in [`support()`]. `exact` holds the
    /// subject ids of the address subjects the caller knows to be exact (see
    /// [`Subject::is_exact_given`]).
    pub fn support_for(
        &self,
        wanted: &PredicateMatch,
        subject: &Digest,
        accept: &Acceptance,
        refuted: &RefutedTargets,
        exact: &BTreeSet<Digest>,
    ) -> Support {
        support(
            self.attestations
                .values()
                .filter(|attestation| attestation.subject.subject_id() == *subject)
                .map(|attestation| attestation.evidence(attestation.subject.is_exact_given(exact))),
            wanted,
            accept,
            refuted,
        )
    }

    /// The gate: does this subject carry the property, on evidence `accept`
    /// counts and with nothing refuting it?
    pub fn permits(
        &self,
        wanted: &PredicateMatch,
        subject: &Digest,
        accept: &Acceptance,
        refuted: &RefutedTargets,
        exact: &BTreeSet<Digest>,
    ) -> bool {
        self.support_for(wanted, subject, accept, refuted, exact) == Support::Supported
    }

    /// The gate over every attested subject: those that carry the property
    /// and those blocked by a refuting record. A subject with neither is in
    /// neither set, and is in [`Gate::inexact`] when only the exactness rule
    /// keeps it out.
    pub fn gate(
        &self,
        wanted: &PredicateMatch,
        accept: &Acceptance,
        refuted: &RefutedTargets,
        exact: &BTreeSet<Digest>,
    ) -> Gate {
        let relaxed = Acceptance {
            exact_bases: BTreeSet::new(),
            ..accept.clone()
        };
        let mut by_subject: BTreeMap<Digest, Vec<Evidence<'_>>> = BTreeMap::new();
        for attestation in self.attestations.values() {
            by_subject
                .entry(attestation.subject.subject_id())
                .or_default()
                .push(attestation.evidence(attestation.subject.is_exact_given(exact)));
        }
        let mut gate = Gate::default();
        for (subject, records) in by_subject {
            match support(records.iter().copied(), wanted, accept, refuted) {
                Support::Supported => {
                    gate.permitted.insert(subject);
                }
                Support::Refuted(_) => {
                    gate.blocked.insert(subject);
                }
                Support::Unsupported => {
                    if support(records, wanted, &relaxed, refuted) == Support::Supported {
                        gate.inexact.insert(subject);
                    }
                }
            }
        }
        gate
    }
}

/// The result of [`AttestationSet::gate`], as subject ids.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// Subjects that carry the property.
    pub permitted: BTreeSet<Digest>,
    /// Subjects with a refuting record for the property, which carry nothing.
    pub blocked: BTreeSet<Digest>,
    /// Subjects that are neither permitted nor blocked, and would be permitted
    /// if no basis needed an exact subject: a proof about an address that is
    /// not exact is the only thing between them and the property.
    pub inexact: BTreeSet<Digest>,
}
