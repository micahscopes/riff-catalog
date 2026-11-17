//! The report of where colour refinement is exact.
//!
//! Colour refinement (1-WL) never separates graphs that are the same, but it
//! can fail to separate graphs that differ. The hashing result reports, per
//! component and per dimension, whether that can happen: a component is
//! `residual` when two of its members share a final colour, and `tainted` when
//! it is residual or reaches a residual component. Nothing in the report is
//! hashed. These tests pin what is reported, and that the report agrees
//! between `node_digests` and `digest_graph`.

use std::collections::BTreeSet;

use riff_catalog_core::*;
use riff_catalog_exact as exact;

const NAMES_ONLY: [Dimension; 1] = [Dimension::Names];

fn key(name: &str) -> NodeKey {
    NodeKey::entity(EntityKey::new("t.node", "o", name).unwrap())
}

fn graph_key() -> GraphKey {
    GraphKey::new(EntityKey::new("t.g", "o", "g").unwrap(), "g").unwrap()
}

fn request(keys: Keys, dimensions: &[Dimension]) -> DigestRequest {
    let policy = HashPolicy::new("exactness/1", keys).unwrap();
    DigestRequest::new(graph_key(), policy, dimensions.iter().copied()).unwrap()
}

fn hash(graph: &Graph, keys: Keys) -> GraphHashes {
    digest_graph(&request(keys, &Dimension::ALL), graph).unwrap().hashes
}

/// `n` nodes `n0`, `n1`, ... that agree in every fact.
fn plain(n: usize) -> Graph {
    let mut graph = Graph::new(graph_key());
    for i in 0..n {
        graph.add_node(key(&format!("n{i}")), "node").unwrap();
    }
    graph
}

fn n(i: usize) -> NodeKey {
    key(&format!("n{i}"))
}

fn depends(graph: &mut Graph, from: usize, to: usize) {
    graph.add_edge(&n(from), "e", &n(to), EdgeRole::Dependency).unwrap();
}

/// An undirected graph as Dependency edges in both directions: one component
/// when the graph is connected.
fn symmetric(size: usize, pairs: &[(usize, usize)]) -> Graph {
    let mut graph = plain(size);
    for &(a, b) in pairs {
        depends(&mut graph, a, b);
        depends(&mut graph, b, a);
    }
    graph
}

/// A directed ring of `size` identical nodes.
fn ring(size: usize) -> Graph {
    let mut graph = plain(size);
    for i in 0..size {
        depends(&mut graph, i, (i + 1) % size);
    }
    graph
}

/// The pair `riff_catalog_exact` uses for refinement's limit: a prism and the
/// complete bipartite graph on 3 + 3 vertices. Both are 3-regular on 6
/// vertices, so colour refinement gives every vertex the same colour in both.
const PRISM: [(usize, usize); 9] = [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3), (0, 3), (1, 4), (2, 5)];
const BIPARTITE: [(usize, usize); 9] = [(0, 3), (0, 4), (0, 5), (1, 3), (1, 4), (1, 5), (2, 3), (2, 4), (2, 5)];

/// The graph as the exact canonicaliser takes it: one label, one role.
fn exact_graph(size: usize, edges: &[(usize, usize)]) -> exact::Graph {
    let mut edges: Vec<exact::Edge> =
        edges.iter().map(|&(from, to)| exact::Edge { from, to, role: "e".to_string() }).collect();
    edges.sort();
    exact::Graph { labels: vec!["n".to_string(); size], edges }
}

fn canonical(graph: &exact::Graph) -> exact::Graph {
    match exact::canonicalize(graph, exact::Budget::default()) {
        exact::Outcome::Exact { canonical, .. } => canonical,
        other => panic!("the exact crate gave no canonical form: {other:?}"),
    }
}

fn both_directions(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    pairs.iter().flat_map(|&(a, b)| [(a, b), (b, a)]).collect()
}

fn all_dimensions() -> BTreeSet<Dimension> {
    Dimension::ALL.into_iter().collect()
}

