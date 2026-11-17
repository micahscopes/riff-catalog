//! Oracle for the meaning of a facet address.
//!
//! Meaning: two graphs are equal at facet F when the graphs that keep only F's
//! facts, on the skeleton every dimension shares, are the same up to renaming
//! of keys (free mode). The skeleton is the nodes, the child edges with their
//! labels and ordinals, and the flat edges with their roles and labels. Kinds
//! count only when F contains structure.
//!
//! The oracle compares facet addresses with the exact canonicaliser in
//! `riff_catalog_exact` on small random graphs, in both directions:
//!
//! - equal meaning must give equal addresses;
//! - equal addresses must mean equal meaning, except for pairs that colour
//!   refinement itself cannot tell apart (the documented 1-WL limit). Such a
//!   pair is not exempt: the library must report it. Both graphs must carry a
//!   tainted component (`ComponentHash::tainted`) at one of the facet's
//!   dimensions, so that it has said the address may collide. The report
//!   names components of child and Dependency links; the refinement of the
//!   whole graph over a node shared by two parents or over flat edges can
//!   also collide, outside any component. A collision of that kind is counted
//!   separately and allowed only when the graph's skeleton has a cycle once
//!   directions are ignored, because colour refinement identifies forests.
//!
//! The random corpus below contains no pair that colour refinement cannot
//! separate; `a_collision_inside_a_component_is_reported` supplies one, and
//! `a_larger_corpus_contains_collisions` (run explicitly) finds some at random.
//! `collisions_outside_the_components_are_not_reported` pins the limit.

use std::collections::BTreeMap;

use riff_catalog_core::*;
use riff_catalog_exact as exact;

const DIMS: [Dimension; 3] = [Dimension::Structure, Dimension::Names, Dimension::Types];

/// A small deterministic generator (xorshift64*), so failures reproduce.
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

