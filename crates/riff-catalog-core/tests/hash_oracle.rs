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
//! The library also reports, for the whole graph, whether the colouring of the
//! bare shape gives every node a colour of its own (`GraphHashes::shape_discrete`)
//! and whether each facet address is exact (`GraphHashes::facet_exact`, with the
//! bit of the joint pass where the address needs it). A graph with a discrete
//! shape must have no collision: the corpus asserts that no address claimed
//! exact is equal to the address of a graph with a different meaning, and that
//! graphs with equal addresses carry equal bits.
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

/// The canonical form of a graph, if the exact canonicaliser gets there within
/// its budget.
fn canonical_form(g: &exact::Graph) -> Option<exact::Graph> {
    match exact::canonicalize(g, exact::Budget::default()) {
        exact::Outcome::Exact { canonical, .. } => Some(canonical),
        _ => None,
    }
}

/// A short stand-in for a canonical form, to keep it in a bucket.
fn form_id(g: &exact::Graph) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    g.labels.hash(&mut hasher);
    for edge in &g.edges {
        (edge.from, edge.to, &edge.role).hash(&mut hasher);
    }
    hasher.finish()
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

/// The address of a graph at a facet, and whether the library says it is exact:
/// the bits of the hashes, and for a facet that needs the joint pass the bit of
/// that pass.
fn address(g: &Graph, hashes: &GraphHashes, facet: &[Dimension]) -> (Digest, bool) {
    let policy = HashPolicy::new("oracle/1", Keys::Free).unwrap();
    let facet_ref = Facet::new(policy.policy_id(), facet.iter().copied()).unwrap();
    let digest = facet_address(&policy, g, hashes, &facet_ref).unwrap().address_digest();
    let exact = if hashes.needs_joint(&facet_ref) {
        joint_pass(&policy, g, &facet_ref.dimensions).unwrap().discrete
    } else {
        hashes.facet_exact(&facet_ref)
    };
    (digest, exact)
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
    /// Graphs whose shape colouring is discrete (`GraphHashes::shape_discrete`).
    shape_discrete_graphs: usize,
    /// (pair, facet) checks by the shape bit of the two graphs: true on both,
    /// or false on at least one.
    checks_shape_discrete: usize,
    checks_shape_symmetric: usize,
    /// Of the colliding checks, those where the shape bit is false on both
    /// graphs. The others are collisions the bit failed to flag.
    collisions_shape_symmetric: usize,
    /// Colliding checks on which the library claims exactness: the shape bit
    /// of a graph, or `facet_exact` at the facet (with the joint pass where the
    /// address needs it), is true. Every such collision is a defect.
    claimed_exact: Vec<String>,
    /// Addresses of graphs at facets, grouped by facet and address, with what
    /// the exact canonicaliser says about the members of each group.
    classes: BTreeMap<(u8, Digest), Class>,
}

/// The graphs of the corpus that share one address at one facet.
#[derive(Default)]
struct Class {
    /// The canonical forms of the members' `keep_F` graphs.
    forms: std::collections::BTreeSet<u64>,
    members: usize,
    /// Members whose graph has a symmetric shape (`shape_discrete` false), and
    /// members whose address `facet_exact` does not claim.
    shape_symmetric: usize,
    not_claimed: usize,
}

/// What the groups of equal addresses show about the bits. A group whose
/// members' canonical forms differ is a collision, between any two graphs of
/// the corpus and not only the two of a pair. A group of several graphs whose
/// forms are all one shows no collision. Neither says that an address is exact
/// in fact: a graph alone in its group shows nothing, and a partner that would
/// collide may not be among the graphs generated.
#[derive(Default, Debug)]
struct ClassReport {
    /// Groups, and graphs in them.
    groups: usize,
    members: usize,
    /// Groups where the bits of the members disagree: equal addresses must
    /// carry equal bits.
    disagreements: usize,
    /// For each bit: members that the bit does not claim exact, split by what
    /// the group shows.
    shape: BitReport,
    facet: BitReport,
}

#[derive(Default, Debug)]
struct BitReport {
    /// Not claimed, in a group with a collision.
    colliding: usize,
    /// Not claimed, in a group of several graphs that all keep one graph: no
    /// collision on this corpus, so the bit may be a false alarm (or the
    /// partner that would collide is not among the graphs generated).
    false_alarm: usize,
    /// Not claimed, alone in the group: no evidence either way.
    alone: usize,
    /// Claimed exact, and of those in a group with a collision (a defect).
    claimed: usize,
    claimed_colliding: usize,
}

