//! What a record says it covers and how it was established: the predicate it
//! names, its scope (assumptions and inputs), its basis and its verdict. The
//! same four parts sit on attestations and on links, so a reader that gates on
//! them reads both the same way.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use riff_catalog_core::meta::MetaRecord;
use riff_catalog_core::{Digest, Name};

use crate::error::ClaimsError;

/// A named relation or property, and the digest of its definition. Changing
/// the definition (a new theorem statement, a new harness) gives different
/// records, not an update of the old ones. A reader that wants one definition
/// says so ([`crate::PredicateMatch`]); by name alone it takes every definition
/// of the name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Predicate {
    pub name: Name,
    pub definition: Digest,
}

impl Predicate {
    pub fn new(name: impl Into<String>, definition: Digest) -> Result<Self, ClaimsError> {
        Ok(Self {
            name: Name::new(name, "predicate name").map_err(ClaimsError::Core)?,
            definition,
        })
    }

    /// `str(name) digest(definition)`
    pub(crate) fn push_into(&self, record: &mut MetaRecord) {
        record
            .push_str(self.name.as_str())
            .push_digest(&self.definition);
    }
}

/// The inputs a record covers.
///
/// A listed or generated domain covers at least one input: reading one with a
/// count of 0 is refused, since a record with no inputs behind it would pass a
/// reader that accepts such sets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", try_from = "DomainWire")]
pub enum Domain {
    /// Every input the predicate's definition admits (under the assumptions).
    All,
    /// Exactly the listed inputs: `root` is `set_root` of the input digests.
    Listed { root: Digest, count: u64 },
    /// Inputs drawn by a generator: its digest, the seed and how many.
    Generated {
        generator: Digest,
        seed: u64,
        count: u64,
    },
}

/// A [`Domain`] as written, before the check that it covers an input.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum DomainWire {
    All,
    Listed {
        root: Digest,
        count: u64,
    },
    Generated {
        generator: Digest,
        seed: u64,
        count: u64,
    },
}

impl TryFrom<DomainWire> for Domain {
    type Error = ClaimsError;

    fn try_from(wire: DomainWire) -> Result<Self, ClaimsError> {
        match wire {
            DomainWire::All => Ok(Self::All),
            DomainWire::Listed { root, count } if count > 0 => Ok(Self::Listed { root, count }),
            DomainWire::Generated {
                generator,
                seed,
                count,
            } if count > 0 => Ok(Self::Generated {
                generator,
                seed,
                count,
            }),
            DomainWire::Listed { .. } | DomainWire::Generated { .. } => {
                Err(ClaimsError::EmptyDomain)
            }
        }
    }
}

impl Domain {
    /// Which kind of input set this is, without its root, generator or count.
    pub fn kind(&self) -> DomainKind {
        match self {
            Self::All => DomainKind::All,
            Self::Listed { .. } => DomainKind::Listed,
            Self::Generated { .. } => DomainKind::Generated,
        }
    }
}

/// The kind of input set a record covers: what a reader chooses to rely on,
/// since a finite set of inputs, listed or drawn by a generator, is weaker
/// evidence than every input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DomainKind {
    /// Every input the predicate admits.
    All,
    /// Exactly the listed inputs.
    Listed,
    /// Inputs drawn by a generator.
    Generated,
}

impl DomainKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Listed => "listed",
            Self::Generated => "generated",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::All, Self::Listed, Self::Generated]
            .into_iter()
            .find(|kind| kind.as_str() == text)
    }
}

impl fmt::Display for DomainKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Assumptions and inputs: the conditions under which a record holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    /// Root of the assumption set (`set_root`), or `None` when unconditional.
    pub assumptions: Option<Digest>,
    pub domain: Domain,
}

impl Scope {
    /// No assumptions, every input.
    pub fn unconditional() -> Self {
        Self {
            assumptions: None,
            domain: Domain::All,
        }
    }

    /// ```text
    /// str("scope")
    /// str("assumptions") digest(root) | str("unconditional")
    /// str("all") | str("listed") digest(root) u64(count)
    ///            | str("generated") digest(generator) u64(seed) u64(count)
    /// ```
    pub(crate) fn push_into(&self, record: &mut MetaRecord) {
        record.push_str("scope");
        match &self.assumptions {
            Some(root) => record.push_str("assumptions").push_digest(root),
            None => record.push_str("unconditional"),
        };
        match &self.domain {
            Domain::All => record.push_str("all"),
            Domain::Listed { root, count } => {
                record.push_str("listed").push_digest(root).push_u64(*count)
            }
            Domain::Generated {
                generator,
                seed,
                count,
            } => record
                .push_str("generated")
                .push_digest(generator)
                .push_u64(*seed)
                .push_u64(*count),
        };
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.assumptions {
            Some(root) => write!(f, "modulo {}", root.display_short())?,
            None => f.write_str("unconditional")?,
        }
        match &self.domain {
            Domain::All => f.write_str(", all inputs"),
            Domain::Listed { count, .. } => write!(f, ", {count} listed inputs"),
            Domain::Generated { seed, count, .. } => {
                write!(f, ", {count} generated inputs (seed {seed})")
            }
        }
    }
}

