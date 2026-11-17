//! Oracle for the unfolding meaning of a per-node digest.
//!
//! The unfolding of a node is the tree obtained by following its child and
//! Dependency links for ever, copying a node each time it is reached again.
//! Every tree node carries the facts of its graph node (the kind in the
//! Structure dimension, the name in the Names dimension; the key too under
//! bound keys) and every tree edge carries (role, label, ordinal). Children are
//! an unordered collection with repeats. Two nodes have the same unfolding when
//! their trees are equal up to the order of children, which is the same as
//! being counting-bisimilar.
//!
//! The oracle decides "same unfolding" without hashing: it interns, level by
//! level, the cut of every unfolding at depth `2 * n_max`, which is deep enough
//! for any two nodes of graphs with at most `n_max` nodes (the bound
//! `n + n' - 1` of the design report, `FABLE-B2-UNFOLDING.md` section 2.1). A
//! second oracle that builds the cut trees as strings checks it on small
//! graphs. The per-node `tree` digests of `node_digests` (free keys, one
//! dimension at a time) are compared with it in both directions:
//!
//! - P1, no false merge: equal digests imply the same unfolding;
//! - P2, no false split: the same unfolding implies equal digests.
//!
//! What this file says about the digests as they are today:
//!
//! - P1 is expected to hold outside the components flagged residual or tainted
//!   (`ComponentHash::residual`, `ComponentHash::tainted`, `is_exact`) and is
//!   asserted there, for two nodes that are both outside tainted components:
//!   on the eleven shapes, on random pairs of graphs, and on every graph of one
//!   and two nodes. The number of violating pairs that involve a tainted node
//!   is printed and not asserted. Observed: it is zero as well, in every run,
//!   including one million random pairs. A reading of `wl.rs` and
//!   `condensed.rs` gives a reason: equal digests fix the quotient of the
//!   component by final colour, and the digests of what it reaches, and these
//!   fix the unfolding; the flags concern isomorphism of the reached structure,
//!   which is finer.
//! - P2 is expected to fail, and does. The component digest counts members and
//!   reads incoming edges, and a node alone in its component folds in the
//!   digest of what it reaches, so a copy in front of a cycle (shape 1), two
//!   members of one component that equal a lower cycle (shape 2), rings of
//!   different size (shape 3), a tail into a cycle (shape 4) and a tail into a
//!   ring of two distinct members (shape 5) each have one unfolding and several
//!   digests; so do shapes 8, 9 and 11, which repeat those patterns. The set of
//!   shapes on which P2 fails is pinned in `p2_fails_today_on_exactly_these_shapes`;
//!   a change of the digests must update that pin on purpose.
//!   `p2_holds_for_every_shape`, `p2_holds_on_the_corpora` and
//!   `p2_holds_for_the_marked_unfolding` are ignored and state the goal: enable
//!   them after the change that makes the per-node digest depend on the
//!   unfolding alone (merge all nodes with the same unfolding, then fold) or,
//!   for the last, on the marked unfolding.
//! - P3 (bound keys), P5 (the reference merge pass and the quotient), P6, and
//!   the check that merging first repairs P2 with today's fold hold today and
//!   are asserted. The last one is not in the report's list: it digests a node
//!   as the digest of its class in the merged graph and finds P1 and P2 with no
//!   exception and no flag.
//! - P4 (no flag remains) and P7 (a faster merge pass agrees with the
//!   reference pass) only make sense after the change. They are ignored and
//!   compile; P7 has a placeholder, `faster_merge_classes`.
//!
//! The graphs: every node has a kind in {a, b} and a name in {x, y}. Edges are
//! child edges (label `c`, ordinal 0 or 1) or Dependency edges (label `d` or
//! `e`, ordinal 0), repeats allowed. The generator mixes random graphs, the
//! fixed shapes, and mutations that keep every unfolding (split a node, merge
//! two nodes of one unfolding) next to mutations that change it. The default
//! run is seeded and deterministic and takes about 40 seconds of processor time
//! in a debug build. The large runs are ignored; run them in release mode:
//! `cargo test --release -p riff-catalog-core --test unfolding_oracle -- --ignored --nocapture large`.

// The dimension index (0 Structure, 1 Names) and node numbers address several parallel arrays.
#![allow(clippy::needless_range_loop)]

use std::collections::{BTreeMap, HashMap};

use riff_catalog_core::*;

const DIMS: [Dimension; 2] = [Dimension::Structure, Dimension::Names];
const DIM_NAMES: [&str; 2] = ["Structure", "Names"];
const KINDS: [&str; 2] = ["a", "b"];
const NAMES: [&str; 2] = ["x", "y"];
const DEP_LABELS: [&str; 2] = ["d", "e"];

// --- A small deterministic generator ------------------------------------------------------------

/// A small deterministic generator (xorshift64*, as in `hash_oracle.rs`).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

fn shuffle<T>(rng: &mut Rng, items: &mut [T]) {
    for i in (1..items.len()).rev() {
        items.swap(i, rng.below(i + 1));
    }
}

// --- The plain description of a graph -----------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Child,
    /// Dependency edges always have ordinal 0.
    Dependency,
}

/// (source, role, label index, ordinal, target). A child edge has label `c`
/// (index 0); a Dependency edge has label `d` or `e`.
type EdgeSpec = (usize, Role, u8, u32, usize);

#[derive(Clone, Debug)]
struct Spec {
    /// Index into KINDS: the Structure fact.
    kind: Vec<u8>,
    /// Index into NAMES: the Names fact.
    name: Vec<u8>,
    edges: Vec<EdgeSpec>,
}

impl Spec {
    fn plain(n: usize) -> Spec {
        Spec { kind: vec![0; n], name: vec![0; n], edges: Vec::new() }
    }
    /// Set the kind and the name of every node to the same indices, so that a
    /// shape means the same in both dimensions.
    fn facts(mut self, facts: &[u8]) -> Spec {
        self.kind = facts.to_vec();
        self.name = facts.to_vec();
        self
    }
    fn dep(mut self, src: usize, label: u8, dst: usize) -> Spec {
        self.edges.push((src, Role::Dependency, label, 0, dst));
        self
    }
    fn child(mut self, src: usize, ordinal: u32, dst: usize) -> Spec {
        self.edges.push((src, Role::Child, 0, ordinal, dst));
        self
    }
    fn size(&self) -> usize {
        self.kind.len()
    }
    /// The fact of a node in a dimension (0 Structure, 1 Names).
    fn fact(&self, dim: usize, v: usize) -> u8 {
        if dim == 0 { self.kind[v] } else { self.name[v] }
    }
    /// Outgoing edges per node as (role, label, ordinal, target).
    fn out(&self) -> Vec<Vec<(Role, u8, u32, usize)>> {
        let mut out = vec![Vec::new(); self.size()];
        for &(s, role, label, ordinal, d) in &self.edges {
            out[s].push((role, label, ordinal, d));
        }
        out
    }
    /// `reach[a][b]`: a path of one or more edges from `a` to `b` (Warshall).
    /// Computed here, independently of the library's components.
    fn reach(&self) -> Vec<Vec<bool>> {
        let n = self.size();
        let mut reach = vec![vec![false; n]; n];
        for &(s, _, _, _, d) in &self.edges {
            reach[s][d] = true;
        }
        for k in 0..n {
            for i in 0..n {
                if reach[i][k] {
                    for j in 0..n {
                        if reach[k][j] {
                            reach[i][j] = true;
                        }
                    }
                }
            }
        }
        reach
    }
}

fn label_text(role: Role, label: u8) -> &'static str {
    match role {
        Role::Child => "c",
        Role::Dependency => DEP_LABELS[label as usize],
    }
}

fn default_keys(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("n{i}")).collect()
}

fn node_key(name: &str) -> NodeKey {
    NodeKey::entity(EntityKey::new("t.node", "o", name).unwrap())
}

