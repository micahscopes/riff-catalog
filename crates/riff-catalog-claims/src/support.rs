//! When records support a property: one rule, with one home.
//!
//! The query gate reads attestations through [`support`], and a status that
//! reports on links reads them through the same function, so the two cannot
//! disagree about the same evidence. The rule, over the records about one
//! subject that match the predicate asked for:
//!
//! 1. a record that a refuting [`Check`] points at does not count at all;
//! 2. any other refuted record blocks, whatever its scope and basis: a
//!    counterexample stands even when the reader does not count its kind of
//!    evidence as support;
//! 3. otherwise the property is supported when some record holds and the
//!    reader's [`Acceptance`] counts it. A proof counts only when the record's
//!    subject is exact ([`Evidence::subject_exact`]); exactness never affects
//!    refutation.
//!
//! Rule 2 is conservative. A refutation at one listed set of inputs does not
//! contradict a holding record at another listed set, but the reader is then
//! told ([`Support::Refuted`]) rather than left to trust whichever record
//! happens to be counted. A later confirming check does not undo a refuting
//! one: checks carry no order, so a corrected statement is a new record.

use std::collections::BTreeSet;

use riff_catalog_core::Digest;

use crate::check::{Check, CheckTarget};
use serde::Serialize;

use crate::scope::{Acceptance, Basis, Predicate, Rejection, Scope, Verdict};

/// A predicate as a reader asks for it: a name, and optionally the digest of
/// one definition. Without a definition every definition of the name matches;
/// with one, a record under another definition is a different record and
/// neither supports nor refutes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PredicateMatch {
    pub name: String,
    pub definition: Option<Digest>,
}

impl PredicateMatch {
    /// Every definition of this name.
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            definition: None,
        }
    }

    /// Only this definition of the name.
    pub fn defined_as(mut self, definition: Digest) -> Self {
        self.definition = Some(definition);
        self
    }

    pub fn matches(&self, predicate: &Predicate) -> bool {
        predicate.name.as_str() == self.name
            && self
                .definition
                .is_none_or(|definition| definition == predicate.definition)
    }
}

impl From<&str> for PredicateMatch {
    fn from(name: &str) -> Self {
        Self::named(name)
    }
}

/// The records that a refuting check points at, by kind and id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RefutedTargets(BTreeSet<(CheckTarget, Digest)>);

impl RefutedTargets {
    /// No record is refuted by a check.
    pub fn none() -> Self {
        Self::default()
    }

    /// The targets of the checks whose verdict is `Refuted`.
    pub fn from_checks<'a>(checks: impl IntoIterator<Item = &'a Check>) -> Self {
        Self(
            checks
                .into_iter()
                .filter(|check| check.verdict == Verdict::Refuted)
                .map(|check| (check.target_kind, check.target))
                .collect(),
        )
    }

    pub fn contains(&self, kind: CheckTarget, id: &Digest) -> bool {
        self.0.contains(&(kind, *id))
    }
}

/// What the support rule reads of a record. An attestation and a link both
/// have these parts ([`crate::Attestation::evidence`],
/// [`crate::Link::evidence`]).
#[derive(Clone, Copy, Debug)]
pub struct Evidence<'a> {
    /// What kind of record this is, to match a check's `target_kind`.
    pub kind: CheckTarget,
    /// The record's own id, which a check points at.
    pub id: Digest,
    pub predicate: &'a Predicate,
    pub scope: &'a Scope,
    pub verdict: Verdict,
    pub basis: Basis,
    /// Whether the record's subject is exact (see [`crate::Subject::is_exact_given`]),
    /// which decides whether the reader counts a basis that needs one.
    pub subject_exact: bool,
}

/// What the records about one subject say about a property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// Some record holds and the reader counts it, and nothing refutes.
    Supported,
    /// A matching record refutes (the one with the smallest id, if several).
    Refuted(Digest),
    /// No record that the reader counts holds, and none refutes.
    Unsupported,
}