fn assert_exact_everywhere(hashes: &GraphHashes, what: &str) {
    assert!(hashes.residual_components().next().is_none(), "{what}: a residual component");
    for component in &hashes.components {
        assert!(component.residual.is_empty(), "{what}: residual {:?}", component.residual);
        assert!(component.tainted.is_empty(), "{what}: tainted {:?}", component.tainted);
    }
    for node in hashes.nodes.keys() {
        for dimension in Dimension::ALL {
            assert!(hashes.is_exact(node, dimension), "{what}: {node:?} at {dimension:?}");
        }
    }
}

// (a) The classic pair.

/// Colour refinement cannot separate a prism from the complete bipartite graph
/// on 3 + 3 vertices. Built as one component each with identical facts and
/// identical edge role, label and ordinal, the two get equal component digests
/// at every dimension, which is the documented incompleteness. Both are
/// reported residual and tainted at every dimension, and the exact crate
/// separates them.
#[test]
fn a_prism_and_a_bipartite_graph_collide_and_both_are_reported() {
    let prism = hash(&symmetric(6, &PRISM), Keys::Free);
    let bipartite = hash(&symmetric(6, &BIPARTITE), Keys::Free);

    for hashes in [&prism, &bipartite] {
        assert_eq!(hashes.components.len(), 1, "one strongly connected component");
        assert_eq!(hashes.components[0].members.len(), 6);
    }
    for dimension in Dimension::ALL {
        assert_eq!(
            prism.components[0].digests.get(dimension),
            bipartite.components[0].digests.get(dimension),
            "equal component digests at {dimension:?}"
        );
    }
    assert_eq!(prism.graph, bipartite.graph, "and so equal whole-graph digests");

    for hashes in [&prism, &bipartite] {
        assert_eq!(hashes.residual_components().count(), 1);
        assert_eq!(hashes.components[0].residual, all_dimensions());
        assert_eq!(hashes.components[0].tainted, all_dimensions());
        for node in hashes.nodes.keys() {
            for dimension in Dimension::ALL {
                assert!(!hashes.is_exact(node, dimension), "{node:?} at {dimension:?}");
            }
        }
    }

    let (prism_exact, bipartite_exact) = (exact_graph(6, &both_directions(&PRISM)), exact_graph(6, &both_directions(&BIPARTITE)));
    assert_ne!(canonical(&prism_exact), canonical(&bipartite_exact), "the exact crate separates them");
}

// (b) A discrete cycle.

fn distinct_ring(size: usize, distinct_in: &[Dimension]) -> Graph {
    let mut graph = Graph::new(graph_key());
    for i in 0..size {
        let kind = if distinct_in.contains(&Dimension::Structure) { format!("k{i}") } else { "k".to_string() };
        graph.add_node(n(i), kind).unwrap();
        for dimension in distinct_in.iter().filter(|d| **d != Dimension::Structure) {
            graph.add_field(&n(i), *dimension, "f", i as u64).unwrap();
        }
    }
    for i in 0..size {
        depends(&mut graph, i, (i + 1) % size);
    }
    graph
}

/// A directed cycle whose nodes differ in every dimension ends with a colour
/// per node at every dimension: not residual, not tainted.
#[test]
fn a_cycle_of_distinct_nodes_is_discrete() {
    let hashes = hash(&distinct_ring(5, &Dimension::ALL), Keys::Free);
    assert_eq!(hashes.components.len(), 1);
    assert_eq!(hashes.components[0].members.len(), 5);
    assert_exact_everywhere(&hashes, "distinct cycle");
    let colours: BTreeSet<_> = hashes.components[0]
        .member_colors
        .values()
        .map(|digests| *digests.get(Dimension::Names).unwrap())
        .collect();
    assert_eq!(colours.len(), 5, "a colour per member");
}

