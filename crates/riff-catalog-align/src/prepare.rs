//! Hashing and structure of one side of a comparison.

use std::collections::HashMap;

use riff_catalog_core::{
    CatalogError, Digest, DigestRequest, Dimension, EdgeRole, Graph, HashPolicy, Keys, Node,
    NodeKey, digest_graph, joint_graph,
};

use crate::{AlignOptions, NodeId};

/// Marks "no node" in the id arrays.
pub(crate) const NONE: u32 = u32::MAX;

/// One child link, by the child's id.
pub(crate) struct Child<'g> {
    pub label: &'g str,
    pub ordinal: u32,
    pub id: u32,
}

/// One incoming child link.
pub(crate) struct ParentEdge<'g> {
    pub parent: u32,
    pub label: &'g str,
}

/// One outgoing dependency edge.
pub(crate) struct Dep<'g> {
    pub label: &'g str,
    pub target: u32,
}

/// An edge that is neither a child link, a dependency nor provenance.
pub(crate) struct Loose<'g> {
    pub source: u32,
    pub target: u32,
    pub role: EdgeRole,
    pub label: &'g str,
}

/// One graph, hashed and indexed for matching.
///
/// Nodes are numbered in a structural order, so a [`NodeId`] says nothing about
/// the node's key: a preorder walk from the roots, roots by digest, children by
/// label, ordinal and digest, and what the walk misses by digest. Only nodes
/// with equal digests, which content cannot tell apart, are ordered by key. A
/// node's subtree in the walk is the id range from the node for `size` ids, so
/// "lies below" is a range test.
pub struct Prepared<'g> {
    pub(crate) keys: Vec<&'g NodeKey>,
    pub(crate) nodes: Vec<&'g Node>,
    pub(crate) ids: HashMap<&'g NodeKey, u32>,
    /// The node's context-free digest over the matching facts, free keys.
    pub(crate) digest: Vec<Digest>,
    /// The digest of the node's own facts and kind alone, free keys: what it
    /// says about itself, apart from its children and dependencies.
    pub(crate) local: Vec<Digest>,
    /// The node's colour in its component, free keys.
    pub(crate) colour: Vec<Digest>,
    /// Children by (label, ordinal, digest, id).
    pub(crate) children: Vec<Vec<Child<'g>>>,
    pub(crate) parents: Vec<Vec<ParentEdge<'g>>>,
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
    pub(crate) deps: Vec<Vec<Dep<'g>>>,
    pub(crate) loose: Vec<Loose<'g>>,
}

