//! The scoped digest: a per-node digest that knows which references stay
//! inside the node's subtree.
//!
//! This is an additional, local-only digest. It is not part of
//! [`digest_graph`](crate::hash::digest_graph) or [`node_digests`](crate::hash::node_digests),
//! it is not stored or compared anywhere, and it changes no address that exists.
//!
//! # Meaning
//!
//! The graph is read as an ordered containment forest (the child links) with
//! references (every edge that is not an `Origin` edge, `Dependency` edges
//! included) laid over it. For a node `v`, the open fragment `F(v)` is
//!
//! - the nodes of the subtree `T(v)` with their facts at the dimension,
//! - the child links inside `T(v)`, with their slots (the slot of `v` itself
//!   is left out),
//! - the references with both ends in `T(v)`, and
//! - the references with the source in `T(v)` and the target outside, where
//!   the target is anonymous and only the information of which of these
//!   references share a target is kept.
//!
//! Two fragments are equivalent when a bijection of the subtrees maps one onto
//! the other (facts, parent, slot, internal references, and the outgoing
//! references up to a renaming of the outside targets). The scoped digest of `v`
//! is equal to that of `v'` exactly when `F(v)` and `F(v')` are equivalent, with
//! one exception, reported per node: see [`ScopedDigest::residual`].
//!
//! What the digest leaves out on purpose: references that enter the subtree
//! from outside (the digest says what the subtree reaches, not who reaches
//! it), and the content or position of outside targets. A use of `x` and a use
//! of `y`, both defined outside, have the same scoped digest; the difference
//! between `x := y` and `y := x` shows at the first node that contains both
//! definitions.
//!
//! # The fold
//!
//! One postorder pass per dimension. Children are sorted by (label, ordinal,
//! digest). Children with equal keys are a tie class (twins). The position of
//! a node of `T(v)` relative to `v` is its index in the preorder of `T(v)` in
//! that canonical order, where all twins of one class share one offset, so a
//! node below a twin is *blurred*: its position is shared with the matching
//! node of the other twins. Every subtree hands its parent the ends of the
//! references that cross it, by relative position. At a node, a reference
//! with both ends present is *resolved* there (the node is the lowest common
//! ancestor of its ends) and becomes one record `(source position, role,
//! label, target position)` of the digest. The references that still leave
//! the subtree are grouped by target, and the sorted multiset of these groups
//! is the other part of the digest. No id, key or visiting order enters the
//! digest: it is the same for isomorphic forests (Theorem 1 of the design
//! report).
//!
//! # Residual
//!
//! A node is flagged residual when a record or an outgoing group below it, or
//! at it, names a blurred position: some twin below it has a reference that
//! crosses the twin and is visible to the node. Where the flag is clear, equal
//! digests mean equivalent fragments (Theorem 2). Where it is set, the digest
//! is still the same for equivalent fragments, but two inequivalent fragments
//! can share it, and then both are flagged. The flag follows the digest: equal
//! digests have equal flags. It is computed, not hashed.
//!
//! # Availability
//!
//! The fold needs a forest below the node: every node in the subtree has at
//! most one incoming child link, and the child links form no cycle. A node
//! whose subtree breaks that has no scoped digest; the result says so and
//! names a node that breaks it. No weaker answer is computed in its place. The
//! digest of the whole graph is the digest of a virtual root whose children
//! are the graph's roots; it is unavailable when any node is.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::dimension::Dimension;
use crate::encode;
use crate::error::CatalogError;
use crate::graph::{EdgeRole, Graph};
use crate::hash::DigestRequest;
use crate::hash::local::local_node_digests;
use crate::hash::scc::strongly_connected_components;
use crate::hash::view::{ChildRef, IndexedGraph};
use crate::key::NodeKey;
use crate::policy::PolicyId;
use crate::text::Digest;

/// Record tag of a node digest.
const TAG_NODE: &str = "scoped.node";
/// Record tag of the digest of the virtual root, which is the graph digest.
const TAG_GRAPH: &str = "scoped.graph";
/// The slot all roots share under the virtual root.
const ROOT_LABEL: &str = "root";