/// The report is per dimension: a cycle that differs only in its names is
/// discrete at Names and residual at the dimensions where its nodes agree.
#[test]
fn the_report_is_per_dimension() {
    let hashes = hash(&distinct_ring(5, &NAMES_ONLY), Keys::Free);
    let expected: BTreeSet<Dimension> = all_dimensions().into_iter().filter(|d| *d != Dimension::Names).collect();
    assert_eq!(hashes.components[0].residual, expected);
    assert_eq!(hashes.components[0].tainted, expected);
    for node in hashes.nodes.keys() {
        assert!(hashes.is_exact(node, Dimension::Names));
        for dimension in &expected {
            assert!(!hashes.is_exact(node, *dimension), "{dimension:?}");
        }
    }
}

/// A component of one member is discrete, whatever links it has to itself.
#[test]
fn a_single_member_is_never_residual() {
    let mut graph = plain(1);
    depends(&mut graph, 0, 0);
    assert_exact_everywhere(&hash(&graph, Keys::Free), "self-loop");
}

// (c) A false alarm.

/// A directed ring of identical nodes is reported residual, because all its
/// members share one colour. That is a false alarm: refinement is exact for
/// it, and nothing collides. A strongly connected graph in which every node has
/// one outgoing and one incoming link is the ring of that length, so equal
/// digests do mean equal rings. The exact crate canonicalises the ring, a
/// relabelled copy has the same digest and canonical form, and rings of
/// different length, or two shorter rings, get different digests.
#[test]
fn a_ring_of_identical_nodes_is_a_false_alarm() {
    let hashes = hash(&ring(6), Keys::Free);
    assert_eq!(hashes.components.len(), 1);
    assert_eq!(hashes.components[0].residual, all_dimensions());
    assert_eq!(hashes.components[0].tainted, all_dimensions());
    assert!(!hashes.is_exact(&n(0), Dimension::Structure));

    // The same ring under other keys and in another insertion order.
    let mut relabelled = Graph::new(graph_key());
    for i in (0..6).rev() {
        relabelled.add_node(key(&format!("r{}", (i + 2) % 6)), "node").unwrap();
    }
    for i in (0..6).rev() {
        let (from, to) = (key(&format!("r{}", (i + 2) % 6)), key(&format!("r{}", (i + 3) % 6)));
        relabelled.add_edge(&from, "e", &to, EdgeRole::Dependency).unwrap();
    }
    assert_eq!(hash(&relabelled, Keys::Free).graph, hashes.graph);

    let edges: Vec<(usize, usize)> = (0..6).map(|i| (i, (i + 1) % 6)).collect();
    let rotated: Vec<(usize, usize)> = (0..6).map(|i| ((i + 2) % 6, (i + 3) % 6)).collect();
    assert_eq!(canonical(&exact_graph(6, &edges)), canonical(&exact_graph(6, &rotated)));

    assert_ne!(hash(&ring(5), Keys::Free).graph, hashes.graph, "a shorter ring");
    let mut two_rings = plain(6);
    for (from, to) in [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3)] {
        depends(&mut two_rings, from, to);
    }
    let two = hash(&two_rings, Keys::Free);
    assert_eq!(two.components.len(), 2);
    assert_ne!(two.graph, hashes.graph, "two rings of three");
}

/// Node keys are part of every colour under bound keys, so every component is
/// discrete there, the ring included.
#[test]
fn bound_keys_make_every_component_exact() {
    assert_exact_everywhere(&hash(&ring(6), Keys::Bound), "bound ring");
    assert_exact_everywhere(&hash(&symmetric(6, &PRISM), Keys::Bound), "bound prism");
}

// (d) Acyclic graphs.