/// The catalog graph of a spec. With `shuffle_with`, nodes and edges are added
/// in a random order.
fn catalog_graph(spec: &Spec, keys: &[String], shuffle_with: Option<&mut Rng>) -> Graph {
    let key = GraphKey::new(EntityKey::new("t.g", "o", "g").unwrap(), "g").unwrap();
    let mut graph = Graph::new(key);
    let mut nodes: Vec<usize> = (0..spec.size()).collect();
    let mut edges = spec.edges.clone();
    if let Some(rng) = shuffle_with {
        shuffle(rng, &mut nodes);
        shuffle(rng, &mut edges);
    }
    for &i in &nodes {
        let k = node_key(&keys[i]);
        graph.add_node(k.clone(), KINDS[spec.kind[i] as usize]).unwrap();
        graph.add_field(&k, Dimension::Names, "name", NAMES[spec.name[i] as usize]).unwrap();
    }
    for &(s, role, label, ordinal, d) in &edges {
        let (s, d) = (node_key(&keys[s]), node_key(&keys[d]));
        match role {
            Role::Child => graph.add_child(&s, "c", ordinal, &d).unwrap(),
            Role::Dependency => graph.add_edge(&s, label_text(role, label), &d, EdgeRole::Dependency).unwrap(),
        }
    }
    graph
}

// --- What the library says ----------------------------------------------------------------------

/// The per-node digest at both dimensions, and whether the library flags the
/// node's component there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NodeObs {
    digest: [Digest; 2],
    tainted: [bool; 2],
    residual: [bool; 2],
}

fn observe(spec: &Spec, keys: Keys, key_names: &[String], shuffle_with: Option<&mut Rng>) -> Vec<NodeObs> {
    let graph = catalog_graph(spec, key_names, shuffle_with);
    let policy = HashPolicy::new("unfolding-oracle/1", keys).unwrap();
    let request = DigestRequest::new(graph.graph_key.clone(), policy, DIMS).unwrap();
    let digests = node_digests(&request, &graph).unwrap();
    (0..spec.size())
        .map(|i| {
            let key = node_key(&key_names[i]);
            let component = digests.component_of(&key).unwrap();
            NodeObs {
                digest: DIMS.map(|d| *digests.nodes[&key].tree.get(d).unwrap()),
                tainted: DIMS.map(|d| !digests.is_exact(&key, d)),
                residual: DIMS.map(|d| component.residual.contains(&d)),
            }
        })
        .collect()
}

// --- The oracle for "same unfolding" ------------------------------------------------------------

/// One edge record of a cut tree: role, label, ordinal, whether the edge lies
/// inside a cycle (always false for the plain meaning), id of the target's cut
/// one level up.
type Rec = (Role, u8, u32, bool, u32);

/// An outgoing edge of a node: role, label, ordinal, whether it lies inside a
/// cycle, target.
type OutEdge = (Role, u8, u32, bool, usize);

/// Interns the cuts of unfoldings, one map per level, shared by all graphs of a
/// slice. No hashing: an unseen key gets the next integer.
struct Interner {
    depth: usize,
    /// Mark every edge with whether it lies inside a cycle (its target reaches
    /// its source): the meaning of a digest that folds each component apart
    /// from what it reaches ("Option S" of the report).
    marked: bool,
    zero: BTreeMap<(u8, String), u32>,
    levels: Vec<BTreeMap<(u32, Vec<Rec>), u32>>,
}

/// The depth for graphs of at most `n_max` nodes: `2 * n_max`, one more than
/// the `2 * n_max - 1` the bound `n + n' - 1` asks for.
fn depth_for(n_max: usize) -> usize {
    2 * n_max
}

impl Interner {
    fn new(depth: usize) -> Interner {
        Interner { depth, marked: false, zero: BTreeMap::new(), levels: vec![BTreeMap::new(); depth] }
    }

    fn marked(depth: usize) -> Interner {
        Interner { marked: true, ..Interner::new(depth) }
    }

    /// The ids of the nodes of one graph at the full depth. With `keys`, the key
    /// text is part of every node's facts.
    fn ids(&mut self, spec: &Spec, dim: usize, keys: Option<&[String]>) -> Vec<u32> {
        let n = spec.size();
        let reach = self.marked.then(|| spec.reach());
        let mut out: Vec<Vec<OutEdge>> = vec![Vec::new(); n];
        for &(s, role, label, ordinal, d) in &spec.edges {
            out[s].push((role, label, ordinal, reach.as_ref().is_some_and(|r| r[d][s]), d));
        }
        let id0: Vec<u32> = (0..n)
            .map(|v| {
                let key = (spec.fact(dim, v), keys.map(|k| k[v].clone()).unwrap_or_default());
                let fresh = self.zero.len() as u32;
                *self.zero.entry(key).or_insert(fresh)
            })
            .collect();
        let mut current = id0.clone();
        for level in 0..self.depth {
            let next: Vec<u32> = (0..n)
                .map(|v| {
                    let mut records: Vec<Rec> = out[v]
                        .iter()
                        .map(|&(role, label, ordinal, internal, d)| (role, label, ordinal, internal, current[d]))
                        .collect();
                    records.sort();
                    let map = &mut self.levels[level];
                    let fresh = map.len() as u32;
                    *map.entry((id0[v], records)).or_insert(fresh)
                })
                .collect();
            current = next;
        }
        current
    }
}

/// The ids of the nodes of a slice of graphs, per graph, at a given depth and
/// meaning.
fn slice_ids_with(
    specs: &[&Spec],
    dim: usize,
    keys: Option<&[Vec<String>]>,
    marked: bool,
    depth: usize,
) -> Vec<Vec<u32>> {
    let mut interner = if marked { Interner::marked(depth) } else { Interner::new(depth) };
    specs.iter().enumerate().map(|(i, spec)| interner.ids(spec, dim, keys.map(|k| &k[i][..]))).collect()
}

/// The ids of the nodes of a slice of graphs, per graph, at the depth that is
/// enough for the slice.
fn slice_ids(specs: &[&Spec], dim: usize, keys: Option<&[Vec<String>]>) -> Vec<Vec<u32>> {
    let depth = depth_for(specs.iter().map(|s| s.size()).max().unwrap_or(1));
    slice_ids_with(specs, dim, keys, false, depth)
}

/// The ids of one graph's nodes.
fn single_ids(spec: &Spec, dim: usize) -> Vec<u32> {
    slice_ids(&[spec], dim, None).remove(0)
}

/// The second oracle: the cut tree as a string, children sorted. Only for the
/// smallest graphs.
fn tree_string(spec: &Spec, dim: usize, v: usize, depth: usize) -> String {
    let mut text = format!("({}", spec.fact(dim, v));
    if depth > 0 {
        let mut children: Vec<String> = spec
            .edges
            .iter()
            .filter(|e| e.0 == v)
            .map(|&(_, role, label, ordinal, d)| {
                format!("{role:?}.{label}.{ordinal}:{}", tree_string(spec, dim, d, depth - 1))
            })
            .collect();
        children.sort();
        for child in children {
            text.push(' ');
            text.push_str(&child);
        }
    }
    text.push(')');
    text
}

/// Whether two id vectors describe the same partition of their positions.
fn same_partition(a: &[u32], b: &[u32]) -> bool {
    assert_eq!(a.len(), b.len());
    let mut forward: HashMap<u32, u32> = HashMap::new();
    let mut backward: HashMap<u32, u32> = HashMap::new();
    a.iter().zip(b).all(|(&x, &y)| *forward.entry(x).or_insert(y) == y && *backward.entry(y).or_insert(x) == x)
}

// --- Comparing digests with the oracle ----------------------------------------------------------

/// The (oracle id, digest) pairs of the nodes of one slice at one dimension,
/// grouped both ways.
#[derive(Default)]
struct Groups {
    nodes: usize,
    tainted: usize,
    residual: usize,
    by_id: HashMap<u32, HashMap<Digest, u32>>,
    by_digest_untainted: HashMap<Digest, HashMap<u32, u32>>,
    by_digest_all: HashMap<Digest, HashMap<u32, u32>>,
}

/// Pairs of entries in one outer group whose inner keys differ.
fn conflicting_pairs<K, L>(groups: &HashMap<K, HashMap<L, u32>>) -> usize {
    groups
        .values()
        .map(|inner| {
            let total: usize = inner.values().map(|&c| c as usize).sum();
            let squares: usize = inner.values().map(|&c| (c as usize) * (c as usize)).sum();
            (total * total - squares) / 2
        })
        .sum()
}

