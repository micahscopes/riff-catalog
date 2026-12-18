//! Per-dimension digest computation over a [`Graph`].

mod acyclic;
mod condensed;
mod exactness;
mod graph_digest;
mod local;
mod scc;
mod scoped;
mod view;
mod wl;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::dimension::Dimension;
use crate::error::CatalogError;
use crate::graph::Graph;
use crate::key::{GraphKey, NodeKey};
use crate::policy::{HashPolicy, PolicyId};
use crate::reference::{Address, Facet, FacetAddress};
use crate::text::Digest;

pub use scoped::{ScopedDigest, ScopedDigests, ScopedNode, ScopedUnavailable, scoped_digests};
#[cfg(feature = "scoped-mutants")]
pub use scoped::{ScopedMutant, set_scoped_mutant};

/// What to compute: a graph, the encoding contract, and which dimensions.
///
/// The dimension set is an execution detail, not part of identity; see the
/// note on [`HashPolicy`] (invariant I9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestRequest {
    pub graph: GraphKey,
    pub policy: HashPolicy,
    pub dimensions: BTreeSet<Dimension>,
}

impl DigestRequest {
    pub fn new(
        graph: GraphKey,
        policy: HashPolicy,
        dimensions: impl IntoIterator<Item = Dimension>,
    ) -> Result<Self, CatalogError> {
        let dimensions = dimensions.into_iter().collect::<BTreeSet<_>>();
        if dimensions.is_empty() {
            return Err(CatalogError::EmptyDimensions);
        }
        Ok(Self {
            graph,
            policy,
            dimensions,
        })
    }

    pub fn all_dimensions(graph: GraphKey, policy: HashPolicy) -> Self {
        Self {
            graph,
            policy,
            dimensions: Dimension::ALL.into_iter().collect(),
        }
    }

    pub fn policy_id(&self) -> PolicyId {
        self.policy.policy_id()
    }
}

/// One digest per computed dimension.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DimensionDigests {
    pub values: BTreeMap<Dimension, Digest>,
}

impl DimensionDigests {
    pub fn insert(&mut self, dimension: Dimension, digest: Digest) {
        self.values.insert(dimension, digest);
    }