/// With no cycle every component is one node, so nothing is residual or
/// tainted, including identical siblings, shared children and flat edges
/// between identical nodes.
#[test]
fn acyclic_graphs_are_never_residual() {
    // Identical siblings as a set (one ordinal) and as a sequence.
    let mut siblings = plain(5);
    for (child, ordinal) in [(1, 0), (2, 0), (3, 1), (4, 1)] {
        siblings.add_child(&n(0), "c", ordinal, &n(child)).unwrap();
    }
    // A child shared by two identical parents, one level down.
    let mut shared = plain(5);
    for (parent, child) in [(0, 1), (0, 2), (1, 3), (2, 3), (3, 4)] {
        shared.add_child(&n(parent), "c", 0, &n(child)).unwrap();
    }
    // Dependency links forming a diamond, and flat edges between identical nodes.
    let mut diamond = plain(6);
    for (from, to) in [(0, 1), (0, 2), (1, 3), (2, 3)] {
        depends(&mut diamond, from, to);
    }
    diamond.add_edge(&n(4), "e", &n(5), EdgeRole::Data).unwrap();
    diamond.add_edge(&n(5), "e", &n(4), EdgeRole::Data).unwrap();
    diamond.add_edge(&n(4), "e", &n(4), EdgeRole::Control).unwrap();

    for (name, graph) in [("siblings", &siblings), ("shared child", &shared), ("diamond and flat edges", &diamond)] {
        for keys in [Keys::Free, Keys::Bound] {
            let hashes = hash(graph, keys);
            assert_eq!(hashes.components.len(), graph.nodes.len(), "{name}: one component per node");
            assert_exact_everywhere(&hashes, name);
        }
    }
}

// (e) Taint propagation.

/// `r1` and `r2` depend on each other and both on `below`, and differ only in
/// their names, so that component is residual at every dimension but Names.
/// (A member that alone reaches something outside its component starts with a
/// colour of its own, so the two members must share what they reach.) `mid`
/// depends on the component and `top` has `mid` as a child: two levels above
/// it. `below` is reached by the component, and `side` reaches only `leaf`.
fn tainted_world() -> Graph {
    let mut graph = Graph::new(graph_key());
    for name in ["r1", "r2", "mid", "top", "below", "side", "leaf"] {
        graph.add_node(key(name), "node").unwrap();
    }
    graph.add_field(&key("r1"), Dimension::Names, "name", "a").unwrap();
    graph.add_field(&key("r2"), Dimension::Names, "name", "b").unwrap();
    let dependency = |graph: &mut Graph, from: &str, to: &str| {
        graph.add_edge(&key(from), "e", &key(to), EdgeRole::Dependency).unwrap();
    };
    dependency(&mut graph, "r1", "r2");
    dependency(&mut graph, "r2", "r1");
    dependency(&mut graph, "r1", "below");
    dependency(&mut graph, "r2", "below");
    dependency(&mut graph, "mid", "r1");
    graph.add_child(&key("top"), "c", 0, &key("mid")).unwrap();
    dependency(&mut graph, "side", "leaf");
    graph
}

#[test]
fn taint_reaches_every_component_above_a_residual_one() {
    let hashes = hash(&tainted_world(), Keys::Free);
    let affected: BTreeSet<Dimension> = all_dimensions().into_iter().filter(|d| *d != Dimension::Names).collect();

    let component = |name: &str| hashes.component_of(&key(name)).unwrap();
    assert_eq!(component("r1").members.len(), 2);
    assert_eq!(component("r1").residual, affected);
    for name in ["r1", "r2", "mid", "top"] {
        assert_eq!(component(name).tainted, affected, "{name}");
    }
    for name in ["mid", "top", "below", "side", "leaf"] {
        assert!(component(name).residual.is_empty(), "{name} is not residual itself");
    }
    for name in ["below", "side", "leaf"] {
        assert!(component(name).tainted.is_empty(), "{name} does not reach the residual component");
    }

    for name in ["r1", "mid", "top"] {
        assert!(hashes.is_exact(&key(name), Dimension::Names), "{name} at Names");
        assert!(!hashes.is_exact(&key(name), Dimension::Structure), "{name} at Structure");
    }
    for name in ["below", "side", "leaf"] {
        for dimension in Dimension::ALL {
            assert!(hashes.is_exact(&key(name), dimension), "{name} at {dimension:?}");
        }
    }
    assert_eq!(hashes.residual_components().count(), 1);
    assert_eq!(hashes.residual_components().next().unwrap().component_index, component("r1").component_index);
}

