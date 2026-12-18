//! Hashing and structure of one side of a comparison.

use std::collections::HashMap;
use std::sync::Arc;

use riff_catalog_core::{
    CatalogError, Digest, Dimension, DimensionDigests, EdgeRole, Graph, HashPolicy, Keys, Node,
    NodeKey, joint_node_digests,
};
use serde::{Deserialize, Serialize};

use crate::{AlignOptions, NodeId};

/// Marks "no node" in the id arrays.
pub(crate) const NONE: u32 = u32::MAX;

/// One child link, by the child's id.
pub(crate) struct Child {
    pub label: Arc<str>,
    pub ordinal: u32,
    pub id: u32,
}

/// One incoming child link.
pub(crate) struct ParentEdge {
    pub parent: u32,
    pub label: Arc<str>,
}

/// One outgoing dependency edge.
pub(crate) struct Dep {
    pub label: Arc<str>,
    pub target: u32,
}

/// An edge that is neither a child link, a dependency nor provenance.
pub(crate) struct Loose {
    pub source: u32,
    pub target: u32,
    pub role: EdgeRole,
    pub label: Arc<str>,
}

/// One child link of a node, as [`Prepared::children`] lists it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Link<'a> {
    /// The group the child is in.
    pub label: &'a str,
    /// The child's position in its group; 0 for every child of an unordered group.
    pub ordinal: u32,
    pub id: NodeId,
}

/// One graph, hashed and indexed for matching. It owns what it reads, so it can
/// outlive the caller's handle on the graph and be kept between versions.
///
/// Nodes are numbered in a structural order, so a [`NodeId`] says nothing about
/// the node's key: a preorder walk from the roots, roots by digest, children by
/// label, ordinal and digest, and what the walk misses by digest. Only nodes
/// with equal digests, which content cannot tell apart, are ordered by key. A
/// node's subtree in the walk is the id range from the node for `size` ids, so
/// "lies below" is a range test.
pub struct Prepared {
    pub(crate) graph: Arc<Graph>,
    pub(crate) options: AlignOptions,
    pub(crate) keys: Vec<NodeKey>,
    /// The ids in key order, which is the order the graph lists its nodes in.
    pub(crate) by_key: Vec<u32>,
    pub(crate) kinds: Vec<Arc<str>>,
    /// The node's context-free digest over the matching facts, free keys.
    pub(crate) digest: Vec<Digest>,
    /// The digest of the node's own facts and kind alone, free keys: what it
    /// says about itself, apart from its children and dependencies.
    pub(crate) local: Vec<Digest>,
    /// Children by (label, ordinal, digest, id).
    pub(crate) children: Vec<Vec<Child>>,
    pub(crate) parents: Vec<Vec<ParentEdge>>,
    /// The node that first reached this one in the walk.
    pub(crate) span_parent: Vec<u32>,
    /// Nodes in the node's subtree of the walk, itself included.
    pub(crate) size: Vec<u32>,
    /// Nodes with no incoming child link, in id order.
    pub(crate) roots: Vec<u32>,
    pub(crate) comp_of: Vec<u32>,
    /// Members of each component, in id order.
    pub(crate) components: Vec<Vec<u32>>,
    pub(crate) comp_digest: Vec<Digest>,
    /// The components each component has an edge to, in index order.
    pub(crate) comp_out: Vec<Vec<u32>>,
    pub(crate) deps: Vec<Vec<Dep>>,
    pub(crate) loose: Vec<Loose>,
}

impl Prepared {
    /// The number of nodes.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether the graph has no nodes.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The graph that was prepared.
    pub fn graph(&self) -> &Arc<Graph> {
        &self.graph
    }

    /// The options the graph was prepared with.
    pub fn options(&self) -> &AlignOptions {
        &self.options
    }

    /// The key of a node.
    pub fn key(&self, id: NodeId) -> &NodeKey {
        &self.keys[id.0 as usize]
    }