/// A deliberate fault in the fold, for checking that the oracle
/// (`tests/scoped_oracle.rs`) catches what it is meant to catch. The faults
/// exist only in a build with the feature `scoped-mutants`, which is off by
/// default; without it every fault is permanently off and the fold is the one
/// described in the module notes. One fault is switched on per thread with
/// [`set_scoped_mutant`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "scoped-mutants"), allow(dead_code))]
pub enum ScopedMutant {
    /// The flag is never set.
    FlagNeverSet,
    /// Every outgoing reference is a group of its own, whatever its target.
    NoSharedGroups,
    /// Twins do not blur the ends below them.
    TwinsUnblurred,
    /// The role of a reference is left out of the records and the groups.
    RoleDropped,
    /// An end is blurred only by a twin that is a child of the node being
    /// folded, not by a twin further down.
    BlurNotPropagated,
    /// Twins get offsets that follow the order in which they happen to be
    /// visited, instead of one shared offset.
    TwinOffsetsByOrder,
    /// References that enter the subtree from outside are added to the groups.
    IncomingReferencesLeak,
}

#[cfg(feature = "scoped-mutants")]
thread_local! {
    static MUTANT: std::cell::Cell<Option<ScopedMutant>> = const { std::cell::Cell::new(None) };
}

/// Switch one fault on for the calling thread, or every fault off with `None`.
#[cfg(feature = "scoped-mutants")]
pub fn set_scoped_mutant(mutant: Option<ScopedMutant>) {
    MUTANT.with(|cell| cell.set(mutant));
}

/// Whether a fault is switched on. Always false without the feature.
fn fault(mutant: ScopedMutant) -> bool {
    #[cfg(feature = "scoped-mutants")]
    {
        MUTANT.with(|cell| cell.get() == Some(mutant))
    }
    #[cfg(not(feature = "scoped-mutants"))]
    {
        let _ = mutant;
        false
    }
}

/// The role text of a reference as it enters a record.
fn role_text(role: &'static str) -> &'static str {
    if fault(ScopedMutant::RoleDropped) {
        ""
    } else {
        role
    }
}

/// The scoped digest of a node at one dimension, and whether it is residual.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedDigest {
    pub digest: Digest,
    /// Whether a twin below the node has a reference that crosses it and is
    /// visible to the node (see the module notes). Where this is false, equal
    /// digests mean equivalent fragments. Where it is true, they mean only
    /// that the fragments agree on everything the digest can see; the digest
    /// is still the same for equivalent fragments. Equal digests have equal
    /// flags. Never hashed.
    pub residual: bool,
}

/// Why a node has no scoped digest. Every node of the subtree, the node itself
/// included, must have at most one incoming child link and lie on no cycle of
/// child links. The node named is the offender of either kind with the least
/// canonical key in the subtree; the key is for the report and enters no digest.
#[derive(Clone, Debug, PartialEq, Eq, Error, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopedUnavailable {
    /// The node named has more than one incoming child link (a link repeated
    /// is two).
    #[error("a node with more than one parent at or below this node: {}", .node.canonical_key())]
    MultipleParents { node: NodeKey },
    /// The node named lies on a cycle of child links (a node that is its own
    /// child is on one).
    #[error("a cycle of child links at or below this node: {}", .node.canonical_key())]
    ChildCycle { node: NodeKey },
}

/// What the scoped fold says about one node, or about the whole graph.
///
/// Compare nodes through [`digest`](Self::digest), at one dimension, and never
/// compare whole `ScopedNode` values to decide whether two nodes agree. The
/// derived equality is structural: an `Unavailable` value holds the key of the
/// offending node, so two values that report the same fault compare unequal
/// when the keys differ, although no digest depends on a key under
/// [`Keys::Free`](crate::policy::Keys::Free). An `Available` value holds the
/// digests of every requested dimension together with their flags, so it also
/// differs when only a dimension that the comparison does not care about
/// differs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopedNode {
    /// One scoped digest per requested dimension.
    Available(BTreeMap<Dimension, ScopedDigest>),
    /// The forest precondition fails at or below the node.
    Unavailable(ScopedUnavailable),
}