impl Groups {
    fn add(&mut self, id: u32, digest: Digest, tainted: bool, residual: bool) {
        self.nodes += 1;
        self.tainted += tainted as usize;
        self.residual += residual as usize;
        *self.by_id.entry(id).or_default().entry(digest).or_default() += 1;
        *self.by_digest_all.entry(digest).or_default().entry(id).or_default() += 1;
        if !tainted {
            *self.by_digest_untainted.entry(digest).or_default().entry(id).or_default() += 1;
        }
    }
    fn pairs(&self) -> usize {
        self.nodes * self.nodes.saturating_sub(1) / 2
    }
    /// Pairs equal in digest and different in unfolding, both nodes outside
    /// tainted components.
    fn p1(&self) -> usize {
        conflicting_pairs(&self.by_digest_untainted)
    }
    /// The same pairs over all nodes, tainted ones included.
    fn p1_all(&self) -> usize {
        conflicting_pairs(&self.by_digest_all)
    }
    /// Pairs equal in unfolding and different in digest.
    fn p2(&self) -> usize {
        conflicting_pairs(&self.by_id)
    }
}

/// Counts over a corpus, per dimension.
#[derive(Default)]
struct Tally {
    slices: usize,
    graphs: usize,
    nodes: usize,
    /// Node pairs compared.
    pairs: [usize; 2],
    /// Pairs that break P1, both nodes outside tainted components.
    p1: [usize; 2],
    /// Pairs that break P1 with at least one node in a tainted component.
    p1_tainted: [usize; 2],
    /// Pairs that break P2.
    p2: [usize; 2],
    tainted_nodes: [usize; 2],
    residual_nodes: [usize; 2],
    /// Slices with at least one violation.
    p1_slices: [usize; 2],
    p2_slices: [usize; 2],
    /// The smallest slice that broke P1 (outside tainted components) and P2.
    first_p1: Option<(usize, String)>,
    first_p2: Option<(usize, String)>,
}

impl Tally {
    fn absorb(&mut self, dim: usize, groups: &Groups, size: usize, describe: impl Fn() -> String) {
        self.pairs[dim] += groups.pairs();
        self.tainted_nodes[dim] += groups.tainted;
        self.residual_nodes[dim] += groups.residual;
        let (p1, p1_all, p2) = (groups.p1(), groups.p1_all(), groups.p2());
        self.p1[dim] += p1;
        self.p1_tainted[dim] += p1_all - p1;
        self.p2[dim] += p2;
        self.p1_slices[dim] += (p1 > 0) as usize;
        self.p2_slices[dim] += (p2 > 0) as usize;
        if p1 > 0 && self.first_p1.as_ref().is_none_or(|(s, _)| size < *s) {
            self.first_p1 = Some((size, format!("{} {}", DIM_NAMES[dim], describe())));
        }
        if p2 > 0 && self.first_p2.as_ref().is_none_or(|(s, _)| size < *s) {
            self.first_p2 = Some((size, format!("{} {}", DIM_NAMES[dim], describe())));
        }
    }
    fn total(counts: &[usize; 2]) -> usize {
        counts[0] + counts[1]
    }
    fn summary(&self, name: &str) -> String {
        let mut out = format!("{name}: {} slices, {} graphs, {} nodes\n", self.slices, self.graphs, self.nodes);
        for dim in 0..2 {
            out.push_str(&format!(
                "  {:9}: {} node pairs; P1 {} (+{} with a tainted node); P2 {} ({} slices); \
                 {} tainted nodes, {} in residual components\n",
                DIM_NAMES[dim],
                self.pairs[dim],
                self.p1[dim],
                self.p1_tainted[dim],
                self.p2[dim],
                self.p2_slices[dim],
                self.tainted_nodes[dim],
                self.residual_nodes[dim],
            ));
        }
        if let Some((_, text)) = &self.first_p1 {
            out.push_str(&format!("  smallest P1 violation: {text}\n"));
        }
        if let Some((_, text)) = &self.first_p2 {
            out.push_str(&format!("  smallest P2 violation: {text}\n"));
        }
        out
    }
}

/// Compare the digests of all nodes of a slice of graphs with the oracle.
fn check_slice(specs: &[&Spec], keys: Keys, tally: &mut Tally) {
    check_slice_with(specs, keys, false, tally);
}

/// The same, for the plain unfolding or (`marked`) the unfolding in which every
/// edge says whether it lies inside a cycle.
fn check_slice_with(specs: &[&Spec], keys: Keys, marked: bool, tally: &mut Tally) {
    let key_names: Vec<Vec<String>> = specs.iter().map(|s| default_keys(s.size())).collect();
    let observed: Vec<Vec<NodeObs>> = specs.iter().zip(&key_names).map(|(s, k)| observe(s, keys, k, None)).collect();
    tally.slices += 1;
    tally.graphs += specs.len();
    tally.nodes += specs.iter().map(|s| s.size()).sum::<usize>();
    let size = specs.iter().map(|s| s.size() + s.edges.len()).sum();
    for dim in 0..2 {
        let depth = depth_for(specs.iter().map(|s| s.size()).max().unwrap_or(1));
        let ids = slice_ids_with(specs, dim, (keys == Keys::Bound).then_some(&key_names[..]), marked, depth);
        let mut groups = Groups::default();
        for (g, spec) in specs.iter().enumerate() {
            for v in 0..spec.size() {
                let o = &observed[g][v];
                groups.add(ids[g][v], o.digest[dim], o.tainted[dim], o.residual[dim]);
            }
        }
        tally.absorb(dim, &groups, size, || format!("{specs:?}"));
    }
}

// --- The fixed shapes of the report (6.5) -------------------------------------------------------

/// A node of a shape: (graph index, node index).
type At = (usize, usize);

/// One shape: a slice of graphs, and what the report says about the unfoldings
/// of its nodes in the Structure dimension.
struct Shape {
    number: usize,
    name: &'static str,
    graphs: Vec<Spec>,
    /// Groups of nodes with one unfolding.
    same: Vec<Vec<At>>,
    /// Pairs of nodes with different unfoldings.
    apart: Vec<(At, At)>,
    /// No two nodes of the slice share an unfolding.
    all_apart: bool,
}

fn ring(n: usize) -> Spec {
    (0..n).fold(Spec::plain(n), |spec, i| spec.dep(i, 0, (i + 1) % n))
}

/// A ring of `n` nodes on label `d` in which node 0 has kind b and name y.
fn marked_ring(n: usize) -> Spec {
    let mut spec = ring(n);
    spec.kind[0] = 1;
    spec.name[0] = 1;
    spec
}

/// An undirected graph as Dependency edges in both directions, label `d`.
fn symmetric(n: usize, pairs: &[(usize, usize)]) -> Spec {
    pairs.iter().fold(Spec::plain(n), |spec, &(a, b)| spec.dep(a, 0, b).dep(b, 0, a))
}

/// The pair refinement cannot separate (see `exactness.rs`).
const PRISM: [(usize, usize); 9] = [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3), (0, 3), (1, 4), (2, 5)];
const BIPARTITE: [(usize, usize); 9] = [(0, 3), (0, 4), (0, 5), (1, 3), (1, 4), (1, 5), (2, 3), (2, 4), (2, 5)];

/// Split a node: a new node with the facts of `v` and a copy of every edge
/// leaving `v` (a loop on `v` is copied as an edge from the new node to `v`);
/// each edge that entered `v` enters the new node instead when `moves` says so.
/// Every unfolding is kept.
fn split(spec: &Spec, v: usize, moves: &mut dyn FnMut() -> bool) -> Spec {
    let mut out = spec.clone();
    let fresh = spec.size();
    out.kind.push(spec.kind[v]);
    out.name.push(spec.name[v]);
    for &(s, role, label, ordinal, d) in &spec.edges {
        if s == v {
            out.edges.push((fresh, role, label, ordinal, d));
        }
    }
    for edge in out.edges[..spec.edges.len()].iter_mut() {
        if edge.4 == v && moves() {
            edge.4 = fresh;
        }
    }
    out
}

/// Split every node once, moving every second entering edge.
fn split_every_node(spec: &Spec) -> Spec {
    let mut out = spec.clone();
    for v in 0..spec.size() {
        let mut count = 0;
        out = split(&out, v, &mut || {
            count += 1;
            count % 2 == 0
        });
    }
    out
}

