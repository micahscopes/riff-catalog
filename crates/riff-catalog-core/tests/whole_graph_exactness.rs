//! The report of where the whole-graph addresses are exact.
//!
//! The whole-graph digest of a dimension refines colours over every edge, in
//! both directions, and hashes the bag of final colours and of edges written
//! with colours. When the final colouring gives every node a colour of its own
//! (`GraphHashes::graph_discrete`), equal digests mean isomorphic graphs. When
//! the colouring of the bare shape does (`GraphHashes::shape_discrete`), so
//! does every dimension, the mixed-pairs mask is clear, and every facet
//! address is exact (`GraphHashes::facet_exact`). Nothing reported is hashed.
//!
//! These tests pin what is reported on the minimal collisions, on the
//! containment shapes the recipes declare, and on random graphs.

use std::collections::BTreeSet;

use riff_catalog_core::*;
use riff_catalog_exact as exact;

fn graph_key() -> GraphKey {
    GraphKey::new(EntityKey::new("t.g", "o", "g").unwrap(), "g").unwrap()
}

fn key(i: usize) -> NodeKey {
    NodeKey::entity(EntityKey::new("t.node", "o", format!("n{i}")).unwrap())
}

fn policy(keys: Keys) -> HashPolicy {
    HashPolicy::new("whole/1", keys).unwrap()
}

fn hash(graph: &Graph, keys: Keys) -> GraphHashes {
    let request = DigestRequest::all_dimensions(graph.graph_key.clone(), policy(keys));
    digest_graph(&request, graph).unwrap().hashes
}

/// `n` nodes that agree in every fact.
fn plain(n: usize) -> Graph {
    let mut graph = Graph::new(graph_key());
    for i in 0..n {
        graph.add_node(key(i), "node").unwrap();
    }
    graph
}

fn child(graph: &mut Graph, parent: usize, label: &str, ordinal: u32, to: usize) {
    graph.add_child(&key(parent), label, ordinal, &key(to)).unwrap();
}

fn edge(graph: &mut Graph, from: usize, role: EdgeRole, to: usize) {
    graph.add_edge(&key(from), "e", &key(to), role).unwrap();
}

/// Every non-empty set of dimensions.
fn all_facets(keys: Keys) -> Vec<Facet> {
    let id = policy(keys).policy_id();
    (1u8..32)
        .map(|mask| {
            let dimensions = Dimension::ALL.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, d)| *d);
            Facet::new(id, dimensions).unwrap()
        })
        .collect()
}

/// The address at a facet, with whether it is exact, taking the joint pass
/// where the address needs it.
fn address_and_exactness(graph: &Graph, hashes: &GraphHashes, facet: &Facet, keys: Keys) -> (Digest, bool) {
    if hashes.needs_joint(facet) {
        let pass = joint_pass(&policy(keys), graph, &facet.dimensions).unwrap();
        (FacetAddress::joint(facet.clone(), pass.digest).address_digest(), pass.discrete)
    } else {
        (hashes.facet_address(facet).unwrap().address_digest(), hashes.facet_exact(facet))
    }
}

fn assert_no_facet_exact(hashes: &GraphHashes, what: &str) {
    for facet in all_facets(Keys::Free) {
        assert!(!hashes.facet_exact(&facet), "{what}: facet {:?} reported exact", facet.dimensions);
    }
}

fn assert_every_facet_exact(hashes: &GraphHashes, keys: Keys, what: &str) {
    for facet in all_facets(keys) {
        assert!(hashes.facet_exact(&facet), "{what}: facet {:?} not reported exact", facet.dimensions);
    }
}

/// The graph for the exact canonicaliser: one label per node, edges as given.
fn exact_graph(n: usize, edges: &[(usize, String, usize)]) -> exact::Graph {
    let mut edges: Vec<exact::Edge> =
        edges.iter().map(|(from, role, to)| exact::Edge { from: *from, to: *to, role: role.clone() }).collect();
    edges.sort();
    exact::Graph { labels: vec!["node".to_string(); n], edges }
}

fn canonical(graph: &exact::Graph) -> exact::Graph {
    match exact::canonicalize(graph, exact::Budget::default()) {
        exact::Outcome::Exact { canonical, .. } => canonical,
        other => panic!("the exact crate gave no canonical form: {other:?}"),
    }
}