impl ScopedNode {
    /// The digest at a dimension; `None` when it is unavailable or the
    /// dimension was not requested.
    pub fn digest(&self, dimension: Dimension) -> Option<&ScopedDigest> {
        match self {
            Self::Available(digests) => digests.get(&dimension),
            Self::Unavailable(_) => None,
        }
    }

    /// Why there is no digest, when there is none.
    pub fn unavailable(&self) -> Option<&ScopedUnavailable> {
        match self {
            Self::Available(_) => None,
            Self::Unavailable(reason) => Some(reason),
        }
    }
}

/// The scoped digests of every node of a graph, and of the graph itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopedDigests {
    pub policy_id: PolicyId,
    #[serde(with = "crate::serde_pairs")]
    pub nodes: BTreeMap<NodeKey, ScopedNode>,
    /// The scoped digest of the virtual root whose children are the roots of
    /// the graph: the digest of the whole graph. Its fragment has no outgoing
    /// references, so it means isomorphism of the whole graph at the dimension
    /// (up to a collision of the hash) wherever its flag is clear.
    pub graph: ScopedNode,
}

/// Compute the scoped digests of every node of `graph` at the requested
/// dimensions, the flag of each, and the digest of the whole graph.
///
/// Fails for the same reasons as [`node_digests`](crate::hash::node_digests)
/// (a policy this build does not speak, a graph key that does not match the
/// request, a graph that does not validate). A graph that is not a forest does
/// not fail: the nodes it affects are reported as unavailable.
///
/// Deterministic and independent of the order of nodes, child links and edges
/// in the graph. Under [`Keys::Free`](crate::policy::Keys::Free) no key enters
/// a digest. Iterative: the depth of the graph does not use the stack.
pub fn scoped_digests(
    request: &DigestRequest,
    graph: &Graph,
) -> Result<ScopedDigests, CatalogError> {
    request.policy.check_supported()?;
    if graph.graph_key != request.graph {
        return Err(CatalogError::GraphKeyMismatch {
            requested: request.graph.canonical_key(),
            actual: graph.graph_key.canonical_key(),
        });
    }
    graph.validate()?;

    let policy = &request.policy;
    let dims = &request.dimensions;
    let view = IndexedGraph::build(graph);
    let n = view.len();

    let faults = forest_faults(&view);
    let refs = references(graph, &view);
    let mut own_source: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut own_target: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (id, reference) in refs.iter().enumerate() {
        own_source[reference.src as usize].push(id as u32);
        own_target[reference.dst as usize].push(id as u32);
    }

    let mut local = Vec::with_capacity(n);
    for id in 0..n {
        local.push(local_node_digests(policy, view.node(id), dims)?);
    }

    // The available nodes in an order where every node comes after all of its
    // descendants: the reverse of a preorder of the available forest. A node is
    // available exactly when it and everything below it satisfies the forest
    // precondition, so the descendants of an available node are available.
    const NONE: u32 = u32::MAX;
    // The parent of a node, for the nodes that have exactly one. An available
    // node has at most one, so the value is only read for such nodes.
    let mut parent = vec![NONE; n];
    let mut has_parent = vec![false; n];
    for (id, list) in view.children.iter().enumerate() {
        for child in list {
            parent[child.child as usize] = id as u32;
            has_parent[child.child as usize] = true;
        }
    }
    let mut preorder: Vec<u32> = Vec::new();
    let mut stack: Vec<u32> = Vec::new();
    for top in (0..n).rev() {
        let parent_available = parent[top] != NONE && faults[parent[top] as usize].is_none();
        if faults[top].is_none() && !parent_available {
            stack.push(top as u32);
        }
    }
    while let Some(node) = stack.pop() {
        preorder.push(node);
        for child in view.children[node as usize].iter().rev() {
            stack.push(child.child);
        }
    }

    // The roots of the whole graph, when every node is available.
    let all_available = faults.iter().all(Option::is_none);
    let roots: Vec<ChildRef<'static>> = if all_available {
        (0..n as u32)
            .filter(|&id| !has_parent[id as usize])
            .map(|child| ChildRef {
                label: ROOT_LABEL,
                ordinal: 0,
                child,
            })
            .collect()
    } else {
        Vec::new()
    };

    let mut node_results: Vec<BTreeMap<Dimension, ScopedDigest>> = vec![BTreeMap::new(); n];
    let mut graph_results: BTreeMap<Dimension, ScopedDigest> = BTreeMap::new();

    for &dimension in dims {
        let mut pass = Pass::new(&refs, n);
        for &node in preorder.iter().rev() {
            let id = node as usize;
            let kids = &view.children[id];
            let folded = pass.fold(kids, &own_source[id], &own_target[id]);
            let Folded {
                order,
                res,
                out,
                live,
                size,
                ends,
            } = folded;
            let digest = encode::digest_record(policy, dimension, TAG_NODE, |bytes| {
                encode::push_digest(
                    bytes,
                    local[id]
                        .get(dimension)
                        .expect("local digest of a requested dimension"),
                );
                push_children(bytes, kids, &order, &pass.digest);
                encode::push_sorted_records(bytes, res);
                encode::push_sorted_records(bytes, out);
            })?;
            let residual = live || kids.iter().any(|kid| pass.residual[kid.child as usize]);
            pass.digest[id] = digest;
            pass.size[id] = size;
            pass.residual[id] = residual;
            pass.pending[id] = ends;
            node_results[id].insert(dimension, ScopedDigest { digest, residual });
        }
        if all_available {
            let Folded {
                order,
                res,
                out,
                live,
                ..
            } = pass.fold(&roots, &[], &[]);
            debug_assert!(out.is_empty(), "nothing leaves the virtual root");
            let digest = encode::digest_record(policy, dimension, TAG_GRAPH, |bytes| {
                push_children(bytes, &roots, &order, &pass.digest);
                encode::push_sorted_records(bytes, res);
                encode::push_sorted_records(bytes, out);
            })?;
            let residual = live || roots.iter().any(|root| pass.residual[root.child as usize]);
            graph_results.insert(dimension, ScopedDigest { digest, residual });
        }
    }

    let unavailable = |fault: &Fault| {
        let node = view.key(fault.node as usize).clone();
        ScopedNode::Unavailable(match fault.kind {
            FaultKind::MultipleParents => ScopedUnavailable::MultipleParents { node },
            FaultKind::ChildCycle => ScopedUnavailable::ChildCycle { node },
        })
    };
    let nodes = (0..n)
        .map(|id| {
            let value = match &faults[id] {
                Some(fault) => unavailable(fault),
                None => ScopedNode::Available(std::mem::take(&mut node_results[id])),
            };
            (view.key(id).clone(), value)
        })
        .collect();
    // The offender with the least id overall claimed itself first, so it is
    // the fault of some node.
    let graph = match faults.iter().flatten().min_by_key(|fault| fault.node) {
        Some(fault) => unavailable(fault),
        None => ScopedNode::Available(graph_results),
    };

    Ok(ScopedDigests {
        policy_id: policy.policy_id(),
        nodes,
        graph,
    })
}