    pub fn get(&self, dimension: Dimension) -> Option<&Digest> {
        self.values.get(&dimension)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Dimension, &Digest)> {
        self.values.iter()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeHashes {
    /// The node's own fields (and kind/key per policy), no context.
    pub local: DimensionDigests,
    /// The node's context-free digest: its own digest and its colour in its
    /// component, with the digest of the component, which folds in what the
    /// component reaches along child and dependency links. A node alone in its
    /// component is the Merkle fold of what it reaches.
    pub tree: DimensionDigests,
    /// The digests of the component this node belongs to.
    pub component: Option<DimensionDigests>,
    /// Position of the node's component in [`GraphHashes::components`].
    /// Reporting only, never hashed.
    pub component_index: u32,
}

/// The two kinds of edge the per-node fold follows: a child link, and an edge
/// with the Dependency role. Every other role enters only the whole-graph
/// digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkRole {
    Child,
    Dependency,
}

impl LinkRole {
    /// The name the role is hashed under.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Child => "child",
            Self::Dependency => "dependency",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentHash {
    /// Position in Tarjan emission order, which is deterministic for a given
    /// graph. Reporting only, never hashed. A component's index is higher
    /// than the index of every component it reaches (see [`ComponentEdge`]).
    pub component_index: u32,
    pub members: Vec<NodeKey>,
    /// Final WL color per member, for debugging/provenance.
    #[serde(with = "crate::serde_pairs")]
    pub member_colors: BTreeMap<NodeKey, DimensionDigests>,
    /// The component.tree digests (component + everything it reaches).
    pub digests: DimensionDigests,
    /// The computed dimensions at which two members of this component end
    /// with the same final colour, so that colour refinement does not give
    /// every member a colour of its own. Empty when the colours name the
    /// members at every computed dimension. Reporting only: derived from
    /// `member_colors` after the fact and never hashed.
    ///
    /// Colour refinement never separates components that are the same, but
    /// can fail to separate components that differ. At a dimension where this
    /// set has no entry, every member has its own colour and the colours name
    /// the members, so two components with equal `digests` there are
    /// isomorphic as graphs of members with their facts at that dimension
    /// (assuming no BLAKE3 collision). At a dimension where it has an entry,
    /// equal digests do not prove that.
    ///
    /// The report is conservative: a component with a symmetry that
    /// refinement does handle exactly, such as a ring of identical nodes, is
    /// listed too. A component of one member is never listed, and under
    /// [`Keys::Bound`](crate::policy::Keys::Bound) none is, since node keys
    /// make every colour distinct.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub residual: BTreeSet<Dimension>,
    /// The computed dimensions at which this component is in `residual` or
    /// reaches, through the edges between components, a component that is.
    /// Empty when nothing this component reaches is affected at any computed
    /// dimension. Reporting only: never hashed.
    ///
    /// At a dimension where this set has no entry, equal `digests` of two
    /// components, or equal per-node digests of two nodes in them, mean the
    /// same reached structure, as unfolded along child and dependency links
    /// from each node. The digest does not tell a reached node that several
    /// parents share from separate identical copies of it.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tainted: BTreeSet<Dimension>,
}

impl ComponentHash {
    /// Whether, at `dimension`, equal digests of this component's nodes are
    /// guaranteed to mean equal reached structure: the dimension was computed
    /// and the component is not in `tainted` for it.
    pub fn is_exact(&self, dimension: Dimension) -> bool {
        self.digests.get(dimension).is_some() && !self.tainted.contains(&dimension)
    }
}

/// Whether the node's component is exact at the dimension; false for a node
/// that is not in the graph and for a dimension that was not computed.
fn node_is_exact(
    nodes: &BTreeMap<NodeKey, NodeHashes>,
    components: &[ComponentHash],
    node: &NodeKey,
    dimension: Dimension,
) -> bool {
    nodes
        .get(node)
        .and_then(|hashes| components.get(hashes.component_index as usize))
        .is_some_and(|component| component.is_exact(dimension))
}

/// One edge of the condensation: a child link or a Dependency edge whose two
/// ends lie in different components. Together with
/// [`GraphHashes::components`] these edges are the condensation DAG.
///
/// Every edge goes to a lower component index (`to < from`), so visiting the
/// components in index order visits what a component reaches before the
/// component itself. Edges are kept as a multiset, one per link in the graph,
/// and are sorted by (`from`, `to`, source key, target key, role, label,
/// ordinal) with keys in canonical order. Not hashed.
///
/// ```
/// use riff_catalog_core::*;
///
/// let key = |name: &str| NodeKey::entity(EntityKey::new("doc.node", "o", name).unwrap());
/// let mut graph = Graph::new(GraphKey::new(EntityKey::new("doc.graph", "o", "g").unwrap(), "g").unwrap());
/// for name in ["a", "b", "c"] {
///     graph.add_node(key(name), "fn").unwrap();
/// }
/// // a and b depend on each other; b also depends on c.
/// graph.add_edge(&key("a"), "uses", &key("b"), EdgeRole::Dependency).unwrap();
/// graph.add_edge(&key("b"), "uses", &key("a"), EdgeRole::Dependency).unwrap();
/// graph.add_edge(&key("b"), "uses", &key("c"), EdgeRole::Dependency).unwrap();
///
/// let policy = HashPolicy::new("doc/1", Keys::Bound).unwrap();
/// let request = DigestRequest::all_dimensions(graph.graph_key.clone(), policy);
/// let hashes = digest_graph(&request, &graph).unwrap().hashes;
///
/// // Two components: {c} first, then {a, b}, which depends on it.
/// assert_eq!(hashes.components.len(), 2);
/// let [edge] = &hashes.component_edges[..] else { panic!("one edge between components") };
/// assert_eq!((edge.from, edge.to), (1, 0));
/// assert_eq!(hashes.component_of(&edge.source).unwrap().members.len(), 2);
/// assert_eq!(hashes.component_of(&edge.target).unwrap().members, [key("c")]);
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentEdge {
    pub role: LinkRole,
    pub label: String,
    /// The child ordinal; 0 on a dependency edge, as hashed.
    pub ordinal: u32,
    pub source: NodeKey,
    pub target: NodeKey,
    /// Index of the component holding `source`.
    pub from: u32,
    /// Index of the component holding `target`.
    pub to: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphHashes {
    pub policy_id: PolicyId,
    #[serde(with = "crate::serde_pairs")]
    pub nodes: BTreeMap<NodeKey, NodeHashes>,
    /// The strongly connected components of the child and dependency links.
    pub components: Vec<ComponentHash>,
    /// The edges between components: with `components`, the condensation DAG.
    pub component_edges: Vec<ComponentEdge>,
    pub graph: DimensionDigests,
    /// The bare shape: nodes and edges with no facts and no kinds.
    pub shape: Digest,
    /// Pairs of dimensions that vary together inside one group of nodes the
    /// bare shape cannot tell apart (bit [`pair_bit`]). A facet containing
    /// such a pair cannot be computed by combining per-dimension digests: two
    /// graphs can agree in each dimension separately yet pair the facts
    /// differently. Not hashed.
    pub mixed_pairs: u32,
    /// Whether the colouring of the bare shape (the refinement behind
    /// [`shape`](Self::shape)) gives every node a colour of its own. When it
    /// does, no two nodes can be exchanged by a symmetry of the skeleton, so
    /// every whole-graph digest in [`graph`](Self::graph) and every facet
    /// address of this graph is exact (see
    /// [`facet_exact`](Self::facet_exact)), and `mixed_pairs` is 0. Under
    /// [`Keys::Bound`](crate::policy::Keys::Bound) it is always true, since
    /// node keys make every colour distinct.
    ///
    /// False says only that the skeleton may have two nodes that refinement
    /// cannot tell apart, which includes the case of a true symmetry: two
    /// identical roots, or identical members of an unordered group. It is
    /// derived after the fold and never hashed; it is omitted from the
    /// serialized form when false, and a record written without it reads as
    /// false, which promises nothing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub shape_discrete: bool,
    /// The computed dimensions at which the final colouring of the
    /// whole-graph refinement gives every node a colour of its own. At such a
    /// dimension, two graphs with equal digests keep isomorphic graphs when
    /// only that dimension's facts are kept (equal graphs under bound keys),
    /// up to BLAKE3 collisions. A graph with a discrete shape is discrete at
    /// every computed dimension. Derived after the fold and never hashed; an
    /// empty set is omitted from the serialized form and promises nothing.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub graph_discrete: BTreeSet<Dimension>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The bit for a pair of distinct dimensions in [`GraphHashes::mixed_pairs`];
/// no bit for a dimension paired with itself.
pub fn pair_bit(a: Dimension, b: Dimension) -> u32 {
    if a == b {
        return 0;
    }
    let index = |d: Dimension| Dimension::ALL.iter().position(|x| *x == d).expect("closed set");
    let (i, j) = {
        let (x, y) = (index(a), index(b));
        if x < y { (x, y) } else { (y, x) }
    };
    let n = Dimension::ALL.len();
    // Pairs in order (0,1), (0,2), ..., (0,n-1), (1,2), ...
    let before: usize = (0..i).map(|k| n - 1 - k).sum();
    1 << (before + (j - i - 1))
}

/// Whether a mixed-pairs mask flags a pair inside this set of dimensions.
pub fn mask_needs_joint(mixed_pairs: u32, dimensions: &BTreeSet<Dimension>) -> bool {
    let dims: Vec<Dimension> = dimensions.iter().copied().collect();
    dims.iter()
        .enumerate()
        .any(|(i, &a)| dims[i + 1..].iter().any(|&b| mixed_pairs & pair_bit(a, b) != 0))
}

/// Whether the address at a facet with these `dimensions` is exact, from the
/// unhashed bits a graph carries: its `mixed_pairs` mask, whether its shape is
/// discrete, the dimensions whose whole-graph colouring is discrete, and the
/// [`dimensions_key`] of every joint digest whose colouring is discrete. The
/// dimensions must be ones the graph computed. See [`GraphHashes::facet_exact`]
/// for what the result means.
///
/// This is the one place the decision is made; [`GraphHashes::facet_exact`] and
/// the stored digest rows of the tool both go through it.
pub fn facet_is_exact(
    mixed_pairs: u32,
    shape_discrete: bool,
    graph_discrete: &BTreeSet<Dimension>,
    joint_discrete: &BTreeSet<String>,
    dimensions: &BTreeSet<Dimension>,
) -> bool {
    if dimensions.is_empty() {
        return false;
    }
    // Discrete shape: the skeleton has no symmetry, so an isomorphism of the
    // skeletons is unique and the same for every dimension; it carries the
    // facts of every dimension at once.
    if shape_discrete {
        return true;
    }
    // The address is the joint digest of the graph that keeps the facet's facts.
    if mask_needs_joint(mixed_pairs, dimensions) {
        return joint_discrete.contains(&dimensions_key(dimensions));
    }
    // The address combines the per-dimension digests. One dimension: exact
    // when its colouring is discrete. Several: not claimed. A shape that is not
    // discrete has a class of two nodes; a dimension that is discrete tells
    // them apart, so two discrete dimensions of a facet would flag their pair
    // and send the address to the joint pass above.
    dimensions.len() == 1 && dimensions.iter().all(|dimension| graph_discrete.contains(dimension))
}

/// A stable text key for a set of dimensions: their names joined by `+`, in
/// the fixed dimension order.
pub fn dimensions_key(dimensions: &BTreeSet<Dimension>) -> String {
    dimensions.iter().map(|d| d.as_str()).collect::<Vec<_>>().join("+")
}

impl GraphHashes {
    /// The component that holds a node, if the graph has the node.
    pub fn component_of(&self, key: &NodeKey) -> Option<&ComponentHash> {
        let node = self.nodes.get(key)?;
        self.components.get(node.component_index as usize)
    }

    /// Whether equal digests of this node are guaranteed to mean equal reached
    /// structure at `dimension`: the node's component is not in
    /// [`ComponentHash::tainted`] for it. False for a node the graph does not
    /// have and for a dimension that was not computed.
    ///
    /// This speaks of the per-node digests in [`GraphHashes::nodes`] and the
    /// component digests. It says nothing about the whole-graph digests in
    /// [`GraphHashes::graph`], which refine colours once more over every edge;
    /// [`GraphHashes::graph_discrete`] and [`GraphHashes::facet_exact`] speak of
    /// those. Reporting only: never hashed.
    pub fn is_exact(&self, node: &NodeKey, dimension: Dimension) -> bool {
        node_is_exact(&self.nodes, &self.components, node, dimension)
    }

    /// The components that are residual at some computed dimension, in
    /// component order.
    pub fn residual_components(&self) -> impl Iterator<Item = &ComponentHash> {
        self.components.iter().filter(|component| !component.residual.is_empty())
    }

    /// Whether this graph's address at `facet` needs the joint pass.
    pub fn needs_joint(&self, facet: &Facet) -> bool {
        mask_needs_joint(self.mixed_pairs, &facet.dimensions)
    }

    /// Whether the address of this graph at `facet` is exact: true means that
    /// every graph with an equal address (see [`facet_address`]) keeps the
    /// same graph as this one when only the facet's facts are kept, up to
    /// BLAKE3 collisions. "The same" is isomorphism under
    /// [`Keys::Free`](crate::policy::Keys::Free) and equality under
    /// [`Keys::Bound`](crate::policy::Keys::Bound). False means only that the
    /// two graphs are colour-refinement equivalent, which is weaker than
    /// isomorphic: a prism
    /// and the complete bipartite graph on 3 + 3 nodes, or two identical nodes
    /// with a flat edge each to itself against two identical nodes with flat
    /// edges to each other, are examples.
    ///
    /// Under bound keys every colouring is discrete, so this is true for every
    /// facet the graph computed. Under free keys it is true when
    /// [`shape_discrete`](Self::shape_discrete) is, and for a facet of one
    /// dimension when that dimension is in
    /// [`graph_discrete`](Self::graph_discrete). It is false for a facet that
    /// needs the joint pass, because the joint digest is computed from the
    /// graph and is not known here; [`facet_exact_with_joint`](Self::facet_exact_with_joint)
    /// takes the bits that [`joint_passes`] reports. It is also false for a
    /// facet of another policy and for a facet with a dimension that was not
    /// computed, which this graph says nothing about.
    ///
    /// Combining the digests of several dimensions is claimed exact only when
    /// the shape is discrete. Where it is not, the facet needs the joint pass
    /// as soon as two of its dimensions are discrete, since each of them
    /// separates the nodes of every symmetry class and so their pair is
    /// flagged in [`mixed_pairs`](Self::mixed_pairs).
    ///
    /// Derived after the fold and never hashed.
    pub fn facet_exact(&self, facet: &Facet) -> bool {
        self.facet_exact_with_joint(facet, &BTreeSet::new())
    }

    /// [`facet_exact`](Self::facet_exact) with the joint passes of this graph:
    /// `joint_discrete` holds the [`dimensions_key`] of every joint digest
    /// whose [`JointDigest::discrete`] is true.
    pub fn facet_exact_with_joint(&self, facet: &Facet, joint_discrete: &BTreeSet<String>) -> bool {
        facet.policy_id == self.policy_id
            && facet.dimensions.iter().all(|dimension| self.graph.get(*dimension).is_some())
            && facet_is_exact(
                self.mixed_pairs,
                self.shape_discrete,
                &self.graph_discrete,
                joint_discrete,
                &facet.dimensions,
            )
    }

    /// The combined address at a facet. Refuses a facet that needs the joint
    /// pass, since combining would over-match there; use
    /// [`facet_address`](crate::hash::facet_address) with the graph instead.
    pub fn facet_address(&self, facet: &Facet) -> Result<FacetAddress, CatalogError> {
        if facet.policy_id != self.policy_id {
            return Err(CatalogError::IndexPolicyMismatch {
                expected: facet.policy_id.to_hex(),
                actual: self.policy_id.to_hex(),
            });
        }
        if self.needs_joint(facet) {
            return Err(CatalogError::FacetNeedsJointPass);
        }
        let mut digests = BTreeMap::new();
        for dimension in &facet.dimensions {
            let digest = self
                .graph
                .get(*dimension)
                .ok_or(CatalogError::MissingDimension {
                    dimension: dimension.as_str(),
                })?;
            digests.insert(*dimension, *digest);
        }
        FacetAddress::new(facet.clone(), digests)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestResult {
    pub request: DigestRequest,
    pub hashes: GraphHashes,
}

/// Whether the graph's child edges, and with `include_dependency` also its
/// Dependency edges, form no cycle. Hashing accepts cycles; a recipe that
/// promises acyclic graphs checks this at ingest.
pub fn check_acyclic(graph: &Graph, include_dependency: bool) -> Result<(), CatalogError> {
    graph.validate()?;
    acyclic::check_acyclic(&view::IndexedGraph::build(graph), include_dependency)
}

/// Check a graph against its recipe's declaration, acyclicity included.
pub fn check_recipe(
    decl: &crate::recipe::RecipeDecl,
    graph: &Graph,
) -> Result<(), Vec<crate::recipe::Violation>> {
    use crate::recipe::{Acyclic, Violation};
    // The same structural checks hashing applies: a graph that could not be
    // hashed is not conformant either.
    if let Err(error) = graph.validate() {
        return Err(vec![Violation { at: None, problem: error.to_string() }]);
    }
    let mut violations = decl.check(graph).err().unwrap_or_default();
    let cycle = match decl.acyclic {
        Acyclic::No => Ok(()),
        Acyclic::Children => check_acyclic(graph, false),
        Acyclic::ChildrenAndDependency => check_acyclic(graph, true),
    };
    if let Err(error) = cycle {
        violations.push(Violation { at: None, problem: error.to_string() });
    }
    if violations.is_empty() { Ok(()) } else { Err(violations) }
}

/// The per-node part of a digest result: the digests of every node, the
/// components and the edges between them, and nothing about the graph as a
/// whole. This is what matching nodes of two graphs reads; it skips the
/// whole-graph colour refinements, the bare-shape refinement and the mixed-pairs
/// mask of [`GraphHashes`].
///
/// Every field equals the field of the same name in [`digest_graph`]'s result for
/// the same request and graph.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeDigests {
    pub policy_id: PolicyId,
    #[serde(with = "crate::serde_pairs")]
    pub nodes: BTreeMap<NodeKey, NodeHashes>,
    /// The strongly connected components of the child and dependency links.
    pub components: Vec<ComponentHash>,
    /// The edges between components: with `components`, the condensation DAG.
    pub component_edges: Vec<ComponentEdge>,
}

impl NodeDigests {
    /// The component that holds a node, if the graph has the node.
    pub fn component_of(&self, key: &NodeKey) -> Option<&ComponentHash> {
        let node = self.nodes.get(key)?;
        self.components.get(node.component_index as usize)
    }

    /// As [`GraphHashes::is_exact`].
    pub fn is_exact(&self, node: &NodeKey, dimension: Dimension) -> bool {
        node_is_exact(&self.nodes, &self.components, node, dimension)
    }

    /// As [`GraphHashes::residual_components`].
    pub fn residual_components(&self) -> impl Iterator<Item = &ComponentHash> {
        self.components.iter().filter(|component| !component.residual.is_empty())
    }
}

/// The per-node digests, and what the whole-graph pass reads on top of them.
struct FoldedNodes<'g> {
    view: view::IndexedGraph<'g>,
    /// Each node's `tree` digests, by node id.
    final_digests: Vec<DimensionDigests>,
    digests: NodeDigests,
}

/// The steps both entry points share: check the request, index the graph, and
/// compute the local digests and the condensed fold.
fn fold_nodes<'g>(
    request: &DigestRequest,
    graph: &'g Graph,
) -> Result<FoldedNodes<'g>, CatalogError> {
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
    let view = view::IndexedGraph::build(graph);

    let mut local = Vec::with_capacity(view.len());
    for id in 0..view.len() {
        local.push(local::local_node_digests(policy, view.node(id), dims)?);
    }

    let condensed::Condensed {
        nodes: final_digests,
        components,
        component_edges,
        component_of,
    } = condensed::condensed_digests(policy, &view, dims, &local)?;

    let nodes = (0..view.len())
        .map(|id| {
            let key = view.key(id).clone();
            let ci = component_of[id];
            (
                key,
                NodeHashes {
                    local: local[id].clone(),
                    tree: final_digests[id].clone(),
                    component: Some(components[ci as usize].digests.clone()),
                    component_index: ci,
                },
            )
        })
        .collect();

    Ok(FoldedNodes {
        view,
        final_digests,
        digests: NodeDigests {
            policy_id: policy.policy_id(),
            nodes,
            components,
            component_edges,
        },
    })
}

/// Compute the per-node digests of a graph under a policy, without the
/// whole-graph parts of [`digest_graph`]. Fails for the same reasons.
pub fn node_digests(request: &DigestRequest, graph: &Graph) -> Result<NodeDigests, CatalogError> {
    Ok(fold_nodes(request, graph)?.digests)
}

/// Compute per-dimension digests for a graph under a policy: the per-node
/// digests of [`node_digests`], then the whole-graph digests.
pub fn digest_graph(request: &DigestRequest, graph: &Graph) -> Result<DigestResult, CatalogError> {
    let FoldedNodes {
        view,
        final_digests,
        digests:
            NodeDigests {
                policy_id,
                nodes,
                components,
                component_edges,
            },
    } = fold_nodes(request, graph)?;

    let policy = &request.policy;
    let mut graph_digests = DimensionDigests::default();
    let mut colours: BTreeMap<Dimension, Vec<Digest>> = BTreeMap::new();
    for dimension in &request.dimensions {
        let (digest, final_colours) = graph_digest::graph_digest_for_dimension(
            policy,
            graph,
            &view,
            &final_digests,
            *dimension,
        )?;
        graph_digests.insert(*dimension, digest);
        colours.insert(*dimension, final_colours);
    }
    let (shape, shape_colours) = graph_digest::shape_digest(policy, graph, &view)?;
    let mixed_pairs = mixed_pairs(&shape_colours, &colours);
    // Derived from the final colours; nothing here is hashed.
    let shape_discrete = graph_digest::is_discrete(&shape_colours);
    let graph_discrete = colours
        .iter()
        .filter(|(_, final_colours)| graph_digest::is_discrete(final_colours))
        .map(|(dimension, _)| *dimension)
        .collect();

    Ok(DigestResult {
        request: request.clone(),
        hashes: GraphHashes {
            policy_id,
            nodes,
            components,
            component_edges,
            graph: graph_digests,
            shape,
            mixed_pairs,
            shape_discrete,
            graph_discrete,
        },
    })
}

/// For every group of nodes the bare shape cannot tell apart, which
/// dimensions vary inside it; every pair of dimensions that vary inside one
/// group is recorded.
fn mixed_pairs(shape_colours: &[Digest], colours: &BTreeMap<Dimension, Vec<Digest>>) -> u32 {
    let mut groups: BTreeMap<&Digest, Vec<usize>> = BTreeMap::new();
    for (id, colour) in shape_colours.iter().enumerate() {
        groups.entry(colour).or_default().push(id);
    }
    let mut mask = 0;
    for members in groups.values().filter(|members| members.len() > 1) {
        let varying: Vec<Dimension> = colours
            .iter()
            .filter(|(_, c)| members.iter().any(|&m| c[m] != c[members[0]]))
            .map(|(d, _)| *d)
            .collect();
        for (i, &a) in varying.iter().enumerate() {
            for &b in &varying[i + 1..] {
                mask |= pair_bit(a, b);
            }
        }
    }
    mask
}

/// The address of a graph at a facet: combined from the stored per-dimension
/// digests where that is exact, otherwise from the joint pass.
pub fn facet_address(
    policy: &HashPolicy,
    graph: &Graph,
    hashes: &GraphHashes,
    facet: &Facet,
) -> Result<FacetAddress, CatalogError> {
    if facet.policy_id != hashes.policy_id || !hashes.needs_joint(facet) {
        return hashes.facet_address(facet);
    }
    Ok(FacetAddress::joint(facet.clone(), joint_digest(policy, graph, &facet.dimensions)?))
}

/// [`facet_address`] with whether the address is exact (see [`Address`]), from
/// the same bits a graph carries: the one decision is [`facet_is_exact`]. Where
/// the facet needs the joint pass, the joint digest and whether its colouring is
/// discrete come from the same [`joint_pass`] that gives the address, so the
/// answer does not depend on the caller threading joint bits through
/// [`GraphHashes::facet_exact_with_joint`].
pub fn facet_address_with_exactness(
    policy: &HashPolicy,
    graph: &Graph,
    hashes: &GraphHashes,
    facet: &Facet,
) -> Result<Address, CatalogError> {
    if facet.policy_id != hashes.policy_id || !hashes.needs_joint(facet) {
        return Ok(Address { address: hashes.facet_address(facet)?, exact: hashes.facet_exact(facet) });
    }
    let pass = joint_pass(policy, graph, &facet.dimensions)?;
    let joint_discrete: BTreeSet<String> =
        if pass.discrete { BTreeSet::from([dimensions_key(&facet.dimensions)]) } else { BTreeSet::new() };
    Ok(Address {
        address: FacetAddress::joint(facet.clone(), pass.digest),
        exact: hashes.facet_exact_with_joint(facet, &joint_discrete),
    })
}

/// The address of a graph at a facet, in one call: hashes every dimension and
/// combines the ones the facet keeps.
///
/// To ask about several facets of one graph, call [`digest_graph`] once and
/// [`facet_address`] for each facet; that hashes the graph only once.
pub fn graph_address(policy: &HashPolicy, graph: &Graph, facet: &Facet) -> Result<Digest, CatalogError> {
    Ok(graph_address_with_exactness(policy, graph, facet)?.address.address_digest())
}

/// [`graph_address`] with whether the address is exact: the whole answer for
/// one graph and one facet in one call. The address is the same as
/// [`graph_address`] gives; see [`Address`] for what the bit promises.
///
/// To ask about several facets of one graph, call [`digest_graph`] once and
/// [`facet_address_with_exactness`] for each facet.
pub fn graph_address_with_exactness(
    policy: &HashPolicy,
    graph: &Graph,
    facet: &Facet,
) -> Result<Address, CatalogError> {
    let request = DigestRequest::all_dimensions(graph.graph_key.clone(), policy.clone());
    let hashes = digest_graph(&request, graph)?.hashes;
    facet_address_with_exactness(policy, graph, &hashes, facet)
}

/// The joint digest of every set of computed dimensions the mask flags, keyed
/// by [`dimensions_key`]. Empty for a graph with no flagged pair, which is
/// nearly every graph. Stored at ingest so that a facet query never needs the
/// graph.
pub fn joint_digests(
    policy: &HashPolicy,
    graph: &Graph,
    hashes: &GraphHashes,
) -> Result<BTreeMap<String, Digest>, CatalogError> {
    Ok(joint_passes(policy, graph, hashes)?
        .into_iter()
        .map(|(key, pass)| (key, pass.digest))
        .collect())
}

/// A joint digest and whether its colouring is discrete: whether the graph
/// that keeps the facet's facts has a colour of its own for every node. When it
/// does, equal joint digests mean isomorphic graphs once only the facet's facts
/// are kept (equal graphs under bound keys), up to BLAKE3 collisions. Not
/// hashed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JointDigest {
    pub digest: Digest,
    pub discrete: bool,
}

/// [`joint_digests`] with the exactness bit of each pass, keyed by
/// [`dimensions_key`]. Feed the keys with a true bit to
/// [`GraphHashes::facet_exact_with_joint`].
pub fn joint_passes(
    policy: &HashPolicy,
    graph: &Graph,
    hashes: &GraphHashes,
) -> Result<BTreeMap<String, JointDigest>, CatalogError> {
    let mut out = BTreeMap::new();
    if hashes.mixed_pairs == 0 {
        return Ok(out);
    }
    let computed: Vec<Dimension> = hashes.graph.values.keys().copied().collect();
    for subset in 1u32..(1 << computed.len()) {
        let dimensions: BTreeSet<Dimension> = computed
            .iter()
            .enumerate()
            .filter(|(i, _)| subset & (1 << i) != 0)
            .map(|(_, d)| *d)
            .collect();
        if dimensions.len() > 1 && mask_needs_joint(hashes.mixed_pairs, &dimensions) {
            out.insert(dimensions_key(&dimensions), joint_pass(policy, graph, &dimensions)?);
        }
    }
    Ok(out)
}

/// The graph the joint pass hashes: every fact of `dimensions` moved into the
/// structure dimension under a name prefixed by its dimension, so that one
/// digest covers them all. Kinds are kept only when structure is among the
/// dimensions. The skeleton is unchanged.
pub fn joint_graph(graph: &Graph, dimensions: &BTreeSet<Dimension>) -> Result<Graph, CatalogError> {
    let mut joint = Graph::new(graph.graph_key.clone());
    for node in graph.nodes.values() {
        let kind = if dimensions.contains(&Dimension::Structure) { node.kind.as_str() } else { "_" };
        joint.add_node(node.key.clone(), kind)?;
        for field in node.fields.iter().filter(|f| dimensions.contains(&f.dimension)) {
            joint.add_field(
                &node.key,
                Dimension::Structure,
                format!("{}/{}", field.dimension.as_str(), field.name.as_str()),
                field.value.clone(),
            )?;
        }
    }
    joint.children = graph.children.clone();
    joint.edges = graph.edges.clone();
    Ok(joint)
}

/// The joint pass: hash [`joint_graph`] in the structure dimension.
pub fn joint_digest(
    policy: &HashPolicy,
    graph: &Graph,
    dimensions: &BTreeSet<Dimension>,
) -> Result<Digest, CatalogError> {
    Ok(joint_pass(policy, graph, dimensions)?.digest)
}

/// [`joint_digest`] with whether the colouring of the joint graph is discrete.
pub fn joint_pass(
    policy: &HashPolicy,
    graph: &Graph,
    dimensions: &BTreeSet<Dimension>,
) -> Result<JointDigest, CatalogError> {
    let joint = joint_graph(graph, dimensions)?;
    let request = DigestRequest::new(graph.graph_key.clone(), policy.clone(), [Dimension::Structure])?;
    let hashes = digest_graph(&request, &joint)?.hashes;
    Ok(JointDigest {
        digest: *hashes.graph.get(Dimension::Structure).expect("structure requested"),
        discrete: hashes.graph_discrete.contains(&Dimension::Structure),
    })
}

/// The per-node digests of [`joint_graph`] under `policy`: what the joint pass
/// folds, kept per node instead of as one graph digest. The facts of
/// `dimensions` are all in the structure dimension of the result, so read the
/// `tree` digest at [`Dimension::Structure`]. A node with a given key in the
/// result is the node with that key in `graph`.
pub fn joint_node_digests(
    policy: &HashPolicy,
    graph: &Graph,
    dimensions: &BTreeSet<Dimension>,
) -> Result<NodeDigests, CatalogError> {
    let joint = joint_graph(graph, dimensions)?;
    let request = DigestRequest::new(graph.graph_key.clone(), policy.clone(), [Dimension::Structure])?;
    node_digests(&request, &joint)
}

/// A node's address at a facet together with whether that address is exact.
///
/// The bit is about this node, not about the one it is compared with: it is
/// true when equal addresses of this facet imply the same fragment (see
/// [`node_addresses`]). It is derived after hashing and is never part of an
/// address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAddress {
    /// The node's context-free digest at the facet.
    pub digest: Digest,
    /// Whether the node's component is exact at the facet, as
    /// [`GraphHashes::is_exact`] says for one dimension.
    pub exact: bool,
}