/// Whether two graphs that agree in every fact are isomorphic: the exact
/// canonicaliser on the skeleton, for the edges given as `(from, role, to)`.
fn isomorphic(n: usize, left: &[(usize, String, usize)], right: &[(usize, String, usize)]) -> bool {
    canonical(&exact_graph(n, left)) == canonical(&exact_graph(n, right))
}

fn skeleton(graph: &Graph) -> Vec<(usize, String, usize)> {
    let index = |k: &NodeKey| graph.nodes.keys().position(|other| other == k).unwrap();
    let mut out: Vec<(usize, String, usize)> = graph
        .children
        .iter()
        .map(|c| (index(&c.parent), format!("child:{}:{}", c.label.as_str(), c.ordinal), index(&c.child)))
        .collect();
    out.extend(
        graph.edges.iter().map(|e| (index(&e.source), format!("{}:{}", e.role.as_str(), e.label.as_str()), index(&e.target))),
    );
    out
}

fn assert_collide_at_every_facet(a: &Graph, b: &Graph, what: &str) {
    let (ha, hb) = (hash(a, Keys::Free), hash(b, Keys::Free));
    for facet in all_facets(Keys::Free) {
        let (address_a, _) = address_and_exactness(a, &ha, &facet, Keys::Free);
        let (address_b, _) = address_and_exactness(b, &hb, &facet, Keys::Free);
        assert_eq!(address_a, address_b, "{what}: facet {:?} should collide", facet.dimensions);
    }
}

// (a) The minimal collisions without a cycle of child or dependency links.

/// Two nodes that each have a flat edge to themselves, against two nodes with
/// flat edges to each other. The addresses are equal at every facet, the
/// graphs differ, no component is residual, and the bits say so.
#[test]
fn flat_edges_that_close_a_loop_are_flagged() {
    let mut self_loops = plain(2);
    edge(&mut self_loops, 0, EdgeRole::Data, 0);
    edge(&mut self_loops, 1, EdgeRole::Data, 1);
    let mut two_cycle = plain(2);
    edge(&mut two_cycle, 0, EdgeRole::Data, 1);
    edge(&mut two_cycle, 1, EdgeRole::Data, 0);

    assert_collide_at_every_facet(&self_loops, &two_cycle, "flat edges");
    assert!(!isomorphic(2, &skeleton(&self_loops), &skeleton(&two_cycle)), "the graphs differ");
    for graph in [&self_loops, &two_cycle] {
        let hashes = hash(graph, Keys::Free);
        assert!(hashes.residual_components().next().is_none(), "no component is residual");
        assert!(!hashes.shape_discrete);
        assert!(hashes.graph_discrete.is_empty());
        assert_no_facet_exact(&hashes, "flat edges");
    }
}

/// Two look-alike parents with two children each: the children's ordinals
/// match in one graph (`apart`) and cross in the other (`crossed`).
#[test]
fn shared_children_under_look_alike_roots_are_flagged() {
    let mut apart = plain(4);
    child(&mut apart, 0, "c", 0, 2);
    child(&mut apart, 0, "c", 1, 2);
    child(&mut apart, 1, "c", 0, 3);
    child(&mut apart, 1, "c", 1, 3);
    let mut crossed = plain(4);
    child(&mut crossed, 0, "c", 0, 2);
    child(&mut crossed, 0, "c", 1, 3);
    child(&mut crossed, 1, "c", 0, 3);
    child(&mut crossed, 1, "c", 1, 2);

    assert_collide_at_every_facet(&apart, &crossed, "child links");
    assert!(!isomorphic(4, &skeleton(&apart), &skeleton(&crossed)), "the graphs differ");
    for graph in [&apart, &crossed] {
        let hashes = hash(graph, Keys::Free);
        assert!(hashes.residual_components().next().is_none(), "every component is one node");
        assert!(!hashes.shape_discrete);
        assert!(hashes.graph_discrete.is_empty());
        assert_no_facet_exact(&hashes, "child links");
    }
}

// (b) One root, no directed cycle, unordered groups with references.