/// The list of children in a digest record: count, then for each child in
/// canonical order its slot and digest.
fn push_children(bytes: &mut Vec<u8>, kids: &[ChildRef<'_>], order: &[u32], digests: &[Digest]) {
    encode::push_u32(bytes, kids.len() as u32);
    for &k in order {
        let kid = &kids[k as usize];
        encode::push_str(bytes, kid.label);
        encode::push_u32(bytes, kid.ordinal);
        encode::push_digest(bytes, &digests[kid.child as usize]);
    }
}

// ---------------------------------------------------------------------------
// The forest precondition.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaultKind {
    MultipleParents,
    ChildCycle,
}

/// Why a node is unavailable: the offending node (by id; ids are canonical key
/// order) and the kind of offence.
#[derive(Clone, Copy, Debug)]
struct Fault {
    kind: FaultKind,
    node: u32,
}

/// For each node, `None` when the subtree below it (the nodes reached by child
/// links, the node included) is a tree: every node in it has at most one
/// incoming child link and none lies on a cycle of child links. Otherwise the
/// offending node with the least id that the node reaches.
fn forest_faults(view: &IndexedGraph<'_>) -> Vec<Option<Fault>> {
    let n = view.len();
    let mut in_degree = vec![0u32; n];
    let mut parents: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut successors: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (parent, list) in view.children.iter().enumerate() {
        for child in list {
            in_degree[child.child as usize] += 1;
            parents[child.child as usize].push(parent as u32);
            successors[parent].push(child.child);
        }
    }
    for list in &mut successors {
        list.sort_unstable();
        list.dedup();
    }
    let mut on_cycle = vec![false; n];
    for component in strongly_connected_components(&successors) {
        if component.len() > 1 {
            for &member in &component {
                on_cycle[member as usize] = true;
            }
        } else {
            let member = component[0] as usize;
            on_cycle[member] = successors[member].contains(&component[0]);
        }
    }

    let mut faults: Vec<Option<Fault>> = vec![None; n];
    let mut queue: Vec<u32> = Vec::new();
    for offender in 0..n {
        let kind = if in_degree[offender] > 1 {
            FaultKind::MultipleParents
        } else if on_cycle[offender] {
            FaultKind::ChildCycle
        } else {
            continue;
        };
        // The least offender in the subtree of a node claims it, so offenders
        // are taken in id order and each claims what no earlier one did.
        let fault = Fault {
            kind,
            node: offender as u32,
        };
        if faults[offender].is_none() {
            faults[offender] = Some(fault);
            queue.push(offender as u32);
        }
        while let Some(node) = queue.pop() {
            for &parent in &parents[node as usize] {
                if faults[parent as usize].is_none() {
                    faults[parent as usize] = Some(fault);
                    queue.push(parent);
                }
            }
        }
    }
    faults
}