/// The address of every node of `graph` at `facet`: the digest of the fragment
/// the node starts, which is the node, what it reaches along child links and
/// Dependency edges, and only the facet's facts. It is the node-level
/// counterpart of [`facet_address`].
///
/// The law, for a facet of several dimensions:
///
/// ```text
/// node_addresses(policy, graph, facet) = the `tree` digests, in the structure
///                                        dimension, of node_digests(joint_graph(graph, facet.dimensions))
/// ```
///
/// All the facts of the facet are hashed together in one graph, so a node
/// address pairs the facts of different dimensions the way the graph does. Two
/// nodes can agree in each dimension separately and still differ here: parents
/// whose two children carry the names a, b and the types X, Y, paired as (a, X),
/// (b, Y) in one and as (a, Y), (b, X) in the other, have equal digests at
/// `names` and at `types` and different addresses at both. This is the
/// node-level form of the obstruction [`GraphHashes::mixed_pairs`] reports for
/// whole graphs; unlike [`facet_address`], which combines the per-dimension
/// digests where the graph has no such pair, a node address always takes the
/// joint pass for a facet of several dimensions, so that the address of a node
/// does not depend on which other nodes its graph holds.
///
/// For a facet of one dimension there is no pairing to get wrong, and the
/// address is the node's `tree` digest at that dimension, as
/// [`node_digests`] gives it.
///
/// Equal addresses of two nodes, in one graph or in two, under one policy and
/// facet, say that the two fragments are the same once only the facet's facts
/// are kept (isomorphic under [`Keys::Free`](crate::policy::Keys::Free), equal
/// under [`Keys::Bound`](crate::policy::Keys::Bound)), up to BLAKE3 collisions,
/// when [`NodeAddress::exact`] is true for either node. The fragment is what the
/// node reaches along child links and Dependency edges; the node's parents and
/// edges of any other role are not part of it. When the bit is false, equal
/// addresses mean only that colour refinement cannot tell the two fragments
/// apart. As for [`GraphHashes::is_exact`], an address does not tell a reached
/// node that several parents share from separate identical copies of it.
///
/// Fails when the facet is of another policy than `policy`, when it has no
/// dimension, and for every reason hashing can fail.
pub fn node_addresses(
    policy: &HashPolicy,
    graph: &Graph,
    facet: &Facet,
) -> Result<BTreeMap<NodeKey, NodeAddress>, CatalogError> {
    if facet.policy_id != policy.policy_id() {
        return Err(CatalogError::IndexPolicyMismatch {
            expected: facet.policy_id.to_hex(),
            actual: policy.policy_id().to_hex(),
        });
    }
    let (folded, dimension) = match facet.dimensions.iter().copied().collect::<Vec<_>>()[..] {
        [] => return Err(CatalogError::EmptyDimensions),
        [dimension] => {
            let request = DigestRequest::new(graph.graph_key.clone(), policy.clone(), [dimension])?;
            (node_digests(&request, graph)?, dimension)
        }
        _ => (joint_node_digests(policy, graph, &facet.dimensions)?, Dimension::Structure),
    };
    folded
        .nodes
        .iter()
        .map(|(key, hashes)| {
            let digest = *hashes.tree.get(dimension).ok_or(CatalogError::MissingDimension {
                dimension: dimension.as_str(),
            })?;
            Ok((key.clone(), NodeAddress { digest, exact: folded.is_exact(key, dimension) }))
        })
        .collect()
}