fn shapes() -> Vec<Shape> {
    let x2 = |p1: usize, p2: usize, q: usize| {
        Spec::plain(3).dep(q, 0, q).dep(q, 1, q).dep(p1, 0, p2).dep(p1, 1, p1).dep(p2, 0, p1).dep(p2, 1, q)
    };
    let eight = Spec::plain(2).dep(0, 0, 1).dep(1, 0, 0).dep(1, 1, 0);
    let eight_split = split_every_node(&eight);
    vec![
        Shape {
            number: 1,
            name: "X1: a copy in front of a cycle",
            graphs: vec![Spec::plain(2).dep(0, 0, 0).dep(1, 0, 0)],
            same: vec![vec![(0, 0), (0, 1)]],
            apart: vec![],
            all_apart: false,
        },
        Shape {
            number: 2,
            name: "X2: two members of one component equal a lower cycle",
            // q = 0, p1 = 1, p2 = 2
            graphs: vec![x2(1, 2, 0)],
            same: vec![vec![(0, 0), (0, 1), (0, 2)]],
            apart: vec![],
            all_apart: false,
        },
        Shape {
            number: 3,
            name: "rings of 1, 2, 3 and 5",
            graphs: vec![ring(1), ring(2), ring(3), ring(5)],
            same: vec![(0..4).flat_map(|g| (0..[1, 2, 3, 5][g]).map(move |v| (g, v))).collect()],
            apart: vec![],
            all_apart: false,
        },
        Shape {
            number: 4,
            name: "a tail of three into a self-loop",
            // g = 0, t1 = 1, t2 = 2, t3 = 3
            graphs: vec![Spec::plain(4).dep(0, 0, 0).dep(1, 0, 0).dep(2, 0, 1).dep(3, 0, 2)],
            same: vec![vec![(0, 0), (0, 1), (0, 2), (0, 3)]],
            apart: vec![],
            all_apart: false,
        },
        Shape {
            number: 5,
            name: "a tail into a ring of two distinct members",
            // x = 0 (a), y = 1 (b), v = 2 (a)
            graphs: vec![Spec::plain(3).facts(&[0, 1, 0]).dep(0, 0, 1).dep(1, 0, 0).dep(2, 0, 1)],
            same: vec![vec![(0, 0), (0, 2)]],
            apart: vec![((0, 1), (0, 2)), ((0, 0), (0, 1))],
            all_apart: false,
        },
        Shape {
            number: 6,
            name: "multiplicity",
            graphs: vec![
                Spec::plain(1).dep(0, 0, 0),
                Spec::plain(1).dep(0, 0, 0).dep(0, 0, 0),
                // v = 0 with two alike leaves w1 = 1, w2 = 2
                Spec::plain(3).dep(0, 0, 1).dep(0, 0, 2),
                // v = 0 with one leaf w = 1 reached twice
                Spec::plain(2).dep(0, 0, 1).dep(0, 0, 1),
            ],
            same: vec![vec![(2, 0), (3, 0)], vec![(2, 1), (2, 2), (3, 1)]],
            apart: vec![((0, 0), (1, 0))],
            all_apart: false,
        },
        Shape {
            number: 7,
            name: "ordinals",
            // v = 0, x = 1, y = 2; x and y differ in kind in the first two graphs
            graphs: vec![
                Spec::plain(3).facts(&[0, 0, 1]).child(0, 0, 1).child(0, 1, 2),
                Spec::plain(3).facts(&[0, 0, 1]).child(0, 0, 2).child(0, 1, 1),
                Spec::plain(3).child(0, 0, 1).child(0, 1, 2),
                Spec::plain(3).child(0, 0, 2).child(0, 1, 1),
            ],
            same: vec![vec![(2, 0), (3, 0)]],
            apart: vec![((0, 0), (1, 0))],
            all_apart: false,
        },
        Shape {
            number: 8,
            name: "different out-degree inside a cycle, and the same with every node split once",
            graphs: vec![eight, eight_split],
            // u = 0, w = 1; the split graph adds u' = 2 and w' = 3
            same: vec![vec![(0, 0), (1, 0), (1, 2)], vec![(0, 1), (1, 1), (1, 3)]],
            apart: vec![((0, 0), (0, 1))],
            all_apart: false,
        },
        Shape {
            number: 9,
            name: "a component that reaches a component",
            graphs: vec![
                // r1 = 0 and r2 = 1 in a ring on d, r1 -e-> s, s = 2 a self-loop of kind b
                Spec::plain(3).facts(&[0, 0, 1]).dep(0, 0, 1).dep(1, 0, 0).dep(0, 1, 2).dep(2, 0, 2),
                // the same with equal kinds, arranged as X2 with the cross edge on the other member
                x2(2, 1, 0),
            ],
            same: vec![vec![(1, 0), (1, 1), (1, 2)]],
            apart: vec![((0, 0), (0, 1))],
            all_apart: false,
        },
        Shape {
            number: 10,
            name: "deep separation: rings of 6 and 5 with one member of kind b",
            graphs: vec![marked_ring(6), marked_ring(5)],
            same: vec![],
            apart: vec![],
            all_apart: true,
        },
        Shape {
            number: 11,
            name: "prism, complete bipartite 3+3, and one node with three loops",
            graphs: vec![
                symmetric(6, &PRISM),
                symmetric(6, &BIPARTITE),
                Spec::plain(1).dep(0, 0, 0).dep(0, 0, 0).dep(0, 0, 0),
            ],
            same: vec![(0..3).flat_map(|g| (0..[6, 6, 1][g]).map(move |v| (g, v))).collect()],
            apart: vec![],
            all_apart: false,
        },
    ]
}

/// Every graph of every shape, for the generator.
fn fixed_graphs() -> Vec<Spec> {
    shapes().into_iter().flat_map(|shape| shape.graphs).collect()
}

/// What each shape's slice shows at both dimensions, and a table of its nodes.
fn shape_tally(shape: &Shape) -> Tally {
    let mut tally = Tally::default();
    let specs: Vec<&Spec> = shape.graphs.iter().collect();
    check_slice(&specs, Keys::Free, &mut tally);
    tally
}

fn shape_table(shape: &Shape) -> String {
    let specs: Vec<&Spec> = shape.graphs.iter().collect();
    let observed: Vec<Vec<NodeObs>> =
        specs.iter().map(|s| observe(s, Keys::Free, &default_keys(s.size()), None)).collect();
    let mut out = String::new();
    for dim in 0..2 {
        let ids = slice_ids(&specs, dim, None);
        out.push_str(&format!("    {}:", DIM_NAMES[dim]));
        for (g, spec) in specs.iter().enumerate() {
            for v in 0..spec.size() {
                let o = &observed[g][v];
                out.push_str(&format!(
                    " ({g},{v}) id {} {}{};",
                    ids[g][v],
                    &o.digest[dim].to_hex()[..8],
                    if o.tainted[dim] { " tainted" } else { "" }
                ));
            }
        }
        out.push('\n');
    }
    out
}

// --- Generator ----------------------------------------------------------------------------------

fn random_edge(rng: &mut Rng, n: usize) -> EdgeSpec {
    let (src, dst) = (rng.below(n), rng.below(n));
    if rng.chance(50) {
        (src, Role::Child, 0, rng.below(2) as u32, dst)
    } else {
        (src, Role::Dependency, rng.below(2) as u8, 0, dst)
    }
}

fn random_spec(rng: &mut Rng) -> Spec {
    let n = 1 + rng.below(6);
    let mut spec = Spec::plain(n);
    for v in 0..n {
        spec.kind[v] = if rng.chance(75) { 0 } else { 1 };
        spec.name[v] = if rng.chance(75) { 0 } else { 1 };
    }
    for _ in 0..rng.below(2 * n + 1) {
        let edge = random_edge(rng, n);
        spec.edges.push(edge);
        while rng.chance(15) {
            spec.edges.push(edge);
        }
    }
    spec
}

/// A random graph, or with probability 30 percent one of the fixed shapes.
fn start_graph(rng: &mut Rng, fixed: &[Spec]) -> Spec {
    if rng.chance(30) { fixed[rng.below(fixed.len())].clone() } else { random_spec(rng) }
}

/// Merge `w` into `v` (two nodes of one unfolding): edges entering `w` enter
/// `v`, `w` and its outgoing edges are deleted, later nodes move down.
fn merge(spec: &Spec, v: usize, w: usize) -> Spec {
    let shift = |x: usize| if x > w { x - 1 } else { x };
    let target = |x: usize| shift(if x == w { v } else { x });
    let mut out = spec.clone();
    out.kind.remove(w);
    out.name.remove(w);
    out.edges = spec
        .edges
        .iter()
        .filter(|e| e.0 != w)
        .map(|&(s, role, label, ordinal, d)| (shift(s), role, label, ordinal, target(d)))
        .collect();
    out
}

