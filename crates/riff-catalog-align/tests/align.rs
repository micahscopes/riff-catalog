//! Tests 1 to 12 of the matcher specification, tests of the stages those leave
//! out, and benchmarks (`--ignored`).
//!
//! Graphs are made of `t.op` leaves that carry their operation as a structure
//! fact, `t.blk` blocks of nodes, and a `t.fn` root with a `name` fact. Every node
//! has a logical name that tests use to find it, whatever its key is spelled.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Instant;

use riff_catalog_align::{
    AlignError, AlignOptions, Alignment, Differences, KeyUse, MatchedBy, Move, NodeChange, NodeId,
    PairDiff, Prepared, Summary, align, classify, prepare,
};
use riff_catalog_core::{CatalogError, Dimension, EdgeRole, EntityKey, Graph, GraphKey, NodeKey};

const LEVEL: &str = "t/1";

/// How node keys are spelled. The same graph under any spelling must be
/// matched the same way.
#[derive(Clone, Copy, Debug)]
enum Spelling {
    /// `s0`, `s1`, ... in creation order; `s10` sorts before `s2`.
    Counter,
    /// Zero-padded and decreasing, so the textual order is the reverse of creation.
    Reversed,
    /// Zero-padded and in a fixed shuffled order.
    Scrambled,
}

struct Built {
    graph: Arc<Graph>,
    named: BTreeMap<String, NodeKey>,
}

struct Builder {
    graph: Graph,
    spelling: Spelling,
    count: usize,
    named: BTreeMap<String, NodeKey>,
}

/// A tree of blocks and operations to build under some parent.
#[derive(Clone)]
enum Tree {
    Op(String, String),
    Blk(String, Vec<Tree>),
    /// A block with a `name` fact, so that its own facts can differ.
    Named(String, String, Vec<Tree>),
}

/// An operation whose name is its text.
fn leaf(name: &str) -> Tree {
    Tree::Op(name.into(), name.into())
}

fn leaf_op(name: &str, op: &str) -> Tree {
    Tree::Op(name.into(), op.into())
}

/// A block of operations, each named `<block>/<op>`.
fn block(name: &str, ops: &[&str]) -> Tree {
    Tree::Blk(
        name.into(),
        ops.iter()
            .map(|op| Tree::Op(format!("{name}/{op}"), op.to_string()))
            .collect(),
    )
}

fn blk(name: &str, kids: Vec<Tree>) -> Tree {
    Tree::Blk(name.into(), kids)
}

/// A block whose `name` fact is `fact`.
fn named_blk(name: &str, fact: &str, kids: Vec<Tree>) -> Tree {
    Tree::Named(name.into(), fact.into(), kids)
}

impl Builder {
    fn new(spelling: Spelling) -> Self {
        let key = GraphKey::new(EntityKey::new("t.graph", "o", "g").unwrap(), "g").unwrap();
        Self {
            graph: Graph::new(key),
            spelling,
            count: 0,
            named: BTreeMap::new(),
        }
    }

    fn node(&mut self, name: &str, kind: &str, facts: &[(Dimension, &str, &str)]) -> NodeKey {
        let i = self.count;
        self.count += 1;
        let local = match self.spelling {
            Spelling::Counter => format!("s{i}"),
            Spelling::Reversed => format!("s{:05}", 99_999 - i),
            Spelling::Scrambled => format!("s{:05}", (i * 7_919 + 13) % 99_991),
        };
        let key = NodeKey::entity(EntityKey::new("t.node", "o", local).unwrap());
        self.graph.add_node(key.clone(), kind).unwrap();
        for (dimension, field, value) in facts {
            self.graph
                .add_field(&key, *dimension, *field, *value)
                .unwrap();
        }
        assert!(
            self.named.insert(name.to_string(), key.clone()).is_none(),
            "`{name}` named twice"
        );
        key
    }

    fn op(&mut self, name: &str, op: &str) -> NodeKey {
        self.node(name, "t.op", &[(Dimension::Structure, "op", op)])
    }

    fn child(&mut self, parent: &NodeKey, label: &str, ordinal: u32, child: &NodeKey) {
        self.graph.add_child(parent, label, ordinal, child).unwrap();
    }

    /// Children in order, ordinals 0, 1, ...
    fn seq(&mut self, parent: &NodeKey, label: &str, kids: &[NodeKey]) {
        for (i, kid) in kids.iter().enumerate() {
            self.child(parent, label, i as u32, kid);
        }
    }

    /// Children that are unordered: every ordinal 0.
    fn set(&mut self, parent: &NodeKey, label: &str, kids: &[NodeKey]) {
        for kid in kids {
            self.child(parent, label, 0, kid);
        }
    }

    fn tree(&mut self, tree: &Tree) -> NodeKey {
        match tree {
            Tree::Op(name, op) => self.op(name, op),
            Tree::Blk(name, kids) => self.container(name, &[], kids),
            Tree::Named(name, fact, kids) => {
                self.container(name, &[(Dimension::Names, "name", fact)], kids)
            }
        }
    }

    /// A `t.blk` node with the given facts and `kids` in order under `body`.
    fn container(
        &mut self,
        name: &str,
        facts: &[(Dimension, &str, &str)],
        kids: &[Tree],
    ) -> NodeKey {
        let node = self.node(name, "t.blk", facts);
        let keys: Vec<NodeKey> = kids.iter().map(|kid| self.tree(kid)).collect();
        self.seq(&node, "body", &keys);
        node
    }

    fn root(&mut self) -> NodeKey {
        self.node("root", "t.fn", &[(Dimension::Names, "name", "f")])
    }

    fn finish(self) -> Built {
        Built {
            graph: Arc::new(self.graph),
            named: self.named,
        }
    }
}

/// A root with `kids` in order under `body`.
fn program(spelling: Spelling, kids: &[Tree]) -> Built {
    let mut b = Builder::new(spelling);
    let root = b.root();
    let keys: Vec<NodeKey> = kids.iter().map(|kid| b.tree(kid)).collect();
    b.seq(&root, "body", &keys);
    b.finish()
}

/// A root with `kids` as an unordered group under `items`.
fn program_set(spelling: Spelling, kids: &[Tree]) -> Built {
    let mut b = Builder::new(spelling);
    let root = b.root();
    let keys: Vec<NodeKey> = kids.iter().map(|kid| b.tree(kid)).collect();
    b.set(&root, "items", &keys);
    b.finish()
}

fn options(keys: KeyUse) -> AlignOptions {
    let mut options = AlignOptions::new(LEVEL, [Dimension::Structure, Dimension::Names]);
    options.keys = keys;
    options
}

fn compared() -> BTreeSet<Dimension> {
    [Dimension::Structure, Dimension::Names].into()
}

struct Run<'g> {
    left: &'g Built,
    right: &'g Built,
    l: Prepared,
    r: Prepared,
    a: Alignment,
    d: Differences,
}

fn run<'g>(left: &'g Built, right: &'g Built, keys: KeyUse) -> Run<'g> {
    run_with(left, right, &options(keys))
}

fn run_with<'g>(left: &'g Built, right: &'g Built, options: &AlignOptions) -> Run<'g> {
    let l = prepare(left.graph.clone(), options).unwrap();
    let r = prepare(right.graph.clone(), options).unwrap();
    let a = align(&l, &r).unwrap();
    let d = classify(&l, &r, &a, &compared());
    let run = Run {
        left,
        right,
        l,
        r,
        a,
        d,
    };
    run.check_consistent();
    run
}

