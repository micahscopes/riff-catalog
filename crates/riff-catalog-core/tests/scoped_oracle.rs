//! Oracle for the meaning of the scoped digest (`scoped_digests`).
//!
//! Meaning, from the design report on binding-aware per-node digests (section 1).
//! The open fragment `F(v)` of a node `v` is its subtree (nodes with their
//! facts at one dimension, child links with their slots), the references with
//! both ends in the subtree, and the references with the source in the subtree
//! and the target outside, where the targets are anonymous and only which of
//! these references share a target is kept. `F(v)` and `F(v')` are equivalent
//! when a bijection of the subtrees maps one onto the other, preserving facts,
//! parent and slot, mapping the internal references onto each other, and
//! mapping the outgoing references onto each other under some bijection of
//! the outside targets. The digest of `v` is equal to that of `v'` exactly
//! when the fragments are equivalent, except where the flag is set.
//!
//! The oracle decides equivalence by brute force: it enumerates every
//! bijection of the subtrees that preserves facts and slots (every permutation
//! inside every repeated slot) and compares the references under each. It
//! shares no code with the fold: no positions, no sorting by digest, no
//! hashing. The assertions, over all pairs of nodes of random small forests
//! and mutations of them, at two dimensions:
//!
//! 1. Equivalent fragments have equal digests, flagged or not (Theorem 1).
//! 2. Equal digests with a clear flag on one side imply equivalent fragments
//!    (Theorem 2). A violation here means the definition or a proof is wrong.
//! 3. Equal digests have equal flags. 3b. The flag is exactly the twin condition
//!    of section 4.3 of the design report: a node below the node has a sibling in
//!    its slot with the same digest, and a reference crossing its subtree has its
//!    source in the subtree of the node.
//! 4. Renaming the keys and shuffling the order of nodes, child links and
//!    edges changes no digest and no flag.
//! 5. After one edit, every node whose digest changed is the edited node, an
//!    ancestor of it, or an ancestor of the source of an edited reference.
//! 6. The digest of the whole graph agrees with the exact canonicaliser of
//!    `riff_catalog_exact`: equal for isomorphic forests; where the flag is
//!    clear, equal only for isomorphic forests; a collision of non-isomorphic
//!    forests is flagged on both. The brute-force oracle is checked against
//!    the canonicaliser on the same pairs.
//! 7. On a corpus of stored graphs whose recipe has no unordered group: every
//!    graph is a forest, no flag is set, and the digest of the whole graph
//!    splits the corpus into the same classes as the digest `digest_graph`
//!    gives (`graph.full`) at every dimension, both being exact there. This
//!    runs in `assertion_7_a_stored_corpus` when the environment variable
//!    `SCOPED_ORACLE_CORPUS` names a directory of `*.json` files, each holding
//!    one `Graph` as serde writes it, and does nothing when it is unset.
//!
//! Beyond the report: the same assertions 1 to 3 hold for the available nodes
//! of graphs that are not forests (`available_nodes_of_graphs_that_are_not_forests`),
//! and the set of unavailable nodes is the set that reaches a node with two
//! parents or a cycle (`availability_matches_reachability`).
//!
//! The generator draws from three shapes: forests of uniformly drawn nodes and
//! references (half of the graphs); a root with a few unordered leaves that
//! refer to ordered siblings, which is where collisions live (a quarter); and
//! unordered twins that have subtrees of their own, nested unordered groups,
//! and references from inside the twins to other twins, to ancestors and to
//! ordered targets (a quarter). Mutations of each graph supply the near
//! misses.
//!
//! A run that passes the assertions proves little if the generator no longer
//! produces the cases they are about. `Coverage` counts them from the specs
//! and the digests (self-loops, repeated references, references to an
//! ancestor, a descendant, another subtree and another tree, classes of
//! equivalent nodes, twins and what they hold and reach, blurred ends at
//! depth), and `COVERAGE_FLOORS` gives a minimum of each per 10,000 graph
//! pairs. The floors are meant for runs of a few thousand pairs or more.
//!
//! The oracle has itself been checked by breaking the fold in seven ways, each
//! of which it catches (`the_oracle_catches_each_deliberate_fault`). The faults
//! exist only in a build with the feature `scoped-mutants` and are switched on
//! one at a time:
//!
//! 1. `FlagNeverSet`: the flag is never set.
//! 2. `NoSharedGroups`: every outgoing reference is a group of its own, so
//!    two references to one outside target look like two references to two.
//! 3. `TwinsUnblurred`: twins do not blur the ends below them. The effect on
//!    the outputs equals that of the first fault (a flag that is never set)
//!    and it breaks a different line.
//! 4. `RoleDropped`: the role of a reference is left out of the records and
//!    the groups.
//! 5. `BlurNotPropagated`: an end is blurred only by a twin that is a child of
//!    the node being folded, so the blur is lost one level above the twin.
//! 6. `TwinOffsetsByOrder`: twins get offsets that follow the order in which
//!    they are visited, instead of one shared offset.
//! 7. `IncomingReferencesLeak`: references that enter the subtree from outside
//!    are added to the groups, so a digest depends on who refers to the node.
//!
//! In a run of 4,000 graph pairs the faults are reported by the assertions
//! 2, 6 and 3b (1 and 3), 2 (2), 2 and 6 (4), 3b (5), 1, 4 and 6 (6) and 1 and
//! 5 (7).
//!
//! To repeat the check:
//! `cargo test --release -p riff-catalog-core --features scoped-mutants --test scoped_oracle -- --ignored --nocapture deliberate`.
//!
//! The default run is seeded and deterministic. The large run is ignored and
//! meant for release mode:
//! `cargo test --release -p riff-catalog-core --test scoped_oracle -- --ignored --nocapture large`.
//! The number of graph pairs and the seed of the large run can be changed with
//! the environment variables `SCOPED_ORACLE_PAIRS` and `SCOPED_ORACLE_SEED`.

use std::collections::{BTreeMap, BTreeSet};

use riff_catalog_core::*;
use riff_catalog_exact as exact;

const DIMS: [Dimension; 2] = [Dimension::Structure, Dimension::Names];
const KINDS: [&str; 2] = ["a", "b"];
const NAMES: [&str; 2] = ["x", "y"];
const LABELS: [&str; 2] = ["p", "q"];
const REF_LABELS: [&str; 2] = ["m", "k"];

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
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

