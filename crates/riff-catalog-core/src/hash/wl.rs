//! Weisfeiler-Leman color refinement inside one strongly-connected component.
//!
//! This replaces the prototype's key-ordered SCC hashing (its anonymity flaw):
//! member ordering inside every payload comes from refined colors and byte-
//! sorted records, never from node keys (invariant I5).
//!
//! Caveat, documented on purpose: 1-WL is incomplete on pathological regular
//! graphs, so anonymous equality means "WL-equivalent under policy", never
//! "isomorphic". Isomorphic components always hash equal (no false splits);
//! adversarial non-isomorphic pairs can collide. The equivalence is the kernel
//! of this function, versioned by the schema. The claims layer cannot repair a
//! collision: claims only merge address classes and never split one. The fold
//! reports the components where two members can end with one colour
//! (`ComponentHash::residual`) and what reaches them (`ComponentHash::tainted`);
//! see `exactness.rs`. Nothing reported is hashed.

use std::collections::{BTreeMap, BTreeSet};

use crate::dimension::Dimension;
use crate::encode;
use crate::error::CatalogError;
use crate::hash::LinkRole;
use crate::policy::HashPolicy;
use crate::text::Digest;

/// An internal edge of the component, in id space.
pub(crate) struct InternalEdge<'g> {
    pub role: LinkRole,
    pub label: &'g str,
    pub ordinal: u32,
    pub src: u32,
    pub dst: u32,
}

/// The internal edges of one component at each of its members, as indices into
/// the component's list of internal edges. The member at position `p` of the
/// component's member list has the edges that leave it in `out[p]` and the
/// edges that enter it in `into[p]`; an edge from a member to itself is in both
/// lists, and a repeated edge has one index per repeat.
pub(crate) struct Incident {
    out: Vec<Vec<usize>>,
    into: Vec<Vec<usize>>,
}

impl Incident {
    /// `position[node]` is the place of `node` in the member list of its own
    /// component. Every edge of `internal` joins two members of `members`.
    pub(crate) fn new(members: &[u32], position: &[u32], internal: &[InternalEdge<'_>]) -> Self {
        let mut out: Vec<Vec<usize>> = vec![Vec::new(); members.len()];
        let mut into: Vec<Vec<usize>> = vec![Vec::new(); members.len()];
        for (index, edge) in internal.iter().enumerate() {
            let source = position[edge.src as usize] as usize;
            let target = position[edge.dst as usize] as usize;
            debug_assert_eq!(members[source], edge.src);
            debug_assert_eq!(members[target], edge.dst);
            out[source].push(index);
            into[target].push(index);
        }
        Incident { out, into }
    }
}

/// Refine colors to a fixpoint. `init` maps each member to its starting color
/// (its per-dimension local digest). Returns the final color per member.
/// `incident` lists, for each member, the edges of `internal` that touch it, so
/// that a round builds each member's records from its own edges only.
///
/// Stop condition: the signature includes the node's own previous color, so
/// the partition can only split, never merge — when the class count is stable
/// the partition is stable. Round cap |members| is the theoretical maximum
/// number of splits.
pub(crate) fn refine(
    policy: &HashPolicy,
    dimension: Dimension,
    members: &[u32],
    internal: &[InternalEdge<'_>],
    incident: &Incident,
    init: &BTreeMap<u32, Digest>,
) -> Result<BTreeMap<u32, Digest>, CatalogError> {
    let mut color = init.clone();
    let mut classes = distinct(&color);

    for _ in 0..members.len() {
        let mut next = BTreeMap::new();
        for (position, &member) in members.iter().enumerate() {
            let out_records: Vec<Vec<u8>> = incident.out[position]
                .iter()
                .map(|&index| {
                    let edge = &internal[index];
                    edge_record(dimension, edge, &color[&edge.dst])
                })
                .collect();
            let in_records: Vec<Vec<u8>> = incident.into[position]
                .iter()
                .map(|&index| {
                    let edge = &internal[index];
                    edge_record(dimension, edge, &color[&edge.src])
                })
                .collect();
            let digest = encode::digest_record(policy, dimension, "wl.signature", |bytes| {
                encode::push_digest(bytes, &color[&member]);
                encode::push_sorted_records(bytes, out_records);
                encode::push_sorted_records(bytes, in_records);
            })?;
            next.insert(member, digest);
        }
        let next_classes = distinct(&next);
        color = next;
        if next_classes == classes {
            break;
        }
        classes = next_classes;
    }

    Ok(color)
}

// Edge topology (role/label/ordinal) is bound in every dimension, not just
// Structure: the out/in records feed a byte-sorted WL signature, so omitting it
// would let a member's color ignore how its incident edges are wired and
// labeled — collapsing distinct cyclic positions at the non-Structure facets.
fn edge_record(_dimension: Dimension, edge: &InternalEdge<'_>, neighbor_color: &Digest) -> Vec<u8> {
    let mut record = Vec::new();
    encode::push_str(&mut record, edge.role.as_str());
    encode::push_str(&mut record, edge.label);
    encode::push_u32(&mut record, edge.ordinal);
    encode::push_digest(&mut record, neighbor_color);
    record
}

fn distinct(colors: &BTreeMap<u32, Digest>) -> usize {
    colors.values().collect::<BTreeSet<_>>().len()
}

/// Digest of one component: member-count, the sorted multiset of final colors
/// (duplicates kept — orbit sizes count), and the quotient edge multiset over
/// colors.
///
/// The quotient edge multiset is bound in every dimension, not just Structure:
/// it carries the component's internal wiring (role/label/ordinal) that the
/// member-color multiset alone can leave ambiguous, so two components with the
/// same colors but different cyclic wiring must not collide at the Names,
/// Constants, or Types facets either.
pub(crate) fn component_digest(
    policy: &HashPolicy,
    dimension: Dimension,
    members: &[u32],
    internal: &[InternalEdge<'_>],
    color: &BTreeMap<u32, Digest>,
) -> Result<Digest, CatalogError> {
    let mut colors: Vec<&Digest> = members.iter().map(|m| &color[m]).collect();
    colors.sort_unstable();

    encode::digest_record(policy, dimension, "wl.component", |bytes| {
        encode::push_u32(bytes, members.len() as u32);
        for digest in &colors {
            encode::push_digest(bytes, digest);
        }
        let records = internal
            .iter()
            .map(|edge| {
                let mut record = Vec::new();
                encode::push_str(&mut record, edge.role.as_str());
                encode::push_str(&mut record, edge.label);
                encode::push_u32(&mut record, edge.ordinal);
                encode::push_digest(&mut record, &color[&edge.src]);
                encode::push_digest(&mut record, &color[&edge.dst]);
                record
            })
            .collect();
        encode::push_sorted_records(bytes, records);
    })
}