impl Tally {
    fn class_report(&self) -> ClassReport {
        let mut report = ClassReport::default();
        for class in self.classes.values() {
            report.groups += 1;
            report.members += class.members;
            let agree = |not: usize| not == 0 || not == class.members;
            if !agree(class.shape_symmetric) || !agree(class.not_claimed) {
                report.disagreements += 1;
            }
            for (bit, not) in [(&mut report.shape, class.shape_symmetric), (&mut report.facet, class.not_claimed)] {
                bit.claimed += class.members - not;
                if class.forms.len() > 1 {
                    bit.colliding += not;
                    bit.claimed_colliding += class.members - not;
                } else if class.members > 1 {
                    bit.false_alarm += not;
                } else {
                    bit.alone += not;
                }
            }
        }
        report
    }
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
        tally.shape_discrete_graphs += usize::from(hashes.shape_discrete);
    }
    for facet in facets(sizes) {
        tally.pairs += 1;
        let (ka, kb) = (kept(a, &facet), kept(b, &facet));
        let (Some(ca), Some(cb)) = (canonical_form(&ka), canonical_form(&kb)) else {
            tally.skipped += 1;
            continue;
        };
        let same = ca == cb;
        let ((address_a, exact_a), (address_b, exact_b)) = (address(&ga, &ha, &facet), address(&gb, &hb, &facet));
        let equal_address = address_a == address_b;
        let case = || format!("facet {facet:?}\n  A {a:?}\n  B {b:?}");

        let mask: u8 = facet.iter().map(|d| 1u8 << DIMS.iter().position(|x| x == d).unwrap()).sum();
        for (address, form, hashes, exact) in [(address_a, &ca, &ha, exact_a), (address_b, &cb, &hb, exact_b)] {
            let class = tally.classes.entry((mask, address)).or_default();
            class.forms.insert(form_id(form));
            class.members += 1;
            class.shape_symmetric += usize::from(!hashes.shape_discrete);
            class.not_claimed += usize::from(!exact);
        }
        if ha.shape_discrete && hb.shape_discrete {
            tally.checks_shape_discrete += 1;
        } else {
            tally.checks_shape_symmetric += 1;
        }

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
            if ha.shape_discrete || hb.shape_discrete || exact_a || exact_b {
                tally.claimed_exact.push(case());
            } else {
                tally.collisions_shape_symmetric += 1;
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
    let classes = tally.class_report();
    let mut out = format!(
        "{} (pair, facet) checks, {} skipped; {} splits of equal meaning; {} false agreements; \
         {} collisions on graphs with no tainted component whose skeleton is a forest; \
         {} collisions on an address the library claims exact; {} groups of equal addresses whose \
         members disagree on the bits, {} members claimed exact in a group with a collision\n",
        tally.pairs,
        tally.skipped,
        tally.split.len(),
        tally.false_agreement.len(),
        tally.unflagged.len(),
        tally.claimed_exact.len(),
        classes.disagreements,
        classes.shape.claimed_colliding + classes.facet.claimed_colliding,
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
    for case in tally.claimed_exact.iter().take(3) {
        out.push_str(&format!("collision on an address claimed exact: {case}\n"));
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
    let colliding = tally.exempt + tally.false_agreement.len();
    println!(
        "{name}, shape bit: {} of {} graphs have a discrete shape; {} checks with the bit true on both \
         graphs, {} with it false on at least one; {} of the {} colliding checks have it false on both \
         graphs, {} collisions have it true on a graph",
        tally.shape_discrete_graphs,
        tally.graphs,
        tally.checks_shape_discrete,
        tally.checks_shape_symmetric,
        tally.collisions_shape_symmetric,
        colliding,
        tally.claimed_exact.len(),
    );
    let classes = tally.class_report();
    for (what, bit) in [("shape bit", &classes.shape), ("facet_exact", &classes.facet)] {
        let not_claimed = bit.colliding + bit.false_alarm + bit.alone;
        println!(
            "{name}, {what}, over {} addresses (graph, facet) in {} groups of equal address: {} claimed exact \
             ({} of them in a group with a collision); {} not claimed: {} in a group with a collision, {} \
             in a group of several graphs that all keep one graph (no collision seen), {} alone in their \
             group (no evidence); groups whose members disagree on the bits: {}",
            classes.members,
            classes.groups,
            bit.claimed,
            bit.claimed_colliding,
            not_claimed,
            bit.colliding,
            bit.false_alarm,
            bit.alone,
            classes.disagreements,
        );
    }
}

fn assert_clean(tally: &Tally) {
    let classes = tally.class_report();
    assert!(
        tally.split.is_empty()
            && tally.false_agreement.is_empty()
            && tally.unflagged.is_empty()
            && tally.claimed_exact.is_empty()
            && classes.disagreements == 0
            && classes.shape.claimed_colliding == 0
            && classes.facet.claimed_colliding == 0,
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
/// whose skeleton has a cycle, which the report does not cover. Every
/// collision must also lie on two graphs whose shape bit is false
/// (`GraphHashes::shape_discrete`), and on no address that `facet_exact`
/// claims: a graph with a discrete shape has no collision (Lemma D of the
/// design report). The summary prints how many checks and collisions have the
/// bit false, and how many addresses the bits do not claim although no
/// collision was seen.
#[test]
#[ignore = "about a minute in release mode; run explicitly"]
fn a_larger_corpus_contains_collisions() {
    for (name, seed, sizes) in [("one dimension", 0x5eed_0101, &[1][..]), ("several dimensions", 0x5eed_0102, &[2, 3][..])] {
        let tally = run(seed, 100_000, sizes);
        print_summary(name, &tally);
        assert!(tally.exempt > 0, "{name}: the corpus should contain a collision");
        assert_clean(&tally);
        assert_eq!(
            tally.collisions_shape_symmetric,
            tally.exempt + tally.false_agreement.len(),
            "{name}: every collision lies on two graphs with a symmetric shape"
        );
    }
}