/// A plain description of a graph: easy to mutate, and read by the oracle
/// without going through the catalog.
#[derive(Clone, Debug)]
struct Spec {
    kinds: Vec<&'static str>,
    names: Vec<&'static str>,
    /// (parent, label, ordinal, child)
    children: Vec<(usize, &'static str, u32, usize)>,
    /// (source, role, label, target); `Origin` edges are provenance, not references.
    refs: Vec<(usize, EdgeRole, &'static str, usize)>,
    /// Key text per node; free-mode digests must not depend on it.
    keys: Vec<String>,
}

impl Spec {
    fn n(&self) -> usize {
        self.kinds.len()
    }

    /// The fact of a node at a dimension.
    fn fact(&self, node: usize, dimension: Dimension) -> &'static str {
        match dimension {
            Dimension::Structure => self.kinds[node],
            Dimension::Names => self.names[node],
            _ => unreachable!("the oracle covers two dimensions"),
        }
    }

    fn children_of(&self, node: usize) -> impl Iterator<Item = &(usize, &'static str, u32, usize)> {
        self.children.iter().filter(move |c| c.0 == node)
    }

    fn parent(&self, node: usize) -> Option<usize> {
        self.children.iter().find(|c| c.3 == node).map(|c| c.0)
    }

    /// The nodes reached from `node` by child links, the node first. A visited
    /// set keeps it finite on graphs that are not forests.
    fn subtree(&self, node: usize) -> Vec<usize> {
        let mut seen = vec![false; self.n()];
        let mut out = vec![node];
        seen[node] = true;
        let mut next = 0;
        while next < out.len() {
            let current = out[next];
            next += 1;
            for &(_, _, _, child) in self.children_of(current) {
                if !seen[child] {
                    seen[child] = true;
                    out.push(child);
                }
            }
        }
        out
    }

    /// The node and its ancestors, in a forest.
    fn ancestors_or_self(&self, node: usize) -> Vec<usize> {
        let mut out = vec![node];
        while let Some(parent) = self.parent(*out.last().unwrap()) {
            out.push(parent);
        }
        out
    }

    /// The references: every edge but `Origin`.
    fn references(&self) -> impl Iterator<Item = &(usize, EdgeRole, &'static str, usize)> {
        self.refs.iter().filter(|r| r.1 != EdgeRole::Origin)
    }
}

fn pick<T: Copy>(rng: &mut Rng, items: &[T]) -> T {
    items[rng.below(items.len())]
}

fn random_role(rng: &mut Rng) -> EdgeRole {
    match rng.below(100) {
        0..=9 => EdgeRole::Origin,
        10..=34 => EdgeRole::Dependency,
        _ => EdgeRole::Data,
    }
}

/// A forest of 1 to 8 nodes: two kinds, two names, slots of two labels whose
/// ordinals are distinct (a sequence) or all 0 (a set, with repeated slots), and
/// 0 to 6 references of two roles and two labels between uniformly drawn
/// nodes, so that self-loops, references to ancestors and descendants,
/// references across trees and parallel references all occur. Half of the
/// graphs are of two other shapes: a few unordered twins with references to
/// ordered siblings (`twin_spec`), which is where collisions live, and twins
/// with subtrees of their own, nested unordered groups, and references that
/// run between and out of them (`nested_twin_spec`).
fn random_spec(rng: &mut Rng) -> Spec {
    match rng.below(100) {
        0..=24 => return twin_spec(rng),
        25..=49 => return nested_twin_spec(rng),
        _ => {}
    }
    let n = 1 + rng.below(8);
    // The more alike the facts, the more twins.
    let kind_a = pick(rng, &[50, 80, 100]);
    let name_x = pick(rng, &[50, 80, 100]);
    let mut spec = Spec {
        kinds: (0..n)
            .map(|_| if rng.chance(kind_a) { "a" } else { "b" })
            .collect(),
        names: (0..n)
            .map(|_| if rng.chance(name_x) { "x" } else { "y" })
            .collect(),
        children: Vec::new(),
        refs: Vec::new(),
        keys: (0..n).map(|i| format!("n{i}")).collect(),
    };
    let mut set_slot: BTreeMap<(usize, &str), bool> = BTreeMap::new();
    let mut next_ordinal: BTreeMap<(usize, &str), u32> = BTreeMap::new();
    for child in 1..n {
        if rng.chance(12) {
            continue;
        }
        let parent = rng.below(child);
        let label = pick(rng, &LABELS);
        let set = *set_slot
            .entry((parent, label))
            .or_insert_with(|| rng.chance(50));
        let ordinal = if set {
            0
        } else {
            let next = next_ordinal.entry((parent, label)).or_insert(0);
            *next += 1;
            *next - 1
        };
        spec.children.push((parent, label, ordinal, child));
    }
    for _ in 0..rng.below(7) {
        let role = random_role(rng);
        spec.refs
            .push((rng.below(n), role, pick(rng, &REF_LABELS), rng.below(n)));
    }
    spec
}

/// A root with `k` unordered leaves (twins) and `m` ordered targets, and one or
/// two references from every twin to targets (or, rarely, to another twin).
fn twin_spec(rng: &mut Rng) -> Spec {
    let k = 2 + rng.below(3);
    let m = (2 + rng.below(3)).min(7 - k);
    let n = 1 + k + m;
    let mut spec = Spec {
        kinds: (0..n)
            .map(|i| if i <= k { "a" } else { pick(rng, &KINDS) })
            .collect(),
        names: vec!["x"; n],
        children: Vec::new(),
        refs: Vec::new(),
        keys: (0..n).map(|i| format!("n{i}")).collect(),
    };
    for twin in 1..=k {
        spec.children.push((0, "p", 0, twin));
    }
    for (j, target) in (k + 1..n).enumerate() {
        spec.children.push((0, "q", j as u32, target));
    }
    let label = pick(rng, &REF_LABELS);
    // The same number of references for every twin, to distinct targets: with
    // two each this is the shape of a phi node.
    let arity = 1 + rng.below(2).min(m - 1);
    for twin in 1..=k {
        let mut targets: Vec<usize> = (k + 1..n).collect();
        rng.shuffle(&mut targets);
        for &target in targets.iter().take(arity) {
            let target = if rng.chance(5) {
                1 + rng.below(k)
            } else {
                target
            };
            spec.refs.push((twin, EdgeRole::Data, label, target));
        }
    }
    spec
}

/// A root, sometimes a middle node under it, and under that an unordered slot
/// with two or three look-alike subtrees (twins). Each twin has one or two
/// levels of subtree below its top, sometimes with an unordered group inside it
/// (twins within a twin). Every twin gets the same references: to ordered
/// targets beside the group, to the root and the middle node above it, to nodes
/// inside the twin itself, and to nodes of the other twins. A third of the
/// graphs then have one twin changed (a target, a kind, a name, a reference
/// added or dropped), so that near-twins occur as well.
fn nested_twin_spec(rng: &mut Rng) -> Spec {
    /// A node of the shape of one twin. Node 0 is the top. Nodes of one class
    /// have the same shape and the same references.
    struct Part {
        parent: usize,
        label: &'static str,
        ordinal: u32,
        kind: &'static str,
        name: &'static str,
        class: usize,
    }
    enum Dest {
        Target(usize),
        Above(usize),
        Own(usize),
        Other(usize, usize),
    }
    let twins = 2 + rng.below(2);
    // Nodes per twin, the top included: the whole graph stays small enough for
    // the brute-force oracle.
    let cap = if twins == 2 { 5 } else { 3 };
    let mut tpl = vec![Part {
        parent: 0,
        label: "",
        ordinal: 0,
        kind: pick(rng, &KINDS),
        name: pick(rng, &NAMES),
        class: 0,
    }];
    let mut classes = 1;
    let mut level: Vec<Vec<usize>> = vec![vec![0]];
    for depth in 0..1 + rng.below(2) {
        let mut next: Vec<Vec<usize>> = Vec::new();
        for members in &level {
            // Under every member of a class: nothing (not at the first level),
            // one child, two identical children in one unordered slot, or two
            // children in two ordered slots.
            let mut choice = rng.below(4);
            if depth == 0 && choice == 0 {
                choice = 1 + rng.below(3);
            }
            let label = pick(rng, &LABELS);
            let (kind, name) = (pick(rng, &KINDS), pick(rng, &NAMES));
            let group: Vec<(u32, &'static str, &'static str, usize)> = match choice {
                0 => Vec::new(),
                1 => vec![(0, kind, name, classes)],
                2 => vec![(0, kind, name, classes); 2],
                _ => vec![
                    (0, kind, name, classes),
                    (1, pick(rng, &KINDS), pick(rng, &NAMES), classes + 1),
                ],
            };
            if group.is_empty() || tpl.len() + members.len() * group.len() > cap {
                continue;
            }
            classes += if choice == 3 { 2 } else { 1 };
            let mut by_class: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for &member in members {
                for &(ordinal, kind, name, class) in &group {
                    by_class.entry(class).or_default().push(tpl.len());
                    tpl.push(Part {
                        parent: member,
                        label,
                        ordinal,
                        kind,
                        name,
                        class,
                    });
                }
            }
            next.extend(by_class.into_values());
        }
        level = next;
    }

    let size = tpl.len();
    let mid = usize::from(rng.chance(50));
    let targets = 1 + rng.below(2);
    let first = 1 + mid;
    let node = |copy: usize, i: usize| first + copy * size + i;
    let n = first + twins * size + targets;
    let host = mid; // the middle node, or the root
    let mut spec = Spec {
        kinds: vec!["a"; n],
        names: vec!["x"; n],
        children: Vec::new(),
        refs: Vec::new(),
        keys: (0..n).map(|i| format!("n{i}")).collect(),
    };
    for i in (0..first).chain(first + twins * size..n) {
        spec.kinds[i] = pick(rng, &KINDS);
        spec.names[i] = pick(rng, &NAMES);
    }
    if mid == 1 {
        spec.children.push((0, "q", 0, 1));
    }
    for copy in 0..twins {
        spec.children.push((host, "p", 0, node(copy, 0)));
        for (i, part) in tpl.iter().enumerate() {
            spec.kinds[node(copy, i)] = part.kind;
            spec.names[node(copy, i)] = part.name;
            if i > 0 {
                spec.children.push((
                    node(copy, part.parent),
                    part.label,
                    part.ordinal,
                    node(copy, i),
                ));
            }
        }
    }
    for j in 0..targets {
        spec.children
            .push((host, "q", j as u32, first + twins * size + j));
    }

    // The same references from every twin.
    for _ in 0..1 + rng.below(3) {
        let class = rng.below(classes);
        let dest = match rng.below(20) {
            0..=4 => Dest::Target(rng.below(targets)),
            5..=8 => Dest::Above(rng.below(1 + mid)),
            9..=12 => Dest::Own(rng.below(size)),
            _ => Dest::Other(rng.below(size), 1 + rng.below(twins - 1)),
        };
        let role = match rng.below(20) {
            0 => EdgeRole::Origin,
            1..=6 => EdgeRole::Dependency,
            _ => EdgeRole::Data,
        };
        let label = pick(rng, &REF_LABELS);
        for copy in 0..twins {
            for source in (0..size).filter(|&i| tpl[i].class == class) {
                let target = match dest {
                    Dest::Target(j) => first + twins * size + j,
                    Dest::Above(a) => a * mid,
                    Dest::Own(i) => node(copy, i),
                    Dest::Other(i, delta) => node((copy + delta) % twins, i),
                };
                spec.refs.push((node(copy, source), role, label, target));
            }
        }
    }

    if rng.chance(35) {
        let copy = rng.below(twins);
        let inside = |x: usize| (node(copy, 0)..node(copy, size)).contains(&x);
        match rng.below(5) {
            0 => {
                let mine: Vec<usize> = (0..spec.refs.len())
                    .filter(|&r| inside(spec.refs[r].0))
                    .collect();
                if !mine.is_empty() {
                    let r = mine[rng.below(mine.len())];
                    spec.refs[r].3 = rng.below(n);
                }
            }
            1 => {
                let x = node(copy, rng.below(size));
                spec.kinds[x] = if spec.kinds[x] == "a" { "b" } else { "a" };
            }
            2 => spec.refs.push((
                node(copy, rng.below(size)),
                EdgeRole::Data,
                pick(rng, &REF_LABELS),
                rng.below(n),
            )),
            3 => {
                let mine: Vec<usize> = (0..spec.refs.len())
                    .filter(|&r| inside(spec.refs[r].0))
                    .collect();
                if !mine.is_empty() {
                    spec.refs.remove(mine[rng.below(mine.len())]);
                }
            }
            _ => {
                let x = node(copy, rng.below(size));
                spec.names[x] = if spec.names[x] == "x" { "y" } else { "x" };
            }
        }
    }
    spec
}

/// A second graph that is often close to the first: the interesting pairs.
fn mutate(rng: &mut Rng, spec: &Spec) -> Spec {
    let mut out = spec.clone();
    let n = out.n();
    match rng.below(9) {
        0 => {
            // Re-point one reference.
            if !out.refs.is_empty() {
                let r = rng.below(out.refs.len());
                out.refs[r].3 = rng.below(n);
            }
        }
        1 => {
            // Swap the targets of two references, of different sources when
            // there are some.
            if out.refs.len() >= 2 {
                let i = rng.below(out.refs.len());
                let others: Vec<usize> = (0..out.refs.len())
                    .filter(|&j| out.refs[j].0 != out.refs[i].0)
                    .collect();
                let j = if others.is_empty() || rng.chance(10) {
                    rng.below(out.refs.len())
                } else {
                    others[rng.below(others.len())]
                };
                let target = out.refs[i].3;
                out.refs[i].3 = out.refs[j].3;
                out.refs[j].3 = target;
            }
        }
        2 => {
            // Change one kind.
            let i = rng.below(n);
            out.kinds[i] = if out.kinds[i] == "a" { "b" } else { "a" };
        }
        3 => {
            // Change one name.
            let i = rng.below(n);
            out.names[i] = if out.names[i] == "x" { "y" } else { "x" };
        }
        4 => {
            // Move a subtree under another node that is not inside it.
            let node = rng.below(n);
            let inside = out.subtree(node);
            let outside: Vec<usize> = (0..n).filter(|i| !inside.contains(i)).collect();
            if !outside.is_empty() {
                let parent = outside[rng.below(outside.len())];
                out.children.retain(|c| c.3 != node);
                let ordinal = if rng.chance(50) {
                    0
                } else {
                    50 + rng.below(50) as u32
                };
                out.children
                    .push((parent, pick(rng, &LABELS), ordinal, node));
            }
        }
        5 => {
            // Duplicate a child of an unordered group, and with some chance the
            // references that start at it.
            let group: Vec<_> = out.children.iter().filter(|c| c.2 == 0).copied().collect();
            if !group.is_empty() {
                let (parent, label, _, child) = group[rng.below(group.len())];
                let copy = n;
                out.kinds.push(out.kinds[child]);
                out.names.push(out.names[child]);
                out.keys.push(format!("n{copy}"));
                out.children.push((parent, label, 0, copy));
                if rng.chance(60) {
                    let copied: Vec<_> =
                        out.refs.iter().filter(|r| r.0 == child).copied().collect();
                    for (_, role, label, target) in copied {
                        out.refs.push((copy, role, label, target));
                    }
                }
            }
        }
        6 => {
            // Change the role or the label of one reference.
            if !out.refs.is_empty() {
                let r = rng.below(out.refs.len());
                if rng.chance(50) {
                    out.refs[r].1 = random_role(rng);
                } else {
                    out.refs[r].2 = pick(rng, &REF_LABELS);
                }
            }
        }
        7 => {
            // Change one ordinal (sequence and set).
            if !out.children.is_empty() {
                let c = rng.below(out.children.len());
                out.children[c].2 = if out.children[c].2 == 0 {
                    1 + rng.below(3) as u32
                } else {
                    0
                };
            }
        }
        _ => return random_spec(rng),
    }
    out
}

fn node_key(spec: &Spec, i: usize) -> NodeKey {
    NodeKey::entity(EntityKey::new("t.node", "o", &spec.keys[i]).unwrap())
}

/// The catalog graph of a spec. With a generator the nodes, child links and
/// edges are added in a shuffled order.
fn catalog_graph(spec: &Spec, mut shuffle: Option<&mut Rng>) -> Graph {
    let key = GraphKey::new(EntityKey::new("t.g", "o", "g").unwrap(), "g").unwrap();
    let mut g = Graph::new(key);
    let mut order: Vec<usize> = (0..spec.n()).collect();
    if let Some(rng) = shuffle.as_deref_mut() {
        rng.shuffle(&mut order);
    }
    for &i in &order {
        let k = node_key(spec, i);
        g.add_node(k.clone(), spec.kinds[i]).unwrap();
        g.add_field(&k, Dimension::Names, "name", spec.names[i])
            .unwrap();
    }
    for &(p, label, ordinal, c) in &spec.children {
        g.add_child(&node_key(spec, p), label, ordinal, &node_key(spec, c))
            .unwrap();
    }
    for &(s, role, label, t) in &spec.refs {
        g.add_edge(&node_key(spec, s), label, &node_key(spec, t), role)
            .unwrap();
    }
    if let Some(rng) = shuffle {
        rng.shuffle(&mut g.children);
        rng.shuffle(&mut g.edges);
    }
    g
}

/// The scoped digests of a graph, by node index of its spec.
struct Analysed {
    spec: Spec,
    /// Per node: the digest and flag at each dimension, or `None` where unavailable.
    nodes: Vec<Option<[ScopedDigest; 2]>>,
    whole: Option<[ScopedDigest; 2]>,
}

fn request(g: &Graph) -> DigestRequest {
    let policy = HashPolicy::new("scoped-oracle/1", Keys::Free).unwrap();
    DigestRequest::new(g.graph_key.clone(), policy, DIMS).unwrap()
}

fn both(node: &ScopedNode) -> Option<[ScopedDigest; 2]> {
    Some([node.digest(DIMS[0])?.clone(), node.digest(DIMS[1])?.clone()])
}

fn analyse_graph(spec: Spec, g: &Graph) -> Analysed {
    let result = scoped_digests(&request(g), g).unwrap();
    let nodes = (0..spec.n())
        .map(|i| both(&result.nodes[&node_key(&spec, i)]))
        .collect();
    Analysed {
        spec,
        nodes,
        whole: both(&result.graph),
    }
}

fn analyse(spec: Spec) -> Analysed {
    let g = catalog_graph(&spec, None);
    analyse_graph(spec, &g)
}

// ---------------------------------------------------------------------------
// The brute-force oracle.

/// A step of the search: match two nodes, or match two lists of children of
/// one slot (every way of pairing them).
enum Todo {
    Pair(usize, usize),
    Group(Vec<usize>, Vec<usize>),
}

struct Search<'a> {
    a: &'a Spec,
    b: &'a Spec,
    dimension: Dimension,
    in_a: Vec<bool>,
    in_b: Vec<bool>,
    map: Vec<(usize, usize)>,
}