/// A root with two unordered groups `a` and `b` of four alike leaves each, and
/// reference edges from the a leaves to the b leaves: one 8-cycle when
/// directions are ignored, or two 4-cycles. Every a leaf has two outgoing
/// references and one incoming child link, every b leaf two incoming
/// references and one incoming child link, so refinement stops at once and the
/// two graphs collide at every facet although they are not isomorphic. One
/// root is not enough once a group is unordered.
fn grouped(references: &[(usize, usize)]) -> Graph {
    let mut graph = plain(9);
    for leaf in 1..=4 {
        child(&mut graph, 0, "a", 0, leaf);
        child(&mut graph, 0, "b", 0, leaf + 4);
    }
    for &(a, b) in references {
        edge(&mut graph, a, EdgeRole::Reference, 4 + b);
    }
    graph
}

#[test]
fn unordered_groups_with_references_under_one_root_are_flagged() {
    // a leaves are 1..=4, b leaves are 5..=8; (a, b) means leaf a to leaf 4 + b.
    let eight_cycle = grouped(&[(1, 1), (1, 2), (2, 2), (2, 3), (3, 3), (3, 4), (4, 4), (4, 1)]);
    let two_four_cycles = grouped(&[(1, 1), (1, 2), (2, 1), (2, 2), (3, 3), (3, 4), (4, 3), (4, 4)]);

    assert_collide_at_every_facet(&eight_cycle, &two_four_cycles, "unordered groups");
    assert!(!isomorphic(9, &skeleton(&eight_cycle), &skeleton(&two_four_cycles)), "the graphs differ");
    for graph in [&eight_cycle, &two_four_cycles] {
        let hashes = hash(graph, Keys::Free);
        assert!(hashes.residual_components().next().is_none(), "no cycle of child or dependency links");
        assert!(!hashes.shape_discrete);
        assert_no_facet_exact(&hashes, "unordered groups");
    }
}

// (c) Rigid containment.

/// A function in the manner of a lowered syntax tree: one root, ordered
/// children, identical-looking subtrees, and `binds` edges (reference role)
/// from each use to its binder. No fact tells any two nodes apart, and the
/// shape colouring is discrete all the same.
fn hull_like(binds: [(usize, usize); 3]) -> Graph {
    // 0: fn; statements 1, 2, 3 at ordinals 0, 1, 2, each `let` with a `var`
    // (4, 5, 6) at ordinal 0 and a `use` (7, 8, 9) at ordinal 1.
    let mut graph = plain(10);
    for statement in 1..=3 {
        child(&mut graph, 0, "stmt", statement as u32 - 1, statement);
        child(&mut graph, statement, "var", 0, statement + 3);
        child(&mut graph, statement, "use", 1, statement + 6);
    }
    for (user, binder) in binds {
        graph.add_edge(&key(user), "binds", &key(binder), EdgeRole::Reference).unwrap();
    }
    graph
}

#[test]
fn ordered_trees_with_binds_edges_have_a_discrete_shape() {
    for binds in [[(7, 4), (8, 4), (9, 5)], [(7, 4), (8, 5), (9, 6)], [(7, 6), (8, 6), (9, 6)]] {
        let hashes = hash(&hull_like(binds), Keys::Free);
        assert!(hashes.shape_discrete, "{binds:?}");
        assert_eq!(hashes.mixed_pairs, 0);
        assert_eq!(hashes.graph_discrete, Dimension::ALL.into_iter().collect::<BTreeSet<_>>());
        assert_every_facet_exact(&hashes, Keys::Free, "hull-like");
    }
}

/// The `binds` edges are part of the whole-graph address, although they take
/// no part in the per-node digests: two rigid trees that differ only in which
/// binder a use points at have different addresses at every facet.
#[test]
fn binds_edges_move_the_address_of_a_rigid_tree() {
    let (a, b) = (hull_like([(7, 4), (8, 5), (9, 6)]), hull_like([(7, 5), (8, 4), (9, 6)]));
    let (ha, hb) = (hash(&a, Keys::Free), hash(&b, Keys::Free));
    for facet in all_facets(Keys::Free) {
        assert_ne!(ha.facet_address(&facet).unwrap().address_digest(), hb.facet_address(&facet).unwrap().address_digest());
    }
}

/// Lemma B of the design report: one node without an incoming child link,
/// every node reachable from it by child links, and no node with two
/// outgoing child links under one (label, ordinal) give a discrete shape
/// whatever other edges the graph has. Shared children and child cycles below
/// the root are allowed.
fn rigid(rng: &mut Rng) -> Graph {
    containment(rng, true, true)
}