impl Support {
    /// Both of two things hold: the support of a chain made of two parts, or
    /// of the two sides of a diamond. The minimum in the order
    /// `refuted < unsupported < supported`; of two refuted values the one with
    /// the smaller id is kept.
    ///
    /// This is the second operation on supports, beside the evidence join (the
    /// maximum in `unsupported < supported < refuted`, which is how the records
    /// of one subject combine). Evidence for one statement accumulates, so a
    /// refutation outweighs support; parts of one chain must all hold, so a
    /// refutation of any part refutes the chain. `and` is associative,
    /// commutative and idempotent, `Supported` is its identity and `Refuted`
    /// absorbs everything up to the smaller id (tested here, and proved for the
    /// Lean port in `Riffcat.Laws.Support`).
    pub fn and(self, other: Support) -> Support {
        match (self, other) {
            (Support::Refuted(a), Support::Refuted(b)) => Support::Refuted(a.min(b)),
            (Support::Refuted(a), _) | (_, Support::Refuted(a)) => Support::Refuted(a),
            (Support::Unsupported, _) | (_, Support::Unsupported) => Support::Unsupported,
            (Support::Supported, Support::Supported) => Support::Supported,
        }
    }
}

/// The support rule over `records`, which the caller has already limited to one
/// subject. Records whose predicate `wanted` does not match are ignored.
pub fn support<'a>(
    records: impl IntoIterator<Item = Evidence<'a>>,
    wanted: &PredicateMatch,
    accept: &Acceptance,
    refuted: &RefutedTargets,
) -> Support {
    let mut holds = false;
    let mut refuting: Option<Digest> = None;
    for record in records {
        if !wanted.matches(record.predicate) || refuted.contains(record.kind, &record.id) {
            continue;
        }
        match record.verdict {
            Verdict::Refuted => {
                refuting = Some(refuting.map_or(record.id, |first| first.min(record.id)));
            }
            Verdict::Holds => {
                holds |= accept.accepts(
                    record.scope,
                    record.verdict,
                    record.basis,
                    record.subject_exact,
                );
            }
        }
    }
    match refuting {
        Some(id) => Support::Refuted(id),
        None if holds => Support::Supported,
        None => Support::Unsupported,
    }
}

/// Why a record that matches the predicate did not count as support.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOut {
    /// A refuting check points at the record, so it is not evidence at all.
    RemovedByCheck,
    /// The record is itself a refutation: it blocks support instead of giving it.
    Refutes,
    /// See [`Rejection::BasisNotAccepted`].
    BasisNotAccepted,
    /// See [`Rejection::NeedsExactSubject`].
    NeedsExactSubject,
    /// See [`Rejection::AssumptionsNotAssumed`].
    AssumptionsNotAssumed,
    /// See [`Rejection::DomainNotAccepted`].
    DomainNotAccepted,
}

impl LeftOut {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RemovedByCheck => "removed_by_check",
            Self::Refutes => "refutes",
            Self::BasisNotAccepted => "basis_not_accepted",
            Self::NeedsExactSubject => "needs_exact_subject",
            Self::AssumptionsNotAssumed => "assumptions_not_assumed",
            Self::DomainNotAccepted => "domain_not_accepted",
        }
    }
}

/// For a record that matches the predicate (the caller has checked that), why
/// it did not count as support in [`support`], or `None` when it did. It asks
/// the same questions as [`support`] in the same order: a record a check points
/// at is out first, then the conditions of [`Acceptance::rejection`].
pub fn left_out(
    record: &Evidence<'_>,
    accept: &Acceptance,
    refuted: &RefutedTargets,
) -> Option<LeftOut> {
    if refuted.contains(record.kind, &record.id) {
        return Some(LeftOut::RemovedByCheck);
    }
    accept
        .rejection(record.scope, record.verdict, record.basis, record.subject_exact)
        .map(|rejection| match rejection {
            Rejection::Refuted => LeftOut::Refutes,
            Rejection::BasisNotAccepted => LeftOut::BasisNotAccepted,
            Rejection::NeedsExactSubject => LeftOut::NeedsExactSubject,
            Rejection::AssumptionsNotAssumed => LeftOut::AssumptionsNotAssumed,
            Rejection::DomainNotAccepted => LeftOut::DomainNotAccepted,
        })
}