impl Run<'_> {
    /// The entry of a left node: its pair, or the node alone.
    fn lchange(&self, name: &str) -> &NodeChange {
        let key = &self.left.named[name];
        self.d
            .nodes
            .iter()
            .find(|entry| entry.node == *key && entry.change != NodeChange::OnlyRight)
            .map(|entry| &entry.change)
            .unwrap_or_else(|| panic!("no entry for left `{name}`"))
    }

    /// The entry of a right node: its pair, or the node alone.
    fn rchange(&self, name: &str) -> &NodeChange {
        let key = &self.right.named[name];
        self.d
            .nodes
            .iter()
            .find(|entry| match &entry.change {
                NodeChange::OnlyLeft => false,
                NodeChange::OnlyRight => entry.node == *key,
                NodeChange::Matched { partner, .. } => partner == key,
            })
            .map(|entry| &entry.change)
            .unwrap_or_else(|| panic!("no entry for right `{name}`"))
    }

    /// The pair the left node is in: the right node's name and how they were paired.
    fn partner(&self, name: &str) -> Option<(String, MatchedBy)> {
        let NodeChange::Matched { partner, by, .. } = self.lchange(name) else {
            return None;
        };
        let found = self.right.named.iter().find(|(_, key)| *key == partner);
        Some((found.expect("partner has a name").0.clone(), *by))
    }

    fn expect_pair(&self, left: &str, right: &str, how: MatchedBy) {
        assert_eq!(
            self.partner(left),
            Some((right.to_string(), how)),
            "left `{left}`"
        );
    }

    fn how(&self, left: &str) -> MatchedBy {
        self.partner(left)
            .unwrap_or_else(|| panic!("left `{left}` is unpaired"))
            .1
    }

    fn diff(&self, left: &str) -> &PairDiff {
        match self.lchange(left) {
            NodeChange::Matched { diff, .. } => diff,
            other => panic!("left `{left}` is {other:?}"),
        }
    }

    fn only_left(&self, name: &str) -> bool {
        *self.lchange(name) == NodeChange::OnlyLeft
    }

    fn only_right(&self, name: &str) -> bool {
        *self.rchange(name) == NodeChange::OnlyRight
    }

    /// The pairing and the differences agree with each other: every node of
    /// either side has one entry, and the pairs are the pairs of the alignment.
    fn check_consistent(&self) {
        assert!(
            self.d.nodes.windows(2).all(|w| w[0].node <= w[1].node),
            "entries are in key order"
        );
        let mut lefts = BTreeMap::new();
        let mut rights = BTreeMap::new();
        for entry in &self.d.nodes {
            let seen = match entry.change {
                NodeChange::OnlyRight => rights.insert(&entry.node, entry),
                _ => lefts.insert(&entry.node, entry),
            };
            assert!(seen.is_none(), "one entry per node: {:?}", entry.node);
        }
        let mut paired = 0;
        for (x, entry) in self.a.left.iter().enumerate() {
            let key = self.l.key(NodeId(x as u32));
            let found = lefts.get(key).expect("every left node has an entry");
            match (entry, &found.change) {
                (Some((y, how)), NodeChange::Matched { partner, by, .. }) => {
                    assert_eq!(self.a.right[y.0 as usize], Some(NodeId(x as u32)));
                    assert_eq!((partner, *by), (self.r.key(*y), *how));
                    if *how != MatchedBy::Key {
                        assert_eq!(
                            self.l.kind(NodeId(x as u32)),
                            self.r.kind(*y),
                            "paired nodes have one kind"
                        );
                    }
                    paired += 1;
                }
                (None, NodeChange::OnlyLeft) => {}
                (pair, change) => panic!("pairing {pair:?} but entry {change:?}"),
            }
        }
        for (y, entry) in self.a.right.iter().enumerate() {
            if entry.is_none() {
                let key = self.r.key(NodeId(y as u32));
                assert!(rights.contains_key(key), "unpaired right node has an entry");
            }
        }
        assert_eq!(self.d.nodes.len(), self.l.len() + self.r.len() - paired);
        assert_eq!(self.a.gave_up_gaps, 0, "no common subsequence gave up");
        assert_eq!(self.d.summary.gave_up_gaps, self.a.gave_up_gaps);
        assert_eq!(self.d.summary.only_left, (self.l.len() - paired) as u32);
        assert_eq!(self.d.summary.only_right, (self.r.len() - paired) as u32);
    }

    /// (left id, right id, how) for every pair, by left id.
    fn pairs(&self) -> Vec<(u32, u32, MatchedBy)> {
        self.a
            .left
            .iter()
            .enumerate()
            .filter_map(|(x, entry)| entry.map(|(y, how)| (x as u32, y.0, how)))
            .collect()
    }
}

fn no_diff() -> PairDiff {
    PairDiff {
        moved: None,
        own: BTreeSet::new(),
        links: false,
        below: BTreeSet::new(),
    }
}

fn summary() -> Summary {
    Summary::default()
}

const SPELLINGS: [Spelling; 3] = [Spelling::Counter, Spelling::Reversed, Spelling::Scrambled];

/// Every spelling on the left against every spelling on the right.
fn spelling_pairs() -> impl Iterator<Item = (Spelling, Spelling)> {
    SPELLINGS
        .into_iter()
        .flat_map(|left| SPELLINGS.into_iter().map(move |right| (left, right)))
}

// 1. Equal graphs.
#[test]
fn equal_graphs_match_completely() {
    for spelling in SPELLINGS {
        let kids = [leaf("a"), leaf("b"), block("B", &["p", "q", "r"])];
        let (left, right) = (program(spelling, &kids), program(spelling, &kids));
        let run = run(&left, &right, KeyUse::Ignore);
        assert_eq!(run.d.summary, summary());
        assert!(run.d.edges.is_empty());
        assert_eq!(run.how("root"), MatchedBy::Root);
        for name in left.named.keys().filter(|name| *name != "root") {
            assert!(
                matches!(
                    run.how(name),
                    MatchedBy::IdenticalSubtree | MatchedBy::InsideIdentical
                ),
                "`{name}` was paired by {:?}",
                run.how(name)
            );
            assert_eq!(*run.diff(name), no_diff());
            run.expect_pair(name, name, run.how(name));
        }
    }
}

// 2. One statement inserted before a block that does not change.
#[test]
fn an_insertion_is_not_a_move() {
    let left = program(
        Spelling::Counter,
        &[leaf("a"), leaf("b"), block("B", &["p", "q", "r"])],
    );
    let right = program(
        Spelling::Counter,
        &[
            leaf("a"),
            leaf("x"),
            leaf("b"),
            block("B", &["p", "q", "r"]),
        ],
    );
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            only_right: 1,
            only_right_blocks: 1,
            links: 1,
            ..summary()
        }
    );
    assert!(run.only_right("x"));
    run.expect_pair("root", "root", MatchedBy::Root);
    for name in ["a", "b", "B"] {
        run.expect_pair(name, name, MatchedBy::IdenticalSubtree);
        assert_eq!(*run.diff(name), no_diff(), "`{name}`");
    }
    for name in ["B/p", "B/q", "B/r"] {
        run.expect_pair(name, name, MatchedBy::InsideIdentical);
    }
    assert!(run.diff("root").links);
    assert!(run.diff("root").below.is_empty(), "the root's links already differ");
}

// 3. Two distinct blocks swap places.
#[test]
fn swapped_blocks_report_one_reorder() {
    let a = block("A", &["p", "q", "r"]);
    let b = block("B", &["s", "t", "u"]);
    let left = program(Spelling::Counter, &[a.clone(), b.clone()]);
    let right = program(Spelling::Counter, &[b, a]);
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            moved: 1,
            links: 1,
            ..summary()
        }
    );
    assert_eq!(run.diff("B").moved, Some(Move::Reordered));
    assert_eq!(
        run.diff("A").moved,
        None,
        "the first element of the left side keeps its place"
    );
    assert!(run.diff("root").links);
    run.expect_pair("A", "A", MatchedBy::IdenticalSubtree);
    run.expect_pair("B", "B", MatchedBy::IdenticalSubtree);
}

/// Test 3 with siblings too small for the global stage: the subsequence keeps
/// one of the two, and the other, equal on both sides, is paired and reported as
/// reordered, not as a deletion and an insertion.
#[test]
fn swapped_small_siblings_report_one_reorder() {
    let swapped = |left: &[&str], right: &[&str]| {
        let tree = |names: &[&str]| names.iter().map(|name| leaf(name)).collect::<Vec<_>>();
        let (left, right) = (
            program(Spelling::Counter, &tree(left)),
            program(Spelling::Counter, &tree(right)),
        );
        let run = run(&left, &right, KeyUse::Ignore);
        let moved: Vec<&str> = left
            .named
            .keys()
            .filter(|name| run.diff(name).moved.is_some())
            .map(String::as_str)
            .collect();
        assert_eq!(run.d.summary.only_left + run.d.summary.only_right, 0);
        assert!(run.diff("root").links);
        for name in left.named.keys().filter(|name| *name != "root") {
            assert_eq!(run.how(name), MatchedBy::IdenticalSubtree, "`{name}`");
        }
        moved.into_iter().map(String::from).collect::<Vec<_>>()
    };
    assert_eq!(swapped(&["p", "q"], &["q", "p"]), ["q"]);
    // One node moves from the end to the front.
    assert_eq!(swapped(&["p", "q", "r"], &["r", "p", "q"]), ["r"]);
}

/// A root with two children under their own labels, `k1` and `k2`, each a group
/// node; the block `A` hangs under one of them.
fn two_groups(spelling: Spelling, under_first: bool) -> Built {
    let mut b = Builder::new(spelling);
    let root = b.root();
    let k1 = b.node("k1", "t.grp", &[(Dimension::Names, "name", "k1")]);
    let k2 = b.node("k2", "t.grp", &[(Dimension::Names, "name", "k2")]);
    let a = b.tree(&block("A", &["p", "q", "r"]));
    b.child(&root, "k1", 0, &k1);
    b.child(&root, "k2", 0, &k2);
    b.child(if under_first { &k1 } else { &k2 }, "body", 0, &a);
    b.finish()
}

// 4. A block moves from one group to another.
#[test]
fn a_block_that_changes_group_is_reparented() {
    let left = two_groups(Spelling::Counter, true);
    let right = two_groups(Spelling::Counter, false);
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            moved: 1,
            links: 2,
            below: 1,
            ..summary()
        }
    );
    assert_eq!(run.diff("A").moved, Some(Move::Reparented));
    run.expect_pair("A", "A", MatchedBy::IdenticalSubtree);
    run.expect_pair("k1", "k1", MatchedBy::Sequence);
    run.expect_pair("k2", "k2", MatchedBy::Sequence);
    assert!(run.diff("k1").links && run.diff("k2").links);
    assert!(!run.diff("root").below.is_empty() && !run.diff("root").links);
}