/// Random containment with the premises of Lemma B switched on or off:
/// `distinct_ordinals` gives every child link of a parent an ordinal of its
/// own, `single_root` hangs every node under an earlier one.
fn containment(rng: &mut Rng, distinct_ordinals: bool, single_root: bool) -> Graph {
    let n = 1 + rng.below(9);
    let mut graph = plain(n);
    let mut next_ordinal = vec![0u32; n];
    let mut link = |graph: &mut Graph, parent: usize, label: &'static str, to: usize| {
        let ordinal = next_ordinal[parent];
        if distinct_ordinals {
            next_ordinal[parent] += 1;
        }
        child(graph, parent, label, ordinal, to);
    };
    for node in 1..n {
        if !single_root && rng.chance(30) {
            continue;
        }
        let parent = rng.below(node);
        let label = ["c", "d"][rng.below(2)];
        link(&mut graph, parent, label, node);
    }
    for _ in 0..rng.below(4) {
        // A second parent, or a child link back up the tree: never into the root.
        if n > 1 {
            link(&mut graph, rng.below(n), "s", 1 + rng.below(n - 1));
        }
    }
    for _ in 0..rng.below(5) {
        let role = [EdgeRole::Data, EdgeRole::Reference, EdgeRole::Dependency, EdgeRole::Call][rng.below(4)];
        edge(&mut graph, rng.below(n), role, rng.below(n));
    }
    graph
}

#[test]
fn rigid_containment_gives_a_discrete_shape_whatever_else_the_graph_has() {
    let mut rng = Rng(0xb0b0_0001);
    let mut with_sharing = 0;
    for _ in 0..4000 {
        let graph = rigid(&mut rng);
        let hashes = hash(&graph, Keys::Free);
        assert!(hashes.shape_discrete, "{graph:#?}");
        assert_eq!(hashes.mixed_pairs, 0);
        assert_eq!(hashes.graph_discrete.len(), Dimension::ALL.len());
        with_sharing += usize::from(graph.children.len() >= graph.nodes.len());
    }
    assert!(with_sharing > 400, "the corpus should contain shared children and child cycles: {with_sharing}");
}

/// The premises matter: with every child link at one ordinal (unordered
/// children), or with several roots, some graphs of the same generator have a
/// shape that is not discrete.
#[test]
fn dropping_a_premise_of_rigid_containment_gives_symmetric_shapes() {
    for (distinct_ordinals, single_root) in [(false, true), (true, false)] {
        let mut rng = Rng(0xb0b0_0004);
        let symmetric = (0..2000)
            .filter(|_| !hash(&containment(&mut rng, distinct_ordinals, single_root), Keys::Free).shape_discrete)
            .count();
        println!("distinct ordinals {distinct_ordinals}, single root {single_root}: {symmetric} of 2000 not discrete");
        assert!(symmetric > 100, "distinct ordinals {distinct_ordinals}, single root {single_root}: {symmetric}");
    }
}

// Distinct facts make a dimension discrete, not the shape.

/// The bare shape ignores facts. Two nodes that differ only in their names
/// have a symmetric skeleton, so the shape is not discrete; at names the
/// colouring is, so a facet of names alone is exact, and the others are not.
#[test]
fn distinct_facts_make_their_dimension_discrete_but_not_the_shape() {
    let mut graph = plain(2);
    graph.add_field(&key(0), Dimension::Names, "name", "x").unwrap();
    graph.add_field(&key(1), Dimension::Names, "name", "y").unwrap();
    let hashes = hash(&graph, Keys::Free);

    assert!(!hashes.shape_discrete);
    assert_eq!(hashes.graph_discrete, BTreeSet::from([Dimension::Names]));
    let id = policy(Keys::Free).policy_id();
    let facet = |dimensions: &[Dimension]| Facet::new(id, dimensions.iter().copied()).unwrap();
    assert!(hashes.facet_exact(&facet(&[Dimension::Names])));
    assert!(!hashes.facet_exact(&facet(&[Dimension::Structure])));
    assert!(!hashes.facet_exact(&facet(&[Dimension::Types])));
    // Names with another dimension that does not tell the nodes apart: the
    // pair is not flagged, the address combines, and combining is not claimed.
    assert!(!hashes.needs_joint(&facet(&[Dimension::Names, Dimension::Types])));
    assert!(!hashes.facet_exact(&facet(&[Dimension::Names, Dimension::Types])));
}