// ---------------------------------------------------------------------------
// The fold.

/// A reference: any edge that is not an `Origin` edge. Ids are positions in the
/// edge list; they pair the two ends of a reference and enter no digest.
struct Reference<'g> {
    src: u32,
    dst: u32,
    role: &'static str,
    label: &'g str,
}

fn references<'g>(graph: &'g Graph, view: &IndexedGraph<'g>) -> Vec<Reference<'g>> {
    graph
        .edges
        .iter()
        .filter(|edge| edge.role != EdgeRole::Origin)
        .map(|edge| Reference {
            src: view.id_of(&edge.source).expect("validated"),
            dst: view.id_of(&edge.target).expect("validated"),
            role: edge.role.as_str(),
            label: edge.label.as_str(),
        })
        .collect()
}

/// Marks an end that was resolved while the ends of a node were sorted out.
const RESOLVED: u32 = u32::MAX;

/// One end of a reference that crosses a finished subtree, seen from the root
/// of that subtree.
#[derive(Clone, Copy)]
struct End {
    reference: u32,
    /// Position of the node holding this end, relative to the subtree root.
    pos: u32,
    /// The target end of the reference; otherwise the source end.
    target: bool,
    /// Some node on the path from the root (excluded) down to this node is a twin.
    blurred: bool,
}

/// What folding one node produces.
struct Folded {
    /// Indices into the children, in canonical order.
    order: Vec<u32>,
    /// Encoded resolution records: `(source position, role, label, target position)`.
    res: Vec<Vec<u8>>,
    /// Encoded groups of outgoing references, one per outside target.
    out: Vec<Vec<u8>>,
    /// A record or a group names a blurred position.
    live: bool,
    /// Nodes in the subtree.
    size: u32,
    /// The ends that still cross the subtree.
    ends: Vec<End>,
}

/// The state of one pass (one dimension) over the forest.
struct Pass<'a, 'g> {
    refs: &'a [Reference<'g>],
    /// Per finished node: digest, size, residual flag and pending ends.
    digest: Vec<Digest>,
    size: Vec<u32>,
    residual: Vec<bool>,
    pending: Vec<Vec<End>>,
    /// Scratch, all zero between uses. Per reference: 1 + the index of the end
    /// seen first. Per node: 1 + the index of its group of outgoing references.
    slot: Vec<u32>,
    group: Vec<u32>,
}

