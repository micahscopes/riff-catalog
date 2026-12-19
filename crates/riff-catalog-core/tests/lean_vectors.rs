//! Golden-vector dumper for the Lean lockstep spec (see `lean/README.md`).
//!
//! This is an ADDITIVE test: it changes no crate source and no Cargo.toml. When
//! run, it writes `lean/golden/vectors.json`, a versioned corpus of
//! `(input graph, policy) -> canonical digests` vectors that the Lean
//! executable spec (`lake exe check`) recomputes and compares byte for byte.
//!
//! Run explicitly to (re)generate the corpus:
//!   cargo test -p riff-catalog-core --test lean_vectors -- --ignored --nocapture
//!
//! An ordinary test in this file checks the other direction: the committed
//! corpus must be what the engine produces now.
//!
//! The corpus is emitted in a deliberately regular JSON shape so the Lean side
//! can parse it with a tiny purpose-built reader (no JSON dependency in Lean).
//! Each graph is described as a list of build "ops" (the same calls a producer
//! makes), so both languages construct the identical `Graph`. We also emit a
//! BLAKE3 known-answer section: the Rust `blake3` crate hashes the standard
//! reference inputs, pinning that the pure-Lean BLAKE3 matches the same library
//! riffcat actually ships.

use riff_catalog_core::{
    Address, AddressValue, Digest, DigestRequest, Dimension, DimensionDigests, EdgeRole, EntityKey,
    Facet, Graph, GraphKey, HashPolicy, Keys, NodeKey, digest_graph, facet_address_with_exactness,
    joint_passes, node_addresses,
};

const VECTORS_PATH: &str = "../../lean/golden/vectors.json";

/// JSON-escape a string (only the characters our identifiers can contain plus
/// the unit separator, which appears in canonical keys; serde-compatible).
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// A build op, serialized as a JSON object the Lean side replays. Node keys are
/// always "entity" keys here (kind, owner, local); that covers the corpus.
enum Op {
    Node {
        kind: String,
        owner: String,
        local: String,
        node_kind: String,
    },
    FieldU64 {
        owner: String,
        local: String,
        dim: Dimension,
        name: String,
        value: u64,
    },
    FieldI64 {
        owner: String,
        local: String,
        dim: Dimension,
        name: String,
        value: i64,
    },
    FieldText {
        owner: String,
        local: String,
        dim: Dimension,
        name: String,
        value: String,
    },
    FieldBool {
        owner: String,
        local: String,
        dim: Dimension,
        name: String,
        value: bool,
    },
    FieldBytes {
        owner: String,
        local: String,
        dim: Dimension,
        name: String,
        value: Vec<u8>,
    },
    Child {
        p: (String, String),
        label: String,
        ordinal: u32,
        c: (String, String),
    },
    Edge {
        s: (String, String),
        label: String,
        t: (String, String),
        role: EdgeRole,
    },
}

fn ek(kind: &str, owner: &str, local: &str) -> NodeKey {
    NodeKey::entity(EntityKey::new(kind, owner, local).unwrap())
}

impl Op {
    fn apply(&self, g: &mut Graph) {
        match self {
            Op::Node {
                kind,
                owner,
                local,
                node_kind,
            } => {
                g.add_node(ek(kind, owner, local), node_kind.as_str())
                    .unwrap();
            }
            Op::FieldU64 {
                owner,
                local,
                dim,
                name,
                value,
            } => {
                g.add_field(&ek("n", owner, local), *dim, name.as_str(), *value)
                    .unwrap();
            }
            Op::FieldI64 {
                owner,
                local,
                dim,
                name,
                value,
            } => {
                g.add_field(&ek("n", owner, local), *dim, name.as_str(), *value)
                    .unwrap();
            }
            Op::FieldText {
                owner,
                local,
                dim,
                name,
                value,
            } => {
                g.add_field(&ek("n", owner, local), *dim, name.as_str(), value.as_str())
                    .unwrap();
            }
            Op::FieldBool {
                owner,
                local,
                dim,
                name,
                value,
            } => {
                g.add_field(&ek("n", owner, local), *dim, name.as_str(), *value)
                    .unwrap();
            }
            Op::FieldBytes {
                owner,
                local,
                dim,
                name,
                value,
            } => {
                g.add_field(&ek("n", owner, local), *dim, name.as_str(), value.clone())
                    .unwrap();
            }
            Op::Child {
                p,
                label,
                ordinal,
                c,
            } => {
                g.add_child(
                    &ek("n", &p.0, &p.1),
                    label.as_str(),
                    *ordinal,
                    &ek("n", &c.0, &c.1),
                )
                .unwrap();
            }
            Op::Edge { s, label, t, role } => {
                g.add_edge(
                    &ek("n", &s.0, &s.1),
                    label.as_str(),
                    &ek("n", &t.0, &t.1),
                    *role,
                )
                .unwrap();
            }
        }
    }