fn slots(spec: &Spec, node: usize) -> BTreeMap<(&'static str, u32), Vec<usize>> {
    let mut out: BTreeMap<(&'static str, u32), Vec<usize>> = BTreeMap::new();
    for &(_, label, ordinal, child) in spec.children_of(node) {
        out.entry((label, ordinal)).or_default().push(child);
    }
    out
}

impl Search<'_> {
    /// Whether some bijection extends the matches made so far and finishes the
    /// todo list. On false the list is as it was on entry.
    fn solve(&mut self, todo: &mut Vec<Todo>) -> bool {
        let Some(item) = todo.pop() else {
            return self.references_match();
        };
        match item {
            Todo::Pair(x, y) => {
                if self.a.fact(x, self.dimension) != self.b.fact(y, self.dimension) {
                    todo.push(Todo::Pair(x, y));
                    return false;
                }
                let (sa, sb) = (slots(self.a, x), slots(self.b, y));
                let same_shape = sa.len() == sb.len()
                    && sa.iter().all(|(slot, list)| {
                        sb.get(slot).is_some_and(|other| other.len() == list.len())
                    });
                if !same_shape {
                    todo.push(Todo::Pair(x, y));
                    return false;
                }
                self.map.push((x, y));
                let pushed = sa.len();
                for (slot, list) in sa {
                    todo.push(Todo::Group(list, sb[&slot].clone()));
                }
                let found = self.solve(todo);
                if !found {
                    for _ in 0..pushed {
                        todo.pop();
                    }
                    self.map.pop();
                    todo.push(Todo::Pair(x, y));
                }
                found
            }
            Todo::Group(list_a, list_b) => {
                if list_a.is_empty() {
                    let found = self.solve(todo);
                    if !found {
                        todo.push(Todo::Group(list_a, list_b));
                    }
                    return found;
                }
                for j in 0..list_b.len() {
                    let mut rest = list_b.clone();
                    let partner = rest.remove(j);
                    todo.push(Todo::Group(list_a[1..].to_vec(), rest));
                    todo.push(Todo::Pair(list_a[0], partner));
                    if self.solve(todo) {
                        return true;
                    }
                    todo.pop();
                    todo.pop();
                }
                todo.push(Todo::Group(list_a, list_b));
                false
            }
        }
    }

    /// The references, under the bijection of the subtrees that is complete.
    fn references_match(&self) -> bool {
        let mut phi = vec![usize::MAX; self.a.n()];
        for &(x, y) in &self.map {
            phi[x] = y;
        }
        // Internal references, mapped, as a sorted list.
        let mut internal_a: Vec<(usize, &str, &str, usize)> = self
            .a
            .references()
            .filter(|r| self.in_a[r.0] && self.in_a[r.3])
            .map(|r| (phi[r.0], r.1.as_str(), r.2, phi[r.3]))
            .collect();
        let mut internal_b: Vec<(usize, &str, &str, usize)> = self
            .b
            .references()
            .filter(|r| self.in_b[r.0] && self.in_b[r.3])
            .map(|r| (r.0, r.1.as_str(), r.2, r.3))
            .collect();
        internal_a.sort();
        internal_b.sort();
        if internal_a != internal_b {
            return false;
        }
        // Outgoing references: one class per outside target, a class being the
        // sorted list of (mapped source, role, label).
        let classes = |spec: &Spec, inside: &[bool], map: &dyn Fn(usize) -> usize| {
            let mut by_target: BTreeMap<usize, Vec<(usize, &str, &str)>> = BTreeMap::new();
            for r in spec.references().filter(|r| inside[r.0] && !inside[r.3]) {
                by_target
                    .entry(r.3)
                    .or_default()
                    .push((map(r.0), r.1.as_str(), r.2));
            }
            let mut classes: Vec<_> = by_target.into_values().collect();
            for class in &mut classes {
                class.sort();
            }
            classes.sort();
            classes
        };
        classes(self.a, &self.in_a, &|x| phi[x]) == classes(self.b, &self.in_b, &|x| x)
    }
}