/// Like [`two_groups`], but both groups are children under one label, so that
/// the groups sit in one sequence.
fn two_groups_in_a_sequence(under_first: bool) -> Built {
    let mut b = Builder::new(Spelling::Counter);
    let root = b.root();
    let k1 = b.node("k1", "t.grp", &[(Dimension::Names, "name", "k1")]);
    let k2 = b.node("k2", "t.grp", &[(Dimension::Names, "name", "k2")]);
    let a = b.tree(&block("A", &["p", "q", "r"]));
    b.seq(&root, "body", &[k1.clone(), k2.clone()]);
    b.child(if under_first { &k1 } else { &k2 }, "body", 0, &a);
    b.finish()
}

/// Test 4 under one label: the groups differ in their own facts, so overlap in
/// a gap does not pair a group with the other one. Each pairs with the group
/// of its kind in the same place, and the block is the one that moved.
#[test]
fn groups_in_one_sequence_pair_by_kind_not_by_overlap() {
    let left = two_groups_in_a_sequence(true);
    let right = two_groups_in_a_sequence(false);
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            moved: 1,
            links: 2,
            below: 1,
            ..summary()
        }
    );
    run.expect_pair("A", "A", MatchedBy::IdenticalSubtree);
    run.expect_pair("k1", "k1", MatchedBy::Sequence);
    run.expect_pair("k2", "k2", MatchedBy::Sequence);
    assert_eq!(run.diff("A").moved, Some(Move::Reparented));
    assert!(run.diff("k1").links && run.diff("k2").links);
    assert!(run.diff("k1").own.is_empty() && run.diff("k2").own.is_empty());
    assert!(!run.diff("root").below.is_empty() && !run.diff("root").links);
    assert_eq!(run.d.summary.only_left + run.d.summary.only_right, 0);
}

/// Like [`two_groups`], but both groups are members of one unordered group.
fn two_groups_in_a_set(spelling: Spelling, under_first: bool) -> Built {
    let mut b = Builder::new(spelling);
    let root = b.root();
    let k1 = b.node("k1", "t.grp", &[(Dimension::Names, "name", "k1")]);
    let k2 = b.node("k2", "t.grp", &[(Dimension::Names, "name", "k2")]);
    let a = b.tree(&block("A", &["p", "q", "r"]));
    b.set(&root, "items", &[k1.clone(), k2.clone()]);
    b.child(if under_first { &k1 } else { &k2 }, "body", 0, &a);
    b.finish()
}

/// Test 4 in an unordered group: the groups differ in their own facts, so overlap
/// does not pair a group with the other one, and each pairs with the group that
/// has the same own facts. Overlap alone paired them across, which read as two
/// renamed groups and a block that stayed.
#[test]
fn groups_in_one_set_pair_by_own_facts_not_by_overlap() {
    for (left_spelling, right_spelling) in spelling_pairs() {
        let left = two_groups_in_a_set(left_spelling, true);
        let right = two_groups_in_a_set(right_spelling, false);
        let run = run(&left, &right, KeyUse::Ignore);
        let context = format!("{left_spelling:?} against {right_spelling:?}");
        assert_eq!(
            run.d.summary,
            Summary {
                moved: 1,
                links: 2,
                below: 1,
                ..summary()
            },
            "{context}"
        );
        run.expect_pair("A", "A", MatchedBy::IdenticalSubtree);
        run.expect_pair("k1", "k1", MatchedBy::OnlyOfKind);
        run.expect_pair("k2", "k2", MatchedBy::OnlyOfKind);
        assert_eq!(run.diff("A").moved, Some(Move::Reparented), "{context}");
        assert!(run.diff("k1").links && run.diff("k2").links, "{context}");
        assert!(
            run.diff("k1").own.is_empty() && run.diff("k2").own.is_empty(),
            "{context}"
        );
        assert!(
            !run.diff("root").below.is_empty() && !run.diff("root").links,
            "{context}"
        );
        assert_eq!(
            run.d.summary.only_left + run.d.summary.only_right,
            0,
            "{context}"
        );
    }
}

// 5. One operation changes inside a block.
#[test]
fn a_changed_leaf_pairs_by_sequence_and_ripples_up() {
    let left = program(Spelling::Counter, &[block("B", &["add", "mul", "sub"])]);
    let right = program(Spelling::Counter, &[block("B", &["add", "div", "sub"])]);
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            own: 1,
            below: 2,
            ..summary()
        }
    );
    run.expect_pair("B/mul", "B/div", MatchedBy::Sequence);
    assert_eq!(run.diff("B/mul").own, [Dimension::Structure].into());
    run.expect_pair("B/add", "B/add", MatchedBy::IdenticalSubtree);
    run.expect_pair("B/sub", "B/sub", MatchedBy::IdenticalSubtree);
    let structure: BTreeSet<Dimension> = [Dimension::Structure].into();
    assert_eq!(run.diff("B").below, structure, "the names facts below are the same");
    assert_eq!(run.diff("root").below, structure);
    assert!(run.diff("B/add").below.is_empty());
    run.expect_pair("B", "B", MatchedBy::Sequence);
}

// 6. An insertion next to a block that is partly changed.
#[test]
fn a_partly_changed_block_is_recovered_by_overlap() {
    let sub1 = block("S1", &["p", "q"]);
    let sub2 = block("S2", &["r", "s"]);
    let changed = |op: &str| blk("B", vec![sub1.clone(), sub2.clone(), leaf_op("c", op)]);
    let left = program(Spelling::Counter, &[leaf("a"), changed("old")]);
    let right = program(Spelling::Counter, &[leaf("a"), leaf("x"), changed("new")]);
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            only_right: 1,
            only_right_blocks: 1,
            own: 1,
            links: 1,
            below: 1,
            ..summary()
        }
    );
    assert!(run.only_right("x"));
    run.expect_pair("B", "B", MatchedBy::ContainerOverlap);
    run.expect_pair("S1", "S1", MatchedBy::IdenticalSubtree);
    run.expect_pair("S2", "S2", MatchedBy::IdenticalSubtree);
    run.expect_pair("c", "c", MatchedBy::Sequence);
    assert_eq!(run.diff("c").own, [Dimension::Structure].into());
    assert!(!run.diff("B").below.is_empty());
    assert!(run.diff("root").links);
}

/// Test 6 with the inserted statement a block like the changed one: it has no
/// matched content, so overlap leaves it out, and the changed block pairs with
/// its partner, not with the first block of its kind.
#[test]
fn an_inserted_block_of_the_same_kind_does_not_take_the_changed_blocks_place() {
    let sub1 = block("S1", &["p", "q"]);
    let sub2 = block("S2", &["r", "s"]);
    let changed = |op: &str| blk("B", vec![sub1.clone(), sub2.clone(), leaf_op("c", op)]);
    let left = program(Spelling::Counter, &[leaf("a"), changed("old")]);
    let right = program(
        Spelling::Counter,
        &[leaf("a"), block("X", &["u", "v", "w"]), changed("new")],
    );
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            only_right: 4,
            only_right_blocks: 1,
            own: 1,
            links: 1,
            below: 1,
            ..summary()
        }
    );
    assert!(run.only_right("X"));
    run.expect_pair("B", "B", MatchedBy::ContainerOverlap);
    run.expect_pair("c", "c", MatchedBy::Sequence);
}

/// A gap that holds one container on the left and two of its kind on the right,
/// none of which overlaps it enough: it is ambiguous which one the left
/// container became, so none is paired. Reported as a deletion and two
/// insertions, not as a change of the first of them.
#[test]
fn a_gap_with_unequal_counts_of_a_kind_is_not_paired_by_kind() {
    let sub = block("S1", &["p", "q"]);
    let ops = |prefix: &str| -> Vec<Tree> {
        (1..=5)
            .map(|i| leaf(&format!("{prefix}{i}")))
            .collect::<Vec<_>>()
    };
    let with = |kids: Vec<Tree>| {
        let mut all = vec![sub.clone()];
        all.extend(kids);
        blk("B", all)
    };
    let left = program(Spelling::Counter, &[leaf("a"), with(ops("u"))]);
    let right = program(
        Spelling::Counter,
        &[leaf("a"), block("X", &["x1", "x2", "x3"]), with(ops("v"))],
    );
    let run = run(&left, &right, KeyUse::Ignore);
    assert!(run.only_left("B"));
    assert!(run.only_right("X") && run.only_right("B"));
    // The shared block is paired by content and is the only pair that changed
    // parent.
    run.expect_pair("S1", "S1", MatchedBy::IdenticalSubtree);
    assert_eq!(run.diff("S1").moved, Some(Move::Reparented));
    assert_eq!(
        run.d.summary,
        Summary {
            only_left: 6,
            only_left_blocks: 1,
            only_right: 10,
            only_right_blocks: 2,
            moved: 1,
            links: 1,
            ..summary()
        }
    );
}

