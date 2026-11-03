//! Oracle for the meaning of a node's `tree` digest.
//!
//! Meaning: a node's `tree` digest in a dimension is a function of exactly what
//! the node reaches through child and dependency edges (itself included): the
//! facts of that dimension on those nodes, and the edges among them with their
//! roles, labels and ordinals. Nothing else may enter, in particular edges that
//! arrive from nodes the node does not reach (invariant I3).
//!
//! The oracle computes "reaches" with a plain graph walk, independent of the
//! engine's condensation, and checks on small random graphs, cycles included:
//!
//! - changing one fact changes the digest of every node that reaches the
//!   changed node in that dimension, and of no other node or dimension (bound
//!   and free keys);
//! - adding a node that only points into the graph changes no existing digest
//!   (bound and free keys);
//! - adding an edge changes the digest of every node that reaches its source,
//!   in every dimension, and of no other node (bound and free keys);
//! - under bound keys, where every node is distinguishable: swapping the
//!   ordinals of two siblings, pointing an edge at another member of the same
//!   cycle, and repeating an edge each change the digest of every node that
//!   reaches the edge's source, and of no other node.
//!
//! A node's `local` digest changes exactly with the node's own facts.
//!
//! The whole-graph digests cannot stand in for these checks: they refine over
//! all edges in both directions, so a node digest that failed to reflect what
//! is below it would still move the graph digest.

use std::collections::BTreeSet;

use riff_catalog_core::*;

const DIMS: [Dimension; 3] = [Dimension::Structure, Dimension::Names, Dimension::Constants];
const KEYS: [Keys; 2] = [Keys::Bound, Keys::Free];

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

#[derive(Clone, Debug)]
struct Spec {
    kinds: Vec<&'static str>,
    names: Vec<&'static str>,
    values: Vec<u64>,
    /// (parent, ordinal, child) under label `c`; always parent < child, so the
    /// children form a forest.
    children: Vec<(usize, u32, usize)>,
    /// Dependency edges under label `d`; cycles and self loops allowed.
    deps: Vec<(usize, usize)>,
    /// Data edges under label `f`: in the whole-graph digest only.
    flats: Vec<(usize, usize)>,
}

fn random_spec(rng: &mut Rng) -> Spec {
    let n = 2 + rng.below(6);
    let mut spec = Spec {
        kinds: (0..n).map(|_| ["a", "b"][rng.below(2)]).collect(),
        names: (0..n).map(|_| ["x", "y", "z"][rng.below(3)]).collect(),
        values: (0..n).map(|_| rng.below(3) as u64).collect(),
        children: Vec::new(),
        deps: Vec::new(),
        flats: Vec::new(),
    };
    for child in 1..n {
        if !rng.chance(20) {
            spec.children.push((rng.below(child), rng.below(2) as u32, child));
        }
    }
    for _ in 0..rng.below(4) {
        spec.deps.push((rng.below(n), rng.below(n)));
    }
    for _ in 0..rng.below(3) {
        spec.flats.push((rng.below(n), rng.below(n)));
    }
    spec
}

fn key(i: usize) -> NodeKey {
    NodeKey::entity(EntityKey::new("agg.node", "o", format!("n{i}")).unwrap())
}

fn build(spec: &Spec) -> Graph {
    let mut g = Graph::new(GraphKey::new(EntityKey::new("agg.graph", "o", "g").unwrap(), "g").unwrap());
    for i in 0..spec.kinds.len() {
        g.add_node(key(i), spec.kinds[i]).unwrap();
        g.add_field(&key(i), Dimension::Names, "name", spec.names[i]).unwrap();
        g.add_field(&key(i), Dimension::Constants, "value", spec.values[i]).unwrap();
    }
    for &(p, o, c) in &spec.children {
        g.add_child(&key(p), "c", o, &key(c)).unwrap();
    }
    for &(s, t) in &spec.deps {
        g.add_edge(&key(s), "d", &key(t), EdgeRole::Dependency).unwrap();
    }
    for &(s, t) in &spec.flats {
        g.add_edge(&key(s), "f", &key(t), EdgeRole::Data).unwrap();
    }
    g
}