impl<'g> Prepared<'g> {
    /// The number of nodes.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether the graph has no nodes.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The key of a node.
    pub fn key(&self, id: NodeId) -> &'g NodeKey {
        self.keys[id.0 as usize]
    }

    /// The node with a key, if the graph has it.
    pub fn id_of(&self, key: &NodeKey) -> Option<NodeId> {
        self.ids.get(key).map(|&id| NodeId(id))
    }

    /// The node's kind.
    pub fn kind(&self, id: NodeId) -> &'g str {
        self.nodes[id.0 as usize].kind.as_str()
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

    /// The groups of a node's children, one slice per label.
    pub(crate) fn groups(&self, id: u32) -> impl Iterator<Item = &[Child<'g>]> + '_ {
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
pub(crate) fn is_set(a: &[Child<'_>], b: &[Child<'_>]) -> bool {
    a.iter().chain(b).all(|child| child.ordinal == 0) && (a.len() >= 2 || b.len() >= 2)
}

/// Hash `graph` with free keys over the matching facts and index it.
///
/// Fails when the matching facts do not include structure, which carries node
/// kinds, and for every reason hashing can fail.
pub fn prepare<'g>(graph: &'g Graph, options: &AlignOptions) -> Result<Prepared<'g>, CatalogError> {
    if !options.matching.contains(&Dimension::Structure) {
        return Err(CatalogError::MissingDimension {
            dimension: Dimension::Structure.as_str(),
        });
    }
    let joint = joint_graph(graph, &options.matching)?;
    let policy = HashPolicy::new(options.level.as_str(), Keys::Free)?;
    let request = DigestRequest::new(graph.graph_key.clone(), policy, [Dimension::Structure])?;
    let hashes = digest_graph(&request, &joint)?.hashes;

    // Provisional ids in key order, which is the order the hashes list nodes in.
    // They only index the arrays below until the walk assigns the real ids.
    let n = graph.nodes.len();
    let tkeys: Vec<&'g NodeKey> = graph.nodes.keys().collect();
    let tnodes: Vec<&'g Node> = graph.nodes.values().collect();
    let tid: HashMap<&'g NodeKey, u32> = tkeys
        .iter()
        .enumerate()
        .map(|(i, key)| (*key, i as u32))
        .collect();
    let missing = |key: &NodeKey| CatalogError::MissingNode {
        key: key.canonical_key(),
    };

    let mut tdigest: Vec<Digest> = Vec::with_capacity(n);
    let mut tlocal: Vec<Digest> = Vec::with_capacity(n);
    let mut tcolour: Vec<Digest> = Vec::with_capacity(n);
    let mut tcomp: Vec<u32> = Vec::with_capacity(n);
    for (key, hashed) in &hashes.nodes {
        let digest =
            hashed
                .tree
                .get(Dimension::Structure)
                .ok_or(CatalogError::MissingDimension {
                    dimension: Dimension::Structure.as_str(),
                })?;
        let local =
            hashed
                .local
                .get(Dimension::Structure)
                .ok_or(CatalogError::MissingDimension {
                    dimension: Dimension::Structure.as_str(),
                })?;
        let colour = hashes
            .components
            .get(hashed.component_index as usize)
            .and_then(|component| component.member_colors.get(key))
            .and_then(|colours| colours.get(Dimension::Structure))
            .ok_or_else(|| missing(key))?;
        tdigest.push(*digest);
        tlocal.push(*local);
        tcolour.push(*colour);
        tcomp.push(hashed.component_index);
    }
    debug_assert!(hashes.nodes.keys().eq(tkeys.iter().copied()));

    // Child links, each parent's in (label, ordinal, digest, key order).
    let mut tchildren: Vec<Vec<(&'g str, u32, u32)>> = vec![Vec::new(); n];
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
    let keys: Vec<&'g NodeKey> = order.iter().map(|&t| tkeys[t as usize]).collect();
    let nodes: Vec<&'g Node> = order.iter().map(|&t| tnodes[t as usize]).collect();
    let digest: Vec<Digest> = order.iter().map(|&t| tdigest[t as usize]).collect();
    let local: Vec<Digest> = order.iter().map(|&t| tlocal[t as usize]).collect();
    let colour: Vec<Digest> = order.iter().map(|&t| tcolour[t as usize]).collect();
    let comp_of: Vec<u32> = order.iter().map(|&t| tcomp[t as usize]).collect();
    let span_parent: Vec<u32> = order
        .iter()
        .map(|&t| match tspan[t as usize] {
            NONE => NONE,
            parent => rank[parent as usize],
        })
        .collect();
    let ids: HashMap<&'g NodeKey, u32> = keys
        .iter()
        .enumerate()
        .map(|(i, key)| (*key, i as u32))
        .collect();

    // A parent has a lower id than everything it first reached, so one pass from
    // the end sums each subtree.
    let mut size = vec![1u32; n];
    for id in (0..n).rev() {
        if span_parent[id] != NONE {
            size[span_parent[id] as usize] += size[id];
        }
    }

    let mut children: Vec<Vec<Child<'g>>> = order
        .iter()
        .map(|&t| {
            tchildren[t as usize]
                .iter()
                .map(|&(label, ordinal, child)| Child {
                    label,
                    ordinal,
                    id: rank[child as usize],
                })
                .collect()
        })
        .collect();
    for list in &mut children {
        list.sort_by(|a, b| {
            (a.label, a.ordinal)
                .cmp(&(b.label, b.ordinal))
                .then_with(|| digest[a.id as usize].cmp(&digest[b.id as usize]))
                .then_with(|| a.id.cmp(&b.id))
        });
    }
    let mut parents: Vec<Vec<ParentEdge<'g>>> = (0..n).map(|_| Vec::new()).collect();
    for (parent, list) in children.iter().enumerate() {
        for child in list {
            parents[child.id as usize].push(ParentEdge {
                parent: parent as u32,
                label: child.label,
            });
        }
    }
    let roots: Vec<u32> = (0..n as u32)
        .filter(|&id| parents[id as usize].is_empty())
        .collect();

    let components: Vec<Vec<u32>> = hashes
        .components
        .iter()
        .map(|component| {
            let mut members: Vec<u32> = component.members.iter().map(|key| ids[key]).collect();
            members.sort_unstable();
            members
        })
        .collect();
    let comp_digest = hashes
        .components
        .iter()
        .map(|component| {
            component.digests.get(Dimension::Structure).copied().ok_or(
                CatalogError::MissingDimension {
                    dimension: Dimension::Structure.as_str(),
                },
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut comp_out: Vec<Vec<u32>> = vec![Vec::new(); components.len()];
    for edge in &hashes.component_edges {
        comp_out[edge.from as usize].push(edge.to);
    }
    for list in &mut comp_out {
        list.sort_unstable();
        list.dedup();
    }

    let mut deps: Vec<Vec<Dep<'g>>> = (0..n).map(|_| Vec::new()).collect();
    let mut loose = Vec::new();
    for edge in &graph.edges {
        let (source, target) = (ids[&edge.source], ids[&edge.target]);
        if edge.role.is_recursive() {
            deps[source as usize].push(Dep {
                label: edge.label.as_str(),
                target,
            });
        } else if edge.role != EdgeRole::Origin {
            loose.push(Loose {
                source,
                target,
                role: edge.role,
                label: edge.label.as_str(),
            });
        }
    }
    for list in &mut deps {
        list.sort_by(|a, b| (a.label, a.target).cmp(&(b.label, b.target)));
    }

    Ok(Prepared {
        keys,
        nodes,
        ids,
        digest,
        local,
        colour,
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