/// Only the requested dimensions are reported, and a dimension that was not
/// computed, or a node the graph does not have, is never called exact.
#[test]
fn the_report_covers_the_requested_dimensions_only() {
    let graph = tainted_world();
    let requested = [Dimension::Names, Dimension::Structure];
    let hashes = digest_graph(&request(Keys::Free, &requested), &graph).unwrap().hashes;
    let component = hashes.component_of(&key("top")).unwrap();
    assert_eq!(component.tainted, BTreeSet::from([Dimension::Structure]));
    assert!(hashes.is_exact(&key("top"), Dimension::Names));
    assert!(!hashes.is_exact(&key("top"), Dimension::Structure));
    assert!(!hashes.is_exact(&key("top"), Dimension::Constants), "not computed");
    assert!(!hashes.is_exact(&key("missing"), Dimension::Names), "not in the graph");
    assert!(!hashes.components[0].is_exact(Dimension::Constants));
}

/// `node_digests` and `digest_graph` agree on the report and on its helpers.
#[test]
fn node_digests_and_digest_graph_report_the_same() {
    let graphs = [tainted_world(), symmetric(6, &PRISM), ring(4), distinct_ring(3, &Dimension::ALL)];
    for graph in &graphs {
        for keys in [Keys::Free, Keys::Bound] {
            let request = request(keys, &Dimension::ALL);
            let whole = digest_graph(&request, graph).unwrap().hashes;
            let nodes = node_digests(&request, graph).unwrap();
            assert_eq!(nodes.components, whole.components);
            for (left, right) in nodes.components.iter().zip(&whole.components) {
                assert_eq!((&left.residual, &left.tainted), (&right.residual, &right.tainted));
            }
            assert_eq!(
                nodes.residual_components().map(|c| c.component_index).collect::<Vec<_>>(),
                whole.residual_components().map(|c| c.component_index).collect::<Vec<_>>()
            );
            for node in whole.nodes.keys() {
                assert_eq!(
                    nodes.component_of(node).map(|c| c.component_index),
                    whole.component_of(node).map(|c| c.component_index)
                );
                for dimension in Dimension::ALL {
                    assert_eq!(nodes.is_exact(node, dimension), whole.is_exact(node, dimension));
                }
            }
        }
    }
}

/// The report is derived after the fold: the digests of a graph do not depend
/// on which dimensions were requested beside them, and the report of a
/// dimension does not either.
#[test]
fn the_report_of_a_dimension_does_not_depend_on_the_others() {
    let graph = tainted_world();
    let all = hash(&graph, Keys::Free);
    let some = digest_graph(&request(Keys::Free, &[Dimension::Structure, Dimension::Names]), &graph).unwrap().hashes;
    for (left, right) in all.components.iter().zip(&some.components) {
        for dimension in [Dimension::Structure, Dimension::Names] {
            assert_eq!(left.digests.get(dimension), right.digests.get(dimension));
            assert_eq!(left.residual.contains(&dimension), right.residual.contains(&dimension));
            assert_eq!(left.tainted.contains(&dimension), right.tainted.contains(&dimension));
        }
    }
}

// Wire form.

/// An exact component serializes as before, without the new fields; a
/// component with a report keeps it through a round trip; a record written
/// before the fields existed reads as having none.
#[test]
fn the_report_survives_serialization() {
    let hashes = hash(&tainted_world(), Keys::Free);
    for component in &hashes.components {
        let json = serde_json::to_value(component).unwrap();
        let object = json.as_object().unwrap();
        assert_eq!(object.contains_key("residual"), !component.residual.is_empty());
        assert_eq!(object.contains_key("tainted"), !component.tainted.is_empty());
        let back: ComponentHash = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(&back, component);

        let mut old = json;
        old.as_object_mut().unwrap().remove("residual");
        old.as_object_mut().unwrap().remove("tainted");
        let read: ComponentHash = serde_json::from_value(old).unwrap();
        assert!(read.residual.is_empty() && read.tainted.is_empty());
    }
    assert!(hashes.components.iter().any(|c| !c.tainted.is_empty()));
}