/// A pair of nodes that have the same unfolding in both dimensions.
fn mergeable(spec: &Spec, rng: &mut Rng) -> Option<(usize, usize)> {
    let (a, b) = (single_ids(spec, 0), single_ids(spec, 1));
    let mut pairs = Vec::new();
    for v in 0..spec.size() {
        for w in v + 1..spec.size() {
            if a[v] == a[w] && b[v] == b[w] {
                pairs.push((v, w));
            }
        }
    }
    (!pairs.is_empty()).then(|| pairs[rng.below(pairs.len())])
}

/// A second graph for a pair: eight kinds of change, two of which keep every
/// unfolding.
fn mutate(rng: &mut Rng, spec: &Spec) -> Spec {
    let n = spec.size();
    let mut out = spec.clone();
    match rng.below(8) {
        0 => {
            let v = rng.below(n);
            return split(spec, v, &mut || rng.chance(50));
        }
        1 => match mergeable(spec, rng) {
            Some((v, w)) => return merge(spec, v, w),
            None => return split(spec, rng.below(n), &mut || rng.chance(50)),
        },
        2 => {
            let v = rng.below(n);
            if rng.chance(50) {
                out.kind[v] ^= 1;
            } else {
                out.name[v] ^= 1;
            }
        }
        3 => out.edges.push(random_edge(rng, n)),
        4 => {
            if out.edges.is_empty() {
                out.edges.push(random_edge(rng, n));
            } else {
                out.edges.remove(rng.below(spec.edges.len()));
            }
        }
        5 => {
            if out.edges.is_empty() {
                out.edges.push(random_edge(rng, n));
            } else {
                let i = rng.below(out.edges.len());
                match out.edges[i].1 {
                    Role::Child => out.edges[i].3 = 1 - out.edges[i].3,
                    Role::Dependency => out.edges[i].2 ^= 1,
                }
            }
        }
        6 => {
            if out.edges.len() < 2 {
                out.edges.push(random_edge(rng, n));
            } else {
                let (i, j) = (rng.below(out.edges.len()), rng.below(out.edges.len()));
                let target = out.edges[i].4;
                out.edges[i].4 = out.edges[j].4;
                out.edges[j].4 = target;
            }
        }
        _ => return random_spec(rng),
    }
    out
}

fn random_pairs_tally(seed: u64, pairs: usize, keys: Keys) -> Tally {
    let mut rng = Rng(seed);
    let fixed = fixed_graphs();
    let mut tally = Tally::default();
    for _ in 0..pairs {
        let a = start_graph(&mut rng, &fixed);
        let b = mutate(&mut rng, &a);
        check_slice(&[&a, &b], keys, &mut tally);
    }
    tally
}

/// Every graph with `n` nodes, kinds below `kinds`, one name, and each
/// (source, Dependency label d or e, target) present 0 to `base - 1` times.
fn for_each_exhaustive(n: usize, kinds: usize, base: u32, mut visit: impl FnMut(&Spec)) {
    let slots = 2 * n * n;
    let configs = (base as u64).pow(slots as u32);
    for kind_config in 0..(kinds as u64).pow(n as u32) {
        let kind: Vec<u8> =
            (0..n).map(|i| ((kind_config / (kinds as u64).pow(i as u32)) % kinds as u64) as u8).collect();
        for config in 0..configs {
            let mut edges = Vec::new();
            let mut rest = config;
            for slot in 0..slots {
                let multiplicity = (rest % base as u64) as usize;
                rest /= base as u64;
                let (src, label, dst) = (slot / (2 * n), (slot / n) % 2, slot % n);
                for _ in 0..multiplicity {
                    edges.push((src, Role::Dependency, label as u8, 0, dst));
                }
            }
            visit(&Spec { kind: kind.clone(), name: vec![0; n], edges });
        }
    }
}

/// All graphs of the listed (nodes, kinds, base) classes as one slice: one
/// interner, one pair of groups.
fn exhaustive_tally(classes: &[(usize, usize, u32)]) -> Tally {
    let n_max = classes.iter().map(|c| c.0).max().unwrap();
    let mut interners = [Interner::new(depth_for(n_max)), Interner::new(depth_for(n_max))];
    let mut groups = [Groups::default(), Groups::default()];
    let mut tally = Tally { slices: 1, ..Tally::default() };
    for &(n, kinds, base) in classes {
        for_each_exhaustive(n, kinds, base, |spec| {
            tally.graphs += 1;
            tally.nodes += n;
            let observed = observe(spec, Keys::Free, &default_keys(n), None);
            for dim in 0..2 {
                let ids = interners[dim].ids(spec, dim, None);
                for v in 0..n {
                    let o = &observed[v];
                    groups[dim].add(ids[v], o.digest[dim], o.tainted[dim], o.residual[dim]);
                }
            }
        });
    }
    for dim in 0..2 {
        tally.absorb(dim, &groups[dim], 0, || "(exhaustive corpus)".to_string());
    }
    tally
}

// --- Tests: the oracle itself -------------------------------------------------------------------

/// The interning oracle and the explicit trees give one partition on graphs of
/// at most four nodes with at most two edges out of any node.
#[test]
fn the_oracle_matches_explicit_trees() {
    let mut rng = Rng(0x5eed_0001);
    let mut graphs = Vec::new();
    while graphs.len() < 300 {
        let n = 1 + rng.below(4);
        let mut spec = Spec::plain(n);
        for v in 0..n {
            spec.kind[v] = rng.below(2) as u8;
            spec.name[v] = rng.below(2) as u8;
            for _ in 0..rng.below(3) {
                let (role, label, ordinal) = if rng.chance(50) {
                    (Role::Child, 0, rng.below(2) as u32)
                } else {
                    (Role::Dependency, rng.below(2) as u8, 0)
                };
                spec.edges.push((v, role, label, ordinal, rng.below(n)));
            }
        }
        graphs.push(spec);
    }
    graphs.extend(fixed_graphs().into_iter().filter(|s| s.size() <= 4 && s.out().iter().all(|o| o.len() <= 2)));
    let specs: Vec<&Spec> = graphs.iter().collect();
    for dim in 0..2 {
        let ids: Vec<u32> = slice_ids(&specs, dim, None).into_iter().flatten().collect();
        let mut strings: BTreeMap<String, u32> = BTreeMap::new();
        let mut text_ids = Vec::new();
        for spec in &specs {
            for v in 0..spec.size() {
                let fresh = strings.len() as u32;
                text_ids.push(*strings.entry(tree_string(spec, dim, v, depth_for(4))).or_insert(fresh));
            }
        }
        assert!(same_partition(&ids, &text_ids), "oracles disagree at {}", DIM_NAMES[dim]);
    }
}

/// Depth `2 * n_max - 1` is enough: the partition does not change at deeper
/// levels. And a depth of `n_max` is not: shape 10 (rings of 6 and 5 with one
/// marked member) has eleven unfoldings that differ, and the partition into
/// eleven classes is first reached at a depth between `n_max + 1` and
/// `2 * n_max - 1`.
#[test]
fn the_oracle_depth_is_enough_and_is_needed() {
    let mut rng = Rng(0x5eed_0002);
    let fixed = fixed_graphs();
    for _ in 0..300 {
        let a = start_graph(&mut rng, &fixed);
        let b = mutate(&mut rng, &a);
        let n_max = a.size().max(b.size());
        for dim in 0..2 {
            let ids = |depth: usize| {
                let mut interner = Interner::new(depth);
                [&a, &b].map(|s| interner.ids(s, dim, None)).concat()
            };
            let enough = ids(2 * n_max - 1);
            assert!(same_partition(&enough, &ids(2 * n_max + 3)), "{a:?} {b:?}");
        }
    }
    let ten = shapes().remove(9);
    let ids = |depth: usize| {
        let mut interner = Interner::new(depth);
        ten.graphs.iter().map(|s| interner.ids(s, 0, None)).collect::<Vec<_>>().concat()
    };
    let enough = ids(2 * 6 - 1);
    let distinct = |ids: &[u32]| ids.iter().collect::<std::collections::BTreeSet<_>>().len();
    assert_eq!(distinct(&enough), 11, "shape 10 has eleven nodes of eleven unfoldings");
    let first = (1..=2 * 6 - 1).find(|&depth| distinct(&ids(depth)) == 11).unwrap();
    println!("shape 10: all eleven unfoldings are apart from depth {first} on");
    assert!(
        first > 6 && first < 2 * 6,
        "a depth of n_max = 6 should not be enough for shape 10; first enough: {first}"
    );
}