/// A root with two children under one label and ordinal, with the given names
/// and types.
fn two_children(names: [&str; 2], types: [&str; 2]) -> Graph {
    let mut graph = plain(3);
    child(&mut graph, 0, "arg", 0, 1);
    child(&mut graph, 0, "arg", 0, 2);
    for i in 0..2 {
        graph.add_field(&key(i + 1), Dimension::Names, "n", names[i]).unwrap();
        graph.add_field(&key(i + 1), Dimension::Types, "t", types[i]).unwrap();
    }
    graph
}

/// Three children under one label and ordinal. Names, types and constants all
/// vary among them, so every pair of those is flagged; the first two agree in
/// names and in types and differ only in a constant, so the joint graph of
/// names and types keeps a twin pair while the joint graph of all five
/// dimensions does not.
fn three_children() -> Graph {
    let mut graph = plain(4);
    for i in 1..=3 {
        child(&mut graph, 0, "arg", 0, i);
        graph.add_field(&key(i), Dimension::Names, "n", if i == 3 { "mul" } else { "add" }).unwrap();
        graph.add_field(&key(i), Dimension::Types, "t", if i == 3 { "u16" } else { "u8" }).unwrap();
    }
    graph.add_field(&key(1), Dimension::Constants, "c", 1u64).unwrap();
    graph.add_field(&key(2), Dimension::Constants, "c", 2u64).unwrap();
    graph
}

/// Two children under the same label and ordinal, told apart by names and by
/// types: the pair of dimensions is flagged, so the address is the joint
/// digest, and it is exact when the joint graph is discrete. The hashes alone
/// do not know that.
#[test]
fn a_facet_that_needs_the_joint_pass_is_exact_when_the_joint_colouring_is_discrete() {
    let id = policy(Keys::Free).policy_id();
    let facet = Facet::new(id, [Dimension::Names, Dimension::Types]).unwrap();

    let distinct = two_children(["add", "mul"], ["u8", "u16"]);
    let hashes = hash(&distinct, Keys::Free);
    assert!(hashes.needs_joint(&facet));
    assert!(!hashes.shape_discrete);
    assert!(!hashes.facet_exact(&facet), "the hashes alone cannot know the joint colouring");
    let passes = joint_passes(&policy(Keys::Free), &distinct, &hashes).unwrap();
    let joint_key = dimensions_key(&facet.dimensions);
    assert!(passes[&joint_key].discrete);
    let discrete: BTreeSet<String> = passes.iter().filter(|(_, pass)| pass.discrete).map(|(k, _)| k.clone()).collect();
    assert!(hashes.facet_exact_with_joint(&facet, &discrete));
    assert_eq!(passes[&joint_key].digest, joint_digest(&policy(Keys::Free), &distinct, &facet.dimensions).unwrap());
    assert_eq!(
        joint_digests(&policy(Keys::Free), &distinct, &hashes).unwrap()[&joint_key],
        passes[&joint_key].digest,
        "joint_digests and joint_passes agree"
    );

    // The two children agree in names and in types: they are twins, the
    // names and types dimensions do not vary inside the class, nothing is
    // flagged, and nothing is claimed.
    let twins = two_children(["add", "add"], ["u8", "u8"]);
    let hashes = hash(&twins, Keys::Free);
    assert!(!hashes.needs_joint(&facet));
    assert!(!hashes.facet_exact(&facet));

    // Flagged, but the joint graph keeps a twin pair: the children agree in
    // names and in types in one pair of the three, so the joint colouring has
    // two nodes of one colour.
    let three = three_children();
    let hashes = hash(&three, Keys::Free);
    let passes = joint_passes(&policy(Keys::Free), &three, &hashes).unwrap();
    let names_types = &passes[&joint_key];
    assert!(!names_types.discrete, "nodes 1 and 2 agree in names and types");
    let discrete: BTreeSet<String> = passes.iter().filter(|(_, pass)| pass.discrete).map(|(k, _)| k.clone()).collect();
    assert!(!hashes.facet_exact_with_joint(&facet, &discrete));
}

// The address and its bit in one call.