/// A plain description of a graph, easy to mutate and to turn into either a
/// catalog graph or an exact-canonicaliser graph.
#[derive(Clone, Debug)]
struct Spec {
    kinds: Vec<&'static str>,
    names: Vec<&'static str>,
    types: Vec<&'static str>,
    /// (parent, label, ordinal, child)
    children: Vec<(usize, &'static str, u32, usize)>,
    /// (source, role, label, target)
    edges: Vec<(usize, EdgeRole, &'static str, usize)>,
    /// Key text per node; renaming keys must not change free-mode meaning.
    keys: Vec<String>,
}

fn random_spec(rng: &mut Rng) -> Spec {
    let n = 2 + rng.below(5);
    let pick = |rng: &mut Rng, xs: &[&'static str]| xs[rng.below(xs.len())];
    let mut spec = Spec {
        kinds: (0..n).map(|_| pick(rng, &["a", "b"])).collect(),
        names: (0..n).map(|_| pick(rng, &["x", "y"])).collect(),
        types: (0..n).map(|_| pick(rng, &["t0", "t1"])).collect(),
        children: Vec::new(),
        edges: Vec::new(),
        keys: (0..n).map(|i| format!("n{i}")).collect(),
    };
    // A forest: each node after the first either starts a new root (rarely) or
    // hangs under an earlier node. Ordinals 0 or 1 under label `c` give both
    // sequences and sets (tied children).
    for child in 1..n {
        if rng.chance(15) {
            continue;
        }
        let parent = rng.below(child);
        let ordinal = rng.below(2) as u32;
        spec.children.push((parent, "c", ordinal, child));
    }
    for _ in 0..rng.below(3) {
        let role = if rng.chance(20) { EdgeRole::Dependency } else { EdgeRole::Data };
        spec.edges.push((rng.below(n), role, "e", rng.below(n)));
    }
    spec
}

/// A second graph that is often close to the first: the interesting pairs.
fn mutate(rng: &mut Rng, spec: &Spec) -> Spec {
    let mut out = spec.clone();
    let n = out.kinds.len();
    match rng.below(7) {
        0 => {
            // Swap one dimension's facts between two nodes.
            let (i, j) = (rng.below(n), rng.below(n));
            match rng.below(3) {
                0 => out.kinds.swap(i, j),
                1 => out.names.swap(i, j),
                _ => out.types.swap(i, j),
            }
        }
        1 => {
            // Swap the targets of two flat edges.
            if out.edges.len() >= 2 {
                let t = out.edges[0].3;
                out.edges[0].3 = out.edges[1].3;
                out.edges[1].3 = t;
            }
        }
        2 => {
            // Retarget one flat edge.
            if let Some(edge) = out.edges.first_mut() {
                edge.3 = rng.below(n);
            }
        }
        3 => {
            // Change one fact.
            let i = rng.below(n);
            out.types[i] = if out.types[i] == "t0" { "t1" } else { "t0" };
        }
        4 => {
            // Rename every key: free-mode meaning must not move.
            out.keys = (0..n).map(|i| format!("m{}", n - i)).collect();
        }
        5 => {
            // Change one ordinal (sequence <-> set).
            if let Some(child) = out.children.first_mut() {
                child.2 = 1 - child.2;
            }
        }
        _ => return random_spec(rng),
    }
    out
}

fn node_key(spec: &Spec, i: usize) -> NodeKey {
    NodeKey::entity(EntityKey::new("t.node", "o", &spec.keys[i]).unwrap())
}

fn catalog_graph(spec: &Spec) -> Graph {
    let key = GraphKey::new(EntityKey::new("t.g", "o", "g").unwrap(), "g").unwrap();
    let mut g = Graph::new(key);
    for i in 0..spec.kinds.len() {
        let k = node_key(spec, i);
        g.add_node(k.clone(), spec.kinds[i]).unwrap();
        g.add_field(&k, Dimension::Names, "name", spec.names[i]).unwrap();
        g.add_field(&k, Dimension::Types, "type", spec.types[i]).unwrap();
    }
    for &(p, label, ordinal, c) in &spec.children {
        g.add_child(&node_key(spec, p), label, ordinal, &node_key(spec, c)).unwrap();
    }
    for &(s, role, label, t) in &spec.edges {
        g.add_edge(&node_key(spec, s), label, &node_key(spec, t), role).unwrap();
    }
    g
}

/// `keep_F(G)` as a vertex- and edge-labelled multigraph for the canonicaliser.
fn kept(spec: &Spec, facet: &[Dimension]) -> exact::Graph {
    let labels = (0..spec.kinds.len())
        .map(|i| {
            let mut parts = Vec::new();
            if facet.contains(&Dimension::Structure) {
                parts.push(format!("kind={}", spec.kinds[i]));
            }
            if facet.contains(&Dimension::Names) {
                parts.push(format!("names.name={}", spec.names[i]));
            }
            if facet.contains(&Dimension::Types) {
                parts.push(format!("types.type={}", spec.types[i]));
            }
            parts.join(";")
        })
        .collect();
    let mut edges: Vec<exact::Edge> = spec
        .children
        .iter()
        .map(|&(p, label, ordinal, c)| exact::Edge { from: p, to: c, role: format!("child:{label}:{ordinal}") })
        .collect();
    edges.extend(spec.edges.iter().map(|&(s, role, label, t)| exact::Edge {
        from: s,
        to: t,
        role: format!("edge:{}:{label}", role.as_str()),
    }));
    edges.sort();
    exact::Graph { labels, edges }
}

fn exact_equal(a: &exact::Graph, b: &exact::Graph) -> Option<bool> {
    let canon = |g: &exact::Graph| match exact::canonicalize(g, exact::Budget::default()) {
        exact::Outcome::Exact { canonical, .. } => Some(canonical),
        _ => None,
    };
    Some(canon(a)? == canon(b)?)
}

/// Whether 1-WL colour refinement (over labels and edges, both directions)
/// tells the two graphs apart. Equal hashes on a pair it cannot tell apart are
/// the documented limit, not a defect.
fn wl_distinguishes(a: &exact::Graph, b: &exact::Graph) -> bool {
    let offset = a.labels.len();
    let mut labels = a.labels.clone();
    labels.extend(b.labels.iter().cloned());
    let mut edges = a.edges.clone();
    edges.extend(b.edges.iter().map(|e| exact::Edge { from: e.from + offset, to: e.to + offset, role: e.role.clone() }));
    let rank = |keys: Vec<String>| -> Vec<usize> {
        let sorted: BTreeMap<String, usize> = keys.iter().cloned().map(|k| (k, 0)).collect();
        let index: BTreeMap<String, usize> = sorted.into_keys().enumerate().map(|(i, k)| (k, i)).collect();
        keys.iter().map(|k| index[k]).collect()
    };
    let mut colours = rank(labels.clone());
    for _ in 0..=labels.len() {
        let signatures: Vec<String> = (0..labels.len())
            .map(|v| {
                let mut out: Vec<_> = edges.iter().filter(|e| e.from == v).map(|e| (&e.role, colours[e.to])).collect();
                let mut inc: Vec<_> = edges.iter().filter(|e| e.to == v).map(|e| (&e.role, colours[e.from])).collect();
                out.sort();
                inc.sort();
                format!("{}|{:?}|{:?}", colours[v], out, inc)
            })
            .collect();
        colours = rank(signatures);
    }
    let mut left: Vec<_> = colours[..offset].to_vec();
    let mut right: Vec<_> = colours[offset..].to_vec();
    left.sort();
    right.sort();
    left != right
}

/// The hashes of one graph under the oracle's policy, for all test dimensions.
fn hashes_of(g: &Graph) -> GraphHashes {
    let policy = HashPolicy::new("oracle/1", Keys::Free).unwrap();
    let request = DigestRequest::new(g.graph_key.clone(), policy, DIMS).unwrap();
    digest_graph(&request, g).unwrap().hashes
}

fn address(g: &Graph, hashes: &GraphHashes, facet: &[Dimension]) -> Digest {
    let policy = HashPolicy::new("oracle/1", Keys::Free).unwrap();
    let facet_ref = Facet::new(policy.policy_id(), facet.iter().copied()).unwrap();
    facet_address(&policy, g, hashes, &facet_ref).unwrap().address_digest()
}

/// Whether the library reports a tainted component at some dimension of the
/// facet. "Some" and not "every": the address of a facet that needs no joint
/// pass is combined from the per-dimension digests, and it collides as soon as
/// one of them does. A joint address collides only where every dimension of
/// the facet is affected, which is the stronger case.
fn flagged(hashes: &GraphHashes, facet: &[Dimension]) -> bool {
    hashes
        .components
        .iter()
        .any(|component| facet.iter().any(|dimension| component.tainted.contains(dimension)))
}

/// Whether the graph, with the direction of every link ignored, has a cycle:
/// a node shared by two parents, an edge joining nodes that are already
/// connected, a self-loop or a repeated edge. Colour refinement identifies
/// every forest, so a collision needs such a cycle.
fn has_undirected_cycle(spec: &Spec) -> bool {
    fn find(parent: &mut [usize], mut node: usize) -> usize {
        while parent[node] != node {
            parent[node] = parent[parent[node]];
            node = parent[node];
        }
        node
    }
    let mut parent: Vec<usize> = (0..spec.kinds.len()).collect();
    let links = spec
        .children
        .iter()
        .map(|&(p, _, _, c)| (p, c))
        .chain(spec.edges.iter().map(|&(s, _, _, t)| (s, t)));
    for (a, b) in links {
        let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
        if ra == rb {
            return true;
        }
        parent[ra] = rb;
    }
    false
}

#[derive(Default)]
struct Tally {
    /// Graph pairs, and (pair, facet) checks.
    graph_pairs: usize,
    pairs: usize,
    skipped: usize,
    /// Equal meaning, different addresses: the hash sees something it should forget.
    split: Vec<String>,
    /// Different meaning, equal addresses, and refinement can tell them apart.
    false_agreement: Vec<String>,
    /// Different meaning, equal addresses, and refinement cannot tell them
    /// apart: the documented limit, formerly exempt from the check.
    exempt: usize,
    /// Of the colliding checks (the two kinds above): both graphs have a
    /// tainted component at one of the facet's dimensions, so the library has
    /// said the address may collide.
    covered: usize,
    /// Of the colliding checks: a graph has no tainted component, but the
    /// skeleton of a graph has a cycle when directions are ignored (a node
    /// shared by two parents, a flat edge closing a loop). The report names
    /// components of child and Dependency links; the refinement of the whole
    /// graph over shared nodes and flat edges is outside it.
    outside: usize,
    /// Of the colliding checks: a graph has no tainted component and its
    /// skeleton is a forest. Colour refinement identifies forests, so this
    /// would be a defect of the report or of the hash.
    unflagged: Vec<String>,
    /// Graphs generated, and graphs with a tainted component at some dimension.
    graphs: usize,
    flagged_graphs: usize,
    /// Nodes in those graphs, and nodes not exact at some dimension.
    nodes: usize,
    flagged_nodes: usize,
}

fn facets(sizes: &[usize]) -> Vec<Vec<Dimension>> {
    let mut out = Vec::new();
    for mask in 1u8..(1 << DIMS.len()) {
        let facet: Vec<Dimension> =
            DIMS.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, d)| *d).collect();
        if sizes.contains(&facet.len()) {
            out.push(facet);
        }
    }
    out
}

/// Compare the addresses of two graphs at each facet with their meaning, and
/// count what the library reports about them.
fn compare(tally: &mut Tally, a: &Spec, b: &Spec, sizes: &[usize]) {
    let (ga, gb) = (catalog_graph(a), catalog_graph(b));
    let (ha, hb) = (hashes_of(&ga), hashes_of(&gb));
    tally.graph_pairs += 1;
    for (graph, hashes) in [(&ga, &ha), (&gb, &hb)] {
        tally.graphs += 1;
        tally.nodes += graph.nodes.len();
        let nodes_flagged = graph
            .nodes
            .keys()
            .filter(|key| DIMS.iter().any(|dimension| !hashes.is_exact(key, *dimension)))
            .count();
        tally.flagged_nodes += nodes_flagged;
        tally.flagged_graphs += usize::from(nodes_flagged > 0);
    }
    for facet in facets(sizes) {
        tally.pairs += 1;
        let (ka, kb) = (kept(a, &facet), kept(b, &facet));
        let Some(same) = exact_equal(&ka, &kb) else {
            tally.skipped += 1;
            continue;
        };
        let equal_address = address(&ga, &ha, &facet) == address(&gb, &hb, &facet);
        let case = || format!("facet {facet:?}\n  A {a:?}\n  B {b:?}");
        if same && !equal_address {
            tally.split.push(case());
        }
        if !same && equal_address {
            if wl_distinguishes(&ka, &kb) {
                tally.false_agreement.push(case());
            } else {
                tally.exempt += 1;
            }
            if flagged(&ha, &facet) && flagged(&hb, &facet) {
                tally.covered += 1;
            } else if has_undirected_cycle(a) || has_undirected_cycle(b) {
                tally.outside += 1;
            } else {
                tally.unflagged.push(case());
            }
        }
    }
}

fn run(seed: u64, pairs: usize, sizes: &[usize]) -> Tally {
    let mut rng = Rng(seed);
    let mut tally = Tally::default();
    for _ in 0..pairs {
        let a = random_spec(&mut rng);
        let b = mutate(&mut rng, &a);
        compare(&mut tally, &a, &b, sizes);
    }
    tally
}

fn report(tally: &Tally) -> String {
    let mut out = format!(
        "{} (pair, facet) checks, {} skipped; {} splits of equal meaning; {} false agreements; \
         {} collisions on graphs with no tainted component whose skeleton is a forest\n",
        tally.pairs,
        tally.skipped,
        tally.split.len(),
        tally.false_agreement.len(),
        tally.unflagged.len()
    );
    for case in tally.split.iter().take(3) {
        out.push_str(&format!("split: {case}\n"));
    }
    for case in tally.false_agreement.iter().take(3) {
        out.push_str(&format!("false agreement: {case}\n"));
    }
    for case in tally.unflagged.iter().take(3) {
        out.push_str(&format!("unflagged collision: {case}\n"));
    }
    out
}

/// What the corpus shows about collisions and about false alarms, printed so
/// that the frequency of both is visible (`cargo test -- --nocapture`).
fn print_summary(name: &str, tally: &Tally) {
    println!(
        "{name}: {} graph pairs, {} (pair, facet) checks; {} colliding checks that refinement \
         cannot separate (formerly exempt), of which {} on graphs with a tainted component, {} \
         outside the report (shared nodes, flat edges), {} unexplained; {} of {} graphs and {} of {} nodes \
         reported not exact",
        tally.graph_pairs,
        tally.pairs,
        tally.exempt,
        tally.covered,
        tally.outside,
        tally.unflagged.len(),
        tally.flagged_graphs,
        tally.graphs,
        tally.flagged_nodes,
        tally.nodes
    );
}

fn assert_clean(tally: &Tally) {
    assert!(
        tally.split.is_empty() && tally.false_agreement.is_empty() && tally.unflagged.is_empty(),
        "{}",
        report(tally)
    );
}

/// One dimension: `digest_d` means `keep_d` (law L2).
#[test]
fn dimension_digests_mean_the_projection() {
    let tally = run(0x5eed_0001, 3000, &[1]);
    print_summary("one dimension", &tally);
    assert_clean(&tally);
}

/// Several dimensions: the facet means `keep_F`. Combining per-dimension
/// digests cannot be exact when sets vary in two dimensions of F (review
/// appendix B.1); those graphs take the joint pass (decision 1, option b).
#[test]
fn facet_addresses_mean_the_projection() {
    let tally = run(0x5eed_0002, 3000, &[2, 3]);
    print_summary("several dimensions", &tally);
    assert_clean(&tally);
}

/// A graph of `n` nodes that agree in every fact, with no edges.
fn plain(n: usize) -> Spec {
    Spec {
        kinds: vec!["a"; n],
        names: vec!["x"; n],
        types: vec!["t0"; n],
        children: Vec::new(),
        edges: Vec::new(),
        keys: (0..n).map(|i| format!("n{i}")).collect(),
    }
}

/// An undirected graph as edges in both directions, with the given role.
fn symmetric(n: usize, pairs: &[(usize, usize)], role: EdgeRole) -> Spec {
    let mut spec = plain(n);
    for &(a, b) in pairs {
        spec.edges.push((a, role, "e", b));
        spec.edges.push((b, role, "e", a));
    }
    spec
}

/// The pair `riff_catalog_exact` uses for refinement's limit: a prism and the
/// complete bipartite graph on 3 + 3 vertices. Both are 3-regular on 6
/// vertices, so colour refinement gives every vertex the same colour in both.
const PRISM: [(usize, usize); 9] = [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3), (0, 3), (1, 4), (2, 5)];
const BIPARTITE: [(usize, usize); 9] = [(0, 3), (0, 4), (0, 5), (1, 3), (1, 4), (1, 5), (2, 3), (2, 4), (2, 5)];