/// Splitting a node and merging two nodes of one unfolding keep every unfolding
/// (both dimensions): the generator's claim, checked with the oracle.
#[test]
fn the_generator_mutations_keep_unfoldings() {
    let mut rng = Rng(0x5eed_0003);
    let fixed = fixed_graphs();
    let (mut splits, mut merges) = (0, 0);
    for _ in 0..1500 {
        let a = start_graph(&mut rng, &fixed);
        let n = a.size();
        let v = rng.below(n);
        let b = split(&a, v, &mut || rng.chance(50));
        for dim in 0..2 {
            let ids = slice_ids(&[&a, &b], dim, None);
            assert_eq!(ids[0][..], ids[1][..n], "split changed an unfolding: {a:?} at {v}");
            assert_eq!(ids[1][v], ids[1][n], "the copy differs from the original: {a:?} at {v}");
        }
        splits += 1;
        if let Some((v, w)) = mergeable(&a, &mut rng) {
            let b = merge(&a, v, w);
            for dim in 0..2 {
                let ids = slice_ids(&[&a, &b], dim, None);
                let shift = |x: usize| if x > w { x - 1 } else { x };
                for x in (0..n).filter(|&x| x != w) {
                    assert_eq!(ids[0][x], ids[1][shift(x)], "merge changed an unfolding: {a:?} {v} {w}");
                }
            }
            merges += 1;
        }
    }
    println!("split {splits} times, merged {merges} times, no unfolding changed");
    assert!(merges > 100, "too few merges to mean anything");
}

/// The report states what the unfolding of each shape's nodes should be (6.5);
/// the oracle must agree before the digests are compared with it. A shape
/// gives its nodes one fact in both dimensions, so the statements hold in both.
#[test]
fn the_shapes_have_the_unfoldings_the_report_states() {
    for shape in shapes() {
        for dim in 0..2 {
            let specs: Vec<&Spec> = shape.graphs.iter().collect();
            let ids = slice_ids(&specs, dim, None);
            let id = |(g, v): At| ids[g][v];
            for group in &shape.same {
                for node in group {
                    assert_eq!(
                        id(*node),
                        id(group[0]),
                        "shape {} at {}: {node:?} and {:?} should be equal",
                        shape.number,
                        DIM_NAMES[dim],
                        group[0]
                    );
                }
            }
            for &(a, b) in &shape.apart {
                assert_ne!(id(a), id(b), "shape {} at {}: {a:?} and {b:?} should differ", shape.number, DIM_NAMES[dim]);
            }
            if shape.all_apart {
                let all: Vec<u32> = ids.concat();
                let distinct: std::collections::BTreeSet<_> = all.iter().collect();
                assert_eq!(
                    distinct.len(),
                    all.len(),
                    "shape {} at {}: every node should differ",
                    shape.number,
                    DIM_NAMES[dim]
                );
            }
        }
    }
}

// --- Tests: P1 and P2 on the shapes -------------------------------------------------------------

#[test]
fn p1_holds_on_the_shapes_outside_tainted_components() {
    for shape in shapes() {
        let tally = shape_tally(&shape);
        println!(
            "shape {:2} {}: P1 {} (+{} with a tainted node), P2 {} / {}",
            shape.number,
            shape.name,
            Tally::total(&tally.p1),
            Tally::total(&tally.p1_tainted),
            tally.p2[0],
            tally.p2[1]
        );
        assert_eq!(Tally::total(&tally.p1), 0, "shape {} breaks P1:\n{}", shape.number, shape_table(&shape));
    }
}

/// The shapes on which P2 fails today (the same in the Structure and in the
/// Names dimension, since a shape gives its nodes one fact in both). Shapes 1
/// to 5 are the report's prediction. Shape 8 fails because splitting every node
/// doubles the component, shape 9 because its second graph is X2 again, and
/// shape 11 because the node with three loops is a component of one member
/// against components of six. Shapes 6, 7 and 10 hold. When the digests change,
/// update this list on purpose.
const P2_FAILS_TODAY: [usize; 8] = [1, 2, 3, 4, 5, 8, 9, 11];

#[test]
fn p2_fails_today_on_exactly_these_shapes() {
    let mut failing: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for shape in shapes() {
        let tally = shape_tally(&shape);
        println!(
            "shape {:2} {}: P2 {} pairs (Structure), {} pairs (Names)\n{}",
            shape.number,
            shape.name,
            tally.p2[0],
            tally.p2[1],
            shape_table(&shape)
        );
        for dim in 0..2 {
            if tally.p2[dim] > 0 {
                failing[dim].push(shape.number);
            }
        }
    }
    for dim in 0..2 {
        assert_eq!(failing[dim], P2_FAILS_TODAY, "the shapes on which P2 fails at {} have changed", DIM_NAMES[dim]);
    }
}

/// P2 on every shape: the goal. Enable after the per-node digest is changed to
/// depend on the unfolding alone (merge all nodes with the same unfolding, then
/// fold); delete `p2_fails_today_on_exactly_these_shapes` then.
#[test]
#[ignore = "P2 fails today on several shapes; enable after the format change"]
fn p2_holds_for_every_shape() {
    for shape in shapes() {
        let tally = shape_tally(&shape);
        assert_eq!(Tally::total(&tally.p2), 0, "shape {} breaks P2:\n{}", shape.number, shape_table(&shape));
    }
}

// --- Tests: corpora -----------------------------------------------------------------------------

const DEFAULT_PAIRS: usize = 20_000;

#[test]
fn p1_holds_on_random_pairs_outside_tainted_components() {
    let tally = random_pairs_tally(0x0bad_cafe, DEFAULT_PAIRS, Keys::Free);
    println!("{}", tally.summary("random pairs, free keys"));
    assert_eq!(Tally::total(&tally.p1), 0, "{}", tally.summary("P1 broke"));
}

#[test]
fn p1_holds_on_every_small_graph_outside_tainted_components() {
    let tally = exhaustive_tally(&[(1, 2, 3), (2, 2, 3)]);
    println!("{}", tally.summary("every graph of one and two nodes"));
    assert_eq!(Tally::total(&tally.p1), 0, "{}", tally.summary("P1 broke"));
}

/// P2 on the corpora. Enable with `p2_holds_for_every_shape`.
#[test]
#[ignore = "P2 fails today; enable after the format change"]
fn p2_holds_on_the_corpora() {
    let random = random_pairs_tally(0x0bad_cafe, DEFAULT_PAIRS, Keys::Free);
    assert_eq!(Tally::total(&random.p2), 0, "{}", random.summary("random pairs"));
    let small = exhaustive_tally(&[(1, 2, 3), (2, 2, 3)]);
    assert_eq!(Tally::total(&small.p2), 0, "{}", small.summary("small graphs"));
}

/// P3: with bound keys the digests of one graph are pairwise distinct, P1 and
/// P2 hold with the key in every node's facts, and nothing is flagged.
#[test]
fn p3_bound_keys_name_every_node() {
    let mut rng = Rng(0x0bad_f00d);
    let fixed = fixed_graphs();
    let mut tally = Tally::default();
    for _ in 0..3_000 {
        let a = start_graph(&mut rng, &fixed);
        let b = mutate(&mut rng, &a);
        for spec in [&a, &b] {
            let observed = observe(spec, Keys::Bound, &default_keys(spec.size()), None);
            for dim in 0..2 {
                let distinct: std::collections::BTreeSet<_> = observed.iter().map(|o| o.digest[dim]).collect();
                assert_eq!(distinct.len(), spec.size(), "bound digests collide in {spec:?}");
            }
            assert!(observed.iter().all(|o| o.tainted == [false; 2] && o.residual == [false; 2]), "{spec:?}");
        }
        check_slice(&[&a, &b], Keys::Bound, &mut tally);
    }
    println!("{}", tally.summary("random pairs, bound keys"));
    assert_eq!(Tally::total(&tally.p1) + Tally::total(&tally.p1_tainted), 0, "{}", tally.summary("P1 broke"));
    assert_eq!(Tally::total(&tally.p2), 0, "{}", tally.summary("P2 broke"));
}