/// Graphs of every kind in this file: no symmetry, a symmetric skeleton, a
/// dimension that is discrete on its own, flagged pairs with a discrete joint
/// graph and with a twin pair, the minimal collisions and the unordered groups.
fn fixtures() -> Vec<(&'static str, Graph)> {
    let mut self_loops = plain(2);
    edge(&mut self_loops, 0, EdgeRole::Data, 0);
    edge(&mut self_loops, 1, EdgeRole::Data, 1);
    let mut crossed = plain(4);
    child(&mut crossed, 0, "c", 0, 2);
    child(&mut crossed, 0, "c", 1, 3);
    child(&mut crossed, 1, "c", 0, 3);
    child(&mut crossed, 1, "c", 1, 2);
    let mut named = plain(2);
    named.add_field(&key(0), Dimension::Names, "name", "x").unwrap();
    named.add_field(&key(1), Dimension::Names, "name", "y").unwrap();
    vec![
        ("empty", plain(0)),
        ("one node", plain(1)),
        ("self loops", self_loops),
        ("crossed children", crossed),
        ("rigid tree", hull_like([(7, 4), (8, 5), (9, 6)])),
        ("unordered groups", grouped(&[(1, 1), (1, 2), (2, 2), (2, 3), (3, 3), (3, 4), (4, 4), (4, 1)])),
        ("names only", named),
        ("two children, joint discrete", two_children(["add", "mul"], ["u8", "u16"])),
        ("two children, twins", two_children(["add", "add"], ["u8", "u8"])),
        ("three children, joint twins", three_children()),
    ]
}

/// The new entry points give the address of the existing ones and the bit of
/// the existing decision, at every facet of every fixture under both keys
/// modes: through `facet_exact` where the facet combines, and through the joint
/// pass where it does not.
#[test]
fn the_address_with_exactness_follows_the_existing_decision() {
    let mut counts = [[0usize; 2]; 2]; // [needs the joint pass][exact]
    for keys in [Keys::Free, Keys::Bound] {
        let pol = policy(keys);
        for (what, graph) in fixtures() {
            let hashes = hash(&graph, keys);
            for facet in all_facets(keys) {
                let (digest, exact) = address_and_exactness(&graph, &hashes, &facet, keys);
                let from_hashes = facet_address_with_exactness(&pol, &graph, &hashes, &facet).unwrap();
                let one_call = graph_address_with_exactness(&pol, &graph, &facet).unwrap();
                let why = format!("{what}, {keys:?}, facet {:?}", facet.dimensions);

                assert_eq!(from_hashes.address.address_digest(), digest, "{why}");
                assert_eq!(from_hashes.exact, exact, "{why}");
                assert_eq!(one_call, from_hashes, "{why}");
                assert_eq!(graph_address(&pol, &graph, &facet).unwrap(), digest, "{why}");
                assert_eq!(from_hashes.address, facet_address(&pol, &graph, &hashes, &facet).unwrap(), "{why}");
                counts[usize::from(hashes.needs_joint(&facet))][usize::from(exact)] += 1;
            }
        }
    }
    println!("combined inexact/exact: {:?}, joint inexact/exact: {:?}", counts[0], counts[1]);
    assert!(counts.iter().flatten().all(|&count| count > 0), "every kind of case occurs: {counts:?}");
}

/// A facet that needs the joint pass, with a discrete joint graph: the bit is
/// true, where `facet_exact` of the hashes alone says false.
#[test]
fn the_bit_of_a_joint_facet_with_a_discrete_joint_graph_is_true() {
    let pol = policy(Keys::Free);
    let graph = two_children(["add", "mul"], ["u8", "u16"]);
    let facet = Facet::new(pol.policy_id(), [Dimension::Names, Dimension::Types]).unwrap();
    let hashes = hash(&graph, Keys::Free);
    assert!(hashes.needs_joint(&facet));
    assert!(!hashes.facet_exact(&facet));

    let address = graph_address_with_exactness(&pol, &graph, &facet).unwrap();
    assert!(address.exact);
    assert!(matches!(address.address.value, AddressValue::Joint(_)));
    // The full facet needs the joint pass too, and its joint graph is discrete.
    let full = Facet::full(pol.policy_id());
    assert!(hashes.needs_joint(&full) && !hashes.facet_exact(&full));
    assert!(graph_address_with_exactness(&pol, &graph, &full).unwrap().exact);
}