    /// The node with a key, if the graph has it.
    pub fn id_of(&self, key: &NodeKey) -> Option<NodeId> {
        let at = self
            .by_key
            .binary_search_by(|&id| self.keys[id as usize].cmp(key))
            .ok()?;
        Some(NodeId(self.by_key[at]))
    }

    /// The node, with its kind and facts.
    pub fn node(&self, id: NodeId) -> &Node {
        &self.graph.nodes[&self.keys[id.0 as usize]]
    }

    /// The node's kind.
    pub fn kind(&self, id: NodeId) -> &str {
        &self.kinds[id.0 as usize]
    }

    /// The node's digest over the matching facts, with free keys.
    pub fn digest(&self, id: NodeId) -> &Digest {
        &self.digest[id.0 as usize]
    }

    /// The number of nodes in the node's subtree of the structural walk.
    pub fn size(&self, id: NodeId) -> u32 {
        self.size[id.0 as usize]
    }

    /// The node that first reached this one in the structural walk.
    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        match self.span_parent[id.0 as usize] {
            NONE => None,
            parent => Some(NodeId(parent)),
        }
    }

    /// The nodes with no incoming child link, in id order.
    pub fn roots(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.roots.iter().map(|&id| NodeId(id))
    }

    /// The child links of a node, by label, ordinal and then the child's digest:
    /// an order that does not depend on any key.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = Link<'_>> + '_ {
        self.children[id.0 as usize].iter().map(|child| Link {
            label: &child.label,
            ordinal: child.ordinal,
            id: NodeId(child.id),
        })
    }

    /// The graph's nodes by id.
    pub(crate) fn node_refs(&self) -> Vec<&Node> {
        let mut refs: Vec<Option<&Node>> = vec![None; self.len()];
        for (&id, node) in self.by_key.iter().zip(self.graph.nodes.values()) {
            refs[id as usize] = Some(node);
        }
        refs.into_iter()
            .map(|node| node.expect("every id has a node"))
            .collect()
    }

    /// The groups of a node's children, one slice per label.
    pub(crate) fn groups(&self, id: u32) -> impl Iterator<Item = &[Child]> + '_ {
        self.children[id as usize].chunk_by(|a, b| a.label == b.label)
    }

    /// Whether the node has a child link.
    pub(crate) fn has_children(&self, id: u32) -> bool {
        !self.children[id as usize].is_empty()
    }
}

/// A preorder walk over child links with an explicit stack.
struct Walk {
    /// The walk id of each provisional id, or `NONE` before it is reached.
    rank: Vec<u32>,
    /// Provisional ids in walk order.
    order: Vec<u32>,
    /// The provisional id that first reached each node.
    via: Vec<u32>,
    stack: Vec<(u32, u32)>,
}

impl Walk {
    /// Number the nodes first reached from `start`, in preorder, unless a
    /// previous walk numbered them.
    fn run(&mut self, start: u32, children: &[Vec<(&str, u32, u32)>]) {
        self.stack.push((start, NONE));
        while let Some((node, via)) = self.stack.pop() {
            if self.rank[node as usize] != NONE {
                continue;
            }
            self.rank[node as usize] = self.order.len() as u32;
            self.order.push(node);
            self.via[node as usize] = via;
            for &(_, _, child) in children[node as usize].iter().rev() {
                if self.rank[child as usize] == NONE {
                    self.stack.push((child, node));
                }
            }
        }
    }
}

/// Whether two groups of children under one label are unordered: every ordinal
/// is 0 and a side has two or more children. Anything else is a sequence, and
/// a single child is a sequence of length one.
pub(crate) fn is_set(a: &[Child], b: &[Child]) -> bool {
    a.iter().chain(b).all(|child| child.ordinal == 0) && (a.len() >= 2 || b.len() >= 2)
}

/// One shared copy of each distinct text, so that the many nodes and links that
/// repeat a kind or a label hold one allocation between them.
#[derive(Default)]
struct Interner<'g>(HashMap<&'g str, Arc<str>>);