/// P4: no flags remain at node level. Today the flags exist (a ring of alike
/// members is residual), so this is ignored. Enable after the change that
/// removes `residual` and `tainted` at node level; if the fields are removed,
/// replace the body by a check that the code compiles without them.
#[test]
#[ignore = "the flags exist today; enable after the format change"]
fn p4_no_flag_remains_at_node_level() {
    let tally = random_pairs_tally(0x0bad_cafe, DEFAULT_PAIRS, Keys::Free);
    assert_eq!(Tally::total(&tally.tainted_nodes), 0, "{}", tally.summary("flags remain"));
    assert_eq!(Tally::total(&tally.residual_nodes), 0, "{}", tally.summary("flags remain"));
}

/// The marked meaning (every edge also says whether it lies inside a cycle, the
/// meaning of a digest that folds each component apart from what it reaches;
/// "Option S" of the report). Equal digests must still imply the same marked
/// unfolding today: the fold keeps cross edges and internal edges apart.
#[test]
fn p1_holds_for_the_marked_unfolding_outside_tainted_components() {
    let mut rng = Rng(0x0bad_cafe);
    let fixed = fixed_graphs();
    let mut tally = Tally::default();
    for _ in 0..DEFAULT_PAIRS / 4 {
        let a = start_graph(&mut rng, &fixed);
        let b = mutate(&mut rng, &a);
        check_slice_with(&[&a, &b], Keys::Free, true, &mut tally);
    }
    println!("{}", tally.summary("random pairs, free keys, marked unfolding"));
    assert_eq!(Tally::total(&tally.p1), 0, "{}", tally.summary("P1 broke"));
}

/// P2 for the marked meaning: the goal if the digest is changed to the marked
/// unfolding only (no merge pass, "Option S"). Fails today on rings, which the
/// component digest counts by size. Enable only if that option is chosen.
#[test]
#[ignore = "P2 for the marked meaning fails today; enable if the marked meaning is chosen and implemented"]
fn p2_holds_for_the_marked_unfolding() {
    let mut rng = Rng(0x0bad_cafe);
    let fixed = fixed_graphs();
    let mut tally = Tally::default();
    for _ in 0..DEFAULT_PAIRS {
        let a = start_graph(&mut rng, &fixed);
        let b = mutate(&mut rng, &a);
        check_slice_with(&[&a, &b], Keys::Free, true, &mut tally);
    }
    assert_eq!(Tally::total(&tally.p2), 0, "{}", tally.summary("P2 broke"));
}

/// A digest made from an integer, for the checks of the harness.
fn fake_digest(x: u32) -> Digest {
    let mut bytes = [0u8; 32];
    bytes[..4].copy_from_slice(&x.to_le_bytes());
    Digest::from_bytes(bytes)
}

/// The comparison can see both failures: digests made from a cut of depth one
/// merge nodes with different unfoldings, and a digest per node splits nodes
/// with one unfolding; digests made from the oracle's ids break neither.
#[test]
fn the_comparison_sees_a_false_merge_and_a_false_split() {
    let mut rng = Rng(0x5eed_000a);
    let fixed = fixed_graphs();
    let (mut merges, mut splits) = (0, 0);
    for _ in 0..500 {
        let a = start_graph(&mut rng, &fixed);
        let b = mutate(&mut rng, &a);
        let specs = [&a, &b];
        let depth = depth_for(a.size().max(b.size()));
        let ids = slice_ids_with(&specs, 0, None, false, depth);
        let shallow = slice_ids_with(&specs, 0, None, false, 1);
        let (mut shallow_groups, mut unique_groups, mut exact_groups) =
            (Groups::default(), Groups::default(), Groups::default());
        let mut next = 0;
        for (g, spec) in specs.iter().enumerate() {
            for v in 0..spec.size() {
                shallow_groups.add(ids[g][v], fake_digest(shallow[g][v]), false, false);
                unique_groups.add(ids[g][v], fake_digest(next), false, false);
                exact_groups.add(ids[g][v], fake_digest(ids[g][v]), false, false);
                next += 1;
            }
        }
        merges += shallow_groups.p1();
        splits += unique_groups.p2();
        assert_eq!((exact_groups.p1(), exact_groups.p2()), (0, 0));
    }
    assert!(merges > 0 && splits > 0, "the comparison saw {merges} false merges and {splits} false splits");
}

// --- P5: the merge pass and the merged graph ----------------------------------------------------

/// The reference merge pass of the report (5.4, steps 1 to 3), written
/// independently of the oracle: well-founded nodes get the one-record fold,
/// successors first; the other nodes start from their facts and their edges
/// to well-founded targets and are refined over the edges among themselves
/// until the class count stops growing. Returns a class per node.
fn reference_merge_classes(spec: &Spec, dim: usize) -> Vec<u32> {
    let n = spec.size();
    let out = spec.out();
    let reach = spec.reach();
    let well_founded: Vec<bool> = (0..n).map(|v| !reach[v][v] && !(0..n).any(|x| reach[v][x] && reach[x][x])).collect();

    // Step 2: well-founded nodes, successors first.
    let mut class: Vec<Option<u32>> = vec![None; n];
    let mut folds: BTreeMap<(u8, Vec<Rec>), u32> = BTreeMap::new();
    loop {
        let mut progress = false;
        for v in 0..n {
            if well_founded[v] && class[v].is_none() && out[v].iter().all(|&(_, _, _, d)| class[d].is_some()) {
                let mut records: Vec<Rec> =
                    out[v].iter().map(|&(r, l, o, d)| (r, l, o, false, class[d].unwrap())).collect();
                records.sort();
                let fresh = folds.len() as u32;
                class[v] = Some(*folds.entry((spec.fact(dim, v), records)).or_insert(fresh));
                progress = true;
            }
        }
        if !progress {
            break;
        }
    }
    // Step 3: the other nodes. Class ids start above every well-founded id.
    let offset = 1 << 20;
    let rest: Vec<usize> = (0..n).filter(|&v| !well_founded[v]).collect();
    let mut starts: BTreeMap<(u8, Vec<Rec>), u32> = BTreeMap::new();
    for &v in &rest {
        let mut records: Vec<Rec> = out[v]
            .iter()
            .filter(|&&(_, _, _, d)| well_founded[d])
            .map(|&(r, l, o, d)| (r, l, o, false, class[d].unwrap()))
            .collect();
        records.sort();
        let fresh = starts.len() as u32;
        class[v] = Some(offset + *starts.entry((spec.fact(dim, v), records)).or_insert(fresh));
    }
    let mut count = starts.len();
    loop {
        let mut table: BTreeMap<(u32, Vec<Rec>), u32> = BTreeMap::new();
        let mut next = class.clone();
        for &v in &rest {
            let mut records: Vec<Rec> = out[v]
                .iter()
                .filter(|&&(_, _, _, d)| !well_founded[d])
                .map(|&(r, l, o, d)| (r, l, o, false, class[d].unwrap()))
                .collect();
            records.sort();
            let fresh = table.len() as u32;
            next[v] = Some(offset + *table.entry((class[v].unwrap(), records)).or_insert(fresh));
        }
        class = next;
        let grown = table.len();
        if grown == count {
            break;
        }
        count = grown;
    }
    class.into_iter().map(|c| c.unwrap()).collect()
}

/// The graph of the classes of `ids`: one node per class, with the facts and
/// the out-edges of its first member, targets replaced by classes. Also the
/// class of each original node.
fn quotient(spec: &Spec, ids: &[u32]) -> (Spec, Vec<usize>) {
    let mut index: BTreeMap<u32, usize> = BTreeMap::new();
    let mut reps: Vec<usize> = Vec::new();
    for v in 0..spec.size() {
        index.entry(ids[v]).or_insert_with(|| {
            reps.push(v);
            reps.len() - 1
        });
    }
    let class_of: Vec<usize> = (0..spec.size()).map(|v| index[&ids[v]]).collect();
    let mut out = Spec::plain(reps.len());
    for (c, &r) in reps.iter().enumerate() {
        out.kind[c] = spec.kind[r];
        out.name[c] = spec.name[r];
        for &(s, role, label, ordinal, d) in &spec.edges {
            if s == r {
                out.edges.push((c, role, label, ordinal, class_of[d]));
            }
        }
    }
    (out, class_of)
}

fn corpus_graphs(seed: u64, count: usize) -> Vec<Spec> {
    let mut rng = Rng(seed);
    let fixed = fixed_graphs();
    let mut graphs = Vec::new();
    while graphs.len() < count {
        let a = start_graph(&mut rng, &fixed);
        let b = mutate(&mut rng, &a);
        graphs.push(a);
        graphs.push(b);
    }
    graphs
}