/// Inexact cases: a symmetric skeleton at every facet, and a joint facet whose
/// joint graph keeps a twin pair, next to a joint facet of the same graph that
/// is exact.
#[test]
fn the_bit_is_false_where_the_colouring_leaves_a_symmetry() {
    let pol = policy(Keys::Free);
    let id = pol.policy_id();

    let mut self_loops = plain(2);
    edge(&mut self_loops, 0, EdgeRole::Data, 0);
    edge(&mut self_loops, 1, EdgeRole::Data, 1);
    for facet in all_facets(Keys::Free) {
        assert!(!graph_address_with_exactness(&pol, &self_loops, &facet).unwrap().exact, "{:?}", facet.dimensions);
    }

    let three = three_children();
    let names_types = Facet::new(id, [Dimension::Names, Dimension::Types]).unwrap();
    let hashes = hash(&three, Keys::Free);
    assert!(hashes.needs_joint(&names_types));
    let address = graph_address_with_exactness(&pol, &three, &names_types).unwrap();
    assert!(matches!(address.address.value, AddressValue::Joint(_)));
    assert!(!address.exact, "nodes 1 and 2 agree in names and types");
    assert!(graph_address_with_exactness(&pol, &three, &Facet::full(id)).unwrap().exact);

    // A facet of another policy is refused, as by `graph_address`.
    let other = Facet::new(policy(Keys::Bound).policy_id(), [Dimension::Names]).unwrap();
    assert!(graph_address_with_exactness(&pol, &three, &other).is_err());
}

// Bound keys: every colouring is discrete.

/// Under bound keys node keys make every colour distinct, so every bit is
/// set and every facet is exact, whatever the symmetry of the skeleton. Under
/// free keys the same graphs are not.
#[test]
fn under_bound_keys_everything_is_exact() {
    let mut loops = plain(2);
    edge(&mut loops, 0, EdgeRole::Data, 0);
    edge(&mut loops, 1, EdgeRole::Data, 1);
    let mut crossed = plain(4);
    child(&mut crossed, 0, "c", 0, 2);
    child(&mut crossed, 0, "c", 1, 3);
    child(&mut crossed, 1, "c", 0, 3);
    child(&mut crossed, 1, "c", 1, 2);
    let mut ring = plain(5);
    for i in 0..5 {
        edge(&mut ring, i, EdgeRole::Dependency, (i + 1) % 5);
    }
    let groups = grouped(&[(1, 1), (1, 2), (2, 2), (2, 3), (3, 3), (3, 4), (4, 4), (4, 1)]);
    for graph in [&loops, &crossed, &ring, &groups] {
        let bound = hash(graph, Keys::Bound);
        assert!(bound.shape_discrete);
        assert_eq!(bound.mixed_pairs, 0);
        assert_eq!(bound.graph_discrete, Dimension::ALL.into_iter().collect::<BTreeSet<_>>());
        assert_every_facet_exact(&bound, Keys::Bound, "bound keys");

        let free = hash(graph, Keys::Free);
        assert!(!free.shape_discrete);
        assert_no_facet_exact(&free, "free keys, symmetric skeleton");
    }

    let mut rng = Rng(0xb0b0_0002);
    for _ in 0..500 {
        let graph = any_graph(&mut rng);
        let bound = hash(&graph, Keys::Bound);
        assert!(bound.shape_discrete);
        assert_every_facet_exact(&bound, Keys::Bound, "random graph, bound keys");
    }
}

// Lemma D on random graphs.

/// Random graphs with several roots, unordered groups and flat edges.
fn any_graph(rng: &mut Rng) -> Graph {
    let n = 1 + rng.below(7);
    let mut graph = plain(n);
    for node in 0..n {
        for (dimension, name, values) in [
            (Dimension::Names, "n", ["x", "y"]),
            (Dimension::Types, "t", ["t0", "t1"]),
        ] {
            if rng.chance(50) {
                graph.add_field(&key(node), dimension, name, values[rng.below(2)]).unwrap();
            }
        }
    }
    for node in 1..n {
        if !rng.chance(15) {
            child(&mut graph, rng.below(node), "c", rng.below(2) as u32, node);
        }
    }
    for _ in 0..rng.below(4) {
        let role = if rng.chance(20) { EdgeRole::Dependency } else { EdgeRole::Data };
        edge(&mut graph, rng.below(n), role, rng.below(n));
    }
    graph
}