    fn to_json(&self) -> String {
        let dim = |d: &Dimension| esc(d.as_str());
        match self {
            Op::Node {
                kind,
                owner,
                local,
                node_kind,
            } => format!(
                r#"{{"op":"node","kind":"{}","owner":"{}","local":"{}","node_kind":"{}"}}"#,
                esc(kind),
                esc(owner),
                esc(local),
                esc(node_kind)
            ),
            Op::FieldU64 {
                owner,
                local,
                dim: d,
                name,
                value,
            } => format!(
                r#"{{"op":"field","owner":"{}","local":"{}","dim":"{}","name":"{}","vkind":"u64","value":"{}"}}"#,
                esc(owner),
                esc(local),
                dim(d),
                esc(name),
                value
            ),
            Op::FieldI64 {
                owner,
                local,
                dim: d,
                name,
                value,
            } => format!(
                r#"{{"op":"field","owner":"{}","local":"{}","dim":"{}","name":"{}","vkind":"i64","value":"{}"}}"#,
                esc(owner),
                esc(local),
                dim(d),
                esc(name),
                value
            ),
            Op::FieldText {
                owner,
                local,
                dim: d,
                name,
                value,
            } => format!(
                r#"{{"op":"field","owner":"{}","local":"{}","dim":"{}","name":"{}","vkind":"text","value":"{}"}}"#,
                esc(owner),
                esc(local),
                dim(d),
                esc(name),
                esc(value)
            ),
            Op::FieldBool {
                owner,
                local,
                dim: d,
                name,
                value,
            } => format!(
                r#"{{"op":"field","owner":"{}","local":"{}","dim":"{}","name":"{}","vkind":"bool","value":"{}"}}"#,
                esc(owner),
                esc(local),
                dim(d),
                esc(name),
                if *value { 1 } else { 0 }
            ),
            Op::FieldBytes {
                owner,
                local,
                dim: d,
                name,
                value,
            } => {
                let hex: String = value.iter().map(|b| format!("{:02x}", b)).collect();
                format!(
                    r#"{{"op":"field","owner":"{}","local":"{}","dim":"{}","name":"{}","vkind":"bytes","value":"{}"}}"#,
                    esc(owner),
                    esc(local),
                    dim(d),
                    esc(name),
                    hex
                )
            }
            Op::Child {
                p,
                label,
                ordinal,
                c,
            } => format!(
                r#"{{"op":"child","p_owner":"{}","p_local":"{}","label":"{}","ordinal":{},"c_owner":"{}","c_local":"{}"}}"#,
                esc(&p.0),
                esc(&p.1),
                esc(label),
                ordinal,
                esc(&c.0),
                esc(&c.1)
            ),
            Op::Edge { s, label, t, role } => format!(
                r#"{{"op":"edge","s_owner":"{}","s_local":"{}","label":"{}","t_owner":"{}","t_local":"{}","role":"{}"}}"#,
                esc(&s.0),
                esc(&s.1),
                esc(label),
                esc(&t.0),
                esc(&t.1),
                esc(role.as_str())
            ),
        }
    }
}

struct Vector {
    name: &'static str,
    graph_key: (&'static str, &'static str, &'static str, &'static str), // kind, owner, local, gk-local
    ops: Vec<Op>,
}

fn node(kind: &str, owner: &str, local: &str, nk: &str) -> Op {
    Op::Node {
        kind: kind.into(),
        owner: owner.into(),
        local: local.into(),
        node_kind: nk.into(),
    }
}
fn fu64(owner: &str, local: &str, d: Dimension, name: &str, v: u64) -> Op {
    Op::FieldU64 {
        owner: owner.into(),
        local: local.into(),
        dim: d,
        name: name.into(),
        value: v,
    }
}
fn fi64(owner: &str, local: &str, d: Dimension, name: &str, v: i64) -> Op {
    Op::FieldI64 {
        owner: owner.into(),
        local: local.into(),
        dim: d,
        name: name.into(),
        value: v,
    }
}
fn ftext(owner: &str, local: &str, d: Dimension, name: &str, v: &str) -> Op {
    Op::FieldText {
        owner: owner.into(),
        local: local.into(),
        dim: d,
        name: name.into(),
        value: v.into(),
    }
}
fn fbool(owner: &str, local: &str, d: Dimension, name: &str, v: bool) -> Op {
    Op::FieldBool {
        owner: owner.into(),
        local: local.into(),
        dim: d,
        name: name.into(),
        value: v,
    }
}
fn fbytes(owner: &str, local: &str, d: Dimension, name: &str, v: Vec<u8>) -> Op {
    Op::FieldBytes {
        owner: owner.into(),
        local: local.into(),
        dim: d,
        name: name.into(),
        value: v,
    }
}
fn child(po: &str, pl: &str, label: &str, ord: u32, co: &str, cl: &str) -> Op {
    Op::Child {
        p: (po.into(), pl.into()),
        label: label.into(),
        ordinal: ord,
        c: (co.into(), cl.into()),
    }
}
fn edge(so: &str, sl: &str, label: &str, to: &str, tl: &str, role: EdgeRole) -> Op {
    Op::Edge {
        s: (so.into(), sl.into()),
        label: label.into(),
        t: (to.into(), tl.into()),
        role,
    }
}

/// `n` deterministic bytes from a small linear congruential generator.
fn lcg_bytes(seed: u32, n: usize) -> Vec<u8> {
    let mut state = seed;
    (0..n)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect()
}