/// P5, the merge pass: the reference pass finds the classes of the oracle on
/// every single graph of the random corpus and of the one- and two-node graphs.
#[test]
fn p5_the_reference_merge_pass_finds_the_oracle_classes() {
    let mut checked = 0;
    let mut check = |spec: &Spec| {
        for dim in 0..2 {
            let (oracle, pass) = (single_ids(spec, dim), reference_merge_classes(spec, dim));
            assert!(same_partition(&oracle, &pass), "{} {spec:?}: {oracle:?} against {pass:?}", DIM_NAMES[dim]);
            checked += 1;
        }
    };
    corpus_graphs(0x5eed_0005, 2_000).iter().for_each(&mut check);
    for_each_exhaustive(2, 2, 3, &mut check);
    println!("reference merge pass checked on {checked} graph-dimensions");
}

/// P5, the quotient: merging all nodes with one unfolding gives a graph in
/// which no two nodes share an unfolding (minimal), whose nodes keep their
/// unfoldings, and in which every component ends refinement with one member
/// per colour (no node is residual), as the fold of the design report needs.
#[test]
fn p5_quotients_are_minimal_and_every_component_ends_with_one_member_per_colour() {
    let (mut checked, mut smaller, mut with_a_ring) = (0, 0, 0);
    for spec in corpus_graphs(0x5eed_0006, 1_500) {
        for dim in 0..2 {
            let ids = single_ids(&spec, dim);
            let (merged, class_of) = quotient(&spec, &ids);
            let both = slice_ids(&[&spec, &merged], dim, None);
            for v in 0..spec.size() {
                assert_eq!(both[0][v], both[1][class_of[v]], "the quotient changed an unfolding: {spec:?}");
            }
            let distinct: std::collections::BTreeSet<_> = both[1].iter().collect();
            assert_eq!(distinct.len(), merged.size(), "the quotient is not minimal: {spec:?}");
            let observed = observe(&merged, Keys::Free, &default_keys(merged.size()), None);
            assert!(
                observed.iter().all(|o| !o.residual[dim]),
                "a residual component after merging: {spec:?} -> {merged:?}"
            );
            let reach = merged.reach();
            checked += 1;
            smaller += (merged.size() < spec.size()) as usize;
            with_a_ring += (0..merged.size()).any(|v| (0..v).any(|w| reach[v][w] && reach[w][v])) as usize;
        }
    }
    println!(
        "{checked} quotients checked, {smaller} smaller than the graph, {with_a_ring} with a component of several members"
    );
}

/// The repair with today's fold: digest a node as the digest of its class in
/// the merged graph. This is finer than the out-only fold of the design report
/// (it also reads incoming edges and counts members), and it must satisfy P1
/// and P2 with no exception and no flag.
#[test]
fn merging_first_gives_p1_and_p2_with_todays_fold() {
    let mut rng = Rng(0x5eed_0007);
    let fixed = fixed_graphs();
    let mut tally = Tally::default();
    for _ in 0..4_000 {
        let a = start_graph(&mut rng, &fixed);
        let b = mutate(&mut rng, &a);
        let specs = [&a, &b];
        tally.slices += 1;
        tally.graphs += 2;
        tally.nodes += a.size() + b.size();
        for dim in 0..2 {
            let ids = slice_ids(&specs, dim, None);
            let mut groups = Groups::default();
            for (g, spec) in specs.iter().enumerate() {
                let (merged, class_of) = quotient(spec, &ids[g]);
                let observed = observe(&merged, Keys::Free, &default_keys(merged.size()), None);
                for v in 0..spec.size() {
                    let o = &observed[class_of[v]];
                    groups.add(ids[g][v], o.digest[dim], o.tainted[dim], o.residual[dim]);
                }
            }
            tally.absorb(dim, &groups, a.size() + b.size(), || format!("{specs:?}"));
        }
    }
    println!("{}", tally.summary("digests of merged graphs, today's fold"));
    assert_eq!(Tally::total(&tally.p1) + Tally::total(&tally.p1_tainted), 0, "{}", tally.summary("P1 broke"));
    assert_eq!(Tally::total(&tally.p2), 0, "{}", tally.summary("P2 broke"));
    assert_eq!(Tally::total(&tally.tainted_nodes), 0, "{}", tally.summary("a merged graph is flagged"));
}

// --- P6 and P7 ----------------------------------------------------------------------------------

/// P6: free-key digests do not change when keys are renamed (which changes the
/// order the graph is indexed in) and when nodes and edges are added in another
/// order.
#[test]
fn p6_digests_ignore_key_names_and_insertion_order() {
    let mut rng = Rng(0x5eed_0008);
    let fixed = fixed_graphs();
    for _ in 0..1_500 {
        let spec = start_graph(&mut rng, &fixed);
        let n = spec.size();
        let base = observe(&spec, Keys::Free, &default_keys(n), None);
        let mut order: Vec<usize> = (0..n).collect();
        shuffle(&mut rng, &mut order);
        let renamed: Vec<String> = order.iter().map(|i| format!("k{i:02}")).collect();
        let moved = observe(&spec, Keys::Free, &renamed, Some(&mut rng));
        assert_eq!(base, moved, "digests moved with the key names or the order: {spec:?}");
    }
}

/// The per-node digests compared above are the ones both entry points give.
#[test]
fn node_digests_and_digest_graph_give_the_same_per_node_digests() {
    let mut rng = Rng(0x5eed_000b);
    let fixed = fixed_graphs();
    for _ in 0..300 {
        let spec = start_graph(&mut rng, &fixed);
        let graph = catalog_graph(&spec, &default_keys(spec.size()), None);
        let policy = HashPolicy::new("unfolding-oracle/1", Keys::Free).unwrap();
        let request = DigestRequest::new(graph.graph_key.clone(), policy, DIMS).unwrap();
        let alone = node_digests(&request, &graph).unwrap();
        let with_graph = digest_graph(&request, &graph).unwrap().hashes;
        assert_eq!(alone.nodes, with_graph.nodes, "{spec:?}");
    }
}

/// P7: a faster merge pass (smaller-half refinement, or the bottom-up variant of
/// 5.4) finds the classes of the reference pass on the whole corpus. Enable when
/// such a pass exists and `faster_merge_classes` calls it.
#[test]
#[ignore = "no faster merge pass exists yet; point faster_merge_classes at it"]
fn p7_a_faster_merge_pass_finds_the_reference_classes() {
    for spec in corpus_graphs(0x5eed_0009, 2_000) {
        for dim in 0..2 {
            let (reference, faster) = (reference_merge_classes(&spec, dim), faster_merge_classes(&spec, dim));
            assert!(same_partition(&reference, &faster), "{} {spec:?}", DIM_NAMES[dim]);
        }
    }
    for_each_exhaustive(2, 2, 3, |spec| {
        for dim in 0..2 {
            assert!(same_partition(&reference_merge_classes(spec, dim), &faster_merge_classes(spec, dim)), "{spec:?}");
        }
    });
}

/// The place where a faster merge pass is plugged in for P7.
fn faster_merge_classes(_spec: &Spec, _dim: usize) -> Vec<u32> {
    unimplemented!("no faster merge pass exists yet")
}

// --- Large runs ---------------------------------------------------------------------------------

/// One million random pairs. P1 is asserted outside tainted components; the
/// counts, P2 included, are printed.
#[test]
#[ignore = "large; run in release mode: cargo test --release -p riff-catalog-core --test unfolding_oracle -- --ignored --nocapture large"]
fn large_random_corpus() {
    let tally = random_pairs_tally(0x1a9e_0001, 1_000_000, Keys::Free);
    println!("{}", tally.summary("1 000 000 random pairs, free keys"));
    assert_eq!(Tally::total(&tally.p1), 0, "{}", tally.summary("P1 broke"));
}

/// Every graph of three nodes with one kind, one name, and each of the 18
/// (source, label, target) slots present 0 or 1 times, together with all
/// graphs of one and two nodes.
#[test]
#[ignore = "large; run in release mode: cargo test --release -p riff-catalog-core --test unfolding_oracle -- --ignored --nocapture large"]
fn large_exhaustive_three_nodes() {
    let tally = exhaustive_tally(&[(1, 2, 3), (2, 2, 3), (3, 1, 2)]);
    println!("{}", tally.summary("every graph of one and two nodes (3 repeats) and of three nodes (2^18)"));
    assert_eq!(Tally::total(&tally.p1), 0, "{}", tally.summary("P1 broke"));
}