/// How a record was established.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// A proof checked by a proof kernel, with no compiled evaluation.
    Proof,
    /// A kernel proof that relies on compiled evaluation (`native_decide`,
    /// `ofReduceBool`).
    ProofWithEvaluation,
    /// An execution of tests or a differential run.
    Test,
    /// A recorded tool run (a compile, an export, an ingest): it happened,
    /// nothing more.
    Run,
}

impl Basis {
    pub const ALL: [Basis; 4] = [
        Basis::Proof,
        Basis::ProofWithEvaluation,
        Basis::Test,
        Basis::Run,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proof => "proof",
            Self::ProofWithEvaluation => "proof_with_evaluation",
            Self::Test => "test",
            Self::Run => "run",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|basis| basis.as_str() == text)
    }
}

impl fmt::Display for Basis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether the evidence supports the statement or contradicts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Holds,
    Refuted,
}

impl Verdict {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Holds => "holds",
            Self::Refuted => "refuted",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Holds, Self::Refuted]
            .into_iter()
            .find(|verdict| verdict.as_str() == text)
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a reader is willing to rely on. A record outside it is not rejected,
/// only not counted: a gate or a status never treats a conditional, listed or
/// weaker-basis record as unconditional, universal or proved unless the reader
/// said so here (invariant L5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Acceptance {
    /// Assumption roots the reader takes responsibility for.
    pub assumed_roots: BTreeSet<Digest>,
    /// The kinds of input set the reader counts: every input, a listed set, a
    /// generated set. Exactly these, as with `bases`: a reader that counts only
    /// listed sets does not count records about every input.
    pub domains: BTreeSet<DomainKind>,
    /// The bases the reader counts.
    pub bases: BTreeSet<Basis>,
    /// The bases that count only for an exact subject. An attestation about an
    /// address speaks for every graph with that address, and a prover looked at
    /// one graph, so a proof is relied on only where equal addresses mean the
    /// same graph. A test or a run names the inputs it covers and makes no such
    /// step.
    pub exact_bases: BTreeSet<Basis>,
}

impl Default for Acceptance {
    /// No assumption roots, records about every input only, every basis, and
    /// proofs only about exact subjects.
    fn default() -> Self {
        Self {
            assumed_roots: BTreeSet::new(),
            domains: [DomainKind::All].into(),
            bases: Basis::ALL.into_iter().collect(),
            exact_bases: [Basis::Proof, Basis::ProofWithEvaluation].into(),
        }
    }
}

/// The first condition of [`Acceptance`] that a record fails, in the order the
/// conditions are tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// The record's verdict is `refuted`, which never counts as support.
    Refuted,
    /// The record's basis is not one the reader counts.
    BasisNotAccepted,
    /// The record's basis counts only for an exact subject, and the subject is
    /// not exact.
    NeedsExactSubject,
    /// The record is conditional on a root the reader did not assume.
    AssumptionsNotAssumed,
    /// The kind of input set the record covers is not one the reader counts.
    DomainNotAccepted,
}

impl Acceptance {
    /// The first condition a record with this scope, verdict and basis fails,
    /// or `None` when it counts as support. This is the one home of the
    /// conditions: [`Acceptance::accepts`] is defined by it.
    pub fn rejection(
        &self,
        scope: &Scope,
        verdict: Verdict,
        basis: Basis,
        subject_exact: bool,
    ) -> Option<Rejection> {
        if verdict != Verdict::Holds {
            Some(Rejection::Refuted)
        } else if !self.bases.contains(&basis) {
            Some(Rejection::BasisNotAccepted)
        } else if !subject_exact && self.exact_bases.contains(&basis) {
            Some(Rejection::NeedsExactSubject)
        } else if scope
            .assumptions
            .as_ref()
            .is_some_and(|root| !self.assumed_roots.contains(root))
        {
            Some(Rejection::AssumptionsNotAssumed)
        } else if !self.domains.contains(&scope.domain.kind()) {
            Some(Rejection::DomainNotAccepted)
        } else {
            None
        }
    }

    /// Whether a record with this scope, verdict and basis counts as support.
    /// A refuted record never does (invariant L6). `subject_exact` says whether
    /// the record's subject is exact: a basis in `exact_bases` counts only
    /// when it is.
    pub fn accepts(
        &self,
        scope: &Scope,
        verdict: Verdict,
        basis: Basis,
        subject_exact: bool,
    ) -> bool {
        self.rejection(scope, verdict, basis, subject_exact).is_none()
    }
}