/// Test 6 with the block's own `name` fact changed as well: overlap in a gap
/// needs equal own facts, so the block is paired by kind, in place, instead.
#[test]
fn a_block_with_changed_own_facts_is_not_paired_by_overlap_in_a_gap() {
    let sub1 = block("S1", &["p", "q"]);
    let sub2 = block("S2", &["r", "s"]);
    let changed = |fact: &str, op: &str| {
        named_blk(
            "B",
            fact,
            vec![sub1.clone(), sub2.clone(), leaf_op("c", op)],
        )
    };
    let left = program(Spelling::Counter, &[leaf("a"), changed("f", "old")]);
    let right = program(
        Spelling::Counter,
        &[leaf("a"), leaf("x"), changed("g", "new")],
    );
    let run = run(&left, &right, KeyUse::Ignore);
    assert!(run.only_right("x"));
    run.expect_pair("B", "B", MatchedBy::Sequence);
    assert_eq!(run.diff("B").own, [Dimension::Names].into());
    run.expect_pair("S1", "S1", MatchedBy::IdenticalSubtree);
    run.expect_pair("S2", "S2", MatchedBy::IdenticalSubtree);
    run.expect_pair("c", "c", MatchedBy::Sequence);
    assert_eq!(run.d.summary.only_left, 0);
    assert_eq!(run.d.summary.only_right, 1);
}

// 7. A block that occurs twice, with an insertion between the copies. Twins are
// where key order could leak, so every spelling on each side is tried.
#[test]
fn twin_blocks_pair_in_order_around_an_insertion() {
    for (left_spelling, right_spelling) in spelling_pairs() {
        let left = program(
            left_spelling,
            &[block("A1", &["p", "q", "r"]), block("A2", &["p", "q", "r"])],
        );
        let right = program(
            right_spelling,
            &[
                block("A1", &["p", "q", "r"]),
                leaf("X"),
                block("A2", &["p", "q", "r"]),
            ],
        );
        let run = run(&left, &right, KeyUse::Ignore);
        let context = format!("{left_spelling:?} against {right_spelling:?}");
        assert_eq!(
            run.d.summary,
            Summary {
                only_right: 1,
                only_right_blocks: 1,
                links: 1,
                ..summary()
            },
            "{context}"
        );
        run.expect_pair("A1", "A1", MatchedBy::IdenticalSubtree);
        run.expect_pair("A2", "A2", MatchedBy::IdenticalSubtree);
        assert!(run.only_right("X"), "{context}");
        assert_eq!(run.d.summary.moved, 0, "{context}");
    }
}

// 8. An unordered group gains a member and is reordered.
#[test]
fn an_unordered_group_never_reorders() {
    let left = program_set(Spelling::Counter, &[leaf("p"), leaf("q"), leaf("r")]);
    let right = program_set(
        Spelling::Counter,
        &[leaf("r"), leaf("q"), leaf("p"), leaf("s")],
    );
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            only_right: 1,
            only_right_blocks: 1,
            links: 1,
            ..summary()
        }
    );
    assert!(run.only_right("s"));
    for name in ["p", "q", "r"] {
        run.expect_pair(name, name, MatchedBy::IdenticalSubtree);
    }
}

// 9. An unordered group of twins.
#[test]
fn twins_in_an_unordered_group_have_no_differences() {
    let twins = [block("A1", &["p", "q", "r"]), block("A2", &["p", "q", "r"])];
    let (left, right) = (
        program_set(Spelling::Counter, &twins),
        program_set(Spelling::Counter, &twins),
    );
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(run.d.summary, summary());
    assert_eq!(run.how("root"), MatchedBy::Root);
}

/// Twins that are not paired from the top, because the root differs: the group
/// pairs them by digest.
#[test]
fn twins_in_an_unordered_group_pair_in_context() {
    let twins = [block("A1", &["p", "q", "r"]), block("A2", &["p", "q", "r"])];
    let left = program_set(Spelling::Counter, &twins);
    let mut b = Builder::new(Spelling::Counter);
    let root = b.node("root", "t.fn", &[(Dimension::Names, "name", "g")]);
    let keys: Vec<NodeKey> = twins.iter().map(|tree| b.tree(tree)).collect();
    b.set(&root, "items", &keys);
    let right = b.finish();
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            own: 1,
            ..summary()
        }
    );
    assert_eq!(run.diff("root").own, [Dimension::Names].into());
    // Twins have equal digests, so they pair in the order of their ids; with these
    // keys that is the order they were made in.
    run.expect_pair("A1", "A1", MatchedBy::IdenticalSubtree);
    run.expect_pair("A2", "A2", MatchedBy::IdenticalSubtree);
}

/// The (left id, right id, how) of every pair and the summary, for test 2 with
/// different spellings of the keys.
fn insertion_report(left: Spelling, right: Spelling) -> (Vec<(u32, u32, MatchedBy)>, Summary) {
    let l = program(left, &[leaf("a"), leaf("b"), block("B", &["p", "q", "r"])]);
    let r = program(
        right,
        &[
            leaf("a"),
            leaf("x"),
            leaf("b"),
            block("B", &["p", "q", "r"]),
        ],
    );
    let run = run(&l, &r, KeyUse::Ignore);
    (run.pairs(), run.d.summary)
}

// 10. Key spellings do not matter.
#[test]
fn renaming_keys_changes_nothing() {
    // The spellings really differ in textual order.
    let text = |built: &Built, name: &str| built.named[name].canonical_key();
    let a = program(Spelling::Counter, &[leaf("a"), leaf("b")]);
    let b = program(Spelling::Reversed, &[leaf("a"), leaf("b")]);
    assert!(text(&a, "a") < text(&a, "b"));
    assert!(
        text(&b, "a") > text(&b, "b"),
        "reversed spelling reverses the order of keys"
    );
    let ten = program(
        Spelling::Counter,
        &(0..12).map(|i| leaf(&format!("n{i}"))).collect::<Vec<_>>(),
    );
    assert!(
        text(&ten, "n8") > text(&ten, "n9"),
        "`s10` sorts before `s9`"
    );

    let expected = insertion_report(Spelling::Counter, Spelling::Counter);
    assert_eq!(
        expected.1,
        Summary {
            only_right: 1,
            only_right_blocks: 1,
            links: 1,
            ..summary()
        }
    );
    let spellings = [
        (Spelling::Reversed, Spelling::Reversed),
        (Spelling::Scrambled, Spelling::Scrambled),
        (Spelling::Counter, Spelling::Reversed),
        (Spelling::Reversed, Spelling::Scrambled),
    ];
    for (left, right) in spellings {
        assert_eq!(
            insertion_report(left, right),
            expected,
            "{left:?} against {right:?}"
        );
    }

    // Twins have equal digests, the one case where keys may order nodes. Which twin
    // is which can follow the keys; the pairs by id and the summary do not.
    let twins_report = |left: Spelling, right: Spelling| {
        let twins = [block("A1", &["p", "q", "r"]), block("A2", &["p", "q", "r"])];
        let l = program_set(left, &twins);
        let r = program_set(right, &[twins[0].clone(), twins[1].clone(), leaf("X")]);
        let run = run(&l, &r, KeyUse::Ignore);
        (run.pairs(), run.d.summary)
    };
    let expected = twins_report(Spelling::Counter, Spelling::Counter);
    assert_eq!(
        expected.1,
        Summary {
            only_right: 1,
            only_right_blocks: 1,
            links: 1,
            ..summary()
        }
    );
    for (left, right) in spellings {
        assert_eq!(
            twins_report(left, right),
            expected,
            "twins, {left:?} against {right:?}"
        );
    }
}

/// Blocks of operations with one reference edge from the last operation to one
/// of two operations that are equal.
fn with_reference(target: &str) -> Built {
    let mut b = Builder::new(Spelling::Counter);
    let root = b.root();
    let first = b.op("let1", "let");
    let second = b.op("let2", "let");
    let user = b.op("use", "use");
    b.seq(
        &root,
        "body",
        &[first.clone(), second.clone(), user.clone()],
    );
    let target = if target == "let1" { first } else { second };
    b.graph
        .add_edge(&user, "of", &target, EdgeRole::Reference)
        .unwrap();
    b.finish()
}

// 11. A reference edge points to a different but equal node.
#[test]
fn a_reference_to_an_equal_node_is_an_edge_difference_only() {
    let (left, right) = (with_reference("let1"), with_reference("let2"));
    let run = run(&left, &right, KeyUse::Ignore);
    let key = |name: &str| left.named[name].clone();
    assert_eq!(run.d.edges.len(), 2, "{:?}", run.d.edges);
    let edge = |target: NodeKey, left, right| riff_catalog_align::EdgeDiff {
        source: key("use"),
        target,
        role: EdgeRole::Reference,
        label: "of".into(),
        left,
        right,
    };
    assert!(run.d.edges.contains(&edge(key("let1"), 1, 0)));
    assert!(run.d.edges.contains(&edge(key("let2"), 0, 1)));
    assert_eq!(
        run.d.summary,
        Summary {
            edges: 2,
            ..summary()
        }
    );
    for name in left.named.keys() {
        assert_eq!(*run.diff(name), no_diff(), "`{name}`");
    }
}

/// Two nodes that need each other, the first carrying a fact. Keys are equal
/// across calls.
fn pair(fact: &str) -> Built {
    let mut b = Builder::new(Spelling::Counter);
    let first = b.op("a", fact);
    let second = b.node("b", "t.op", &[]);
    b.graph
        .add_edge(&first, "needs", &second, EdgeRole::Dependency)
        .unwrap();
    b.graph
        .add_edge(&second, "needs", &first, EdgeRole::Dependency)
        .unwrap();
    b.finish()
}