/// Whether `F(u)` of `a` and `F(v)` of `b` are equivalent at `dimension`.
fn equivalent(a: &Spec, u: usize, b: &Spec, v: usize, dimension: Dimension) -> bool {
    let (tree_a, tree_b) = (a.subtree(u), b.subtree(v));
    if tree_a.len() != tree_b.len() {
        return false;
    }
    let mut facts_a: Vec<_> = tree_a.iter().map(|&x| a.fact(x, dimension)).collect();
    let mut facts_b: Vec<_> = tree_b.iter().map(|&x| b.fact(x, dimension)).collect();
    facts_a.sort_unstable();
    facts_b.sort_unstable();
    if facts_a != facts_b {
        return false;
    }
    let mark = |n: usize, tree: &[usize]| {
        let mut flags = vec![false; n];
        for &x in tree {
            flags[x] = true;
        }
        flags
    };
    let mut search = Search {
        a,
        b,
        dimension,
        in_a: mark(a.n(), &tree_a),
        in_b: mark(b.n(), &tree_b),
        map: Vec::new(),
    };
    search.solve(&mut vec![Todo::Pair(u, v)])
}

/// The spec with a virtual root over its roots, all in the slot (`root`, 0).
fn with_virtual_root(spec: &Spec) -> (Spec, usize) {
    let mut out = spec.clone();
    let root = out.n();
    out.kinds.push("ROOT");
    out.names.push("ROOT");
    out.keys.push("virtual-root".into());
    let roots: Vec<usize> = (0..root).filter(|&i| spec.parent(i).is_none()).collect();
    for r in roots {
        out.children.push((root, "root", 0, r));
    }
    (out, root)
}

/// `keep_d(G)` as a labelled multigraph for the exact canonicaliser: the facts
/// of the dimension on the nodes, child links with slot, references with role
/// and label.
fn kept(spec: &Spec, dimension: Dimension) -> exact::Graph {
    let labels = (0..spec.n())
        .map(|i| spec.fact(i, dimension).to_string())
        .collect();
    let mut edges: Vec<exact::Edge> = spec
        .children
        .iter()
        .map(|&(p, label, ordinal, c)| exact::Edge {
            from: p,
            to: c,
            role: format!("child:{label}:{ordinal}"),
        })
        .collect();
    edges.extend(spec.references().map(|&(s, role, label, t)| exact::Edge {
        from: s,
        to: t,
        role: format!("ref:{}:{label}", role.as_str()),
    }));
    edges.sort();
    exact::Graph { labels, edges }
}