impl<'a, 'g> Pass<'a, 'g> {
    fn new(refs: &'a [Reference<'g>], nodes: usize) -> Self {
        Self {
            refs,
            digest: vec![Digest::from_bytes([0; 32]); nodes],
            size: vec![0; nodes],
            residual: vec![false; nodes],
            pending: vec![Vec::new(); nodes],
            slot: vec![0; refs.len()],
            group: vec![0; nodes],
        }
    }

    /// Fold one node whose children are `kids` (all folded) and whose own
    /// references have the ids `own_source` (it is the source) and `own_target`
    /// (it is the target).
    fn fold(&mut self, kids: &[ChildRef<'_>], own_source: &[u32], own_target: &[u32]) -> Folded {
        // Canonical order, tie classes and offsets.
        let mut order: Vec<u32> = (0..kids.len() as u32).collect();
        order.sort_by(|&a, &b| {
            let (a, b) = (&kids[a as usize], &kids[b as usize]);
            (a.label, a.ordinal)
                .cmp(&(b.label, b.ordinal))
                .then_with(|| self.digest[a.child as usize].cmp(&self.digest[b.child as usize]))
        });
        let mut offset = vec![0u32; kids.len()];
        let mut twin = vec![false; kids.len()];
        let mut base = 1u32;
        let mut start = 0;
        while start < order.len() {
            let first = &kids[order[start] as usize];
            let mut end = start + 1;
            while end < order.len() {
                let next = &kids[order[end] as usize];
                if (next.label, next.ordinal) != (first.label, first.ordinal)
                    || self.digest[next.child as usize] != self.digest[first.child as usize]
                {
                    break;
                }
                end += 1;
            }
            let mut total = 0u32;
            for &k in &order[start..end] {
                offset[k as usize] = if fault(ScopedMutant::TwinOffsetsByOrder) {
                    base + total
                } else {
                    base
                };
                twin[k as usize] = end - start > 1 && !fault(ScopedMutant::TwinsUnblurred);
                total += self.size[kids[k as usize].child as usize];
            }
            base += total;
            start = end;
        }

        // The ends that cross the children, moved to positions relative to this
        // node, then this node's own.
        let mut ends: Vec<End> = Vec::new();
        for (k, kid) in kids.iter().enumerate() {
            let child_ends = std::mem::take(&mut self.pending[kid.child as usize]);
            ends.reserve(child_ends.len());
            for mut end in child_ends {
                end.pos += offset[k];
                end.blurred = if fault(ScopedMutant::BlurNotPropagated) {
                    twin[k]
                } else {
                    end.blurred || twin[k]
                };
                ends.push(end);
            }
        }
        for &reference in own_source {
            ends.push(End {
                reference,
                pos: 0,
                target: false,
                blurred: false,
            });
        }
        for &reference in own_target {
            ends.push(End {
                reference,
                pos: 0,
                target: true,
                blurred: false,
            });
        }

        // A reference with both ends present is resolved here.
        let mut res: Vec<Vec<u8>> = Vec::new();
        let mut live = false;
        let mut kept: Vec<End> = Vec::with_capacity(ends.len());
        for end in ends {
            let slot = self.slot[end.reference as usize];
            if slot == 0 {
                self.slot[end.reference as usize] = kept.len() as u32 + 1;
                kept.push(end);
                continue;
            }
            let other = kept[slot as usize - 1];
            kept[slot as usize - 1].reference = RESOLVED;
            self.slot[end.reference as usize] = 0;
            let (source, target) = if end.target {
                (other, end)
            } else {
                (end, other)
            };
            let reference = &self.refs[end.reference as usize];
            let mut record = Vec::new();
            encode::push_u32(&mut record, source.pos);
            encode::push_str(&mut record, role_text(reference.role));
            encode::push_str(&mut record, reference.label);
            encode::push_u32(&mut record, target.pos);
            res.push(record);
            live |= source.blurred || target.blurred;
        }
        kept.retain(|end| end.reference != RESOLVED);
        for end in &kept {
            self.slot[end.reference as usize] = 0;
        }

        // The source ends that remain leave the subtree: group them by target.
        let mut groups: Vec<(u32, Vec<Vec<u8>>)> = Vec::new();
        for end in kept.iter().filter(|end| !end.target) {
            let reference = &self.refs[end.reference as usize];
            let marked = if fault(ScopedMutant::NoSharedGroups) {
                0
            } else {
                self.group[reference.dst as usize]
            };
            let index = if marked == 0 {
                groups.push((reference.dst, Vec::new()));
                self.group[reference.dst as usize] = groups.len() as u32;
                groups.len() - 1
            } else {
                marked as usize - 1
            };
            let mut member = Vec::new();
            encode::push_u32(&mut member, end.pos);
            encode::push_str(&mut member, role_text(reference.role));
            encode::push_str(&mut member, reference.label);
            groups[index].1.push(member);
            live |= end.blurred;
        }
        let mut out: Vec<Vec<u8>> = groups
            .into_iter()
            .map(|(target, members)| {
                self.group[target as usize] = 0;
                let mut group = Vec::new();
                encode::push_sorted_records(&mut group, members);
                group
            })
            .collect();
        if fault(ScopedMutant::IncomingReferencesLeak) {
            for end in kept.iter().filter(|end| end.target) {
                let reference = &self.refs[end.reference as usize];
                let mut group = Vec::new();
                encode::push_u32(&mut group, end.pos);
                encode::push_str(&mut group, reference.role);
                encode::push_str(&mut group, reference.label);
                out.push(group);
            }
        }
        let live = live && !fault(ScopedMutant::FlagNeverSet);

        Folded {
            order,
            res,
            out,
            live,
            size: base,
            ends: kept,
        }
    }
}