// 12. A changed cycle needs the keys.
#[test]
fn a_changed_cycle_is_matched_only_through_keys() {
    let (left, right) = (pair("x"), pair("y"));

    let anchored = run(&left, &right, KeyUse::Anchor);
    anchored.expect_pair("a", "a", MatchedBy::Key);
    anchored.expect_pair("b", "b", MatchedBy::Key);
    assert_eq!(anchored.diff("a").own, [Dimension::Structure].into());
    assert!(
        !anchored.diff("a").links,
        "the dependencies are the same through the pairing"
    );
    assert!(anchored.diff("b").own.is_empty() && !anchored.diff("b").links);
    assert!(
        !anchored.diff("b").below.is_empty(),
        "b is in a cycle with a, which changed"
    );
    assert!(anchored.diff("a").below.is_empty());
    let cycle_of = |name: &str| {
        let key = &left.named[name];
        anchored.d.nodes.iter().find(|entry| entry.node == *key).unwrap().cycle
    };
    assert_eq!((cycle_of("a"), cycle_of("b")), (2, 2), "both are in a cycle of two");
    assert_eq!(
        anchored.d.summary,
        Summary {
            own: 1,
            below: 1,
            ..summary()
        }
    );

    let ignored = run(&left, &right, KeyUse::Ignore);
    assert!(ignored.only_left("a") && ignored.only_left("b"));
    assert!(ignored.only_right("a") && ignored.only_right("b"));
    assert_eq!(
        ignored.d.summary,
        Summary {
            only_left: 2,
            only_left_blocks: 2,
            only_right: 2,
            only_right_blocks: 2,
            ..summary()
        }
    );
}

/// The example `node_diff` already has: the children of a root swap ordinals.
#[test]
fn anchored_keys_report_the_swapped_sibling_as_reordered() {
    let build = |order: [&str; 2]| {
        let mut b = Builder::new(Spelling::Counter);
        let root = b.root();
        let add = b.op("add", "add");
        let mul = b.op("mul", "mul");
        let kids: Vec<NodeKey> = order
            .iter()
            .map(|name| {
                if *name == "add" {
                    add.clone()
                } else {
                    mul.clone()
                }
            })
            .collect();
        b.seq(&root, "body", &kids);
        b.finish()
    };
    let (left, right) = (build(["add", "mul"]), build(["mul", "add"]));
    let run = run(&left, &right, KeyUse::Anchor);
    assert_eq!(
        run.d.summary,
        Summary {
            moved: 1,
            links: 1,
            ..summary()
        }
    );
    assert_eq!(run.diff("mul").moved, Some(Move::Reordered));
    assert_eq!(run.diff("add").moved, None);
    assert!(run.diff("root").links);
    for name in left.named.keys() {
        run.expect_pair(name, name, MatchedBy::Key);
    }
}

/// When no key occurs on both sides, anchoring changes nothing.
#[test]
fn anchored_matching_without_common_keys_is_content_matching() {
    let kids = [leaf("a"), leaf("b"), block("B", &["p", "q", "r"])];
    let more = [
        leaf("a"),
        leaf("x"),
        leaf("b"),
        block("B", &["p", "q", "r"]),
    ];
    let (left, right) = (
        program(Spelling::Counter, &kids),
        program(Spelling::Reversed, &more),
    );
    let anchored = run(&left, &right, KeyUse::Anchor);
    let ignored = run(&left, &right, KeyUse::Ignore);
    assert_eq!(anchored.pairs(), ignored.pairs());
    assert_eq!(anchored.d.summary, ignored.d.summary);
}

// Stage 3: twins that context cannot pair.
#[test]
fn twins_that_context_cannot_pair_are_paired_across_parents() {
    let build = |spelling: Spelling, first: &[&str], second: &[&str]| {
        let mut b = Builder::new(spelling);
        let root = b.root();
        let mut groups = Vec::new();
        for (name, copies) in [("k1", first), ("k2", second)] {
            let group = b.node(name, "t.grp", &[(Dimension::Names, "name", name)]);
            let kids: Vec<NodeKey> = copies
                .iter()
                .map(|copy| b.tree(&block(copy, &["p", "q", "r"])))
                .collect();
            b.seq(&group, "body", &kids);
            groups.push(group);
        }
        b.child(&root, "k1", 0, &groups[0]);
        b.child(&root, "k2", 0, &groups[1]);
        b.finish()
    };
    // Twins are where key order could leak, so every spelling on each side is tried.
    for (left_spelling, right_spelling) in spelling_pairs() {
        let left = build(left_spelling, &["A1"], &["A2"]);
        let right = build(right_spelling, &[], &["B1", "B2"]);
        let run = run(&left, &right, KeyUse::Ignore);
        let context = format!("{left_spelling:?} against {right_spelling:?}");
        // The copy under k2 pairs with the first copy under k2 on the right, in
        // context.
        assert_eq!(
            run.partner("A2"),
            Some(("B1".into(), MatchedBy::IdenticalSubtree)),
            "{context}"
        );
        // The copy under k1 has no copy beside it; it pairs with the remaining copy
        // by position, and has moved to another parent.
        assert_eq!(
            run.partner("A1"),
            Some(("B2".into(), MatchedBy::IdenticalSubtree)),
            "{context}"
        );
        assert_eq!(run.diff("A1").moved, Some(Move::Reparented), "{context}");
        assert_eq!(run.diff("A2").moved, None, "{context}");
        assert_eq!(
            run.d.summary.only_left + run.d.summary.only_right,
            0,
            "{context}"
        );
        assert!(run.diff("k1").links && run.diff("k2").links, "{context}");
    }
}

// Stage 4: containers under labels that differ.
#[test]
fn containers_under_different_labels_pair_by_overlap() {
    let build = |label: &str, last: &str| {
        let mut b = Builder::new(Spelling::Counter);
        let root = b.root();
        let tree = b.tree(&blk(
            "C",
            vec![
                block("A", &["p", "q", "r"]),
                block("B", &["s", "t", "u"]),
                leaf_op("c", last),
            ],
        ));
        b.child(&root, label, 0, &tree);
        b.finish()
    };
    let (left, right) = (build("first", "old"), build("second", "new"));
    let run = run(&left, &right, KeyUse::Ignore);
    run.expect_pair("C", "C", MatchedBy::ContainerOverlap);
    run.expect_pair("c", "c", MatchedBy::Sequence);
    run.expect_pair("A", "A", MatchedBy::IdenticalSubtree);
    assert_eq!(run.diff("C").moved, Some(Move::Reparented));
    assert_eq!(run.d.summary.only_left + run.d.summary.only_right, 0);
    assert_eq!(run.diff("c").own, [Dimension::Structure].into());
    assert!(run.diff("root").links);
}

// Stage 5: cycles under labels that differ.
#[test]
fn cycles_that_nothing_else_paired_pair_by_colour() {
    let build = |labels: [&str; 2]| {
        let mut b = Builder::new(Spelling::Counter);
        let root = b.root();
        let first = b.node("a", "t.first", &[]);
        let second = b.node("b", "t.second", &[]);
        b.child(&root, labels[0], 0, &first);
        b.child(&root, labels[1], 0, &second);
        b.graph
            .add_edge(&first, "needs", &second, EdgeRole::Dependency)
            .unwrap();
        b.graph
            .add_edge(&second, "needs", &first, EdgeRole::Dependency)
            .unwrap();
        b.finish()
    };
    let (left, right) = (build(["p", "q"]), build(["r", "s"]));
    let run = run(&left, &right, KeyUse::Ignore);
    run.expect_pair("a", "a", MatchedBy::CycleColour);
    run.expect_pair("b", "b", MatchedBy::CycleColour);
    assert_eq!(run.diff("a").moved, Some(Move::Reparented));
    assert_eq!(run.d.summary.only_left + run.d.summary.only_right, 0);
    assert_eq!(run.d.summary.moved, 2);
}

/// Nodes with no parent at all, in the order given.
fn forest(spelling: Spelling, roots: &[Tree]) -> Built {
    let mut b = Builder::new(spelling);
    for root in roots {
        b.tree(root);
    }
    b.finish()
}

#[test]
fn several_roots_are_an_unordered_group() {
    let left = forest(Spelling::Counter, &[leaf("p"), leaf("q")]);
    let right = forest(Spelling::Counter, &[leaf("q"), leaf("p"), leaf("s")]);
    let run = run(&left, &right, KeyUse::Ignore);
    assert_eq!(
        run.d.summary,
        Summary {
            only_right: 1,
            only_right_blocks: 1,
            ..summary()
        }
    );
    run.expect_pair("p", "p", MatchedBy::IdenticalSubtree);
    run.expect_pair("q", "q", MatchedBy::IdenticalSubtree);
    assert!(run.only_right("s"));
}

#[test]
fn empty_graphs_are_compared() {
    let empty = forest(Spelling::Counter, &[]);
    let one = forest(Spelling::Counter, &[leaf("p")]);
    assert_eq!(run(&empty, &empty, KeyUse::Ignore).d.summary, summary());
    assert_eq!(
        run(&empty, &one, KeyUse::Ignore).d.summary,
        Summary {
            only_right: 1,
            only_right_blocks: 1,
            ..summary()
        }
    );
    assert_eq!(
        run(&one, &empty, KeyUse::Ignore).d.summary,
        Summary {
            only_left: 1,
            only_left_blocks: 1,
            ..summary()
        }
    );
}