fn canonical_form(g: &exact::Graph) -> Option<exact::Graph> {
    match exact::canonicalize(g, exact::Budget::default()) {
        exact::Outcome::Exact { canonical, .. } => Some(canonical),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The checks.

#[derive(Default)]
struct Tally {
    graph_pairs: usize,
    /// (node pair, dimension) checks of assertions 1 to 3.
    pairs: usize,
    equivalent: usize,
    equal_digests: usize,
    /// Equal digests of equivalent fragments, with the flag set on both: the
    /// flag is conservative.
    equal_and_equivalent_but_flagged: usize,
    /// Equal digests, fragments not equivalent.
    collisions: usize,
    collisions_flagged_on_both: usize,
    nodes: usize,
    flagged_nodes: usize,
    /// Whole graphs (assertion 6), per dimension: checks, isomorphic,
    /// equal digests, collisions of non-isomorphic graphs, of which flagged on
    /// both, and checks the canonicaliser could not decide.
    graph_checks: usize,
    graph_isomorphic: usize,
    graph_equal: usize,
    graph_collisions: usize,
    graph_collisions_flagged_on_both: usize,
    graph_skipped: usize,
    graph_flagged: usize,
    graphs: usize,
    /// Assertion 4 and 5.
    permutation_checks: usize,
    edits: usize,
    edit_changed_nodes: usize,
    /// Violations by assertion, with the first cases.
    violations: [Vec<String>; 8],
    /// Assertion 3b: nodes and graphs whose flag was compared with the definition.
    flag_checks: usize,
    /// What the generated graphs contain.
    coverage: Coverage,
}

/// The assertion that each entry of `Tally::violations` belongs to.
const ASSERTION_NAMES: [&str; 8] = [
    "oracle against canonicaliser",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "3b",
];

impl Tally {
    fn violate(&mut self, assertion: usize, case: impl FnOnce() -> String) {
        self.violations[assertion].push(case());
    }

    fn clean(&self) -> bool {
        self.violations.iter().all(Vec::is_empty)
    }

    fn report(&self) -> String {
        let mut out = String::new();
        for (i, cases) in self
            .violations
            .iter()
            .enumerate()
            .filter(|(_, cases)| !cases.is_empty())
        {
            let name = ASSERTION_NAMES[i];
            out.push_str(&format!("assertion {name}: {} violations\n", cases.len()));
            for case in cases.iter().take(3) {
                out.push_str(&format!("  {case}\n"));
            }
        }
        out
    }

    fn print(&self, name: &str) {
        let v = |i: usize| self.violations[i].len();
        println!(
            "{name}: {} graph pairs, {} (node pair, dimension) checks; {} equivalent, {} with equal digests; \
             {} equal digests of equivalent fragments with the flag set on both; {} collisions (equal digests, \
             fragments not equivalent), of which {} flagged on both; {} of {} nodes flagged",
            self.graph_pairs,
            self.pairs,
            self.equivalent,
            self.equal_digests,
            self.equal_and_equivalent_but_flagged,
            self.collisions,
            self.collisions_flagged_on_both,
            self.flagged_nodes,
            self.nodes,
        );
        println!(
            "{name}: whole graphs (assertion 6), {} (pair, dimension) checks, {} isomorphic, {} equal digests, \
             {} collisions of non-isomorphic graphs, of which {} flagged on both; {} undecided by the canonicaliser; \
             {} of {} graphs flagged",
            self.graph_checks,
            self.graph_isomorphic,
            self.graph_equal,
            self.graph_collisions,
            self.graph_collisions_flagged_on_both,
            self.graph_skipped,
            self.graph_flagged,
            self.graphs,
        );
        println!(
            "{name}: violations: assertion 1 (equivalent, different digests) {}; 2 (clear flag, not equivalent) {}; \
             3 (equal digests, different flags) {}; 3b (flag against the twin condition) {} in {} checks; \
             4 (keys and order) {} in {} checks; 5 (edits) {} in {} edits \
             changing {} nodes; 6 (whole graph) {}; oracle against canonicaliser {}",
            v(1),
            v(2),
            v(3),
            v(7),
            self.flag_checks,
            v(4),
            self.permutation_checks,
            v(5),
            self.edits,
            self.edit_changed_nodes,
            v(6),
            v(0),
        );
        let rows: Vec<String> = self
            .coverage
            .rows()
            .iter()
            .map(|(counter, count)| format!("{counter} {count}"))
            .collect();
        println!(
            "{name}: coverage, over {} graph pairs: {}",
            self.graph_pairs,
            rows.join(", ")
        );
    }

    /// Every counter of the generator at or above its floor.
    fn assert_coverage(&self) {
        let below = self.coverage.below_floor(self.graph_pairs);
        assert!(
            below.is_empty(),
            "the generator no longer reaches:\n  {}",
            below.join("\n  ")
        );
    }
}

// ---------------------------------------------------------------------------
// Coverage of the generator.

/// What the generated graphs contain, counted from the specs and the digests
/// alone (twins are nodes whose slot and digest repeat), so that a generator
/// that stops reaching a case cannot pass silently: every counter has a floor
/// in `COVERAGE_FLOORS`. The counters are over the first graph of each pair
/// (the second is a mutation of it). The twin counters are summed over the two
/// dimensions, since twins depend on the digest.
#[derive(Default)]
struct Coverage {
    /// References by the position of the ends: the total; self-loops; a
    /// reference repeated exactly (source, role, label and target equal to an
    /// earlier one); target above the source; target below the source; same
    /// tree but neither above nor below; across trees.
    references: usize,
    self_loops: usize,
    parallel_edges: usize,
    to_ancestor: usize,
    to_descendant: usize,
    to_other_subtree: usize,
    across_trees: usize,
    /// Classes of two or more nodes with equivalent fragments, found by the
    /// brute-force oracle (per dimension).
    classes_of_two: usize,
    /// Nodes that have a twin, and of those the live ones (a reference
    /// crosses the subtree).
    twins: usize,
    live_twins: usize,
    /// Live twins with one or two levels of subtree below them.
    live_twins_with_subtree: usize,
    /// Live twins that have a twin of their own somewhere below.
    live_twins_with_nested_twins: usize,
    /// (Twin, reference) pairs where the reference starts inside the twin and
    /// ends above it; and where it ends inside another twin of the same tie
    /// class.
    twin_to_ancestor: usize,
    between_twins: usize,
    /// Blurred ends. (Reference, end) pairs where the end lies two or more
    /// levels below a twin that the reference crosses. (Reference) pairs where
    /// the twin that blurs an end of the reference is two or more levels below
    /// the node that records the reference (its lowest common ancestor).
    /// (Reference, node) pairs where the twin is two or more levels below a
    /// node whose digest lists the reference as leaving its subtree.
    blurred_two_below_twin: usize,
    blurred_two_below_resolver: usize,
    blurred_two_below_reader: usize,
}

/// The minimum of each counter per 10,000 graph pairs of a run, about half of
/// what the generator reaches. A run that reaches a case less often than this
/// has a generator that has drifted.
const COVERAGE_FLOORS: &[(&str, usize)] = &[
    ("references", 19_000),
    ("self_loops", 3_000),
    ("parallel_edges", 500),
    ("to_ancestor", 3_000),
    ("to_descendant", 1_500),
    ("to_other_subtree", 10_000),
    ("across_trees", 900),
    ("classes_of_two", 13_000),
    ("twins", 16_000),
    ("live_twins", 14_000),
    ("live_twins_with_subtree", 4_800),
    ("live_twins_with_nested_twins", 1_500),
    ("twin_to_ancestor", 3_300),
    ("between_twins", 4_000),
    ("blurred_two_below_twin", 700),
    ("blurred_two_below_resolver", 3_800),
    ("blurred_two_below_reader", 400),
];

impl Coverage {
    fn rows(&self) -> [(&'static str, usize); 17] {
        [
            ("references", self.references),
            ("self_loops", self.self_loops),
            ("parallel_edges", self.parallel_edges),
            ("to_ancestor", self.to_ancestor),
            ("to_descendant", self.to_descendant),
            ("to_other_subtree", self.to_other_subtree),
            ("across_trees", self.across_trees),
            ("classes_of_two", self.classes_of_two),
            ("twins", self.twins),
            ("live_twins", self.live_twins),
            ("live_twins_with_subtree", self.live_twins_with_subtree),
            (
                "live_twins_with_nested_twins",
                self.live_twins_with_nested_twins,
            ),
            ("twin_to_ancestor", self.twin_to_ancestor),
            ("between_twins", self.between_twins),
            ("blurred_two_below_twin", self.blurred_two_below_twin),
            (
                "blurred_two_below_resolver",
                self.blurred_two_below_resolver,
            ),
            ("blurred_two_below_reader", self.blurred_two_below_reader),
        ]
    }

    /// The counters below their floor for a run of `graph_pairs` pairs.
    fn below_floor(&self, graph_pairs: usize) -> Vec<String> {
        let rows = self.rows();
        let mut below = Vec::new();
        for &(name, floor) in COVERAGE_FLOORS {
            let count = rows
                .iter()
                .find(|row| row.0 == name)
                .unwrap_or_else(|| panic!("no counter {name}"))
                .1;
            if count * 10_000 < floor * graph_pairs {
                below.push(format!(
                    "{name}: {count} in {graph_pairs} graph pairs, floor {floor} per 10,000"
                ));
            }
        }
        below
    }
}

/// Count what the graph `a` (a forest) contains. The counters read the spec
/// and the digests, and nothing of the fold.
fn measure(cov: &mut Coverage, a: &Analysed) {
    let spec = &a.spec;
    let n = spec.n();
    // The node and its ancestors, the node first.
    let above: Vec<Vec<usize>> = (0..n).map(|x| spec.ancestors_or_self(x)).collect();
    let depth = |x: usize| above[x].len() - 1;
    let tree_root = |x: usize| *above[x].last().expect("a node");
    let subtree: Vec<Vec<usize>> = (0..n).map(|x| spec.subtree(x)).collect();
    let inside = |t: usize, x: usize| subtree[t].contains(&x);
    let refs: Vec<(usize, EdgeRole, &str, usize)> = spec.references().copied().collect();

    for (i, &reference) in refs.iter().enumerate() {
        let (source, _, _, target) = reference;
        cov.references += 1;
        cov.parallel_edges += usize::from(refs[..i].contains(&reference));
        if source == target {
            cov.self_loops += 1;
        } else if above[source].contains(&target) {
            cov.to_ancestor += 1;
        } else if above[target].contains(&source) {
            cov.to_descendant += 1;
        } else if tree_root(source) == tree_root(target) {
            cov.to_other_subtree += 1;
        } else {
            cov.across_trees += 1;
        }
    }

    for d in 0..DIMS.len() {
        let digest = |x: usize| a.nodes[x].as_ref().expect("a forest")[d].digest;
        let slot = |x: usize| {
            spec.children
                .iter()
                .find(|c| c.3 == x)
                .map(|c| (c.0, c.1, c.2))
        };
        // The other nodes of the tie class of a node: the same slot (roots
        // share one) and the same digest.
        let ties: Vec<Vec<usize>> = (0..n)
            .map(|t| {
                (0..n)
                    .filter(|&s| s != t && slot(s) == slot(t) && digest(s) == digest(t))
                    .collect()
            })
            .collect();
        let twin = |t: usize| !ties[t].is_empty();
        let crossing = |t: usize| refs.iter().any(|r| inside(t, r.0) != inside(t, r.3));

        for t in (0..n).filter(|&t| twin(t)) {
            cov.twins += 1;
            if !crossing(t) {
                continue;
            }
            cov.live_twins += 1;
            let height = subtree[t]
                .iter()
                .map(|&x| depth(x) - depth(t))
                .max()
                .expect("the node itself");
            cov.live_twins_with_subtree += usize::from((1..=2).contains(&height));
            cov.live_twins_with_nested_twins +=
                usize::from(subtree[t].iter().any(|&x| x != t && twin(x)));
        }

        for &(source, _, _, target) in &refs {
            // Starting inside a twin and ending outside it.
            for t in (0..n).filter(|&t| twin(t) && inside(t, source) && !inside(t, target)) {
                cov.twin_to_ancestor += usize::from(above[t].contains(&target));
                cov.between_twins += usize::from(ties[t].iter().any(|&u| inside(u, target)));
            }
            // An end two or more levels below a twin that the reference crosses.
            for (end, other) in [(source, target), (target, source)] {
                cov.blurred_two_below_twin += usize::from((0..n).any(|t| {
                    twin(t) && inside(t, end) && !inside(t, other) && depth(end) >= depth(t) + 2
                }));
            }
            // Recorded at the lowest common ancestor, when there is one.
            if tree_root(source) == tree_root(target) {
                let lca = *above[source]
                    .iter()
                    .find(|&&x| inside(x, target))
                    .expect("the same tree");
                cov.blurred_two_below_resolver +=
                    usize::from([source, target].iter().any(|&end| {
                        (0..n).any(|t| {
                            twin(t)
                                && inside(lca, t)
                                && inside(t, end)
                                && depth(t) >= depth(lca) + 2
                        })
                    }));
            }
            // Listed as leaving the subtree of a node.
            for &v in above[source].iter().filter(|&&v| !inside(v, target)) {
                cov.blurred_two_below_reader += usize::from((0..n).any(|t| {
                    twin(t) && inside(v, t) && inside(t, source) && depth(t) >= depth(v) + 2
                }));
            }
        }
    }
}

fn describe(a: &Spec, u: usize, b: &Spec, v: usize, dimension: Dimension) -> String {
    format!("dimension {dimension:?}, nodes {u} and {v}\n    A {a:?}\n    B {b:?}")
}

/// Assertions 1 to 3 over every pair of available nodes of two analysed graphs.
/// Returns, for the pairs inside one graph (`skip_equal_nodes`, the second
/// graph being the first), the number of classes of two or more nodes with
/// equivalent fragments, per dimension; otherwise 0.
fn check_pairs(tally: &mut Tally, a: &Analysed, b: &Analysed, skip_equal_nodes: bool) -> usize {
    // Per node and dimension: some node of a lower index is equivalent, some
    // node of a higher index is.
    let mut lower = vec![[false; 2]; a.spec.n()];
    let mut higher = vec![[false; 2]; a.spec.n()];
    for u in 0..a.spec.n() {
        for v in 0..b.spec.n() {
            if skip_equal_nodes && u == v {
                continue;
            }
            let (Some(du), Some(dv)) = (&a.nodes[u], &b.nodes[v]) else {
                continue;
            };
            for (d, &dimension) in DIMS.iter().enumerate() {
                tally.pairs += 1;
                let eq = equivalent(&a.spec, u, &b.spec, v, dimension);
                if skip_equal_nodes && eq {
                    if v < u {
                        lower[u][d] = true;
                    } else {
                        higher[u][d] = true;
                    }
                }
                let same = du[d].digest == dv[d].digest;
                let (fu, fv) = (du[d].residual, dv[d].residual);
                tally.equivalent += usize::from(eq);
                tally.equal_digests += usize::from(same);
                if eq && !same {
                    tally.violate(1, || describe(&a.spec, u, &b.spec, v, dimension));
                }
                if same && !eq {
                    tally.collisions += 1;
                    if fu && fv {
                        tally.collisions_flagged_on_both += 1;
                    }
                    if !fu || !fv {
                        tally.violate(2, || {
                            format!(
                                "flags {fu} {fv}; {}",
                                describe(&a.spec, u, &b.spec, v, dimension)
                            )
                        });
                    }
                }
                if same && fu != fv {
                    tally.violate(3, || {
                        format!(
                            "flags {fu} {fv}; {}",
                            describe(&a.spec, u, &b.spec, v, dimension)
                        )
                    });
                }
                if same && eq && fu && fv {
                    tally.equal_and_equivalent_but_flagged += 1;
                }
            }
        }
    }
    // The least node of a class that has more than one member.
    (0..a.spec.n())
        .flat_map(|u| (0..2).map(move |d| (u, d)))
        .filter(|&(u, d)| higher[u][d] && !lower[u][d])
        .count()
}

/// Assertion 3b: the flag is exactly the twin condition of section 4.3 of the
/// design report. A node is flagged when a node `t` below it has a sibling in
/// the same slot with the same digest (a twin) and some reference with exactly
/// one end in the subtree of `t` has its source in the subtree of the node, so
/// that the digest of the node sees it. The graph is flagged when any twin, a
/// root with a root of the same digest included, has a crossing reference.
fn check_flag_condition(tally: &mut Tally, a: &Analysed) {
    let spec = &a.spec;
    let n = spec.n();
    // The slot of every non-root node.
    let slot_of = |t: usize| {
        spec.children
            .iter()
            .find(|c| c.3 == t)
            .map(|c| (c.0, c.1, c.2))
    };
    for (d, &dimension) in DIMS.iter().enumerate() {
        let digest = |x: usize| a.nodes[x].as_ref().expect("a forest")[d].digest;
        let has_twin = |t: usize| match slot_of(t) {
            Some((parent, label, ordinal)) => (0..n).any(|s| {
                s != t && slot_of(s) == Some((parent, label, ordinal)) && digest(s) == digest(t)
            }),
            None => (0..n).any(|s| s != t && spec.parent(s).is_none() && digest(s) == digest(t)),
        };
        let crossing = |t: usize, visible: &dyn Fn(usize) -> bool| {
            let inside = spec.subtree(t);
            spec.references()
                .any(|r| (inside.contains(&r.0) != inside.contains(&r.3)) && visible(r.0))
        };
        for v in 0..n {
            let tree = spec.subtree(v);
            let expected = tree
                .iter()
                .filter(|&&t| t != v)
                .any(|&t| has_twin(t) && crossing(t, &|source| tree.contains(&source)));
            tally.flag_checks += 1;
            let got = a.nodes[v].as_ref().expect("a forest")[d].residual;
            if got != expected {
                tally.violate(7, || {
                    format!("node {v} flag {got}, twin condition {expected}; dimension {dimension:?}; {spec:?}")
                });
            }
        }
        let expected = (0..n).any(|t| has_twin(t) && crossing(t, &|_| true));
        tally.flag_checks += 1;
        let got = a.whole.as_ref().expect("a forest")[d].residual;
        if got != expected {
            tally.violate(7, || {
                format!(
                    "graph flag {got}, twin condition {expected}; dimension {dimension:?}; {spec:?}"
                )
            });
        }
    }
}

fn count_nodes(tally: &mut Tally, a: &Analysed) {
    for node in a.nodes.iter().flatten() {
        tally.nodes += 1;
        tally.flagged_nodes += usize::from(node.iter().any(|d| d.residual));
    }
    tally.graphs += 1;
    tally.graph_flagged += usize::from(
        a.whole
            .as_ref()
            .is_some_and(|w| w.iter().any(|d| d.residual)),
    );
}

/// Assertions 1 to 3 and 6 for the digest of the whole graph.
fn check_whole_graphs(tally: &mut Tally, a: &Analysed, b: &Analysed) {
    let (Some(wa), Some(wb)) = (&a.whole, &b.whole) else {
        return;
    };
    let ((va, ra), (vb, rb)) = (with_virtual_root(&a.spec), with_virtual_root(&b.spec));
    for (d, &dimension) in DIMS.iter().enumerate() {
        tally.graph_checks += 1;
        let eq = equivalent(&va, ra, &vb, rb, dimension);
        let same = wa[d].digest == wb[d].digest;
        let (fa, fb) = (wa[d].residual, wb[d].residual);
        // The oracle against the canonicaliser.
        let (ca, cb) = (
            canonical_form(&kept(&a.spec, dimension)),
            canonical_form(&kept(&b.spec, dimension)),
        );
        let (Some(ca), Some(cb)) = (ca, cb) else {
            tally.graph_skipped += 1;
            continue;
        };
        let iso = ca == cb;
        if iso != eq {
            tally.violate(0, || {
                format!(
                    "oracle {eq}, canonicaliser {iso}; {}",
                    describe(&a.spec, ra, &b.spec, rb, dimension)
                )
            });
        }
        tally.graph_isomorphic += usize::from(iso);
        tally.graph_equal += usize::from(same);
        let case = || describe(&a.spec, ra, &b.spec, rb, dimension);
        if iso && !same {
            tally.violate(6, || {
                format!("isomorphic graphs, different digests; {}", case())
            });
        }
        if same && !iso {
            tally.graph_collisions += 1;
            if fa && fb {
                tally.graph_collisions_flagged_on_both += 1;
            } else {
                tally.violate(6, || format!("collision with flags {fa} {fb}; {}", case()));
            }
        }
        if same && fa != fb {
            tally.violate(6, || format!("equal digests, flags {fa} {fb}; {}", case()));
        }
    }
}

/// Assertion 4: other keys and another order change nothing.
fn check_permutation(tally: &mut Tally, rng: &mut Rng, a: &Analysed) {
    let n = a.spec.n();
    let mut perm: Vec<usize> = (0..n).collect();
    rng.shuffle(&mut perm);
    let mut renamed = a.spec.clone();
    renamed.keys = perm.iter().map(|p| format!("w{p}")).collect();
    let g = catalog_graph(&renamed, Some(rng));
    let b = analyse_graph(renamed, &g);
    tally.permutation_checks += 1;
    if a.nodes != b.nodes || a.whole != b.whole {
        tally.violate(4, || {
            format!(
                "keys {:?} and shuffled order change a digest or a flag; {:?}",
                b.spec.keys, a.spec
            )
        });
    }
}

/// Assertion 5: after one edit, a digest that changed belongs to the edited
/// node, an ancestor of it, or an ancestor of the source of an edited
/// reference. Nodes are matched by key, since an edit can add or remove a node.
fn check_edit(tally: &mut Tally, rng: &mut Rng, a: &Analysed) {
    let spec = &a.spec;
    let n = spec.n();
    let mut edited = spec.clone();
    // The nodes whose ancestors (and themselves) may change.
    let mut anchors: Vec<usize> = Vec::new();
    match rng.below(9) {
        0 => {
            let i = rng.below(n);
            edited.kinds[i] = if edited.kinds[i] == "a" { "b" } else { "a" };
            anchors.push(i);
        }
        1 => {
            let i = rng.below(n);
            edited.names[i] = if edited.names[i] == "x" { "y" } else { "x" };
            anchors.push(i);
        }
        2 => {
            // Re-point a reference.
            if edited.refs.is_empty() {
                return;
            }
            let r = rng.below(edited.refs.len());
            edited.refs[r].3 = rng.below(n);
            anchors.push(edited.refs[r].0);
        }
        3 => {
            // Add a reference.
            let source = rng.below(n);
            edited.refs.push((
                source,
                random_role(rng),
                pick(rng, &REF_LABELS),
                rng.below(n),
            ));
            anchors.push(source);
        }
        4 => {
            // Remove a reference.
            if edited.refs.is_empty() {
                return;
            }
            let r = rng.below(edited.refs.len());
            anchors.push(edited.refs.remove(r).0);
        }
        5 => {
            // Insert a leaf under a node, in a repeated or a fresh slot, with a
            // reference of its own sometimes.
            let parent = rng.below(n);
            let leaf = n;
            edited.kinds.push(pick(rng, &KINDS));
            edited.names.push(pick(rng, &NAMES));
            edited.keys.push(format!("n{leaf}"));
            let ordinal = if rng.chance(50) {
                0
            } else {
                90 + rng.below(9) as u32
            };
            edited
                .children
                .push((parent, pick(rng, &LABELS), ordinal, leaf));
            if rng.chance(50) {
                edited
                    .refs
                    .push((leaf, random_role(rng), pick(rng, &REF_LABELS), rng.below(n)));
            }
            anchors.push(parent);
        }
        6 => {
            // Remove a leaf, with every reference that touches it.
            let leaves: Vec<usize> = (0..n)
                .filter(|&i| spec.children_of(i).next().is_none())
                .collect();
            let leaf = leaves[rng.below(leaves.len())];
            if let Some(parent) = spec.parent(leaf) {
                anchors.push(parent);
            }
            for r in spec.refs.iter().filter(|r| r.0 == leaf || r.3 == leaf) {
                anchors.push(r.0);
            }
            anchors.retain(|&x| x != leaf);
            edited.refs.retain(|r| r.0 != leaf && r.3 != leaf);
            edited.children.retain(|c| c.3 != leaf);
            // Renumber so that the nodes are still 0..n-1; keys keep the identity.
            let shift = |x: usize| if x > leaf { x - 1 } else { x };
            edited.kinds.remove(leaf);
            edited.names.remove(leaf);
            edited.keys.remove(leaf);
            for c in &mut edited.children {
                c.0 = shift(c.0);
                c.3 = shift(c.3);
            }
            for r in &mut edited.refs {
                r.0 = shift(r.0);
                r.3 = shift(r.3);
            }
        }
        7 => {
            // Move a leaf under another node.
            let leaves: Vec<usize> = (0..n)
                .filter(|&i| spec.children_of(i).next().is_none())
                .collect();
            let leaf = leaves[rng.below(leaves.len())];
            let others: Vec<usize> = (0..n).filter(|&i| i != leaf).collect();
            if others.is_empty() {
                return;
            }
            let parent = others[rng.below(others.len())];
            if let Some(old) = spec.parent(leaf) {
                anchors.push(old);
            }
            anchors.push(parent);
            edited.children.retain(|c| c.3 != leaf);
            let ordinal = if rng.chance(50) {
                0
            } else {
                90 + rng.below(9) as u32
            };
            edited
                .children
                .push((parent, pick(rng, &LABELS), ordinal, leaf));
        }
        _ => {
            // Replace the label of a reference (the source is the anchor).
            if edited.refs.is_empty() {
                return;
            }
            let r = rng.below(edited.refs.len());
            edited.refs[r].2 = if edited.refs[r].2 == "m" { "k" } else { "m" };
            anchors.push(edited.refs[r].0);
        }
    }
    let allowed: BTreeSet<String> = anchors
        .iter()
        .flat_map(|&x| spec.ancestors_or_self(x))
        .map(|i| spec.keys[i].clone())
        .collect();
    let after = analyse(edited);
    tally.edits += 1;
    let by_key = |a: &Analysed| -> BTreeMap<String, Option<[ScopedDigest; 2]>> {
        (0..a.spec.n())
            .map(|i| (a.spec.keys[i].clone(), a.nodes[i].clone()))
            .collect()
    };
    let (before_map, after_map) = (by_key(a), by_key(&after));
    for (key, old) in &before_map {
        let Some(new) = after_map.get(key) else {
            continue;
        };
        let (Some(old), Some(new)) = (old, new) else {
            continue;
        };
        let changed = old.iter().zip(new).any(|(x, y)| x.digest != y.digest);
        if changed {
            tally.edit_changed_nodes += 1;
            if !allowed.contains(key) {
                tally.violate(5, || {
                    format!(
                        "node {key} changed, allowed {allowed:?}; before {:?}; after {:?}",
                        a.spec, after.spec
                    )
                });
            }
        }
    }
}

fn run(seed: u64, graph_pairs: usize) -> Tally {
    let mut rng = Rng(seed);
    let mut tally = Tally::default();
    for _ in 0..graph_pairs {
        let a = random_spec(&mut rng);
        let b = mutate(&mut rng, &a);
        let (a, b) = (analyse(a), analyse(b));
        for graph in [&a, &b] {
            assert!(
                graph.nodes.iter().all(Option::is_some) && graph.whole.is_some(),
                "forests are available"
            );
        }
        tally.graph_pairs += 1;
        check_pairs(&mut tally, &a, &b, false);
        // Pairs inside one graph: twins and repeated shapes are likeliest there.
        tally.coverage.classes_of_two += check_pairs(&mut tally, &a, &a, true);
        measure(&mut tally.coverage, &a);
        check_whole_graphs(&mut tally, &a, &b);
        count_nodes(&mut tally, &a);
        check_flag_condition(&mut tally, &a);
        check_permutation(&mut tally, &mut rng, &a);
        check_permutation(&mut tally, &mut rng, &b);
        check_edit(&mut tally, &mut rng, &a);
    }
    tally
}

fn assert_clean(tally: &Tally) {
    assert!(tally.clean(), "{}", tally.report());
}

/// About twenty seconds in a debug build.
#[test]
fn the_scoped_digest_means_the_equivalence_of_fragments() {
    let tally = run(0x005c_00ed_0001, 12_000);
    tally.print("scoped oracle");
    assert_clean(&tally);
    tally.assert_coverage();
    // The run must reach the cases the assertions are about.
    assert!(
        tally.equivalent > 1000 && tally.collisions > 0 && tally.flagged_nodes > 0,
        "{}",
        tally.report()
    );
}

/// Release mode only: more than 200,000 (node pair, dimension) checks.
#[test]
#[ignore = "large; run in release mode"]
fn the_scoped_digest_means_the_equivalence_of_fragments_large() {
    let env = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let pairs = env("SCOPED_ORACLE_PAIRS").unwrap_or(100_000) as usize;
    let tally = run(env("SCOPED_ORACLE_SEED").unwrap_or(0x005c_00ed_0002), pairs);
    tally.print("scoped oracle, large");
    assert_clean(&tally);
    tally.assert_coverage();
    assert!(tally.pairs >= 200_000, "only {} checks", tally.pairs);
}

// ---------------------------------------------------------------------------
// Beyond forests.

/// Arbitrary child links: shared children and cycles occur.
fn random_graph_spec(rng: &mut Rng) -> Spec {
    let n = 1 + rng.below(7);
    let mut spec = random_spec(rng);
    spec.kinds.truncate(n);
    spec.names.truncate(n);
    spec.keys.truncate(n);
    let n = spec.n();
    spec.children.retain(|c| c.0 < n && c.3 < n);
    spec.refs.retain(|r| r.0 < n && r.3 < n);
    for _ in 0..rng.below(4) {
        spec.children.push((
            rng.below(n),
            pick(rng, &LABELS),
            rng.below(2) as u32,
            rng.below(n),
        ));
    }
    spec
}

/// The nodes that cannot have a scoped digest: those that reach, by child
/// links and the node itself included, a node with more than one incoming
/// link or a node on a cycle.
fn expected_unavailable(spec: &Spec) -> Vec<bool> {
    let n = spec.n();
    let offender: Vec<bool> = (0..n)
        .map(|x| {
            let incoming = spec.children.iter().filter(|c| c.3 == x).count();
            let on_cycle = spec.children_of(x).any(|c| spec.subtree(c.3).contains(&x));
            incoming > 1 || on_cycle
        })
        .collect();
    (0..n)
        .map(|x| spec.subtree(x).iter().any(|&y| offender[y]))
        .collect()
}

#[test]
fn availability_matches_reachability() {
    let mut rng = Rng(0x005c_00ed_0003);
    let mut unavailable = 0;
    let mut total = 0;
    for _ in 0..3000 {
        let spec = random_graph_spec(&mut rng);
        let g = catalog_graph(&spec, None);
        let result = scoped_digests(&request(&g), &g).unwrap();
        let expected = expected_unavailable(&spec);
        for (i, &is_unavailable) in expected.iter().enumerate() {
            let node = &result.nodes[&node_key(&spec, i)];
            assert_eq!(
                node.unavailable().is_some(),
                is_unavailable,
                "node {i} of {spec:?}"
            );
            // An available node has a digest at every dimension, and none otherwise.
            assert_eq!(both(node).is_some(), !is_unavailable);
            if let Some(
                ScopedUnavailable::MultipleParents { node }
                | ScopedUnavailable::ChildCycle { node },
            ) = node.unavailable()
            {
                // The node named is a node of the subtree.
                let named = (0..spec.n())
                    .find(|&j| &node_key(&spec, j) == node)
                    .unwrap();
                assert!(
                    spec.subtree(i).contains(&named),
                    "node {i} names {named} in {spec:?}"
                );
            }
            unavailable += usize::from(is_unavailable);
            total += 1;
        }
        assert_eq!(
            result.graph.unavailable().is_some(),
            expected.iter().any(|&u| u),
            "{spec:?}"
        );
    }
    println!("availability: {unavailable} of {total} nodes unavailable");
    assert!(unavailable > 100 && unavailable < total);
}

/// The theorems are statements about the subtree of one node, so they hold for
/// every node that is available, whatever the rest of the graph is.
#[test]
fn available_nodes_of_graphs_that_are_not_forests() {
    let mut rng = Rng(0x005c_00ed_0004);
    let mut tally = Tally::default();
    for _ in 0..600 {
        let spec = random_graph_spec(&mut rng);
        let other = mutate(&mut rng, &spec);
        // The mutation may be a forest; either way the available nodes are compared.
        let (a, b) = (analyse(spec), analyse(other));
        tally.graph_pairs += 1;
        check_pairs(&mut tally, &a, &b, false);
        check_pairs(&mut tally, &a, &a, true);
    }
    tally.print("available nodes of graphs with shared children and cycles");
    assert_clean(&tally);
    assert!(tally.pairs > 5000 && tally.equal_digests > 0);
}

// ---------------------------------------------------------------------------
// Assertion 7, on a stored corpus.

/// Assertion 7: on a corpus of stored graphs whose recipe has no unordered
/// group, every graph is a forest, no flag is set (at the nodes or at the whole
/// graph), and the scoped digest of the whole graph splits the corpus into the
/// same classes as the digest of the whole graph from `digest_graph` at every
/// dimension. Both are exact there, so a disagreement is a bug in one of them.
///
/// The corpus is a directory of `*.json` files, each one a `Graph` as serde
/// writes it; the variable `SCOPED_ORACLE_CORPUS` names the directory. Without
/// the variable the test does nothing and passes.
#[test]
fn assertion_7_a_stored_corpus() {
    let Some(dir) = std::env::var_os("SCOPED_ORACLE_CORPUS") else {
        eprintln!("assertion 7 skipped: SCOPED_ORACLE_CORPUS is not set");
        return;
    };
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("cannot read {dir:?}: {e}"))
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no *.json files in {dir:?}");

    let policy = HashPolicy::new("scoped-oracle/1", Keys::Free).unwrap();
    // Per dimension: the scoped digest of the whole graph for each digest of
    // the whole graph from `digest_graph`, and the other way round.
    type Pairing = BTreeMap<Digest, Digest>;
    let mut classes: BTreeMap<Dimension, (Pairing, Pairing)> = BTreeMap::new();
    let (mut graphs, mut nodes) = (0, 0);
    for path in &paths {
        let text = std::fs::read_to_string(path).unwrap();
        let graph: Graph =
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path:?} is no graph: {e}"));
        let request = DigestRequest::all_dimensions(graph.graph_key.clone(), policy.clone());
        let scoped = scoped_digests(&request, &graph).unwrap();
        let full = digest_graph(&request, &graph).unwrap();
        graphs += 1;
        nodes += graph.nodes.len();
        assert!(
            scoped
                .nodes
                .values()
                .all(|node| node.unavailable().is_none()),
            "{path:?}: not a forest"
        );
        assert!(
            scoped
                .nodes
                .values()
                .flat_map(|node| Dimension::ALL.map(|d| node.digest(d)))
                .flatten()
                .all(|digest| !digest.residual),
            "{path:?}: a node is flagged"
        );
        for dimension in Dimension::ALL {
            let whole = scoped.graph.digest(dimension).expect("a forest");
            assert!(
                !whole.residual,
                "{path:?}: the graph is flagged at {dimension:?}"
            );
            let existing = *full.hashes.graph.get(dimension).expect("requested");
            let (to_scoped, to_existing) = classes.entry(dimension).or_default();
            assert_eq!(
                *to_scoped.entry(existing).or_insert(whole.digest),
                whole.digest,
                "{path:?}: graphs with one `graph.full` digest have two scoped digests at {dimension:?}"
            );
            assert_eq!(
                *to_existing.entry(whole.digest).or_insert(existing),
                existing,
                "{path:?}: graphs with one scoped digest have two `graph.full` digests at {dimension:?}"
            );
        }
    }
    let counts: Vec<String> = classes
        .iter()
        .map(|(d, (_, to_existing))| format!("{d:?} {}", to_existing.len()))
        .collect();
    println!(
        "assertion 7: {graphs} graphs, {nodes} nodes, no flag; classes per dimension (the same for both digests): {}",
        counts.join(", ")
    );
}

// ---------------------------------------------------------------------------
// The oracle checked against deliberate faults in the fold.

/// Each of the seven faults of the header is switched on in turn, the oracle
/// runs over the same graphs, and it must report a violation. Without a fault
/// the same run must be clean. Needs the feature `scoped-mutants`.
#[cfg(feature = "scoped-mutants")]
#[test]
#[ignore = "applies each deliberate fault; run with --features scoped-mutants"]
fn the_oracle_catches_each_deliberate_fault() {
    use riff_catalog_core::hash::{ScopedMutant, set_scoped_mutant};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// Switches every fault off again, whatever happens.
    struct AllOff;
    impl Drop for AllOff {
        fn drop(&mut self) {
            set_scoped_mutant(None);
        }
    }
    let _off = AllOff;

    let env = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let pairs = env("SCOPED_ORACLE_PAIRS").unwrap_or(4_000) as usize;
    let seed = env("SCOPED_ORACLE_SEED").unwrap_or(0x005c_00ed_0001);

    set_scoped_mutant(None);
    assert_clean(&run(seed, pairs));

    let mut missed = Vec::new();
    for mutant in [
        ScopedMutant::FlagNeverSet,
        ScopedMutant::NoSharedGroups,
        ScopedMutant::TwinsUnblurred,
        ScopedMutant::RoleDropped,
        ScopedMutant::BlurNotPropagated,
        ScopedMutant::TwinOffsetsByOrder,
        ScopedMutant::IncomingReferencesLeak,
    ] {
        set_scoped_mutant(Some(mutant));
        let outcome = catch_unwind(AssertUnwindSafe(|| run(seed, pairs)));
        set_scoped_mutant(None);
        match outcome {
            Ok(tally) if tally.clean() => {
                println!("{mutant:?}: NOT caught in {pairs} graph pairs");
                missed.push(mutant);
            }
            Ok(tally) => {
                let counts: Vec<String> = (0..ASSERTION_NAMES.len())
                    .filter(|&i| !tally.violations[i].is_empty())
                    .map(|i| format!("{} ({})", ASSERTION_NAMES[i], tally.violations[i].len()))
                    .collect();
                println!(
                    "{mutant:?}: caught in {pairs} graph pairs by assertion {}",
                    counts.join(", ")
                );
            }
            Err(_) => println!("{mutant:?}: caught in {pairs} graph pairs (the run panicked)"),
        }
    }
    assert!(missed.is_empty(), "the oracle does not catch {missed:?}");
}