impl<'g> Interner<'g> {
    fn get(&mut self, text: &'g str) -> Arc<str> {
        self.0
            .entry(text)
            .or_insert_with(|| Arc::from(text))
            .clone()
    }
}

/// What [`prepare_hashed`] reads from the hashing of one graph: for each node,
/// in key order, its digests and component, and the components with the edges
/// between them. It is a function of the graph's content and the options'
/// `level` and `matching` alone, so it can be kept and used again for the same
/// graph. [`hash`] makes it. Every edge between components goes to a lower
/// component index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hashed {
    nodes: Vec<HashedNode>,
    components: Vec<HashedComponent>,
    /// (from, to) component indices of the edges between components.
    edges: Vec<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct HashedNode {
    digest: Digest,
    local: Digest,
    component: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct HashedComponent {
    /// Positions of the members in key order.
    members: Vec<u32>,
    digest: Digest,
}

impl Hashed {
    /// Whether this can describe `graph`: it has one entry per node and every
    /// index it holds is in range. A [`Hashed`] read back from storage is checked
    /// with this before it is used.
    pub fn fits(&self, graph: &Graph) -> bool {
        let (nodes, components) = (self.nodes.len(), self.components.len() as u32);
        nodes == graph.nodes.len()
            && self.nodes.iter().all(|node| node.component < components)
            && self
                .components
                .iter()
                .all(|c| c.members.iter().all(|&m| (m as usize) < nodes))
            && self.edges.iter().all(|&(from, to)| to < from && from < components)
    }
}

/// Hash `graph` with free keys over the matching facts: the part of [`prepare`]
/// that costs time and depends on the graph's content alone.
///
/// Fails when the matching facts do not include structure, which carries node
/// kinds, and for every reason hashing can fail.
pub fn hash(graph: &Graph, options: &AlignOptions) -> Result<Hashed, CatalogError> {
    if !options.matching.contains(&Dimension::Structure) {
        return Err(CatalogError::MissingDimension {
            dimension: Dimension::Structure.as_str(),
        });
    }
    let policy = HashPolicy::new(options.level.as_str(), Keys::Free)?;
    let hashes = joint_node_digests(&policy, graph, &options.matching)?;
    let structure = |digests: &DimensionDigests| {
        digests
            .get(Dimension::Structure)
            .copied()
            .ok_or(CatalogError::MissingDimension {
                dimension: Dimension::Structure.as_str(),
            })
    };
    let at: HashMap<&NodeKey, u32> = hashes
        .nodes
        .keys()
        .enumerate()
        .map(|(i, key)| (key, i as u32))
        .collect();
    let nodes = hashes
        .nodes
        .values()
        .map(|hashed| {
            Ok(HashedNode {
                digest: structure(&hashed.tree)?,
                local: structure(&hashed.local)?,
                component: hashed.component_index,
            })
        })
        .collect::<Result<Vec<_>, CatalogError>>()?;
    let components = hashes
        .components
        .iter()
        .map(|component| {
            let mut members: Vec<u32> = component.members.iter().map(|key| at[key]).collect();
            members.sort_unstable();
            Ok(HashedComponent {
                members,
                digest: structure(&component.digests)?,
            })
        })
        .collect::<Result<Vec<_>, CatalogError>>()?;
    let edges = hashes
        .component_edges
        .iter()
        .map(|edge| (edge.from, edge.to))
        .collect();
    Ok(Hashed {
        nodes,
        components,
        edges,
    })
}

/// Hash `graph` with free keys over the matching facts and index it.
///
/// The result holds the graph and a copy of the options and borrows nothing.
/// Fails when the matching facts do not include structure, which carries node
/// kinds, and for every reason hashing can fail.
pub fn prepare(graph: Arc<Graph>, options: &AlignOptions) -> Result<Prepared, CatalogError> {
    let hashed = hash(&graph, options)?;
    prepare_hashed(graph, options, &hashed)
}

/// [`prepare`] with the hashing already done: `hashed` must be [`hash`] of
/// `graph` under `options`, or a copy of it that was kept. Fails with
/// [`CatalogError::HashesDoNotFit`] when `hashed` cannot describe `graph`
/// ([`Hashed::fits`]), and when the matching facts do not include structure.
pub fn prepare_hashed(
    graph: Arc<Graph>,
    options: &AlignOptions,
    hashed: &Hashed,
) -> Result<Prepared, CatalogError> {
    if !options.matching.contains(&Dimension::Structure) {
        return Err(CatalogError::MissingDimension {
            dimension: Dimension::Structure.as_str(),
        });
    }
    if !hashed.fits(&graph) {
        return Err(CatalogError::HashesDoNotFit);
    }

    // Provisional ids in key order, which is the order the hashes list nodes in.
    // They only index the arrays below until the walk assigns the real ids.
    let n = graph.nodes.len();
    let tkeys: Vec<&NodeKey> = graph.nodes.keys().collect();
    let tnodes: Vec<&Node> = graph.nodes.values().collect();
    let tid: HashMap<&NodeKey, u32> = tkeys
        .iter()
        .enumerate()
        .map(|(i, key)| (*key, i as u32))
        .collect();

    let tdigest: Vec<Digest> = hashed.nodes.iter().map(|node| node.digest).collect();
    let tlocal: Vec<Digest> = hashed.nodes.iter().map(|node| node.local).collect();
    let tcomp: Vec<u32> = hashed.nodes.iter().map(|node| node.component).collect();

    // Child links, each parent's in (label, ordinal, digest, key order).
    let mut tchildren: Vec<Vec<(&str, u32, u32)>> = vec![Vec::new(); n];
    let mut has_parent = vec![false; n];
    for edge in &graph.children {
        let (parent, child) = (tid[&edge.parent], tid[&edge.child]);
        tchildren[parent as usize].push((edge.label.as_str(), edge.ordinal, child));
        has_parent[child as usize] = true;
    }
    for list in &mut tchildren {
        list.sort_by(|a, b| {
            (a.0, a.1)
                .cmp(&(b.0, b.1))
                .then_with(|| tdigest[a.2 as usize].cmp(&tdigest[b.2 as usize]))
                .then_with(|| a.2.cmp(&b.2))
        });
    }

    // The structural walk: roots by digest, then whatever it did not reach (nodes
    // on child cycles) by digest, each reached from its own start.
    let by_digest = |a: &u32, b: &u32| {
        tdigest[*a as usize]
            .cmp(&tdigest[*b as usize])
            .then_with(|| a.cmp(b))
    };
    let mut starts: Vec<u32> = (0..n as u32).filter(|&t| !has_parent[t as usize]).collect();
    starts.sort_by(by_digest);
    let mut walk = Walk {
        rank: vec![NONE; n],
        order: Vec::with_capacity(n),
        via: vec![NONE; n],
        stack: Vec::new(),
    };
    for &start in &starts {
        walk.run(start, &tchildren);
    }
    let mut rest: Vec<u32> = (0..n as u32)
        .filter(|&t| walk.rank[t as usize] == NONE)
        .collect();
    rest.sort_by(by_digest);
    for &start in &rest {
        walk.run(start, &tchildren);
    }
    let Walk {
        rank,
        order,
        via: tspan,
        ..
    } = walk;
    debug_assert_eq!(order.len(), n);

    // Everything below is indexed by the walk's ids.
    let mut texts = Interner::default();
    let keys: Vec<NodeKey> = order.iter().map(|&t| tkeys[t as usize].clone()).collect();
    let kinds: Vec<Arc<str>> = order
        .iter()
        .map(|&t| texts.get(tnodes[t as usize].kind.as_str()))
        .collect();
    let digest: Vec<Digest> = order.iter().map(|&t| tdigest[t as usize]).collect();
    let local: Vec<Digest> = order.iter().map(|&t| tlocal[t as usize]).collect();
    let comp_of: Vec<u32> = order.iter().map(|&t| tcomp[t as usize]).collect();
    let span_parent: Vec<u32> = order
        .iter()
        .map(|&t| match tspan[t as usize] {
            NONE => NONE,
            parent => rank[parent as usize],
        })
        .collect();
    // Provisional ids are in key order, and `rank` maps them to ids.
    let by_key: Vec<u32> = rank.clone();
    let ids: HashMap<&NodeKey, u32> = tkeys
        .iter()
        .zip(&by_key)
        .map(|(key, &id)| (*key, id))
        .collect();

    // A parent has a lower id than everything it first reached, so one pass from
    // the end sums each subtree.
    let mut size = vec![1u32; n];
    for id in (0..n).rev() {
        if span_parent[id] != NONE {
            size[span_parent[id] as usize] += size[id];
        }
    }

    let mut children: Vec<Vec<Child>> = order
        .iter()
        .map(|&t| {
            tchildren[t as usize]
                .iter()
                .map(|&(label, ordinal, child)| Child {
                    label: texts.get(label),
                    ordinal,
                    id: rank[child as usize],
                })
                .collect()
        })
        .collect();
    for list in &mut children {
        list.sort_by(|a, b| {
            (&a.label, a.ordinal)
                .cmp(&(&b.label, b.ordinal))
                .then_with(|| digest[a.id as usize].cmp(&digest[b.id as usize]))
                .then_with(|| a.id.cmp(&b.id))
        });
    }
    let mut parents: Vec<Vec<ParentEdge>> = (0..n).map(|_| Vec::new()).collect();
    for (parent, list) in children.iter().enumerate() {
        for child in list {
            parents[child.id as usize].push(ParentEdge {
                parent: parent as u32,
                label: child.label.clone(),
            });
        }
    }
    let roots: Vec<u32> = (0..n as u32)
        .filter(|&id| parents[id as usize].is_empty())
        .collect();

    let components: Vec<Vec<u32>> = hashed
        .components
        .iter()
        .map(|component| {
            let mut members: Vec<u32> = component
                .members
                .iter()
                .map(|&t| by_key[t as usize])
                .collect();
            members.sort_unstable();
            members
        })
        .collect();
    let comp_digest: Vec<Digest> = hashed.components.iter().map(|c| c.digest).collect();
    let mut comp_out: Vec<Vec<u32>> = vec![Vec::new(); components.len()];
    for &(from, to) in &hashed.edges {
        comp_out[from as usize].push(to);
    }
    for list in &mut comp_out {
        list.sort_unstable();
        list.dedup();
    }

    let mut deps: Vec<Vec<Dep>> = (0..n).map(|_| Vec::new()).collect();
    let mut loose = Vec::new();
    for edge in &graph.edges {
        let (source, target) = (ids[&edge.source], ids[&edge.target]);
        if edge.role.is_recursive() {
            deps[source as usize].push(Dep {
                label: texts.get(edge.label.as_str()),
                target,
            });
        } else if edge.role != EdgeRole::Origin {
            loose.push(Loose {
                source,
                target,
                role: edge.role,
                label: texts.get(edge.label.as_str()),
            });
        }
    }
    for list in &mut deps {
        list.sort_by(|a, b| (&a.label, a.target).cmp(&(&b.label, b.target)));
    }

    // The borrows of the graph end here, so that the graph can move into the result.
    drop((texts, ids, tid, tkeys, tnodes));
    Ok(Prepared {
        graph,
        options: options.clone(),
        keys,
        by_key,
        kinds,
        digest,
        local,
        children,
        parents,
        span_parent,
        size,
        roots,
        comp_of,
        components,
        comp_digest,
        comp_out,
        deps,
        loose,
    })
}