/// The smallest identical subtree that is paired across the whole graph is an
/// option. Context still pairs the same nodes when it is out of reach.
#[test]
fn identical_subtrees_are_found_in_context_without_the_global_stage() {
    let left = program(
        Spelling::Counter,
        &[leaf("a"), leaf("b"), block("B", &["p", "q", "r"])],
    );
    let right = program(
        Spelling::Counter,
        &[
            leaf("a"),
            leaf("x"),
            leaf("b"),
            block("B", &["p", "q", "r"]),
        ],
    );
    let mut options = options(KeyUse::Ignore);
    options.min_global = u32::MAX;
    let without = run_with(&left, &right, &options);
    let with = run(&left, &right, KeyUse::Ignore);
    assert_eq!(without.d.summary, with.d.summary);
    assert_eq!(without.pairs().len(), with.pairs().len());
}

/// A container that shares 75 percent of its nodes with its partner is paired
/// by overlap at the default 50 percent; at 90 percent the same pair is made
/// by kind, in order.
#[test]
fn the_overlap_threshold_decides_how_a_container_is_paired() {
    let sub1 = block("S1", &["p", "q"]);
    let sub2 = block("S2", &["r", "s"]);
    let changed = |op: &str| blk("B", vec![sub1.clone(), sub2.clone(), leaf_op("c", op)]);
    let left = program(Spelling::Counter, &[leaf("a"), changed("old")]);
    let right = program(Spelling::Counter, &[leaf("a"), leaf("x"), changed("new")]);
    let mut options = options(KeyUse::Ignore);
    options.min_overlap_percent = 90;
    let strict = run_with(&left, &right, &options);
    strict.expect_pair("B", "B", MatchedBy::Sequence);
    assert_eq!(
        strict.d.summary,
        run(&left, &right, KeyUse::Ignore).d.summary
    );
}

#[test]
fn matching_needs_structure() {
    let graph = program(Spelling::Counter, &[leaf("a")]);
    let mut options = options(KeyUse::Ignore);
    options.matching = [Dimension::Names].into();
    assert!(matches!(
        prepare(graph.graph.clone(), &options),
        Err(CatalogError::MissingDimension { .. })
    ));
}

#[test]
fn a_node_is_numbered_inside_its_parents_range() {
    let built = program(
        Spelling::Reversed,
        &[leaf("a"), block("B", &["p", "q"]), leaf("b")],
    );
    let prepared = prepare(built.graph.clone(), &options(KeyUse::Ignore)).unwrap();
    let id = |name: &str| prepared.id_of(&built.named[name]).unwrap();
    assert_eq!(id("root"), NodeId(0));
    assert_eq!(prepared.size(id("root")), 6);
    let (b, p) = (id("B"), id("B/p"));
    assert_eq!(prepared.size(b), 3);
    assert!(b.0 < p.0 && p.0 < b.0 + prepared.size(b));
    assert_eq!(prepared.parent(p), Some(b));
    assert_eq!(prepared.parent(id("root")), None);
}

/// The two sides of a comparison must have been prepared with equal options:
/// with another level, other matching dimensions or another use of keys, their
/// digests would differ for reasons that have nothing to do with the graphs.
#[test]
fn graphs_prepared_with_different_options_are_not_aligned() {
    let built = program(Spelling::Counter, &[leaf("a"), leaf("b")]);
    let base = options(KeyUse::Ignore);
    let prepared = prepare(built.graph.clone(), &base).unwrap();
    assert_eq!(prepared.options(), &base);
    assert!(align(&prepared, &prepared).is_ok());

    let mut other_level = base.clone();
    other_level.level = "t/2".into();
    let mut other_matching = base.clone();
    other_matching.matching = [Dimension::Structure].into();
    let mut other_keys = base.clone();
    other_keys.keys = KeyUse::Anchor;
    let mut other_threshold = base.clone();
    other_threshold.min_global = 4;
    for other in [other_level, other_matching, other_keys, other_threshold] {
        let right = prepare(built.graph.clone(), &other).unwrap();
        let error = align(&prepared, &right).unwrap_err();
        assert_eq!(
            error,
            AlignError::OptionsDiffer {
                left: Box::new(base.clone()),
                right: Box::new(other.clone())
            }
        );
        assert!(align(&right, &prepared).is_err());
        assert!(error.to_string().contains("different options"));
    }
}

/// A prepared graph borrows nothing: it can be moved to another thread, outlive
/// the handle it was prepared from and be aligned later.
#[test]
fn a_prepared_graph_outlives_the_handle_it_was_made_from() {
    fn owned<T: 'static + Send + Sync>(value: T) -> T {
        value
    }
    let options = options(KeyUse::Ignore);
    let prepare_one = |kids: &[Tree]| {
        let built = program(Spelling::Counter, kids);
        prepare(built.graph, &options).unwrap()
    };
    let left = owned(prepare_one(&[leaf("a"), leaf("b")]));
    let right = owned(prepare_one(&[leaf("a"), leaf("x"), leaf("b")]));
    let (left, right) = std::thread::spawn(move || (left, right)).join().unwrap();
    let a = align(&left, &right).unwrap();
    let d = classify(&left, &right, &a, &compared());
    assert_eq!(d.summary.only_right, 1);
    assert_eq!(left.graph().nodes.len(), 3);
}

/// What a layout reads from a prepared graph.
#[test]
fn a_prepared_graph_lists_its_roots_and_children() {
    let built = program(
        Spelling::Reversed,
        &[leaf("a"), block("B", &["p", "q"]), leaf("b")],
    );
    let prepared = prepare(built.graph.clone(), &options(KeyUse::Ignore)).unwrap();
    let id = |name: &str| prepared.id_of(&built.named[name]).unwrap();

    assert_eq!(prepared.roots().collect::<Vec<_>>(), [id("root")]);
    assert_eq!(prepared.kind(id("root")), "t.fn");
    assert_eq!(prepared.kind(id("B")), "t.blk");
    assert_eq!(prepared.key(id("B")), &built.named["B"]);
    assert_eq!(prepared.node(id("B/p")).kind.as_str(), "t.op");

    let links: Vec<(&str, u32, NodeId)> = prepared
        .children(id("root"))
        .map(|link| (link.label, link.ordinal, link.id))
        .collect();
    assert_eq!(
        links,
        [
            ("body", 0, id("a")),
            ("body", 1, id("B")),
            ("body", 2, id("b"))
        ]
    );
    assert_eq!(prepared.children(id("a")).count(), 0);
    assert_eq!(
        prepared.size(id("B")) as usize,
        prepared.children(id("B")).count() + 1
    );
}