#[cfg(test)]
mod tests {
    //! The encoding of section 2.4 of the design report, written out by hand for
    //! the function of example 7.1 and compared with the fold. The positions are
    //! the ones the report lists (function 0, return type 1, first `let` 2 and
    //! its type 3, second `let` 4 and its type 5, assignment 6, uses 7 and 8).

    use super::*;
    use crate::dimension::Dimension;
    use crate::key::{EntityKey, GraphKey};
    use crate::policy::{HashPolicy, Keys};

    fn key(name: &str) -> NodeKey {
        NodeKey::entity(EntityKey::new("t.node", "o", name).unwrap())
    }

    /// A node digest from its parts, as the report writes it: the digest of the
    /// node's own facts, the children in canonical order, the resolution
    /// records and the groups of outgoing references.
    fn by_hand(
        policy: &HashPolicy,
        local: &Digest,
        children: &[(&str, u32, Digest)],
        records: &[(u32, u32)],
        groups: &[&[u32]],
    ) -> Digest {
        let member = |bytes: &mut Vec<u8>, position: u32| {
            encode::push_u32(bytes, position);
            encode::push_str(bytes, "reference");
            encode::push_str(bytes, "binds");
        };
        encode::digest_record(policy, Dimension::Structure, "scoped.node", |bytes| {
            encode::push_digest(bytes, local);
            encode::push_u32(bytes, children.len() as u32);
            for (label, ordinal, digest) in children {
                encode::push_str(bytes, label);
                encode::push_u32(bytes, *ordinal);
                encode::push_digest(bytes, digest);
            }
            let res = records
                .iter()
                .map(|&(from, to)| {
                    let mut record = Vec::new();
                    member(&mut record, from);
                    encode::push_u32(&mut record, to);
                    record
                })
                .collect();
            encode::push_sorted_records(bytes, res);
            let out = groups
                .iter()
                .map(|positions| {
                    let members = positions
                        .iter()
                        .map(|&position| {
                            let mut record = Vec::new();
                            member(&mut record, position);
                            record
                        })
                        .collect();
                    let mut group = Vec::new();
                    encode::push_sorted_records(&mut group, members);
                    group
                })
                .collect();
            encode::push_sorted_records(bytes, out);
        })
        .unwrap()
    }