/// The build operations of the large test graph (45 nodes), which combines what
/// the small graphs show one at a time:
/// - a chain of 12 `block` nodes, each the only child of the one before;
/// - a `call` node with 10 ordered children, added in a shuffled order;
/// - fields in all five dimensions, among them a 3300-byte `bytes` field and an
///   1100-character text field on one node, so that the records of that node
///   span several 1024-byte BLAKE3 chunks (the graph-wide records span more);
/// - two cycles of `dependency` edges (3 and 5 nodes, the second with a chord),
///   edges from the chain, the fan and the first cycle into the others, and two
///   cycles of `reference` edges (3 and 4 nodes) that the components ignore;
/// - structurally identical sibling subtrees: three under distinct ordinals, and
///   two under the same label and ordinal, which free keys cannot tell apart.
fn large_mixed_ops() -> Vec<Op> {
    use Dimension::*;
    let o = "demo";
    let mut ops = vec![
        node("n", o, "root", "module"),
        ftext(o, "root", Names, "name", "large"),
    ];

    // The chain.
    const DEPTH: usize = 12;
    for i in 0..DEPTH {
        let id = format!("c{i}");
        ops.push(node("n", o, &id, "block"));
        ops.push(ftext(o, &id, Names, "name", &format!("block{i}")));
        ops.push(fu64(o, &id, Structure, "depth", i as u64));
        if i % 3 == 0 {
            ops.push(fu64(o, &id, Constants, "slot", (i * i) as u64));
        }
        if i == 0 {
            ops.push(child(o, "root", "body", 0, o, &id));
        } else {
            ops.push(child(o, &format!("c{}", i - 1), "next", 0, o, &id));
        }
    }

    // The fan: ten ordered children, attached in a shuffled order.
    ops.push(node("n", o, "fan", "call"));
    ops.push(child(o, "root", "call", 1, o, "fan"));
    let types = ["u8", "u16", "i64"];
    for k in 0..10usize {
        let id = format!("f{k}");
        ops.push(node("n", o, &id, "lit"));
        let v = if k % 2 == 0 {
            1000 * k as i64
        } else {
            -7919 * k as i64
        };
        ops.push(fi64(o, &id, Constants, "v", v));
        ops.push(ftext(o, &id, Types, "t", types[k % 3]));
    }
    ops.push(fbool(o, "f4", TraceEvents, "hot", true));
    ops.push(ftext(o, "f7", Names, "name", "na\u{ef}ve"));
    for k in 0..10usize {
        let slot = (k * 7) % 10;
        ops.push(child(o, "fan", "arg", slot as u32, o, &format!("f{slot}")));
    }

    // Identical sibling subtrees: three under distinct ordinals, then two under
    // one label and ordinal.
    let twin = |ops: &mut Vec<Op>, parent: &str, id: &str, ordinal: u32| {
        let inner = format!("{id}i");
        ops.push(node("n", o, id, "wrap"));
        ops.push(node("n", o, &inner, "leaf"));
        for n in [id, inner.as_str()] {
            ops.push(ftext(o, n, Names, "name", "same"));
            ops.push(ftext(o, n, Types, "t", "u32"));
        }
        ops.push(fu64(o, &inner, Constants, "k", 7));
        ops.push(child(o, parent, "item", ordinal, o, id));
        ops.push(child(o, id, "inner", 0, o, &inner));
    };
    ops.push(node("n", o, "twins", "pair"));
    ops.push(child(o, "root", "twins", 2, o, "twins"));
    for s in 0..3u32 {
        twin(&mut ops, "twins", &format!("s{s}"), s);
    }
    ops.push(node("n", o, "twins2", "pair"));
    ops.push(child(o, "root", "twins2", 3, o, "twins2"));
    for s in 0..2u32 {
        twin(&mut ops, "twins2", &format!("u{s}"), 0);
    }

    // A node whose records cross chunk boundaries.
    let doc = "riffcat record text. "
        .chars()
        .cycle()
        .take(1100)
        .collect::<String>();
    ops.push(node("n", o, "blob", "data"));
    ops.push(child(o, "root", "blob", 4, o, "blob"));
    ops.push(fbytes(o, "blob", Constants, "payload", lcg_bytes(1, 3300)));
    ops.push(ftext(o, "blob", Names, "doc", &doc));
    ops.push(fu64(o, "blob", Structure, "size", 3300));

    // Two cycles of dependency edges, 3 and 5 nodes.
    for (prefix, size) in [("a", 3usize), ("b", 5)] {
        for i in 0..size {
            let id = format!("{prefix}{i}");
            ops.push(node("n", o, &id, "fn"));
            ops.push(ftext(o, &id, Names, "name", &format!("f{prefix}{i}")));
        }
        for i in 0..size {
            let (from, to) = (
                format!("{prefix}{i}"),
                format!("{prefix}{}", (i + 1) % size),
            );
            ops.push(edge(o, &from, "calls", o, &to, EdgeRole::Dependency));
        }
    }
    ops.push(edge(o, "b0", "chord", o, "b2", EdgeRole::Dependency));
    ops.push(child(o, "root", "cycle_a", 5, o, "a0"));
    ops.push(child(o, "root", "cycle_b", 6, o, "b0"));

    // Edges between components: the first cycle into the second (one edge
    // twice), the chain and the fan into the cycles.
    ops.push(edge(o, "a0", "uses", o, "b0", EdgeRole::Dependency));
    ops.push(edge(o, "a2", "uses", o, "b4", EdgeRole::Dependency));
    ops.push(edge(o, "a2", "uses", o, "b4", EdgeRole::Dependency));
    ops.push(edge(o, "c11", "tail", o, "a0", EdgeRole::Dependency));
    ops.push(edge(o, "f3", "uses", o, "b1", EdgeRole::Dependency));

    // Cycles of reference edges: 3 nodes in the fan, 4 along the chain.
    for (from, to) in [("f0", "f1"), ("f1", "f2"), ("f2", "f0")] {
        ops.push(edge(o, from, "next", o, to, EdgeRole::Reference));
    }
    for (from, to) in [("c2", "c5"), ("c5", "c8"), ("c8", "c11"), ("c11", "c2")] {
        ops.push(edge(o, from, "loop", o, to, EdgeRole::Reference));
    }

    // One edge of each remaining kind that graph.full keeps or skips.
    ops.push(edge(o, "a1", "invokes", o, "fan", EdgeRole::Call));
    ops.push(edge(o, "blob", "feeds", o, "f0", EdgeRole::Data));
    ops.push(edge(o, "s0i", "from", o, "root", EdgeRole::Origin));
    ops.push(edge(o, "s1i", "see", o, "a2", EdgeRole::Reference));
    ops
}

