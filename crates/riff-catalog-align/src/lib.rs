//! riff-catalog-align: match the nodes of two graphs of one recipe by content, and
//! say what differs between the matched nodes.
//!
//! Three stages, each separate so that its cost is paid once:
//!
//! 1. [`prepare`] hashes one graph (free keys, one joint digest per node, none of
//!    the whole-graph digests) and derives the structure the matcher reads: a
//!    structural order, parents, children by label, spanning sizes and
//!    components. The [`Prepared`] graph owns what it reads and remembers the
//!    options it was prepared with, so it can be kept between versions. The
//!    hashing is a stage of its own, [`hash`], whose [`Hashed`] result is
//!    serializable and depends on the graph and the options alone, so a caller
//!    can keep it and hand it to [`prepare_hashed`] instead of hashing again.
//! 2. [`align`] pairs the nodes of two prepared graphs, which must have been
//!    prepared with equal options. It hashes nothing. By default no node key
//!    is read: keys are positions in some recipes, so a single insertion would
//!    otherwise pair every later node with the wrong partner.
//!    [`KeyUse::Anchor`] pairs equal keys first, for recipes whose keys mean
//!    something.
//! 3. [`classify`] reads the pairing and the stored fields and reports, for a
//!    chosen set of compared dimensions, what differs. Several choices reuse one
//!    pairing.
//!
//! Nodes are numbered inside a [`Prepared`] graph and the [`Alignment`] between
//! two of them is by those numbers. Neither the numbers nor the alignment leave
//! the library as a result: [`Differences`] names every node by its key.
//!
//! No stage recurses; graph depth is limited by memory only. A node key never
//! decides a tie, except between nodes whose digests are equal, which content
//! cannot tell apart.

mod align;
mod classify;
pub mod lcs;
mod prepare;

use std::collections::BTreeSet;
use std::fmt;

use riff_catalog_core::{Dimension, EdgeRole, NodeKey};
use serde::{Deserialize, Serialize};

pub use align::align;
pub use classify::classify;
pub use prepare::{Hashed, Link, Prepared, hash, prepare, prepare_hashed};

/// A node of one [`Prepared`] graph: its position in the structural order. It
/// says nothing outside that graph; the results name nodes by [`NodeKey`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u32);

/// Whether node keys take part in matching.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyUse {
    /// Keys are not read.
    Ignore,
    /// Nodes with equal keys are paired before anything else.
    Anchor,
}

/// What to hash and how to match. The options are fixed when a graph is
/// prepared; two graphs can be aligned only if they were prepared with equal
/// options.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlignOptions {
    /// The recipe level the hash policy is named after.
    pub level: String,
    /// The dimensions whose facts take part in matching. Must contain
    /// [`Dimension::Structure`], which carries node kinds.
    pub matching: BTreeSet<Dimension>,
    /// Whether node keys take part in matching.
    pub keys: KeyUse,
    /// The fewest nodes an identical subtree needs to be paired across the whole
    /// graph rather than only in context.
    pub min_global: u32,
    /// The share of two containers' nodes, in percent, that matched nodes must
    /// cover for the containers to be paired by overlap.
    pub min_overlap_percent: u32,
}

impl AlignOptions {
    /// Options matching on `matching`, ignoring keys, with the default
    /// thresholds (3 nodes, 50 percent).
    pub fn new(level: impl Into<String>, matching: impl IntoIterator<Item = Dimension>) -> Self {
        Self {
            level: level.into(),
            matching: matching.into_iter().collect(),
            keys: KeyUse::Ignore,
            min_global: 3,
            min_overlap_percent: 50,
        }
    }
}

/// Why two nodes were paired.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    /// Equal keys ([`KeyUse::Anchor`]).
    Key,
    /// The only root on each side.
    Root,
    /// The head of an identical subtree, unique in its graph or paired in context.
    IdenticalSubtree,
    /// A node below the head of an identical subtree.
    InsideIdentical,
    /// The same position among unpaired siblings of one kind.
    Sequence,
    /// Containers whose matched contents largely coincide.
    ContainerOverlap,
    /// The only unpaired node of its kind on each side of an unordered group, or
    /// the only container with the same kind and facts.
    OnlyOfKind,
    /// Members of two cycles whose component digests are equal, paired by equal
    /// per-node digest.
    CycleColour,
}

/// The pairing of two prepared graphs, by node id: what [`classify`] reads, not
/// a result to keep. [`Differences`] says the same by key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alignment {
    /// For each left node, its partner and why it was paired.
    pub left: Vec<Option<(NodeId, MatchedBy)>>,
    /// For each right node, its partner.
    pub right: Vec<Option<NodeId>>,
    /// How many gaps of a common subsequence were too large to solve exactly
    /// and had no token to anchor on, so that nothing was paired there by the
    /// subsequence. Zero unless a group of siblings is very long and made of
    /// repeats; the nodes in such a gap may then be reported as only on one
    /// side, apart from what later steps pair.
    pub gave_up_gaps: u32,
}