/// The corpus above contains no pair that colour refinement cannot separate,
/// so this pair supplies the case the assertion is for: addresses equal at
/// every facet, meaning different, and both graphs reported as tainted.
#[test]
fn a_collision_inside_a_component_is_reported() {
    let a = symmetric(6, &PRISM, EdgeRole::Dependency);
    let b = symmetric(6, &BIPARTITE, EdgeRole::Dependency);
    let mut tally = Tally::default();
    compare(&mut tally, &a, &b, &[1, 2, 3]);
    print_summary("prism and bipartite graph in one component", &tally);
    assert_eq!(tally.pairs, 7, "one check per facet");
    assert_eq!(tally.exempt, 7, "the addresses must collide at every facet");
    assert_clean(&tally);
}

/// The limit of the report, documented. The report names components of the
/// child and Dependency links. The addresses of whole graphs also refine
/// colours over every other edge and over incoming edges, and can collide
/// there without any residual component:
///
/// - two nodes each with a data edge to itself, against two nodes with data
///   edges to each other (no cycle of child or Dependency links at all);
/// - two parents each with two children, the children's ordinals matching in
///   one graph and crossing in the other (acyclic, every component one node).
///
/// In both pairs the addresses are equal at every facet, the meaning differs
/// and no graph has a tainted component. Delete this test when the report
/// covers whole-graph refinement.
#[test]
fn collisions_outside_the_components_are_not_reported() {
    let mut self_loops = plain(2);
    self_loops.edges = vec![(0, EdgeRole::Data, "e", 0), (1, EdgeRole::Data, "e", 1)];
    let mut two_cycle = plain(2);
    two_cycle.edges = vec![(0, EdgeRole::Data, "e", 1), (1, EdgeRole::Data, "e", 0)];

    let mut apart = plain(4);
    apart.children = vec![(0, "c", 0, 2), (0, "c", 1, 2), (1, "c", 0, 3), (1, "c", 1, 3)];
    let mut crossed = plain(4);
    crossed.children = vec![(0, "c", 0, 2), (0, "c", 1, 3), (1, "c", 0, 3), (1, "c", 1, 2)];

    for (name, a, b) in [("flat edges", &self_loops, &two_cycle), ("child links", &apart, &crossed)] {
        let mut tally = Tally::default();
        compare(&mut tally, a, b, &[1, 2, 3]);
        assert_eq!(tally.exempt, 7, "{name}: the addresses collide at every facet");
        assert_eq!(tally.covered, 0, "{name}: no graph has a tainted component");
        assert_eq!(tally.outside + tally.unflagged.len(), 7, "{name}");
        assert_eq!(tally.flagged_nodes, 0, "{name}");
        assert!(tally.split.is_empty() && tally.false_agreement.is_empty(), "{name}");
    }
}

/// The random corpus above is too small to contain a collision. This one is
/// 33 times larger, takes about a minute with `--release`, and is run
/// explicitly: `cargo test --release --test hash_oracle -- --ignored --nocapture`.
/// Every collision it finds must be covered by the report or lie on a graph
/// whose skeleton has a cycle, which the report does not cover.
#[test]
#[ignore = "about a minute in release mode; run explicitly"]
fn a_larger_corpus_contains_collisions() {
    for (name, seed, sizes) in [("one dimension", 0x5eed_0101, &[1][..]), ("several dimensions", 0x5eed_0102, &[2, 3][..])] {
        let tally = run(seed, 100_000, sizes);
        print_summary(name, &tally);
        assert!(tally.exempt > 0, "{name}: the corpus should contain a collision");
        assert_clean(&tally);
    }
}