/// The corpus. Deliberately includes the adversarial shapes the SCHEMA_VERSION
/// 2 bump fixed plus the standard small cases.
fn corpus() -> Vec<Vector> {
    use Dimension::*;
    let o = "demo"; // common owner for nodes; graph key owner is per-vector

    vec![
        // 1. empty graph (no nodes, no edges)
        Vector {
            name: "empty",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![],
        },
        // 2. single node, all-dimension fields and one self-describing kind
        Vector {
            name: "single_node",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "a", "literal"),
                fu64(o, "a", Constants, "value", 13),
                ftext(o, "a", Names, "name", "x"),
                ftext(o, "a", Types, "type", "u256"),
                fbool(o, "a", TraceEvents, "emitted", true),
            ],
        },
        // 3. body -> literal with one reference edge (the golden.rs fixture
        //    shape; node-key `kind` is uniformly "n" here, see `ek`).
        Vector {
            name: "golden_fixture",
            graph_key: ("test.unit", "golden", "unit:0", "unit"),
            ops: vec![
                node("n", "golden", "body:0", "body"),
                node("n", "golden", "expr:0", "literal"),
                fu64("golden", "expr:0", Constants, "value", 13),
                ftext("golden", "expr:0", Names, "name", "x"),
                ftext("golden", "expr:0", Types, "type", "u256"),
                child("golden", "body:0", "expr", 0, "golden", "expr:0"),
                edge(
                    "golden",
                    "expr:0",
                    "uses",
                    "golden",
                    "body:0",
                    EdgeRole::Reference,
                ),
            ],
        },
        // 4. duplicate (ordinal, label) children, distinct constants:
        //    f(1, 2) shape. Tests the SCHEMA_VERSION 2 fix at the Constants facet.
        Vector {
            name: "dup_children_1_2",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "f", "call"),
                node("n", o, "a1", "literal"),
                node("n", o, "a2", "literal"),
                fu64(o, "a1", Constants, "value", 1),
                fu64(o, "a2", Constants, "value", 2),
                child(o, "f", "arg", 0, o, "a1"),
                child(o, "f", "arg", 0, o, "a2"),
            ],
        },
        // 4b. f(2, 1): same shape, swapped constants. Its Constants/full digests
        //     must differ from 4 (the bug the v2 bump fixed).
        Vector {
            name: "dup_children_2_1",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "f", "call"),
                node("n", o, "a1", "literal"),
                node("n", o, "a2", "literal"),
                fu64(o, "a1", Constants, "value", 2),
                fu64(o, "a2", Constants, "value", 1),
                child(o, "f", "arg", 0, o, "a1"),
                child(o, "f", "arg", 0, o, "a2"),
            ],
        },
        // 5. dependency cycle (a -> b -> a), exercised under CondenseScc.
        Vector {
            name: "dep_cycle",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "a", "fn"),
                node("n", o, "b", "fn"),
                ftext(o, "a", Names, "name", "alpha"),
                ftext(o, "b", Names, "name", "beta"),
                edge(o, "a", "calls", o, "b", EdgeRole::Dependency),
                edge(o, "b", "calls", o, "a", EdgeRole::Dependency),
            ],
        },
        // 6. symmetric SCC with an asymmetric tail outside: two members in a
        //    cycle, one of which also points out to an external node. Exercises
        //    the wl.init cross-edge fold (members must color apart).
        Vector {
            name: "symmetric_scc_with_tail",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "x", "fn"),
                node("n", o, "y", "fn"),
                node("n", o, "leaf", "fn"),
                edge(o, "x", "e", o, "y", EdgeRole::Dependency),
                edge(o, "y", "e", o, "x", EdgeRole::Dependency),
                edge(o, "x", "e", o, "leaf", EdgeRole::Dependency),
            ],
        },
        // 6b. two cycles joined by dependency edges (b -> c twice, a -> d), under
        //     a root with one child in each. Exercises the edges of the
        //     condensation between components of more than one node, two
        //     different edges and one repeated edge between the same pair of
        //     components, and a component (c, d) whose members no digest can
        //     tell apart under free keys.
        Vector {
            name: "two_cycles_chained",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "r", "root"),
                node("n", o, "a", "fn"),
                node("n", o, "b", "fn"),
                node("n", o, "c", "fn"),
                node("n", o, "d", "fn"),
                ftext(o, "a", Names, "name", "alpha"),
                ftext(o, "b", Names, "name", "beta"),
                edge(o, "a", "e", o, "b", EdgeRole::Dependency),
                edge(o, "b", "e", o, "a", EdgeRole::Dependency),
                edge(o, "c", "e", o, "d", EdgeRole::Dependency),
                edge(o, "d", "e", o, "c", EdgeRole::Dependency),
                edge(o, "b", "e", o, "c", EdgeRole::Dependency),
                edge(o, "b", "e", o, "c", EdgeRole::Dependency),
                edge(o, "a", "f", o, "d", EdgeRole::Dependency),
                child(o, "r", "first", 0, o, "a"),
                child(o, "r", "second", 1, o, "c"),
            ],
        },
        // 7. mixed value kinds incl. negative i64 and raw bytes, plus an Origin
        //    edge (which graph.full must skip) and a Call edge (which it keeps).
        Vector {
            name: "mixed_values",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "p", "node"),
                node("n", o, "q", "node"),
                fi64(o, "p", Constants, "delta", -42),
                fbytes(o, "p", Constants, "blob", vec![0xde, 0xad, 0xbe, 0xef]),
                ftext(o, "q", Names, "name", "q"),
                child(o, "p", "kid", 0, o, "q"),
                edge(o, "q", "origin", o, "p", EdgeRole::Origin),
                edge(o, "q", "calls", o, "p", EdgeRole::Call),
            ],
        },
        // 8. joint pass, case (i): one parent with two children under the same
        //    label and ordinal 0, which the bare shape cannot tell apart in
        //    free keys mode. Children differ in Names and in Types, so the
        //    pair (names, types) is flagged and the {names, types} facet (and
        //    the full facet) is answered by the joint pass. Under bound keys
        //    the keys tell the children apart and nothing is flagged.
        Vector {
            name: "joint_pairs_a",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "p", "call"),
                node("n", o, "a", "op"),
                node("n", o, "b", "op"),
                ftext(o, "a", Names, "n", "add"),
                ftext(o, "a", Types, "t", "u8"),
                ftext(o, "b", Names, "n", "mul"),
                ftext(o, "b", Types, "t", "u16"),
                child(o, "p", "arg", 0, o, "a"),
                child(o, "p", "arg", 0, o, "b"),
            ],
        },
        // 8b. case (ii): the same, with the types swapped between the
        //     children. Names and Types digests equal those of case (i); the
        //     joint addresses at {names, types} differ.
        Vector {
            name: "joint_pairs_b",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "p", "call"),
                node("n", o, "a", "op"),
                node("n", o, "b", "op"),
                ftext(o, "a", Names, "n", "add"),
                ftext(o, "a", Types, "t", "u16"),
                ftext(o, "b", Names, "n", "mul"),
                ftext(o, "b", Types, "t", "u8"),
                child(o, "p", "arg", 0, o, "a"),
                child(o, "p", "arg", 0, o, "b"),
            ],
        },
        // 8c. the shape-equal children also differ in kind and in a constant,
        //     so structure, names and constants all vary inside one group:
        //     three flagged pairs, several joint digests, and the joint pass
        //     with kinds kept (Structure among the dimensions).
        Vector {
            name: "joint_three_way",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "p", "call"),
                node("n", o, "a", "lit"),
                node("n", o, "b", "var"),
                ftext(o, "a", Names, "n", "x"),
                fu64(o, "a", Constants, "v", 1),
                ftext(o, "b", Names, "n", "y"),
                fu64(o, "b", Constants, "v", 2),
                child(o, "p", "arg", 0, o, "a"),
                child(o, "p", "arg", 0, o, "b"),
            ],
        },
        // 8d. case (iv): three children under one label and ordinal, in which
        //     names, types and constants all vary, so every pair of the three is
        //     flagged. Children a and b agree in names and in types and differ
        //     only in a constant. The joint pass at {names, types} keeps a twin
        //     pair, so that address is flagged and inexact; the joint pass at
        //     {names, constants} and at the full facet tells every child apart,
        //     so those addresses are flagged and exact.
        Vector {
            name: "joint_twins",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "p", "call"),
                node("n", o, "a", "op"),
                node("n", o, "b", "op"),
                node("n", o, "c", "op"),
                ftext(o, "a", Names, "n", "add"),
                ftext(o, "a", Types, "t", "u8"),
                fu64(o, "a", Constants, "v", 1),
                ftext(o, "b", Names, "n", "add"),
                ftext(o, "b", Types, "t", "u8"),
                fu64(o, "b", Constants, "v", 2),
                ftext(o, "c", Names, "n", "mul"),
                ftext(o, "c", Types, "t", "u16"),
                child(o, "p", "arg", 0, o, "a"),
                child(o, "p", "arg", 0, o, "b"),
                child(o, "p", "arg", 0, o, "c"),
            ],
        },
        // 8e. the shape of case (i) with non-ASCII field names, so that the
        //     joint pass builds field names of the form `<dimension>/<name>`
        //     from names of two, three and four UTF-8 bytes per character:
        //     "é" (2 bytes), "名" (3 bytes), "𝛼" (4 bytes), and one name that
        //     mixes ASCII with all three. The children differ in several
        //     dimensions, so the pairs are flagged under free keys and the
        //     joint pass answers the facets over those dimensions.
        Vector {
            name: "joint_unicode_names",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: vec![
                node("n", o, "p", "call"),
                node("n", o, "a", "op"),
                node("n", o, "b", "op"),
                ftext(o, "a", Names, "nom_é", "add"),
                ftext(o, "a", Types, "名前", "u8"),
                fu64(o, "a", Constants, "v𝛼", 1),
                ftext(o, "a", Types, "t_é名𝛼_x", "w"),
                ftext(o, "b", Names, "nom_é", "mul"),
                ftext(o, "b", Types, "名前", "u16"),
                fu64(o, "b", Constants, "v𝛼", 2),
                ftext(o, "b", Types, "t_é名𝛼_x", "w"),
                child(o, "p", "arg", 0, o, "a"),
                child(o, "p", "arg", 0, o, "b"),
            ],
        },
        // 9. a larger graph: a deep chain, a node with many ordered children,
        //    fields in every dimension (one record over 3 KB), cycles of
        //    dependency and of reference edges, edges between components and
        //    identical sibling subtrees. See `large_mixed_ops`.
        Vector {
            name: "large_mixed",
            graph_key: ("test.unit", "g", "unit:0", "unit"),
            ops: large_mixed_ops(),
        },
    ]
}