/// How a paired node moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Move {
    /// Its parent and label on one side do not correspond to its parent and
    /// label on the other.
    Reparented,
    /// Same parent and label, but outside the longest run of siblings that kept
    /// their order.
    Reordered,
}

/// What differs between two paired nodes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairDiff {
    /// Set when the node moved.
    pub moved: Option<Move>,
    /// The compared dimensions whose own facts differ; the kind counts as a
    /// structure fact.
    pub own: BTreeSet<Dimension>,
    /// The node's children or dependency targets, taken through the pairing,
    /// differ.
    pub links: bool,
    /// The compared dimensions in which something below the node differs, when
    /// nothing differs in the node or its links. Empty when `own` is not empty or
    /// `links` is set.
    pub below: BTreeSet<Dimension>,
}

/// What became of one node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeChange {
    /// Unpaired, on the left.
    OnlyLeft,
    /// Unpaired, on the right.
    OnlyRight,
    /// Paired with a node on the other side.
    Matched {
        /// The partner's key, on the right.
        partner: NodeKey,
        /// Why the two were paired.
        by: MatchedBy,
        diff: PairDiff,
    },
}

/// One node of either graph and what became of it. A pair is one entry, named
/// by the left node; a node with no partner is named by its own key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeDiff {
    pub node: NodeKey,
    pub change: NodeChange,
    /// The size of the largest cycle group the node is in on either side, 0 when
    /// it is in none. A cycle group's digest cannot say which member changed; the
    /// node's own facts can.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cycle: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl NodeDiff {
    /// Whether the node is paired with a node of the same key and nothing
    /// differs between them.
    pub fn is_same(&self) -> bool {
        match &self.change {
            NodeChange::Matched { partner, diff, .. } => {
                *partner == self.node
                    && diff.moved.is_none()
                    && diff.own.is_empty()
                    && !diff.links
                    && diff.below.is_empty()
            }
            NodeChange::OnlyLeft | NodeChange::OnlyRight => false,
        }
    }
}

/// An edge outside the recursive fold whose count differs between the sides.
/// Both ends are paired; the keys are the left graph's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeDiff {
    /// The edge's source, by its key in the left graph.
    pub source: NodeKey,
    /// The edge's target, by its key in the left graph.
    pub target: NodeKey,
    pub role: EdgeRole,
    pub label: String,
    /// How many such edges the left graph has.
    pub left: u32,
    /// How many such edges the right graph has.
    pub right: u32,
}

/// Counts over a [`Differences`]; a pair is counted once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    /// Left nodes with no partner.
    pub only_left: u32,
    /// Maximal unpaired subtrees on the left.
    pub only_left_blocks: u32,
    /// Right nodes with no partner.
    pub only_right: u32,
    /// Maximal unpaired subtrees on the right.
    pub only_right_blocks: u32,
    /// Pairs whose node moved.
    pub moved: u32,
    /// Pairs whose own facts differ.
    pub own: u32,
    /// Pairs whose links differ.
    pub links: u32,
    /// Pairs that differ only below.
    pub below: u32,
    /// Edges whose count differs, as in [`Differences::edges`].
    pub edges: u32,
    /// How many gaps of a common subsequence were too large to solve exactly and
    /// had no token to anchor on ([`Alignment::gave_up_gaps`]).
    pub gave_up_gaps: u32,
}

/// What differs between two graphs under one pairing and one set of compared
/// dimensions, by node key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Differences {
    /// One entry for each pair and each unpaired node, in key order (a node only
    /// on the right is placed by its own key).
    pub nodes: Vec<NodeDiff>,
    /// Sorted by source, target, role and label.
    pub edges: Vec<EdgeDiff>,
    pub summary: Summary,
}

impl Differences {
    /// Whether every node is paired with a node of its own key without a
    /// difference and no edge count differs.
    pub fn is_same(&self) -> bool {
        self.edges.is_empty() && self.nodes.iter().all(NodeDiff::is_same)
    }

    /// The entries that are not [`NodeDiff::is_same`], in key order.
    pub fn differing(&self) -> impl Iterator<Item = &NodeDiff> + '_ {
        self.nodes.iter().filter(|node| !node.is_same())
    }
}

/// Why two prepared graphs could not be aligned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignError {
    /// The graphs were prepared with different options, so that their digests
    /// do not say whether the nodes agree.
    OptionsDiffer {
        left: Box<AlignOptions>,
        right: Box<AlignOptions>,
    },
}

impl fmt::Display for AlignError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OptionsDiffer { left, right } => write!(
                f,
                "the graphs were prepared with different options: {left:?} and {right:?}"
            ),
        }
    }
}

impl std::error::Error for AlignError {}