fn hash_graph(g: &Graph, keys: Keys) -> GraphHashes {
    let policy = HashPolicy::new("agg/1", keys).unwrap();
    let request = DigestRequest::new(g.graph_key.clone(), policy, DIMS).unwrap();
    digest_graph(&request, g).unwrap().hashes
}

fn hash(spec: &Spec, keys: Keys) -> GraphHashes {
    hash_graph(&build(spec), keys)
}

/// For each node, the nodes it reaches through child and dependency edges,
/// itself included. A plain walk; nothing is shared with the engine.
fn reach(spec: &Spec) -> Vec<BTreeSet<usize>> {
    let n = spec.kinds.len();
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(p, _, c) in &spec.children {
        next[p].push(c);
    }
    for &(s, t) in &spec.deps {
        next[s].push(t);
    }
    (0..n)
        .map(|start| {
            let mut seen = BTreeSet::from([start]);
            let mut stack = vec![start];
            while let Some(i) = stack.pop() {
                for &j in &next[i] {
                    if seen.insert(j) {
                        stack.push(j);
                    }
                }
            }
            seen
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
enum Change {
    Kind,
    Name,
    Value,
}

/// Change one fact of node `x`, returning the dimension it lives in.
fn mutate(spec: &Spec, x: usize, change: Change) -> (Spec, Dimension) {
    let mut out = spec.clone();
    match change {
        Change::Kind => {
            out.kinds[x] = if spec.kinds[x] == "a" { "b" } else { "a" };
            (out, Dimension::Structure)
        }
        Change::Name => {
            out.names[x] = if spec.names[x] == "x" { "y" } else { "x" };
            (out, Dimension::Names)
        }
        Change::Value => {
            out.values[x] = spec.values[x] + 1;
            (out, Dimension::Constants)
        }
    }
}

fn node_of(hashes: &GraphHashes, i: usize) -> &NodeHashes {
    &hashes.nodes[&key(i)]
}

fn differs(a: &NodeHashes, b: &NodeHashes, which: fn(&NodeHashes) -> &DimensionDigests, d: Dimension) -> bool {
    which(a).get(d) != which(b).get(d)
}

fn tree(n: &NodeHashes) -> &DimensionDigests {
    &n.tree
}

fn local(n: &NodeHashes) -> &DimensionDigests {
    &n.local
}

/// Check that, in every dimension, the `tree` digest of node `i` differs
/// between the two hashes exactly when `changed(i)` says so, and that no
/// `local` digest differs.
fn expect_tree_changes(
    what: &str,
    case: usize,
    spec: &Spec,
    before: &GraphHashes,
    after: &GraphHashes,
    changed: impl Fn(usize) -> bool,
) {
    for i in 0..spec.kinds.len() {
        let (a, b) = (node_of(before, i), node_of(after, i));
        for d in DIMS {
            assert_eq!(
                differs(a, b, tree, d),
                changed(i),
                "case {case}: tree digest of n{i} in {} after {what}\n{spec:#?}",
                d.as_str()
            );
            assert!(!differs(a, b, local, d), "case {case}: local digest of n{i} in {} after {what}", d.as_str());
        }
    }
}

const CASES: usize = 1500;

#[test]
fn a_changed_fact_changes_the_digest_of_exactly_the_nodes_that_reach_it() {
    for keys in KEYS {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let mut checked = 0;
        for case in 0..CASES {
            let spec = random_spec(&mut rng);
            let x = rng.below(spec.kinds.len());
            let change = [Change::Kind, Change::Name, Change::Value][rng.below(3)];
            let (after, dim) = mutate(&spec, x, change);
            let (before_h, after_h) = (hash(&spec, keys), hash(&after, keys));
            let reaches = reach(&spec);
            for (i, reached) in reaches.iter().enumerate() {
                let (a, b) = (node_of(&before_h, i), node_of(&after_h, i));
                for d in DIMS {
                    assert_eq!(
                        differs(a, b, tree, d),
                        d == dim && reached.contains(&x),
                        "case {case} ({keys:?}): tree digest of n{i} in {}, after changing {change:?} of n{x}; \
                         reaches {:?}\n{spec:#?}",
                        d.as_str(),
                        reached
                    );
                    assert_eq!(
                        differs(a, b, local, d),
                        d == dim && i == x,
                        "case {case} ({keys:?}): local digest of n{i} in {}, after changing {change:?} of n{x}\n{spec:#?}",
                        d.as_str()
                    );
                }
                checked += 1;
            }
        }
        assert!(checked > 5000, "the generator produced too few cases: {checked}");
    }
}

#[test]
fn a_node_that_only_points_into_the_graph_changes_no_existing_digest() {
    for keys in KEYS {
        let mut rng = Rng(0xD1B5_4A32_D192_ED03);
        for case in 0..CASES {
            let spec = random_spec(&mut rng);
            let n = spec.kinds.len();
            let mut grown = spec.clone();
            grown.kinds.push("a");
            grown.names.push("x");
            grown.values.push(0);
            // The new node is index `n`: nothing in the old graph reaches it.
            for _ in 0..1 + rng.below(3) {
                let target = rng.below(n);
                if rng.chance(50) {
                    grown.deps.push((n, target));
                } else {
                    grown.flats.push((n, target));
                }
            }
            let (before_h, after_h) = (hash(&spec, keys), hash(&grown, keys));
            for i in 0..n {
                let (a, b) = (node_of(&before_h, i), node_of(&after_h, i));
                for d in DIMS {
                    assert!(
                        !differs(a, b, tree, d),
                        "case {case} ({keys:?}): tree of n{i} in {}\n{grown:#?}",
                        d.as_str()
                    );
                    assert!(
                        !differs(a, b, local, d),
                        "case {case} ({keys:?}): local of n{i} in {}\n{grown:#?}",
                        d.as_str()
                    );
                }
            }
        }
    }
}

#[test]
fn a_new_dependency_edge_changes_the_digest_of_exactly_the_nodes_that_reach_its_source() {
    for keys in KEYS {
        let mut rng = Rng(0xA076_1D64_78BD_642F);
        for case in 0..CASES {
            let spec = random_spec(&mut rng);
            let n = spec.kinds.len();
            let (s, t) = (rng.below(n), rng.below(n));
            let reaches = reach(&spec);
            // Label `d2` is not used by any existing edge, so the edge is new.
            let mut grown = build(&spec);
            grown.add_edge(&key(s), "d2", &key(t), EdgeRole::Dependency).unwrap();
            let (before_h, after_h) = (hash(&spec, keys), hash_graph(&grown, keys));
            expect_tree_changes(&format!("adding n{s} -d2-> n{t} ({keys:?})"), case, &spec, &before_h, &after_h, |i| {
                reaches[i].contains(&s)
            });
        }
    }
}

#[test]
fn swapping_the_ordinals_of_two_siblings_changes_the_digest_of_exactly_the_nodes_that_reach_the_parent() {
    let mut rng = Rng(0xE703_7ED1_A0B4_28DB);
    let mut exercised = 0;
    for case in 0..3 * CASES {
        let spec = random_spec(&mut rng);
        // Two children of one parent whose ordinals differ.
        let pair = spec.children.iter().enumerate().find_map(|(i, &(p, o, _))| {
            spec.children.iter().enumerate().find(|&(j, &(q, o2, _))| j > i && q == p && o2 != o).map(|(j, _)| (i, j))
        });
        let Some((i, j)) = pair else { continue };
        let mut swapped = spec.clone();
        let (oi, oj) = (spec.children[i].1, spec.children[j].1);
        swapped.children[i].1 = oj;
        swapped.children[j].1 = oi;
        let parent = spec.children[i].0;
        let reaches = reach(&spec);
        let (before_h, after_h) = (hash(&spec, Keys::Bound), hash(&swapped, Keys::Bound));
        expect_tree_changes(
            &format!("swapping the ordinals of two children of n{parent}"),
            case,
            &spec,
            &before_h,
            &after_h,
            |m| reaches[m].contains(&parent),
        );
        exercised += 1;
    }
    assert!(exercised > 200, "too few graphs had two siblings with different ordinals: {exercised}");
}

#[test]
fn pointing_an_edge_at_another_member_of_the_same_cycle_changes_the_digest_of_exactly_the_nodes_that_reach_its_source()
{
    let mut rng = Rng(0x8EBC_6AF0_9C88_C6E3);
    let mut exercised = 0;
    for case in 0..6 * CASES {
        let spec = random_spec(&mut rng);
        let reaches = reach(&spec);
        let mutual = |a: usize, b: usize| reaches[a].contains(&b) && reaches[b].contains(&a);
        // A dependency edge s -> t where s is outside t's cycle, and a second
        // member u of that cycle.
        let pick = spec.deps.iter().enumerate().find_map(|(k, &(s, t))| {
            if reaches[t].contains(&s) {
                return None;
            }
            (0..spec.kinds.len()).find(|&u| u != t && mutual(t, u)).map(|u| (k, s, u))
        });
        let Some((k, s, u)) = pick else { continue };
        let mut moved = spec.clone();
        moved.deps[k].1 = u;
        let (before_h, after_h) = (hash(&spec, Keys::Bound), hash(&moved, Keys::Bound));
        expect_tree_changes(
            &format!("pointing dependency edge {k} (from n{s}) at n{u}, in the same cycle"),
            case,
            &spec,
            &before_h,
            &after_h,
            |m| reaches[m].contains(&s),
        );
        exercised += 1;
    }
    assert!(exercised > 100, "too few graphs had a cycle to move an edge within: {exercised}");
}

#[test]
fn a_repeated_dependency_edge_changes_the_digest_of_exactly_the_nodes_that_reach_its_source() {
    let mut rng = Rng(0xF1BB_CDCB_BF58_476D);
    let mut exercised = 0;
    for case in 0..CASES {
        let spec = random_spec(&mut rng);
        let Some(&(s, t)) = spec.deps.first() else { continue };
        let mut repeated = spec.clone();
        repeated.deps.push((s, t));
        let reaches = reach(&spec);
        let (before_h, after_h) = (hash(&spec, Keys::Bound), hash(&repeated, Keys::Bound));
        expect_tree_changes(&format!("repeating n{s} -d-> n{t}"), case, &spec, &before_h, &after_h, |m| {
            reaches[m].contains(&s)
        });
        exercised += 1;
    }
    assert!(exercised > 500, "too few graphs had a dependency edge to repeat: {exercised}");
}

#[test]
fn the_oracle_itself_sees_what_a_walk_sees() {
    // A chain 0 -> 1 -> 2 by children, and a dependency 2 -> 0 closing a cycle.
    let spec = Spec {
        kinds: vec!["a", "a", "a", "a"],
        names: vec!["x"; 4],
        values: vec![0; 4],
        children: vec![(0, 0, 1), (1, 0, 2)],
        deps: vec![(2, 0)],
        flats: vec![],
    };
    let reaches = reach(&spec);
    assert_eq!(reaches[0], BTreeSet::from([0, 1, 2]));
    assert_eq!(reaches[2], BTreeSet::from([0, 1, 2]));
    assert_eq!(reaches[3], BTreeSet::from([3]));
}

/// One child or dependency link of a spec, as (role, label, ordinal, source,
/// target).
fn links(spec: &Spec) -> Vec<(&'static str, &'static str, u32, usize, usize)> {
    let children = spec.children.iter().map(|&(p, o, c)| ("child", "c", o, p, c));
    let deps = spec.deps.iter().map(|&(s, t)| ("dependency", "d", 0, s, t));
    children.chain(deps).collect()
}

#[test]
fn the_condensation_is_what_a_plain_walk_of_the_links_gives() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let (mut with_cycle, mut with_edges, mut with_parallel, mut with_loop) = (0, 0, 0, 0);
    for case in 0..CASES {
        let spec = random_spec(&mut rng);
        let n = spec.kinds.len();
        let reaches = reach(&spec);
        let together = |i: usize, j: usize| reaches[i].contains(&j) && reaches[j].contains(&i);
        let index_of: std::collections::BTreeMap<NodeKey, usize> = (0..n).map(|i| (key(i), i)).collect();
        let bound = hash(&spec, Keys::Bound);
        let free = hash(&spec, Keys::Free);

        // The condensation does not depend on the key mode.
        assert_eq!(bound.component_edges, free.component_edges, "case {case}: edges differ between key modes");

        for h in [&bound, &free] {
            // The components are the classes of mutual reachability, and every
            // node is in exactly one of them.
            assert_eq!(h.components.iter().map(|c| c.members.len()).sum::<usize>(), n, "case {case}");
            for (ci, component) in h.components.iter().enumerate() {
                assert_eq!(component.component_index as usize, ci, "case {case}: component position");
                let members: BTreeSet<usize> = component.members.iter().map(|m| index_of[m]).collect();
                for &i in &members {
                    let class: BTreeSet<usize> = (0..n).filter(|&j| together(i, j)).collect();
                    assert_eq!(members, class, "case {case}: component {ci} against mutual reachability\n{spec:#?}");
                }
            }
            // Each node knows its component, and the lookup agrees.
            for i in 0..n {
                let node = &h.nodes[&key(i)];
                let component = &h.components[node.component_index as usize];
                assert!(component.members.contains(&key(i)), "case {case}: n{i} is not in its component");
                assert_eq!(node.component.as_ref(), Some(&component.digests), "case {case}: n{i} component digests");
                assert_eq!(h.component_of(&key(i)), Some(component), "case {case}: component_of n{i}");
            }
            assert_eq!(h.component_of(&key(n)), None, "case {case}: a key outside the graph");

            // The edges are exactly the links whose ends are in different
            // components, each going to a lower index, in the documented order.
            // (Keys are `n0` to `n7`, so key order is index order.)
            let component = |i: usize| h.nodes[&key(i)].component_index;
            let mut expected: Vec<_> = links(&spec)
                .into_iter()
                .filter(|&(_, _, _, s, t)| !together(s, t))
                .map(|(role, label, ordinal, s, t)| (component(s), component(t), s, t, role, label, ordinal))
                .collect();
            expected.sort();
            let actual: Vec<_> = h
                .component_edges
                .iter()
                .map(|e| {
                    (
                        e.from,
                        e.to,
                        index_of[&e.source],
                        index_of[&e.target],
                        e.role.as_str(),
                        e.label.as_str(),
                        e.ordinal,
                    )
                })
                .collect();
            assert_eq!(actual, expected, "case {case}: component edges\n{spec:#?}");
            assert!(h.component_edges.iter().all(|e| e.to < e.from), "case {case}: an edge to a higher index");
        }

        with_cycle += bound.components.iter().any(|c| c.members.len() > 1) as usize;
        with_edges += !bound.component_edges.is_empty() as usize;
        with_parallel +=
            bound.component_edges.windows(2).any(|w| (w[0].from, w[0].to) == (w[1].from, w[1].to)) as usize;
        with_loop += spec.deps.iter().any(|&(s, t)| s == t) as usize;
    }
    assert!(with_cycle > 200, "too few graphs with a cycle: {with_cycle}");
    assert!(with_edges > 1000, "too few graphs with an edge between components: {with_edges}");
    assert!(with_parallel > 100, "too few graphs with two edges between the same components: {with_parallel}");
    assert!(with_loop > 50, "too few graphs with a self loop: {with_loop}");
}

#[test]
fn the_order_links_were_added_in_changes_nothing_the_engine_returns() {
    let mut rng = Rng(0x94D0_49BB_1331_11EB);
    for case in 0..CASES {
        let spec = random_spec(&mut rng);
        let mut reversed = spec.clone();
        reversed.children.reverse();
        reversed.deps.reverse();
        reversed.flats.reverse();
        for keys in KEYS {
            assert_eq!(hash(&spec, keys), hash(&reversed, keys), "case {case} ({keys:?})\n{spec:#?}");
        }
    }
}