/// The result types serialize, with names that a script can read, and read back
/// as they were.
#[test]
fn results_serialize_and_read_back() {
    let left = program(
        Spelling::Counter,
        &[leaf("a"), leaf("b"), block("B", &["p"])],
    );
    let right = program(
        Spelling::Counter,
        &[leaf("a"), leaf("x"), block("B", &["p"])],
    );
    let run = run(&left, &right, KeyUse::Ignore);

    let alignment = serde_json::to_string(&run.a).unwrap();
    assert_eq!(
        serde_json::from_str::<Alignment>(&alignment).unwrap(),
        run.a
    );
    let differences = serde_json::to_string(&run.d).unwrap();
    assert_eq!(
        serde_json::from_str::<Differences>(&differences).unwrap(),
        run.d
    );
    let options = options(KeyUse::Anchor);
    let text = serde_json::to_string(&options).unwrap();
    assert_eq!(
        serde_json::from_str::<AlignOptions>(&text).unwrap(),
        options
    );

    let value = serde_json::to_value(&run.d).unwrap();
    assert_eq!(value["summary"]["only_left"], 0);
    let root = &value["nodes"][0];
    assert_eq!(root["node"], serde_json::to_value(&left.named["root"]).unwrap());
    assert_eq!(root["change"]["matched"]["by"], "root");
    assert_eq!(
        root["change"]["matched"]["partner"],
        serde_json::to_value(&right.named["root"]).unwrap()
    );
    assert!(root.get("cycle").is_none(), "no cycle is not written");
    let changed = value["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["change"]["matched"]["diff"]["own"][0] == "structure")
        .count();
    assert_eq!(changed, 1);
    assert_eq!(serde_json::to_value(NodeId(7)).unwrap(), 7);
    assert_eq!(serde_json::to_value(KeyUse::Anchor).unwrap(), "anchor");
    assert_eq!(serde_json::to_value(Move::Reordered).unwrap(), "reordered");
    assert_eq!(
        serde_json::to_value(NodeChange::OnlyLeft).unwrap(),
        "only_left"
    );
}

/// Hashing is a stage of its own: what it returns, kept through serialization
/// and handed to `prepare_hashed`, prepares the graph as `prepare` does, and a
/// kept result that cannot describe the graph is refused.
#[test]
fn kept_hashes_prepare_a_graph_as_hashing_it_does() {
    let left = program(Spelling::Counter, &[leaf("a"), leaf("b"), block("B", &["p"])]);
    let right = program(Spelling::Counter, &[leaf("a"), leaf("x"), block("B", &["p"])]);
    let options = options(KeyUse::Anchor);

    let kept = |built: &Built| {
        let hashed = riff_catalog_align::hash(&built.graph, &options).unwrap();
        let text = serde_json::to_string(&hashed).unwrap();
        let back: riff_catalog_align::Hashed = serde_json::from_str(&text).unwrap();
        assert_eq!(back, hashed);
        assert!(back.fits(&built.graph));
        riff_catalog_align::prepare_hashed(built.graph.clone(), &options, &back).unwrap()
    };
    let (l, r) = (kept(&left), kept(&right));
    let a = align(&l, &r).unwrap();
    let d = classify(&l, &r, &a, &compared());
    assert_eq!(d, run(&left, &right, KeyUse::Anchor).d);

    let hashed = riff_catalog_align::hash(&left.graph, &options).unwrap();
    let other = program(Spelling::Counter, &[leaf("a")]);
    assert!(!hashed.fits(&other.graph));
    assert!(matches!(
        riff_catalog_align::prepare_hashed(other.graph.clone(), &options, &hashed),
        Err(CatalogError::HashesDoNotFit)
    ));
}

/// A group of siblings that is long and made of one repeated statement, with a
/// different statement at the start on the left and at the end on the right: no
/// end is common and no digest is unique, so the subsequence has nothing to
/// anchor on and says so. The repeats are paired afterwards by equal digest.
#[test]
fn a_long_group_of_repeats_reports_that_the_subsequence_gave_up() {
    const COPIES: usize = 2_999;
    let copies = || (0..COPIES).map(|i| leaf_op(&format!("t{i}"), "t"));
    let first: Vec<Tree> = std::iter::once(leaf("x")).chain(copies()).collect();
    let second: Vec<Tree> = copies().chain(std::iter::once(leaf("y"))).collect();
    let (left, right) = (
        program(Spelling::Counter, &first),
        program(Spelling::Counter, &second),
    );
    let options = options(KeyUse::Ignore);
    let (l, r) = (
        prepare(left.graph.clone(), &options).unwrap(),
        prepare(right.graph.clone(), &options).unwrap(),
    );
    let a = align(&l, &r).unwrap();
    assert_eq!(a.gave_up_gaps, 1);

    let d = classify(&l, &r, &a, &compared());
    assert_eq!(
        d.summary,
        Summary {
            moved: 1,
            own: 1,
            links: 1,
            gave_up_gaps: 1,
            ..summary()
        },
        "the repeats pair in order; the odd statements pair by kind"
    );
}

/// A chain of `depth` nodes, each the only child of the one above; the node
/// at `extra_at` has a second child when `extra_at` is given. Each level has
/// its own label: the whole-graph pass of `digest_graph` refines colours once
/// per level when levels look alike, so a chain of equal labels costs time
/// quadratic in its depth before matching starts.
fn chain(depth: usize, extra_at: Option<usize>) -> Built {
    let mut b = Builder::new(Spelling::Counter);
    let mut parent = b.root();
    for i in 0..depth {
        let node = b.op(&format!("n{i}"), &format!("n{i}"));
        b.child(&parent, &format!("d{i}"), 0, &node);
        if extra_at == Some(i) {
            let extra = b.op("extra", "extra");
            b.child(&node, "side", 0, &extra);
        }
        parent = node;
    }
    b.finish()
}

/// Nothing recurses on the depth of a graph: this runs on a thread with a stack
/// of 512 KiB, which a recursive walk over 10,000 levels would exhaust.
#[test]
fn a_deep_chain_does_not_overflow_the_stack() {
    const DEPTH: usize = 10_000;
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let left = chain(DEPTH, None);
            let same = chain(DEPTH, None);
            let run_same = run(&left, &same, KeyUse::Ignore);
            assert_eq!(run_same.d.summary, summary());

            // A change near the top is matched through the whole chain.
            let changed = chain(DEPTH, Some(40));
            let run_changed = run(&left, &changed, KeyUse::Ignore);
            assert_eq!(
                run_changed.d.summary,
                Summary {
                    only_right: 1,
                    only_right_blocks: 1,
                    links: 1,
                    below: 41,
                    ..summary()
                }
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

/// A tree of `size` nodes, four children each, in breadth-first numbering. Leaves
/// carry distinct operations. `inserts` lists the internal nodes that get one
/// more leaf, after their second child.
fn tree4(size: usize, inserts: &BTreeSet<usize>) -> Built {
    let mut b = Builder::new(Spelling::Counter);
    let mut keys: Vec<NodeKey> = Vec::with_capacity(size);
    for i in 0..size {
        let name = format!("n{i}");
        keys.push(if 4 * i + 1 < size {
            b.node(&name, "t.blk", &[])
        } else {
            b.op(&name, &name)
        });
    }
    for i in 0..size {
        let mut kids: Vec<NodeKey> = (4 * i + 1..(4 * i + 5).min(size))
            .map(|c| keys[c].clone())
            .collect();
        if inserts.contains(&i) {
            let extra = b.op(&format!("ins{i}"), &format!("ins{i}"));
            kids.insert(2.min(kids.len()), extra);
        }
        b.seq(&keys[i], "body", &kids);
    }
    b.finish()
}

/// 100,000 nodes against a copy with 1 percent inserted, `cargo test --release
/// -- --ignored --nocapture`.
#[test]
#[ignore = "benchmark: run with --release -- --ignored --nocapture"]
fn align_one_hundred_thousand_nodes() {
    const SIZE: usize = 100_000;
    // Internal nodes whose children are all leaves: the statements' parents.
    let parents: Vec<usize> = (0..SIZE)
        .filter(|&i| 4 * i + 1 < SIZE && 4 * (4 * i + 1) + 1 >= SIZE)
        .collect();
    let wanted = SIZE / 100;
    let inserts: BTreeSet<usize> = (0..wanted)
        .map(|k| parents[k * parents.len() / wanted])
        .collect();
    assert_eq!(inserts.len(), wanted);
    let (left, right) = (tree4(SIZE, &BTreeSet::new()), tree4(SIZE, &inserts));
    assert_eq!(
        (left.graph.nodes.len(), right.graph.nodes.len()),
        (SIZE, SIZE + wanted)
    );

    let options = options(KeyUse::Ignore);
    let started = Instant::now();
    let (l, r) = (
        prepare(left.graph.clone(), &options).unwrap(),
        prepare(right.graph.clone(), &options).unwrap(),
    );
    let prepared = started.elapsed();
    let started = Instant::now();
    let a = align(&l, &r).unwrap();
    let aligned = started.elapsed();
    let started = Instant::now();
    let d = classify(&l, &r, &a, &compared());
    let classified = started.elapsed();

    println!("prepare both sides: {} ms", prepared.as_millis());
    println!("classify: {} ms", classified.as_millis());
    println!("align {SIZE} nodes: {} ms", aligned.as_millis());
    println!(
        "one-sided: {} left, {} right; inserted {wanted}",
        d.summary.only_left, d.summary.only_right
    );
    assert_eq!(
        d.summary.only_right as usize, wanted,
        "every inserted node, and nothing else, is one-sided"
    );
    assert_eq!(d.summary.only_left, 0);
    assert_eq!(d.summary.only_right_blocks as usize, wanted);
    assert_eq!(d.summary.moved + d.summary.own, 0);
}

// Programs shaped like Hull: many functions, each a sequence of statements
// drawn from a small set of idioms that repeat across and inside functions
// (calls of one function with the same literals, `assembly` blocks), with some
// statements that occur once. Identical blocks give the matcher twins to tell
// apart, which a graph of distinct leaves never does.

/// Idioms 0 to 5 are calls, 6 to 8 are `let` bindings of a call, 9 to 11 are
/// `assembly` blocks of two calls. Larger ids are statements that occur once.
const IDIOMS: u32 = 12;

/// The first literal of an edited statement becomes `LITERAL_EDIT + edit`, a
/// value that occurs nowhere else.
const LITERAL_EDIT: u32 = 9_000_000;

/// A statement: which idiom it is, and 0 or the number of the edit that
/// changed its first literal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stmt {
    id: u32,
    edit: u32,
}

/// A program: the statements of each function, in order.
type Plan = Vec<Vec<Stmt>>;

/// SplitMix64, so that the programs are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n`.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// A statement for a plan: an idiom in 85 of 100 cases, otherwise one that occurs
/// once, numbered from `unique`.
fn draw_statement(rng: &mut Rng, unique: &mut u32) -> Stmt {
    let id = if rng.below(100) < 85 {
        rng.below(IDIOMS as usize) as u32
    } else {
        *unique += 1;
        IDIOMS + *unique
    };
    Stmt { id, edit: 0 }
}

/// `functions` functions of `lengths.0` to `lengths.1` statements each. Returns
/// the plan and the number of unique statements used.
fn draw_plan(rng: &mut Rng, functions: usize, lengths: (usize, usize)) -> (Plan, u32) {
    let mut unique = 0;
    let plan = (0..functions)
        .map(|_| {
            let length = lengths.0 + rng.below(lengths.1 - lengths.0 + 1);
            (0..length)
                .map(|_| draw_statement(rng, &mut unique))
                .collect()
        })
        .collect();
    (plan, unique)
}

fn count_statements(plan: &Plan) -> usize {
    plan.iter().map(Vec::len).sum()
}

fn plan_node(b: &mut Builder, kind: &str, facts: &[(Dimension, &str, &str)]) -> NodeKey {
    let name = format!("n{}", b.count);
    b.node(&name, kind, facts)
}

fn plan_literal(b: &mut Builder, value: u32) -> NodeKey {
    plan_node(
        b,
        "h.lit",
        &[(Dimension::Constants, "value", &value.to_string())],
    )
}

/// The nodes of a statement, under no parent; returns its head.
fn plan_statement(b: &mut Builder, stmt: Stmt) -> NodeKey {
    let id = stmt.id;
    // The value of the `k`-th literal, replaced for the first one when edited.
    let value = |k: u32| {
        if stmt.edit != 0 && k == 0 {
            LITERAL_EDIT + stmt.edit
        } else {
            id + k
        }
    };
    let call = |b: &mut Builder, kind: &str, callee: String, first: u32, count: u32| {
        let head = plan_node(b, kind, &[(Dimension::Names, "callee", &callee)]);
        let args: Vec<NodeKey> = (0..count)
            .map(|k| plan_literal(b, value(first + k)))
            .collect();
        b.seq(&head, "arg", &args);
        head
    };
    match id {
        0..=5 => call(b, "h.call", format!("g{id}"), 0, id % 3 + 2),
        6..=8 => {
            let binding = plan_node(b, "h.let", &[(Dimension::Names, "name", &format!("v{id}"))]);
            let inner = call(b, "h.call", format!("g{id}"), 0, 2);
            b.seq(&binding, "value", &[inner]);
            binding
        }
        9..=11 => {
            let block = plan_node(b, "h.assembly", &[]);
            let first = call(b, "h.ycall", format!("y{id}a"), 0, 2);
            let second = call(b, "h.ycall", format!("y{id}b"), 2, 2);
            b.seq(&block, "body", &[first, second]);
            block
        }
        _ => call(b, "h.call", format!("u{id}"), 0, id % 3 + 1),
    }
}

fn build_plan(plan: &Plan) -> Built {
    let mut b = Builder::new(Spelling::Counter);
    let program = plan_node(&mut b, "h.program", &[]);
    let mut functions = Vec::new();
    for (i, body) in plan.iter().enumerate() {
        let function = plan_node(
            &mut b,
            "h.function",
            &[(Dimension::Names, "name", &format!("f{i}"))],
        );
        let statements: Vec<NodeKey> = body
            .iter()
            .map(|&stmt| plan_statement(&mut b, stmt))
            .collect();
        b.seq(&function, "body", &statements);
        functions.push(function);
    }
    b.seq(&program, "fn", &functions);
    b.finish()
}

/// `changes` new statements, each at a random position of a random function.
fn insert_statements(plan: &Plan, rng: &mut Rng, mut unique: u32, changes: usize) -> Plan {
    let mut plan = plan.clone();
    for _ in 0..changes {
        let function = rng.below(plan.len());
        let at = rng.below(plan[function].len() + 1);
        let stmt = draw_statement(rng, &mut unique);
        plan[function].insert(at, stmt);
    }
    plan
}

/// `changes` statements, all different, each with its first literal changed.
fn edit_statements(plan: &Plan, rng: &mut Rng, changes: usize) -> Plan {
    let mut plan = plan.clone();
    let mut chosen: BTreeSet<(usize, usize)> = BTreeSet::new();
    while chosen.len() < changes {
        let function = rng.below(plan.len());
        let at = rng.below(plan[function].len());
        if chosen.insert((function, at)) {
            plan[function][at].edit = chosen.len() as u32;
        }
    }
    plan
}

/// `changes` statements, each in a different function, each moved to another
/// position in its function. A move that leaves the sequence of statements as
/// it was, because everything it passes is the same idiom, is drawn again.
fn move_statements(plan: &Plan, rng: &mut Rng, changes: usize) -> Plan {
    assert!(changes <= plan.len());
    let mut plan = plan.clone();
    let mut functions: Vec<usize> = (0..plan.len()).collect();
    for k in 0..changes {
        let pick = k + rng.below(functions.len() - k);
        functions.swap(k, pick);
        let function = functions[k];
        loop {
            let from = rng.below(plan[function].len());
            let to = rng.below(plan[function].len());
            let mut moved = plan[function].clone();
            let stmt = moved.remove(from);
            moved.insert(to, stmt);
            if moved != plan[function] {
                plan[function] = moved;
                break;
            }
        }
    }
    plan
}

fn hull_options() -> AlignOptions {
    AlignOptions::new(
        LEVEL,
        [Dimension::Structure, Dimension::Names, Dimension::Constants],
    )
}

/// What aligning one variant against the original gave.
struct Variant {
    name: &'static str,
    millis: u128,
    summary: Summary,
    gave_up_gaps: u32,
}

impl Variant {
    fn line(&self) -> String {
        let s = &self.summary;
        format!(
            "align {}: {} ms; only_left {} only_right {} moved {} own {} below {} gave_up_gaps {}",
            self.name,
            self.millis,
            s.only_left,
            s.only_right,
            s.moved,
            s.own,
            s.below,
            self.gave_up_gaps
        )
    }
}

fn align_variant(name: &'static str, left: &Built, right: &Built) -> Variant {
    let options = hull_options();
    let (l, r) = (
        prepare(left.graph.clone(), &options).unwrap(),
        prepare(right.graph.clone(), &options).unwrap(),
    );
    let started = Instant::now();
    let a = align(&l, &r).unwrap();
    let millis = started.elapsed().as_millis();
    let compared: BTreeSet<Dimension> = options.matching.clone();
    let d = classify(&l, &r, &a, &compared);
    Variant {
        name,
        millis,
        summary: d.summary,
        gave_up_gaps: a.gave_up_gaps,
    }
}

/// The three variants of one program: `changes` statements inserted, edited and
/// moved. The numbers of every variant are printed (`--nocapture`) before any is
/// checked.
fn check_repeated_idioms(
    functions: usize,
    lengths: (usize, usize),
    changes: usize,
) -> [Variant; 3] {
    let mut rng = Rng(0x5EED_C0DE_0F48_554C);
    let (plan, unique) = draw_plan(&mut rng, functions, lengths);
    let original = build_plan(&plan);
    let size = original.graph.nodes.len();
    let statements = count_statements(&plan);

    let inserted = build_plan(&insert_statements(&plan, &mut rng, unique, changes));
    let edited = build_plan(&edit_statements(&plan, &mut rng, changes));
    let moved = build_plan(&move_statements(&plan, &mut rng, changes));
    let inserted_nodes = inserted.graph.nodes.len() - size;
    assert_eq!(edited.graph.nodes.len(), size);
    assert_eq!(moved.graph.nodes.len(), size);

    let variants = [
        align_variant("inserted", &original, &inserted),
        align_variant("edited", &original, &edited),
        align_variant("moved", &original, &moved),
    ];
    println!(
        "{size} nodes, {statements} statements in {functions} functions; \
         {changes} statements inserted ({inserted_nodes} nodes), edited, moved"
    );
    for variant in &variants {
        println!("{}", variant.line());
    }

    let [insert, edit, shift] = &variants;
    // (a) Exactly the inserted nodes are one-sided, on the right.
    assert_eq!(
        insert.summary.only_right as usize,
        inserted_nodes,
        "{}",
        insert.line()
    );
    assert_eq!(insert.summary.only_left, 0, "{}", insert.line());
    // (b) Exactly the edited literals differ, and nothing is one-sided.
    assert_eq!(edit.summary.own as usize, changes, "{}", edit.line());
    assert_eq!(
        edit.summary.only_left + edit.summary.only_right,
        0,
        "{}",
        edit.line()
    );
    // (c) Nothing is one-sided, and each moved statement is reported as moved.
    assert_eq!(
        shift.summary.only_left + shift.summary.only_right,
        0,
        "{}",
        shift.line()
    );
    assert!(shift.summary.moved as usize >= changes, "{}", shift.line());
    variants
}

/// The behaviour of the matcher on repeated idioms, on a program of a few
/// hundred nodes.
#[test]
fn repeated_idioms_are_matched_in_a_small_program() {
    let [insert, edit, shift] = check_repeated_idioms(6, (14, 20), 3);
    assert_eq!(
        insert.gave_up_gaps + edit.gave_up_gaps + shift.gave_up_gaps,
        0
    );
}

/// About 20,000 nodes: 110 functions of 30 to 50 statements, with 1 percent of
/// the statements inserted, edited and moved, `cargo test --release -- --ignored
/// --nocapture`.
#[test]
#[ignore = "benchmark: run with --release -- --ignored --nocapture"]
fn align_a_hull_like_program_with_repeated_idioms() {
    let [insert, edit, shift] = check_repeated_idioms(110, (30, 50), 44);
    assert_eq!(
        insert.gave_up_gaps + edit.gave_up_gaps + shift.gave_up_gaps,
        0
    );
}