    #[test]
    fn the_digests_of_example_7_1_follow_the_encoding_of_the_report() {
        let build = |lhs: &str, rhs: &str| {
            let mut g =
                Graph::new(GraphKey::new(EntityKey::new("t.g", "o", "g").unwrap(), "g").unwrap());
            for (name, kind) in [
                ("fn", "fn"),
                ("ret", "ty"),
                ("a", "let"),
                ("at", "ty"),
                ("b", "let"),
                ("bt", "ty"),
                ("as", "assign"),
                ("l", "var"),
                ("r", "var"),
            ] {
                g.add_node(key(name), kind).unwrap();
            }
            for (parent, label, ordinal, child) in [
                ("fn", "ret", 0, "ret"),
                ("fn", "stmt", 0, "a"),
                ("a", "type", 0, "at"),
                ("fn", "stmt", 1, "b"),
                ("b", "type", 0, "bt"),
                ("fn", "stmt", 2, "as"),
                ("as", "lhs", 0, "l"),
                ("as", "rhs", 0, "r"),
            ] {
                g.add_child(&key(parent), label, ordinal, &key(child))
                    .unwrap();
            }
            g.add_edge(&key("l"), "binds", &key(lhs), EdgeRole::Reference)
                .unwrap();
            g.add_edge(&key("r"), "binds", &key(rhs), EdgeRole::Reference)
                .unwrap();
            g
        };
        let policy = HashPolicy::new("scoped-unit/1", Keys::Free).unwrap();
        let dims: std::collections::BTreeSet<Dimension> = [Dimension::Structure].into();
        let local = |g: &Graph, name: &str| {
            local_node_digests(&policy, &g.nodes[&key(name)], &dims)
                .unwrap()
                .get(Dimension::Structure)
                .copied()
                .unwrap()
        };

        for (lhs, rhs, records) in [("a", "b", [(7, 2), (8, 4)]), ("b", "a", [(7, 4), (8, 2)])] {
            let g = build(lhs, rhs);
            let request =
                DigestRequest::new(g.graph_key.clone(), policy.clone(), [Dimension::Structure])
                    .unwrap();
            let result = scoped_digests(&request, &g).unwrap();
            let got = |name: &str| {
                result.nodes[&key(name)]
                    .digest(Dimension::Structure)
                    .unwrap()
                    .digest
            };

            let ty = by_hand(&policy, &local(&g, "ret"), &[], &[], &[]);
            let use_ = by_hand(&policy, &local(&g, "l"), &[], &[], &[&[0]]);
            let let_ = by_hand(&policy, &local(&g, "a"), &[("type", 0, ty)], &[], &[]);
            // Positions relative to the assignment: lhs 1, rhs 2. Two groups of
            // one: the two references go to two different outside targets.
            let assign = by_hand(
                &policy,
                &local(&g, "as"),
                &[("lhs", 0, use_), ("rhs", 0, use_)],
                &[],
                &[&[1], &[2]],
            );
            let function = by_hand(
                &policy,
                &local(&g, "fn"),
                &[
                    ("ret", 0, ty),
                    ("stmt", 0, let_),
                    ("stmt", 1, let_),
                    ("stmt", 2, assign),
                ],
                &records,
                &[],
            );
            assert_eq!(got("ret"), ty);
            assert_eq!(got("l"), use_);
            assert_eq!(got("a"), let_);
            assert_eq!(got("as"), assign);
            assert_eq!(got("fn"), function);

            // The graph digest: one root in the slot (root, 0), no record, no group.
            let graph =
                encode::digest_record(&policy, Dimension::Structure, "scoped.graph", |bytes| {
                    encode::push_u32(bytes, 1);
                    encode::push_str(bytes, "root");
                    encode::push_u32(bytes, 0);
                    encode::push_digest(bytes, &function);
                    encode::push_u32(bytes, 0);
                    encode::push_u32(bytes, 0);
                })
                .unwrap();
            assert_eq!(
                result.graph.digest(Dimension::Structure).unwrap().digest,
                graph
            );
        }
    }
}
