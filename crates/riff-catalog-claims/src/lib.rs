//! riff-catalog-claims: witnessed assertions over subjects.
//!
//! Two shapes, two directions (invariant I13), and a directed record that
//! belongs to neither:
//! - [`Claim`] (binary, `A ≅ B at facet F, witnessed by W`) only ever
//!   *coarsens*: the [`FacetClosure`] union-find merges address classes.
//! - [`Attestation`] (unary, `S attests property P, witnessed by W`) only
//!   ever *filters*: guarantee-bearing queries exclude unattested subjects.
//! - [`Link`] (`A relates to B by R`, directed) only ever *navigates*: it
//!   never enters a closure and never filters a query, so a refinement or a
//!   lowering cannot merge two classes.
//!
//! A [`Subject`] is a graph address, the exact bytes of a file, or a fragment
//! (a node of a graph at a facet). Attestations
//! and links carry a [`Scope`] (assumptions and inputs), a [`Basis`] (proof,
//! test, run) and a [`Verdict`]; a [`Check`] confirms or contradicts an earlier
//! record without rewriting it. Whether such records support a property is
//! decided in one place, [`support()`], for every reader. [`paths()`] reads links
//! along a pattern a reader declares and says how well each chain is supported;
//! it infers no link and stores nothing.
//!
//! The core contract (invariant I11): **claims are inputs, not discoveries.**
//! Nothing here inspects witness payloads — a wrong witness merges, and the
//! merge is attributable via [`FacetClosure::supporting_claims`]. Validity
//! belongs to whoever audits the witness; attributability belongs to us.
//!
//! None of these records enters a graph digest, a node digest, an address or a
//! set root: admitting or deleting them changes no digest row (invariant L1).

mod attest;
mod check;
mod claim;
mod closure;
mod error;
mod link;
mod path;
mod record_set;
mod scope;
mod subject;
mod support;
mod union_find;

pub use attest::{Attestation, AttestationSet, Gate};
pub use check::{Check, CheckTarget};
pub use claim::{Claim, ClaimSet, Relation, Witness};
pub use closure::{ClaimGatedIndex, ClaimGatedLookup, FacetClosure};
pub use error::ClaimsError;
pub use link::{Link, LinkSet};
pub use record_set::{Identified, RecordSet};
pub use path::{Direction, Leg, Path, Step, closing_leg, diamond, paths};
pub use scope::{Acceptance, Basis, Domain, DomainKind, Predicate, Rejection, Scope, Verdict};
pub use subject::{ContentAlgorithm, FragmentKind, Subject};
pub use support::{Evidence, LeftOut, PredicateMatch, RefutedTargets, Support, left_out, support};

/// v4: fragment subjects (a node of a graph at a facet, named by its node
/// address or its scoped digest). v3: content subjects; links, directed and
/// never closed; scope, basis and verdict on attestations and links; checks. A
/// reader refuses every other version: an older record has no scope, so reading
/// it as unconditional would be exactly the quiet overclaim this system exists
/// to prevent. Records are regenerated from their evidence, not migrated.
pub const CLAIMS_SCHEMA_VERSION: u32 = 4;