/// The two policies: keys bound and keys free.
fn policies() -> Vec<(&'static str, HashPolicy)> {
    vec![
        ("bound", HashPolicy::new("test/1", Keys::Bound).unwrap()),
        ("free", HashPolicy::new("test/1", Keys::Free).unwrap()),
    ]
}

/// Digests of a vector under a policy; every valid graph hashes under both.
fn try_digests(policy: &HashPolicy, gk: &GraphKey, g: &Graph) -> Option<Vec<(Dimension, Digest)>> {
    let req = DigestRequest::all_dimensions(gk.clone(), policy.clone());
    match digest_graph(&req, g) {
        Ok(res) => Some(res.hashes.graph.iter().map(|(d, h)| (*d, *h)).collect()),
        Err(_) => None,
    }
}

/// BLAKE3 known-answer cross-check: hash the standard reference inputs with the
/// shipping `blake3` crate so the Lean pure-BLAKE3 is pinned to the same lib.
fn blake3_kats() -> Vec<(usize, String)> {
    [
        0usize, 1, 64, 1023, 1024, 1025, 2048, 2049, 3072, 3073, 4096, 4097, 5121, 8193, 16385,
    ]
    .into_iter()
    .map(|n| {
        let input: Vec<u8> = (0..n).map(|i| (i % 251) as u8).collect();
        (n, blake3::hash(&input).to_hex().to_string())
    })
    .collect()
}

