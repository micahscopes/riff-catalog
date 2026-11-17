//! The scoped digest: the worked examples and the minimal cases of the design
//! report on binding-aware per-node digests (sections 7 and 9), each with the result
//! the report gives.
//!
//! Notation. Graphs are built from a list of nodes `(name, kind)`, child links
//! `(parent, label, ordinal, child)` and references `(source, label, target)`;
//! every reference has the role `reference`. Digests are the Structure
//! dimension under free keys unless a test says otherwise. A "flag" is
//! `ScopedDigest::residual`.

use riff_catalog_core::*;
use riff_catalog_exact as exact;

const DIM: Dimension = Dimension::Structure;

fn policy(keys: Keys) -> HashPolicy {
    HashPolicy::new("scoped-test/1", keys).unwrap()
}

fn key(name: &str) -> NodeKey {
    NodeKey::entity(EntityKey::new("t.node", "o", name).unwrap())
}

fn graph_key() -> GraphKey {
    GraphKey::new(EntityKey::new("t.g", "o", "g").unwrap(), "g").unwrap()
}

type Nodes<'a> = &'a [(&'a str, &'a str)];
type Children<'a> = &'a [(&'a str, &'a str, u32, &'a str)];
type Refs<'a> = &'a [(&'a str, &'a str, &'a str)];

fn build(nodes: Nodes, children: Children, refs: Refs) -> Graph {
    let mut g = Graph::new(graph_key());
    for (name, kind) in nodes {
        g.add_node(key(name), *kind).unwrap();
    }
    for (parent, label, ordinal, child) in children {
        g.add_child(&key(parent), *label, *ordinal, &key(child))
            .unwrap();
    }
    for (source, label, target) in refs {
        g.add_edge(&key(source), *label, &key(target), EdgeRole::Reference)
            .unwrap();
    }
    g
}

/// The scoped digests of a graph.
struct Sc {
    all: ScopedDigests,
}

impl Sc {
    fn of(g: &Graph, keys: Keys, dims: &[Dimension]) -> Self {
        let request =
            DigestRequest::new(g.graph_key.clone(), policy(keys), dims.iter().copied()).unwrap();
        Self {
            all: scoped_digests(&request, g).unwrap(),
        }
    }

    fn node(&self, name: &str) -> &ScopedNode {
        &self.all.nodes[&key(name)]
    }

    fn at(&self, name: &str, dimension: Dimension) -> &ScopedDigest {
        self.node(name)
            .digest(dimension)
            .unwrap_or_else(|| panic!("{name} has no scoped digest"))
    }

    fn d(&self, name: &str) -> Digest {
        self.at(name, DIM).digest
    }

    fn flag(&self, name: &str) -> bool {
        self.at(name, DIM).residual
    }

    fn graph(&self) -> &ScopedDigest {
        self.all
            .graph
            .digest(DIM)
            .expect("the graph digest is available")
    }
}

fn sc(nodes: Nodes, children: Children, refs: Refs) -> Sc {
    Sc::of(&build(nodes, children, refs), Keys::Free, &[DIM])
}

/// Whether two graphs are isomorphic as graphs of kinds, child links with slots
/// and references, by the exact canonicaliser (the oracle does not trust the
/// digests for this).
fn isomorphic(a: &Graph, b: &Graph) -> bool {
    fn exact_graph(g: &Graph) -> exact::Graph {
        let keys: Vec<&NodeKey> = g.nodes.keys().collect();
        let index = |k: &NodeKey| keys.iter().position(|x| *x == k).unwrap();
        let labels = keys
            .iter()
            .map(|k| g.nodes[*k].kind.as_str().to_string())
            .collect();
        let mut edges: Vec<exact::Edge> = g
            .children
            .iter()
            .map(|c| exact::Edge {
                from: index(&c.parent),
                to: index(&c.child),
                role: format!("child:{}:{}", c.label.as_str(), c.ordinal),
            })
            .collect();
        edges.extend(
            g.edges
                .iter()
                .filter(|e| e.role != EdgeRole::Origin)
                .map(|e| exact::Edge {
                    from: index(&e.source),
                    to: index(&e.target),
                    role: format!("ref:{}:{}", e.role.as_str(), e.label.as_str()),
                }),
        );
        edges.sort();
        exact::Graph { labels, edges }
    }
    let canonical = |g: &Graph| match exact::canonicalize(&exact_graph(g), exact::Budget::default())
    {
        exact::Outcome::Exact { canonical, .. } => canonical,
        other => panic!("the exact canonicaliser gave no answer: {other:?}"),
    };
    canonical(a) == canonical(b)
}

// ---------------------------------------------------------------------------
// Section 7: worked examples.

/// `let a; let b; a := b` (`lhs = "a"`, `rhs = "b"` as the targets of the two
/// uses) and `let a; let b; b := a`, with the node names of section 7.1.
fn function_ab(lhs: &str, rhs: &str) -> Graph {
    build(
        &[
            ("fn", "hull.fn"),
            ("ret", "hull.ty"),
            ("a", "hull.let"),
            ("at", "hull.ty"),
            ("b", "hull.let"),
            ("bt", "hull.ty"),
            ("as", "hull.assign"),
            ("l", "hull.var"),
            ("r", "hull.var"),
        ],
        &[
            ("fn", "ret", 0, "ret"),
            ("fn", "stmt", 0, "a"),
            ("a", "type", 0, "at"),
            ("fn", "stmt", 1, "b"),
            ("b", "type", 0, "bt"),
            ("fn", "stmt", 2, "as"),
            ("as", "lhs", 0, "l"),
            ("as", "rhs", 0, "r"),
        ],
        &[("l", "binds", lhs), ("r", "binds", rhs)],
    )
}

#[test]
fn example_7_1_assignment_of_two_outside_variables() {
    let g1 = function_ab("a", "b");
    let g2 = function_ab("b", "a");
    let (one, two) = (
        Sc::of(&g1, Keys::Free, &[DIM]),
        Sc::of(&g2, Keys::Free, &[DIM]),
    );

    // Equal at the types, the lets, the uses and the assignment.
    for name in ["ret", "at", "bt", "a", "b", "l", "r", "as"] {
        assert_eq!(one.d(name), two.d(name), "{name}");
        assert!(!one.flag(name) && !two.flag(name), "{name}");
    }
    // The two lets are equal but sit in different slots, so they are not twins.
    assert_eq!(one.d("a"), one.d("b"));
    // The two uses are equal (one reference leaving, to one outside target).
    assert_eq!(one.d("l"), one.d("r"));
    // Different at the function node, which is the lowest common ancestor of
    // the two references, and nowhere below it.
    assert_ne!(one.d("fn"), two.d("fn"));
    // The graph digest has one child, no record and no outgoing reference, so
    // it separates exactly what the function digest separates. It is the
    // digest of the virtual root and has its own tag, so it is a different
    // value from the digest of the function.
    assert_ne!(one.graph().digest, two.graph().digest);
    assert_ne!(one.graph().digest, one.d("fn"));
    assert!(!one.graph().residual && !two.graph().residual);
    // The same function again gives the same digests.
    let again = Sc::of(&function_ab("a", "b"), Keys::Free, &[DIM]);
    assert_eq!(again.d("fn"), one.d("fn"));
    assert_eq!(again.graph().digest, one.graph().digest);
    // They are different graphs.
    assert!(!isomorphic(&g1, &g2));
}

#[test]
fn example_7_1_assignment_of_one_variable_to_itself_differs_at_the_assignment() {
    let same = Sc::of(&function_ab("a", "a"), Keys::Free, &[DIM]);
    let other = Sc::of(&function_ab("a", "b"), Keys::Free, &[DIM]);
    // `a := a`: one class of two references. `a := b`: two classes of one.
    assert_eq!(same.d("l"), other.d("l"));
    assert_ne!(same.d("as"), other.d("as"));
}

/// `let a; let b; { a := b }`, in the layout of section 7.2.
fn block_ab(lhs: &str, rhs: &str) -> Graph {
    build(
        &[
            ("fn", "hull.fn"),
            ("ret", "hull.ty"),
            ("a", "hull.let"),
            ("at", "hull.ty"),
            ("b", "hull.let"),
            ("bt", "hull.ty"),
            ("blk", "hull.block"),
            ("as", "hull.assign"),
            ("l", "hull.var"),
            ("r", "hull.var"),
        ],
        &[
            ("fn", "ret", 0, "ret"),
            ("fn", "stmt", 0, "a"),
            ("a", "type", 0, "at"),
            ("fn", "stmt", 1, "b"),
            ("b", "type", 0, "bt"),
            ("fn", "stmt", 2, "blk"),
            ("blk", "stmt", 0, "as"),
            ("as", "lhs", 0, "l"),
            ("as", "rhs", 0, "r"),
        ],
        &[("l", "binds", lhs), ("r", "binds", rhs)],
    )
}

#[test]
fn example_7_2_a_use_in_a_nested_block_of_a_let_in_the_enclosing_body() {
    let ab = Sc::of(&block_ab("a", "b"), Keys::Free, &[DIM]);
    let ba = Sc::of(&block_ab("b", "a"), Keys::Free, &[DIM]);
    let aa = Sc::of(&block_ab("a", "a"), Keys::Free, &[DIM]);
    let flat = Sc::of(&function_ab("a", "b"), Keys::Free, &[DIM]);

    // The assignment is the same as in 7.1, and the block, where the two
    // references pass through unresolved, equals the block of `{ b := a }`.
    assert_eq!(ab.d("as"), flat.d("as"));
    assert_eq!(ab.d("blk"), ba.d("blk"));
    // `{ a := a }` has one class of two references.
    assert_ne!(ab.d("blk"), aa.d("blk"));
    // The function is where the references are resolved.
    assert_ne!(ab.d("fn"), ba.d("fn"));

    // The block digest does not depend on where the definitions are: another
    // order, more statements, a deeper body.
    let moved = Sc::of(
        &build(
            &[
                ("top", "hull.body"),
                ("pad", "hull.let"),
                ("b", "hull.let"),
                ("bt", "hull.ty"),
                ("a", "hull.let"),
                ("at", "hull.ty"),
                ("fn", "hull.fn"),
                ("blk", "hull.block"),
                ("as", "hull.assign"),
                ("l", "hull.var"),
                ("r", "hull.var"),
            ],
            &[
                ("top", "stmt", 0, "pad"),
                ("top", "stmt", 1, "b"),
                ("b", "type", 0, "bt"),
                ("top", "stmt", 2, "a"),
                ("a", "type", 0, "at"),
                ("top", "stmt", 3, "fn"),
                ("fn", "stmt", 0, "blk"),
                ("blk", "stmt", 0, "as"),
                ("as", "lhs", 0, "l"),
                ("as", "rhs", 0, "r"),
            ],
            &[("l", "binds", "a"), ("r", "binds", "b")],
        ),
        Keys::Free,
        &[DIM],
    );
    assert_eq!(moved.d("blk"), ab.d("blk"));

    // A block whose `let b` is inside it resolves one reference at the block.
    let inside = Sc::of(
        &build(
            &[
                ("blk", "hull.block"),
                ("b", "hull.let"),
                ("bt", "hull.ty"),
                ("as", "hull.assign"),
                ("l", "hull.var"),
                ("r", "hull.var"),
                ("a", "hull.let"),
            ],
            &[
                ("blk", "stmt", 0, "b"),
                ("b", "type", 0, "bt"),
                ("blk", "stmt", 1, "as"),
                ("as", "lhs", 0, "l"),
                ("as", "rhs", 0, "r"),
            ],
            &[("l", "binds", "a"), ("r", "binds", "b")],
        ),
        Keys::Free,
        &[DIM],
    );
    assert_ne!(inside.d("blk"), ab.d("blk"));
}

#[test]
fn example_7_3_recursion_through_a_local_function() {
    let local_fn = |callee: &str| {
        build(
            &[
                ("body", "hull.body"),
                ("g", "hull.local-fn"),
                ("x", "hull.arg"),
                ("xt", "hull.ty"),
                ("rt", "hull.ty"),
                ("ret", "hull.return"),
                ("call", "hull.call"),
                ("use", "hull.var"),
                ("h", "hull.local-fn"),
            ],
            &[
                ("body", "stmt", 0, "g"),
                ("g", "arg", 0, "x"),
                ("x", "type", 0, "xt"),
                ("g", "ret", 0, "rt"),
                ("g", "stmt", 0, "ret"),
                ("ret", "value", 0, "call"),
                ("call", "arg", 0, "use"),
                ("body", "stmt", 1, "h"),
            ],
            &[("call", "binds", callee), ("use", "binds", "x")],
        )
    };
    let own = Sc::of(&local_fn("g"), Keys::Free, &[DIM]);
    let other = Sc::of(&local_fn("h"), Keys::Free, &[DIM]);

    // Nothing is followed, so there is no cycle to handle. Below the function
    // the digests of the two are equal: the call refers outward in both.
    // Call: two groups of one (its own reference, and its argument's).
    assert_eq!(own.d("call"), other.d("call"));
    assert_eq!(own.d("ret"), other.d("ret"));
    // At the function node the call to itself is a record; a call to something
    // else leaves the function.
    assert_ne!(own.d("g"), other.d("g"));
    // The body holds both functions in both graphs: for the body, `h` is a
    // sibling, so the reference of the second graph resolves there.
    assert_ne!(own.d("body"), other.d("body"));
    assert!(!own.flag("g") && !other.flag("body"));

    // Two mutually recursive sibling functions: their two references are two
    // records at the common parent, and each function has one outgoing group.
    let mutual = build(
        &[
            ("body", "hull.body"),
            ("f", "hull.local-fn"),
            ("g", "hull.local-fn"),
            ("fc", "hull.call"),
            ("gc", "hull.call"),
        ],
        &[
            ("body", "stmt", 0, "f"),
            ("body", "stmt", 1, "g"),
            ("f", "stmt", 0, "fc"),
            ("g", "stmt", 0, "gc"),
        ],
        &[("fc", "binds", "g"), ("gc", "binds", "f")],
    );
    let mutual = Sc::of(&mutual, Keys::Free, &[DIM]);
    assert_eq!(mutual.d("f"), mutual.d("g"));
    assert_eq!(mutual.d("fc"), mutual.d("gc"));
    // Self-calls in both functions are a different program.
    let selfcalls = Sc::of(
        &build(
            &[
                ("body", "hull.body"),
                ("f", "hull.local-fn"),
                ("g", "hull.local-fn"),
                ("fc", "hull.call"),
                ("gc", "hull.call"),
            ],
            &[
                ("body", "stmt", 0, "f"),
                ("body", "stmt", 1, "g"),
                ("f", "stmt", 0, "fc"),
                ("g", "stmt", 0, "gc"),
            ],
            &[("fc", "binds", "f"), ("gc", "binds", "g")],
        ),
        Keys::Free,
        &[DIM],
    );
    assert_ne!(mutual.d("f"), selfcalls.d("f"));
    assert_ne!(mutual.d("body"), selfcalls.d("body"));
}

// ---------------------------------------------------------------------------
// Section 9: the fourteen minimal cases.

/// Case 1. `x := y` and `y := x` with both definitions outside the assignment.
#[test]
fn case_01_two_outside_variables_swapped() {
    let build_fn = |lhs: &str, rhs: &str| {
        build(
            &[
                ("fn", "fn"),
                ("x", "def"),
                ("y", "def"),
                ("as", "assign"),
                ("l", "use"),
                ("r", "use"),
            ],
            &[
                ("fn", "stmt", 0, "x"),
                ("fn", "stmt", 1, "y"),
                ("fn", "stmt", 2, "as"),
                ("as", "lhs", 0, "l"),
                ("as", "rhs", 0, "r"),
            ],
            &[("l", "binds", lhs), ("r", "binds", rhs)],
        )
    };
    let xy = Sc::of(&build_fn("x", "y"), Keys::Free, &[DIM]);
    let yx = Sc::of(&build_fn("y", "x"), Keys::Free, &[DIM]);
    assert_eq!(xy.d("as"), yx.d("as"));
    assert_ne!(xy.d("fn"), yx.d("fn"));
    assert_ne!(xy.graph().digest, yx.graph().digest);
}

/// Case 2. A pair of two uses of one outside target; a pair of uses of two
/// outside targets.
#[test]
fn case_02_pair_of_uses_of_one_target_and_of_two() {
    let one = sc(
        &[
            ("fn", "fn"),
            ("x", "def"),
            ("p", "pair"),
            ("u", "use"),
            ("v", "use"),
        ],
        &[
            ("fn", "d", 0, "x"),
            ("fn", "p", 0, "p"),
            ("p", "e", 0, "u"),
            ("p", "e", 1, "v"),
        ],
        &[("u", "binds", "x"), ("v", "binds", "x")],
    );
    let two = sc(
        &[
            ("fn", "fn"),
            ("x", "def"),
            ("y", "def"),
            ("p", "pair"),
            ("u", "use"),
            ("v", "use"),
        ],
        &[
            ("fn", "d", 0, "x"),
            ("fn", "d", 1, "y"),
            ("fn", "p", 0, "p"),
            ("p", "e", 0, "u"),
            ("p", "e", 1, "v"),
        ],
        &[("u", "binds", "x"), ("v", "binds", "y")],
    );
    assert_eq!(one.d("u"), two.d("u"));
    assert_eq!(one.d("v"), two.d("v"));
    assert_ne!(one.d("p"), two.d("p"));
}

/// Case 3. A use with a reference and a use without.
#[test]
fn case_03_a_use_with_a_reference_and_a_use_without() {
    let with = sc(
        &[("fn", "fn"), ("x", "def"), ("u", "use")],
        &[("fn", "d", 0, "x"), ("fn", "u", 0, "u")],
        &[("u", "binds", "x")],
    );
    let without = sc(
        &[("fn", "fn"), ("x", "def"), ("u", "use")],
        &[("fn", "d", 0, "x"), ("fn", "u", 0, "u")],
        &[],
    );
    assert_ne!(with.d("u"), without.d("u"));
    assert_ne!(with.d("fn"), without.d("fn"));
}

/// Case 4. A call referring to its enclosing function; the same call referring
/// to a sibling function.
#[test]
fn case_04_a_call_to_its_enclosing_function_and_to_a_sibling() {
    let nodes: Nodes = &[("top", "body"), ("f", "fn"), ("g", "fn"), ("c", "call")];
    let children: Children = &[
        ("top", "s", 0, "f"),
        ("top", "s", 1, "g"),
        ("f", "s", 0, "c"),
    ];
    let enclosing = sc(nodes, children, &[("c", "binds", "f")]);
    let sibling = sc(nodes, children, &[("c", "binds", "g")]);
    assert_eq!(enclosing.d("c"), sibling.d("c"));
    assert_ne!(enclosing.d("f"), sibling.d("f"));
    assert_ne!(enclosing.d("top"), sibling.d("top"));
}

/// Case 5. A reference to the parent; a reference to the grandparent.
#[test]
fn case_05_a_reference_to_the_parent_and_to_the_grandparent() {
    let nodes: Nodes = &[("gp", "gp"), ("p", "p"), ("u", "use")];
    let children: Children = &[("gp", "c", 0, "p"), ("p", "c", 0, "u")];
    let to_parent = sc(nodes, children, &[("u", "binds", "p")]);
    let to_grandparent = sc(nodes, children, &[("u", "binds", "gp")]);
    // The use refers outward in both.
    assert_eq!(to_parent.d("u"), to_grandparent.d("u"));
    // At the parent: a record with target position 0 and nothing leaving, or
    // one reference leaving.
    assert_ne!(to_parent.d("p"), to_grandparent.d("p"));
    // At the grandparent: nothing above the parent in the first case; the
    // record sits here in the second.
    assert_ne!(to_parent.d("gp"), to_grandparent.d("gp"));
    // A reference to the use's own parent is not the same as to the use itself.
    let to_self = sc(nodes, children, &[("u", "binds", "u")]);
    assert_ne!(to_self.d("u"), to_parent.d("u"));
    assert_ne!(to_self.d("p"), to_parent.d("p"));
}

/// Case 6. One source with two same-label references to two outside targets;
/// the same with both to one target.
#[test]
fn case_06_two_references_to_two_targets_and_to_one() {
    let nodes: Nodes = &[("fn", "fn"), ("x", "def"), ("y", "def"), ("u", "use")];
    let children: Children = &[
        ("fn", "d", 0, "x"),
        ("fn", "d", 1, "y"),
        ("fn", "u", 0, "u"),
    ];
    let two = sc(nodes, children, &[("u", "m", "x"), ("u", "m", "y")]);
    let one = sc(nodes, children, &[("u", "m", "x"), ("u", "m", "x")]);
    // {{m},{m}} against {{m,m}}.
    assert_ne!(two.d("u"), one.d("u"));
    assert_ne!(two.d("fn"), one.d("fn"));
    // Which of the two targets does not matter for the use alone.
    let other = sc(nodes, children, &[("u", "m", "y"), ("u", "m", "x")]);
    assert_eq!(two.d("u"), other.d("u"));
    assert_eq!(two.d("fn"), other.d("fn"));
}

/// Case 7. Statement 0 referring to statement 1; statement 1 referring to
/// statement 0.
#[test]
fn case_07_statement_zero_refers_to_one_and_the_reverse() {
    let nodes: Nodes = &[("body", "body"), ("s0", "stmt"), ("s1", "stmt")];
    let children: Children = &[("body", "s", 0, "s0"), ("body", "s", 1, "s1")];
    let forward = sc(nodes, children, &[("s0", "r", "s1")]);
    let backward = sc(nodes, children, &[("s1", "r", "s0")]);
    assert_ne!(forward.d("body"), backward.d("body"));
    // Each statement alone: one reference leaving, or none.
    assert_ne!(forward.d("s0"), forward.d("s1"));
    assert_eq!(forward.d("s0"), backward.d("s1"));
    assert_eq!(forward.d("s1"), backward.d("s0"));
}

/// Case 8. An unordered group of identical leaves with no references, in two
/// input orders.
#[test]
fn case_08_an_unordered_group_of_identical_leaves() {
    let a = sc(
        &[("p", "p"), ("l1", "leaf"), ("l2", "leaf"), ("l3", "leaf")],
        &[
            ("p", "c", 0, "l1"),
            ("p", "c", 0, "l2"),
            ("p", "c", 0, "l3"),
        ],
        &[],
    );
    let b = sc(
        &[("p", "p"), ("l1", "leaf"), ("l2", "leaf"), ("l3", "leaf")],
        &[
            ("p", "c", 0, "l3"),
            ("p", "c", 0, "l1"),
            ("p", "c", 0, "l2"),
        ],
        &[],
    );
    assert_eq!(a.d("p"), b.d("p"));
    assert_eq!(a.graph().digest, b.graph().digest);
    assert!(!a.flag("p") && !b.flag("p"));
    assert!(!a.graph().residual && !b.graph().residual);
    // Three leaves are not two.
    let two = sc(
        &[("p", "p"), ("l1", "leaf"), ("l2", "leaf")],
        &[("p", "c", 0, "l1"), ("p", "c", 0, "l2")],
        &[],
    );
    assert_ne!(a.d("p"), two.d("p"));
}

/// Case 9. Unordered twins `s1`, `s2` with `s1 -> A`, `s2 -> B` for ordered
/// siblings `A`, `B`; the same with the targets swapped.
#[test]
fn case_09_twins_with_one_reference_each_swapped() {
    let nodes: Nodes = &[("p", "p"), ("s1", "s"), ("s2", "s"), ("a", "t"), ("b", "t")];
    let children: Children = &[
        ("p", "s", 0, "s1"),
        ("p", "s", 0, "s2"),
        ("p", "t", 0, "a"),
        ("p", "t", 1, "b"),
    ];
    let straight = build(nodes, children, &[("s1", "r", "a"), ("s2", "r", "b")]);
    let crossed = build(nodes, children, &[("s1", "r", "b"), ("s2", "r", "a")]);
    let (straight_sc, crossed_sc) = (
        Sc::of(&straight, Keys::Free, &[DIM]),
        Sc::of(&crossed, Keys::Free, &[DIM]),
    );
    // The graphs are isomorphic (exchange s1 and s2), the digests are equal,
    // and the flag is set on both: exact by certificate B, flagged by the
    // definition.
    assert!(isomorphic(&straight, &crossed));
    assert_eq!(straight_sc.d("p"), crossed_sc.d("p"));
    assert!(straight_sc.flag("p") && crossed_sc.flag("p"));
    assert_eq!(straight_sc.graph().digest, crossed_sc.graph().digest);
    assert!(straight_sc.graph().residual && crossed_sc.graph().residual);
    // A twin alone is not flagged: its reference leaves it, and nothing is
    // blurred relative to it.
    assert!(!straight_sc.flag("s1"));
    // Both targets the same leaf is a different graph, and is told apart.
    let both = Sc::of(
        &build(nodes, children, &[("s1", "r", "a"), ("s2", "r", "a")]),
        Keys::Free,
        &[DIM],
    );
    assert_ne!(both.d("p"), straight_sc.d("p"));
}

/// Case 10. Unordered twins with two references each: `t1 -> (A, X)`,
/// `t2 -> (B, Y)`, and crossed: `t1 -> (A, Y)`, `t2 -> (B, X)`.
#[test]
fn case_10_twins_with_two_references_each_crossed() {
    let nodes: Nodes = &[
        ("p", "p"),
        ("t1", "t"),
        ("t2", "t"),
        ("a", "a"),
        ("b", "b"),
        ("x", "x"),
        ("y", "y"),
    ];
    let children: Children = &[
        ("p", "t", 0, "t1"),
        ("p", "t", 0, "t2"),
        ("p", "a", 0, "a"),
        ("p", "b", 0, "b"),
        ("p", "x", 0, "x"),
        ("p", "y", 0, "y"),
    ];
    let straight = build(
        nodes,
        children,
        &[
            ("t1", "r", "a"),
            ("t1", "r", "x"),
            ("t2", "r", "b"),
            ("t2", "r", "y"),
        ],
    );
    let crossed = build(
        nodes,
        children,
        &[
            ("t1", "r", "a"),
            ("t1", "r", "y"),
            ("t2", "r", "b"),
            ("t2", "r", "x"),
        ],
    );
    let (s, c) = (
        Sc::of(&straight, Keys::Free, &[DIM]),
        Sc::of(&crossed, Keys::Free, &[DIM]),
    );
    // Not isomorphic, equal digests, both flagged: the shape of a phi node.
    assert!(!isomorphic(&straight, &crossed));
    assert_eq!(s.d("p"), c.d("p"));
    assert_eq!(s.graph().digest, c.graph().digest);
    assert!(s.flag("p") && c.flag("p"));
    assert!(s.graph().residual && c.graph().residual);
}

/// Case 11. Two unordered groups of four, joined by references forming an
/// 8-cycle against two 4-cycles (example 3 of section 7.3 of the canonicalization review).
#[test]
fn case_11_an_eight_cycle_against_two_four_cycles() {
    let nodes: Nodes = &[
        ("r", "r"),
        ("a1", "leaf"),
        ("a2", "leaf"),
        ("a3", "leaf"),
        ("a4", "leaf"),
        ("b1", "leaf"),
        ("b2", "leaf"),
        ("b3", "leaf"),
        ("b4", "leaf"),
    ];
    let children: Children = &[
        ("r", "a", 0, "a1"),
        ("r", "a", 0, "a2"),
        ("r", "a", 0, "a3"),
        ("r", "a", 0, "a4"),
        ("r", "b", 0, "b1"),
        ("r", "b", 0, "b2"),
        ("r", "b", 0, "b3"),
        ("r", "b", 0, "b4"),
    ];
    let eight = build(
        nodes,
        children,
        &[
            ("a1", "e", "b1"),
            ("a1", "e", "b2"),
            ("a2", "e", "b2"),
            ("a2", "e", "b3"),
            ("a3", "e", "b3"),
            ("a3", "e", "b4"),
            ("a4", "e", "b4"),
            ("a4", "e", "b1"),
        ],
    );
    let fours = build(
        nodes,
        children,
        &[
            ("a1", "e", "b1"),
            ("a1", "e", "b2"),
            ("a2", "e", "b1"),
            ("a2", "e", "b2"),
            ("a3", "e", "b3"),
            ("a3", "e", "b4"),
            ("a4", "e", "b3"),
            ("a4", "e", "b4"),
        ],
    );
    assert!(!isomorphic(&eight, &fours));
    let (e, f) = (
        Sc::of(&eight, Keys::Free, &[DIM]),
        Sc::of(&fours, Keys::Free, &[DIM]),
    );
    assert_eq!(e.d("r"), f.d("r"));
    assert_eq!(e.graph().digest, f.graph().digest);
    assert!(e.flag("r") && f.flag("r"));
    assert!(e.graph().residual && f.graph().residual);
}

/// Case 12. A reference added from outside into a subtree changes no digest
/// inside that subtree.
#[test]
fn case_12_a_reference_into_a_subtree_from_outside() {
    let nodes: Nodes = &[
        ("top", "top"),
        ("sub", "sub"),
        ("leaf", "leaf"),
        ("deep", "leaf"),
        ("other", "other"),
    ];
    let children: Children = &[
        ("top", "s", 0, "sub"),
        ("sub", "c", 0, "leaf"),
        ("leaf", "c", 0, "deep"),
        ("top", "s", 1, "other"),
    ];
    let before = sc(nodes, children, &[]);
    let after = sc(nodes, children, &[("other", "r", "deep")]);
    for name in ["sub", "leaf", "deep"] {
        assert_eq!(before.d(name), after.d(name), "{name}");
    }
    // The source and the lowest common ancestor change.
    assert_ne!(before.d("other"), after.d("other"));
    assert_ne!(before.d("top"), after.d("top"));
    // Re-pointing it to another node of the same subtree changes none either.
    let repointed = sc(nodes, children, &[("other", "r", "leaf")]);
    for name in ["sub", "leaf", "deep", "other"] {
        assert_eq!(after.d(name), repointed.d(name), "{name}");
    }
    assert_ne!(after.d("top"), repointed.d("top"));
}

/// Case 13. Two identical roots each with a self-loop; the same roots referring
/// to each other (example 1 of section 7.3 of the canonicalization review).
#[test]
fn case_13_two_roots_with_self_loops_and_two_roots_referring_to_each_other() {
    let nodes: Nodes = &[("r1", "r"), ("r2", "r")];
    let loops = build(nodes, &[], &[("r1", "e", "r1"), ("r2", "e", "r2")]);
    let mutual = build(nodes, &[], &[("r1", "e", "r2"), ("r2", "e", "r1")]);
    assert!(!isomorphic(&loops, &mutual));
    let (l, m) = (
        Sc::of(&loops, Keys::Free, &[DIM]),
        Sc::of(&mutual, Keys::Free, &[DIM]),
    );
    // A self-loop is a record inside the root's digest; the mutual references
    // leave each root, and meet at the virtual root.
    assert_ne!(l.d("r1"), m.d("r1"));
    assert_ne!(l.graph().digest, m.graph().digest);
    assert!(
        !l.graph().residual,
        "self-loops of twin roots are resolved inside the roots"
    );
    assert!(
        m.graph().residual,
        "the references between twin roots are blurred"
    );
    assert_eq!(l.d("r1"), l.d("r2"));
    assert_eq!(m.d("r1"), m.d("r2"));
}

/// Case 14. A node with two parents: the fold reports unavailable.
#[test]
fn case_14_a_node_with_two_parents_is_unavailable() {
    let g = build(
        &[
            ("top", "top"),
            ("p", "p"),
            ("q", "q"),
            ("shared", "s"),
            ("under", "u"),
            ("alone", "a"),
        ],
        &[
            ("top", "c", 0, "p"),
            ("top", "c", 1, "q"),
            ("p", "c", 0, "shared"),
            ("q", "c", 0, "shared"),
            ("shared", "c", 0, "under"),
            ("top", "c", 2, "alone"),
        ],
        &[],
    );
    let result = Sc::of(&g, Keys::Free, &[DIM]);
    // The node, and everything that reaches it, is unavailable and names it.
    for name in ["shared", "p", "q", "top"] {
        assert_eq!(
            result.node(name).unavailable(),
            Some(&ScopedUnavailable::MultipleParents {
                node: key("shared")
            }),
            "{name}"
        );
    }
    assert!(result.node("top").digest(DIM).is_none());
    // The nodes below it and beside it have digests of their own.
    assert!(result.node("under").digest(DIM).is_some());
    assert!(result.node("alone").digest(DIM).is_some());
    // The graph has none.
    assert_eq!(
        result.all.graph.unavailable(),
        Some(&ScopedUnavailable::MultipleParents {
            node: key("shared")
        })
    );
    // The same link twice is two incoming links.
    let twice = build(
        &[("p", "p"), ("c", "c")],
        &[("p", "x", 0, "c"), ("p", "x", 0, "c")],
        &[],
    );
    let twice = Sc::of(&twice, Keys::Free, &[DIM]);
    assert!(twice.node("c").unavailable().is_some());
    assert!(twice.node("p").unavailable().is_some());
}

#[test]
fn a_cycle_of_child_links_is_unavailable_and_what_hangs_off_it_is_not() {
    let g = build(
        &[
            ("a", "n"),
            ("b", "n"),
            ("c", "n"),
            ("top", "n"),
            ("tail", "n"),
        ],
        &[
            ("a", "c", 0, "b"),
            ("b", "c", 0, "c"),
            ("c", "c", 0, "a"),
            ("top", "c", 0, "tail"),
        ],
        &[],
    );
    let result = Sc::of(&g, Keys::Free, &[DIM]);
    for name in ["a", "b", "c"] {
        assert_eq!(
            result.node(name).unavailable(),
            Some(&ScopedUnavailable::ChildCycle { node: key("a") }),
            "{name}"
        );
    }
    assert!(result.node("top").digest(DIM).is_some());
    assert!(result.node("tail").digest(DIM).is_some());
    assert!(result.all.graph.unavailable().is_some());
    // A node that is its own child.
    let own = build(&[("a", "n")], &[("a", "c", 0, "a")], &[]);
    assert!(
        Sc::of(&own, Keys::Free, &[DIM])
            .node("a")
            .unavailable()
            .is_some()
    );
}

// ---------------------------------------------------------------------------
// Other properties of the definition.

#[test]
fn an_empty_graph_has_a_graph_digest() {
    let empty = Sc::of(&Graph::new(graph_key()), Keys::Free, &[DIM]);
    assert!(empty.all.nodes.is_empty());
    assert!(!empty.graph().residual);
    let one = sc(&[("a", "n")], &[], &[]);
    assert_ne!(empty.graph().digest, one.graph().digest);
}

#[test]
fn dependency_edges_are_references_and_origin_edges_are_not() {
    let nodes: Nodes = &[("top", "top"), ("s", "s"), ("t", "t"), ("u", "u")];
    let children: Children = &[
        ("top", "c", 0, "s"),
        ("top", "c", 1, "t"),
        ("top", "c", 2, "u"),
    ];
    let mut to_t = build(nodes, children, &[]);
    to_t.add_edge(&key("s"), "d", &key("t"), EdgeRole::Dependency)
        .unwrap();
    let mut to_u = build(nodes, children, &[]);
    to_u.add_edge(&key("s"), "d", &key("u"), EdgeRole::Dependency)
        .unwrap();
    let (a, b) = (
        Sc::of(&to_t, Keys::Free, &[DIM]),
        Sc::of(&to_u, Keys::Free, &[DIM]),
    );
    assert_eq!(a.d("s"), b.d("s"));
    assert_ne!(a.d("top"), b.d("top"));

    // An origin edge is provenance only: it changes nothing.
    let plain = Sc::of(&build(nodes, children, &[]), Keys::Free, &[DIM]);
    let mut with_origin = build(nodes, children, &[]);
    with_origin
        .add_edge(&key("s"), "from", &key("t"), EdgeRole::Origin)
        .unwrap();
    let with_origin = Sc::of(&with_origin, Keys::Free, &[DIM]);
    for name in ["top", "s", "t", "u"] {
        assert_eq!(plain.d(name), with_origin.d(name), "{name}");
    }
    assert_eq!(plain.graph().digest, with_origin.graph().digest);

    // The role of a reference is part of the record.
    let mut data = build(nodes, children, &[]);
    data.add_edge(&key("s"), "d", &key("t"), EdgeRole::Data)
        .unwrap();
    assert_ne!(Sc::of(&data, Keys::Free, &[DIM]).d("s"), a.d("s"));
}

#[test]
fn free_keys_forget_names_and_bound_keys_do_not() {
    let nodes: Nodes = &[("p", "p"), ("x", "leaf"), ("y", "leaf")];
    let children: Children = &[("p", "a", 0, "x"), ("p", "b", 0, "y")];
    let g = build(nodes, children, &[]);
    let free = Sc::of(&g, Keys::Free, &[DIM]);
    assert_eq!(free.d("x"), free.d("y"));
    let bound = Sc::of(&g, Keys::Bound, &[DIM]);
    assert_ne!(bound.d("x"), bound.d("y"));
    // The same graph under other keys: free digests agree, bound ones do not.
    let renamed = build(
        &[("p", "p"), ("m", "leaf"), ("n", "leaf")],
        &[("p", "a", 0, "m"), ("p", "b", 0, "n")],
        &[],
    );
    assert_eq!(Sc::of(&renamed, Keys::Free, &[DIM]).d("p"), free.d("p"));
    assert_ne!(Sc::of(&renamed, Keys::Bound, &[DIM]).d("p"), bound.d("p"));
    // The header commits to the keys mode.
    assert_ne!(free.d("p"), bound.d("p"));
}

#[test]
fn a_dimension_digest_ignores_the_facts_of_other_dimensions() {
    let mut a = build(&[("p", "p"), ("x", "leaf")], &[("p", "c", 0, "x")], &[]);
    let mut b = a.clone();
    a.add_field(&key("x"), Dimension::Names, "name", "one")
        .unwrap();
    b.add_field(&key("x"), Dimension::Names, "name", "two")
        .unwrap();
    let dims = [Dimension::Structure, Dimension::Names];
    let (sa, sb) = (Sc::of(&a, Keys::Free, &dims), Sc::of(&b, Keys::Free, &dims));
    assert_eq!(
        sa.at("p", Dimension::Structure),
        sb.at("p", Dimension::Structure)
    );
    assert_ne!(sa.at("p", Dimension::Names), sb.at("p", Dimension::Names));
    // The digests of a dimension do not depend on which others were requested.
    let only = Sc::of(&a, Keys::Free, &[Dimension::Names]);
    assert_eq!(only.at("p", Dimension::Names), sa.at("p", Dimension::Names));
    assert_eq!(
        only.all.graph.digest(Dimension::Names),
        sa.all.graph.digest(Dimension::Names)
    );
    assert!(only.all.graph.digest(Dimension::Structure).is_none());
}

#[test]
fn the_result_does_not_depend_on_the_order_of_the_input_or_on_the_keys() {
    let nodes: Nodes = &[
        ("p", "p"),
        ("s1", "s"),
        ("s2", "s"),
        ("a", "t"),
        ("b", "t"),
        ("u", "u"),
    ];
    let children: Children = &[
        ("p", "s", 0, "s1"),
        ("p", "s", 0, "s2"),
        ("p", "t", 0, "a"),
        ("p", "t", 1, "b"),
        ("a", "u", 0, "u"),
    ];
    let refs: Refs = &[
        ("s1", "r", "a"),
        ("s2", "r", "b"),
        ("u", "q", "p"),
        ("u", "q", "b"),
    ];
    let reference = Sc::of(&build(nodes, children, refs), Keys::Free, &[DIM]);

    // Shuffled links, and other keys for every node.
    let rename = |name: &str| format!("renamed-{}", name.chars().rev().collect::<String>());
    let mut g = Graph::new(graph_key());
    for (name, kind) in nodes.iter().rev() {
        g.add_node(key(&rename(name)), *kind).unwrap();
    }
    for (parent, label, ordinal, child) in children.iter().rev() {
        g.add_child(
            &key(&rename(parent)),
            *label,
            *ordinal,
            &key(&rename(child)),
        )
        .unwrap();
    }
    for (source, label, target) in refs.iter().rev() {
        g.add_edge(
            &key(&rename(source)),
            *label,
            &key(&rename(target)),
            EdgeRole::Reference,
        )
        .unwrap();
    }
    let shuffled = Sc::of(&g, Keys::Free, &[DIM]);
    for (name, _) in nodes {
        assert_eq!(
            reference.at(name, DIM).digest,
            shuffled.at(&rename(name), DIM).digest,
            "{name}"
        );
        assert_eq!(reference.flag(name), shuffled.flag(&rename(name)), "{name}");
    }
    assert_eq!(reference.graph(), shuffled.graph());
}

#[test]
fn a_deep_graph_does_not_use_the_stack() {
    // A chain of 100,000 nodes with a reference from the leaf to the root and
    // one from the middle to the leaf.
    let n = 100_000usize;
    let mut g = Graph::new(graph_key());
    let name = |i: usize| format!("n{i}");
    for i in 0..n {
        g.add_node(key(&name(i)), "n").unwrap();
    }
    for i in 1..n {
        g.add_child(&key(&name(i - 1)), "c", 0, &key(&name(i)))
            .unwrap();
    }
    g.add_edge(
        &key(&name(n - 1)),
        "up",
        &key(&name(0)),
        EdgeRole::Reference,
    )
    .unwrap();
    g.add_edge(
        &key(&name(n / 2)),
        "down",
        &key(&name(n - 1)),
        EdgeRole::Reference,
    )
    .unwrap();
    let result = Sc::of(&g, Keys::Free, &[DIM]);
    assert_eq!(result.all.nodes.len(), n);
    assert!(result.all.graph.digest(DIM).is_some());
    // The chain's nodes differ: each is at a different distance from the leaf.
    assert_ne!(result.d("n0"), result.d("n1"));
}

#[test]
fn the_result_reports_the_request_and_rejects_a_wrong_graph_key() {
    let g = build(&[("a", "n")], &[], &[]);
    let other = GraphKey::new(EntityKey::new("t.g", "o", "other").unwrap(), "other").unwrap();
    let request = DigestRequest::new(other, policy(Keys::Free), [DIM]).unwrap();
    assert!(matches!(
        scoped_digests(&request, &g),
        Err(CatalogError::GraphKeyMismatch { .. })
    ));
    let wrong_version = HashPolicy {
        schema_version: 99,
        ..policy(Keys::Free)
    };
    let request = DigestRequest::new(g.graph_key.clone(), wrong_version, [DIM]).unwrap();
    assert!(matches!(
        scoped_digests(&request, &g),
        Err(CatalogError::SchemaVersionMismatch { .. })
    ));
    let ok = DigestRequest::new(g.graph_key.clone(), policy(Keys::Free), [DIM]).unwrap();
    assert_eq!(
        scoped_digests(&ok, &g).unwrap().policy_id,
        policy(Keys::Free).policy_id()
    );
}