/// A discrete shape makes every dimension discrete and clears the mask; and
/// a facet reported exact is a facet whose address needs no more than the
/// reported bits. Also counts how often each bit is set on random graphs.
#[test]
fn a_discrete_shape_makes_every_dimension_discrete() {
    let mut rng = Rng(0xb0b0_0003);
    let (mut shape, mut some_dimension, total) = (0, 0, 3000);
    for _ in 0..total {
        let graph = any_graph(&mut rng);
        let hashes = hash(&graph, Keys::Free);
        if hashes.shape_discrete {
            shape += 1;
            assert_eq!(hashes.mixed_pairs, 0, "{graph:#?}");
            assert_eq!(hashes.graph_discrete.len(), Dimension::ALL.len(), "{graph:#?}");
            assert_every_facet_exact(&hashes, Keys::Free, "discrete shape");
        }
        // A dimension that is discrete tells every pair of nodes apart, so
        // two discrete dimensions flag their pair on every symmetric class.
        if !hashes.shape_discrete && !hashes.graph_discrete.is_empty() {
            some_dimension += 1;
            let discrete: Vec<Dimension> = hashes.graph_discrete.iter().copied().collect();
            for (i, &a) in discrete.iter().enumerate() {
                for &b in &discrete[i + 1..] {
                    assert_ne!(hashes.mixed_pairs & pair_bit(a, b), 0, "{graph:#?}");
                }
            }
        }
    }
    println!("random graphs: {shape} of {total} with a discrete shape, {some_dimension} with a discrete dimension but not a discrete shape");
    assert!(shape > 0 && some_dimension > 0);
}

// The report is not hashed.

#[test]
fn the_bits_are_omitted_when_unset_and_read_back_as_unset() {
    let rigid = hash(&hull_like([(7, 4), (8, 5), (9, 6)]), Keys::Free);
    let symmetric = hash(&plain(2), Keys::Free);

    let json = serde_json::to_value(&rigid).unwrap();
    assert_eq!(json["shape_discrete"], true);
    assert_eq!(json["graph_discrete"].as_array().unwrap().len(), Dimension::ALL.len());
    assert_eq!(serde_json::from_value::<GraphHashes>(json).unwrap(), rigid);

    let json = serde_json::to_value(&symmetric).unwrap();
    assert!(!json.as_object().unwrap().contains_key("shape_discrete"), "omitted when false");
    assert!(!json.as_object().unwrap().contains_key("graph_discrete"), "omitted when empty");
    assert_eq!(serde_json::from_value::<GraphHashes>(json).unwrap(), symmetric);

    // A record written before the bits existed promises nothing.
    let mut old = serde_json::to_value(&rigid).unwrap();
    old.as_object_mut().unwrap().remove("shape_discrete");
    old.as_object_mut().unwrap().remove("graph_discrete");
    let read: GraphHashes = serde_json::from_value(old).unwrap();
    assert!(!read.shape_discrete && read.graph_discrete.is_empty());
    assert_no_facet_exact(&read, "a record without the bits");
}

/// A facet of another policy, or with a dimension the request did not compute,
/// is not claimed exact, whatever the bits say. (The golden digests and the Lean
/// vectors pin that no digest moved.)
#[test]
fn facets_of_another_policy_or_an_uncomputed_dimension_are_not_claimed() {
    let graph = hull_like([(7, 4), (8, 5), (9, 6)]);
    let request = DigestRequest::new(graph.graph_key.clone(), policy(Keys::Free), [Dimension::Names, Dimension::Types])
        .unwrap();
    let hashes = digest_graph(&request, &graph).unwrap().hashes;
    assert!(hashes.shape_discrete);
    let id = policy(Keys::Free).policy_id();
    assert!(hashes.facet_exact(&Facet::new(id, [Dimension::Names]).unwrap()));
    assert!(hashes.facet_exact(&Facet::new(id, [Dimension::Names, Dimension::Types]).unwrap()));
    assert!(!hashes.facet_exact(&Facet::new(id, [Dimension::Structure]).unwrap()), "structure was not computed");
    assert!(!hashes.facet_exact(&Facet::new(id, [Dimension::Names, Dimension::Constants]).unwrap()));
    let other = policy(Keys::Bound).policy_id();
    assert!(!hashes.facet_exact(&Facet::new(other, [Dimension::Names]).unwrap()), "another policy");
    assert_eq!(hashes.graph_discrete, BTreeSet::from([Dimension::Names, Dimension::Types]));
}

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