fn build_graph(v: &Vector) -> (GraphKey, Graph) {
    let (kind, owner, local, gk_local) = v.graph_key;
    let gk = GraphKey::new(EntityKey::new(kind, owner, local).unwrap(), gk_local).unwrap();
    let mut g = Graph::new(gk.clone());
    for op in &v.ops {
        op.apply(&mut g);
    }
    (gk, g)
}

/// The contents of `lean/golden/vectors.json` as the engine produces them now,
/// and the number of test graphs in it.
fn render_vectors() -> (String, usize) {
    let mut json = String::new();
    json.push_str("{\n");
    json.push_str(&format!(
        "  \"schema_version\": {},\n",
        riff_catalog_core::SCHEMA_VERSION
    ));
    json.push_str("  \"magic\": \"riffcat\",\n");

    // blake3 KATs
    json.push_str("  \"blake3_kats\": [\n");
    let kats = blake3_kats();
    for (i, (n, hex)) in kats.iter().enumerate() {
        let comma = if i + 1 < kats.len() { "," } else { "" };
        json.push_str(&format!(
            "    {{\"len\": {}, \"hash\": \"{}\"}}{}\n",
            n, hex, comma
        ));
    }
    json.push_str("  ],\n");

    // policy ids (meta records)
    json.push_str("  \"policies\": [\n");
    let pols = policies();
    for (i, (label, p)) in pols.iter().enumerate() {
        let comma = if i + 1 < pols.len() { "," } else { "" };
        json.push_str(&format!(
            "    {{\"label\": \"{}\", \"recipe\": \"{}\", \"keys\": \"{}\", \"policy_id\": \"{}\"}}{}\n",
            label, p.recipe.as_str(), p.keys.as_str(), p.policy_id().to_hex(), comma
        ));
    }
    json.push_str("  ],\n");

    // vectors
    json.push_str("  \"vectors\": [\n");
    let vectors = corpus();
    let mut vector_jsons: Vec<String> = Vec::new();
    for v in &vectors {
        let (gk, g) = build_graph(v);
        // ops
        let ops_json: Vec<String> = v
            .ops
            .iter()
            .map(|o| format!("        {}", o.to_json()))
            .collect();
        // per applicable policy: shape digest + mixed-pairs mask, graph digests,
        // joint digests, facet ids/addresses, and the exactness bits (the bare
        // shape, each dimension, each joint pass and each facet address)
        let mut results: Vec<String> = Vec::new();
        for (label, p) in &pols {
            if let Some(digests) = try_digests(p, &gk, &g) {
                let dim_json: Vec<String> = digests
                    .iter()
                    .map(|(d, h)| {
                        format!(r#"{{"dim":"{}","digest":"{}"}}"#, d.as_str(), h.to_hex())
                    })
                    .collect();
                // facet addresses: combined where the mixed-pairs mask allows it,
                // the joint pass where the graph is flagged
                let res = digest_graph(&DigestRequest::all_dimensions(gk.clone(), p.clone()), &g)
                    .unwrap();
                let hashes = &res.hashes;
                let facets = [
                    ("full", Facet::full(p.policy_id())),
                    ("names_blind", Facet::names_blind(p.policy_id())),
                    ("structure_only", Facet::structure_only(p.policy_id())),
                    (
                        "names_types",
                        Facet::new(p.policy_id(), [Dimension::Names, Dimension::Types]).unwrap(),
                    ),
                ];
                let mut facet_json: Vec<String> = Vec::new();
                for (fname, facet) in facets.iter() {
                    let Address {
                        address: addr,
                        exact,
                    } = facet_address_with_exactness(p, &g, hashes, facet).unwrap();
                    let mode = match addr.value {
                        AddressValue::Combined(_) => "combined",
                        AddressValue::Joint(_) => "joint",
                    };
                    facet_json.push(format!(
                        r#"{{"name":"{}","facet_id":"{}","mode":"{}","address_digest":"{}","exact":{}}}"#,
                        fname,
                        facet.facet_id().to_hex(),
                        mode,
                        addr.address_digest().to_hex(),
                        exact
                    ));
                }
                // the address of every node at two facets: one of five dimensions
                // and one of two, both through the joint pass
                let node_addresses_json: Vec<String> = facets
                    .iter()
                    .filter(|(fname, _)| *fname == "full" || *fname == "names_types")
                    .map(|(fname, facet)| {
                        let nodes: Vec<String> = node_addresses(p, &g, facet)
                            .unwrap()
                            .iter()
                            .map(|(key, address)| {
                                format!(
                                    r#"{{"key":"{}","digest":"{}"}}"#,
                                    esc(&key.canonical_key()),
                                    address.digest.to_hex()
                                )
                            })
                            .collect();
                        format!(r#"{{"facet":"{}","nodes":[{}]}}"#, fname, nodes.join(", "))
                    })
                    .collect();
                // the stored joint digests of the flagged dimension sets, with
                // whether the colouring of each joint graph is discrete
                let joint_json: Vec<String> = joint_passes(p, &g, hashes)
                    .unwrap()
                    .iter()
                    .map(|(key, pass)| {
                        format!(
                            r#"{{"key":"{}","digest":"{}","discrete":{}}}"#,
                            key,
                            pass.digest.to_hex(),
                            pass.discrete
                        )
                    })
                    .collect();
                // whether the final colouring of each computed dimension gives
                // every node a colour of its own (every dimension is listed)
                let graph_discrete_json: Vec<String> = hashes
                    .graph
                    .iter()
                    .map(|(d, _)| {
                        format!(
                            r#"{{"dim":"{}","discrete":{}}}"#,
                            d.as_str(),
                            hashes.graph_discrete.contains(d)
                        )
                    })
                    .collect();
                // Per-node digests (own facts, everything reached, the node's
                // component) and the components, which the whole-graph digests
                // above reach only through the refinement over all edges.
                let digests_json = |d: &DimensionDigests| -> String {
                    d.iter()
                        .map(|(dim, h)| {
                            format!(r#"{{"dim":"{}","digest":"{}"}}"#, dim.as_str(), h.to_hex())
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let nodes_json: Vec<String> = hashes
                    .nodes
                    .iter()
                    .map(|(key, node)| {
                        let component = match &node.component {
                            Some(digests) => format!("[{}]", digests_json(digests)),
                            None => "null".to_string(),
                        };
                        format!(
                            r#"{{"key":"{}","local":[{}],"tree":[{}],"component":{},"component_index":{}}}"#,
                            esc(&key.canonical_key()),
                            digests_json(&node.local),
                            digests_json(&node.tree),
                            component,
                            node.component_index
                        )
                    })
                    .collect();
                let components_json: Vec<String> = hashes
                    .components
                    .iter()
                    .map(|component| {
                        let members: Vec<String> = component
                            .members
                            .iter()
                            .map(|m| format!("\"{}\"", esc(&m.canonical_key())))
                            .collect();
                        format!(
                            r#"{{"index":{},"members":[{}],"digests":[{}]}}"#,
                            component.component_index,
                            members.join(", "),
                            digests_json(&component.digests)
                        )
                    })
                    .collect();
                // The edges between components, which no digest above names.
                let edges_json: Vec<String> = hashes
                    .component_edges
                    .iter()
                    .map(|e| {
                        format!(
                            r#"{{"role":"{}","label":"{}","ordinal":{},"source":"{}","target":"{}","from":{},"to":{}}}"#,
                            e.role.as_str(),
                            esc(&e.label),
                            e.ordinal,
                            esc(&e.source.canonical_key()),
                            esc(&e.target.canonical_key()),
                            e.from,
                            e.to
                        )
                    })
                    .collect();
                results.push(format!(
                    "        {{\"policy\": \"{}\", \"shape\": \"{}\", \"mixed_pairs\": {}, \"shape_discrete\": {}, \"graph_discrete\": [{}], \"graph\": [{}], \"joint_digests\": [{}], \"facets\": [{}], \"node_addresses\": [{}], \"nodes\": [{}], \"components\": [{}], \"component_edges\": [{}]}}",
                    label,
                    hashes.shape.to_hex(),
                    hashes.mixed_pairs,
                    hashes.shape_discrete,
                    graph_discrete_json.join(", "),
                    dim_json.join(", "),
                    joint_json.join(", "),
                    facet_json.join(", "),
                    node_addresses_json.join(", "),
                    nodes_json.join(", "),
                    components_json.join(", "),
                    edges_json.join(", ")
                ));
            }
        }
        let (kind, owner, local, gk_local) = v.graph_key;
        vector_jsons.push(format!(
            "    {{\n      \"name\": \"{}\",\n      \"graph_key\": {{\"kind\":\"{}\",\"owner\":\"{}\",\"local\":\"{}\",\"gk_local\":\"{}\"}},\n      \"ops\": [\n{}\n      ],\n      \"results\": [\n{}\n      ]\n    }}",
            v.name, kind, owner, local, gk_local,
            ops_json.join(",\n"),
            results.join(",\n"),
        ));
    }
    json.push_str(&vector_jsons.join(",\n"));
    json.push_str("\n  ]\n}\n");

    (json, vectors.len())
}

#[test]
#[ignore = "run explicitly to regenerate lean/golden/vectors.json"]
fn dump_lean_vectors() {
    let (json, count) = render_vectors();
    std::fs::write(VECTORS_PATH, json).expect("write vectors.json");
    eprintln!("wrote {} vectors to {}", count, VECTORS_PATH);
}

/// Every test graph is valid under both policies, so that the file holds a
/// result for each pair and the Lean check compares all of them. A graph the
/// engine refuses would silently drop out of the file.
#[test]
fn every_corpus_graph_hashes_under_both_policies() {
    for v in corpus() {
        let (gk, g) = build_graph(&v);
        for (label, p) in policies() {
            assert!(
                try_digests(&p, &gk, &g).is_some(),
                "{} does not hash under the {} policy",
                v.name,
                label
            );
        }
    }
}

/// The large graph has at least 40 nodes and a field longer than three BLAKE3
/// chunks.
#[test]
fn the_large_graph_is_large() {
    let large = corpus()
        .into_iter()
        .find(|v| v.name == "large_mixed")
        .expect("large_mixed");
    let (_, g) = build_graph(&large);
    assert!(g.nodes.len() >= 40, "{} nodes", g.nodes.len());
    let longest = g
        .nodes
        .values()
        .flat_map(|n| n.fields.iter())
        .map(|f| match &f.value {
            riff_catalog_core::Value::Bytes(b) => b.len(),
            riff_catalog_core::Value::Text(t) => t.len(),
            _ => 0,
        })
        .max()
        .unwrap();
    assert!(longest > 3072, "longest field {longest} bytes");
}

/// The Lean check compares Lean with the committed file, not with the engine.
/// This is the other half: the engine must still produce the committed file, so
/// that a change to any digest on these graphs fails `cargo test` and is
/// accepted only by regenerating the file (`lean/scripts/regen-vectors.sh`) and
/// running `lake exe check`, which then compares the new values with Lean's.
#[test]
fn the_committed_lean_vectors_are_what_the_engine_produces() {
    let (json, _) = render_vectors();
    let committed = std::fs::read_to_string(VECTORS_PATH).expect("lean/golden/vectors.json");
    assert!(
        json == committed,
        "lean/golden/vectors.json no longer matches the engine's digests on the Lean test graphs. If the change is \
         intended, run lean/scripts/regen-vectors.sh and then `lake exe check` in lean/check/; the Lean implementation \
         must agree with the new values."
    );
}
