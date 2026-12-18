//! `diff --nodes` over a corpus on disk: units admitted into two worlds, read
//! back, rehashed and compared node by node.

use std::path::PathBuf;

use riff_catalog_core::{Dimension, EntityKey, Graph, GraphKey, Name, NodeKey, RecipeDecl, Status, Unit};
use riff_catalog_store::admit_units;
use riff_catalog_store::corpus::Corpus;
use riff_catalog_store::node_diff::{Outcome, UnitState, build, hash_calls};

const RECIPE: &str = "toy/1";

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("riffcat-node-diff-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn corpus(&self) -> Corpus {
        let mut corpus = Corpus::open(&self.0.join("corpus")).unwrap();
        corpus.declare(declaration()).unwrap();
        corpus
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A function named `name` whose body is the operations `ops`, in order. Node
/// keys do not name the world, so the same function in two worlds pairs node
/// by node.
fn toy(name: &str, ops: &[&str]) -> Graph {
    let key = |local: String| NodeKey::entity(EntityKey::new("toy.node", name, local).unwrap());
    let mut graph = Graph::new(GraphKey::new(EntityKey::new("toy.fn", "program", name).unwrap(), "fn").unwrap());
    let root = key("fn".into());
    graph.add_node(root.clone(), "toy.fn").unwrap();
    graph.add_field(&root, Dimension::Names, "name", name).unwrap();
    for (index, op) in ops.iter().enumerate() {
        let node = key(format!("op{index}"));
        graph.add_node(node.clone(), "toy.op").unwrap();
        graph.add_field(&node, Dimension::Structure, "op", *op).unwrap();
        graph.add_child(&root, "body", index as u32, &node).unwrap();
    }
    graph
}

fn unit(name: &str, ops: &[&str]) -> Unit {
    Unit {
        recipe: Name::new(RECIPE, "recipe").unwrap(),
        population: Name::new("toy-fn", "population").unwrap(),
        name: name.to_string(),
        status: Status::Final,
        graph: toy(name, ops),
    }
}

fn declaration() -> RecipeDecl {
    let samples = [toy("a", &["add", "mul"]), toy("b", &[])];
    RecipeDecl::infer(RECIPE, samples.iter()).unwrap()
}

fn two_worlds(corpus: &Corpus) {
    admit_units(
        corpus,
        "left",
        "batch",
        &[unit("f", &["add", "mul"]), unit("g", &["mul", "add"]), unit("h", &["sub"])],
    )
    .unwrap();
    admit_units(corpus, "right", "batch", &[unit("f", &["add", "mul"]), unit("g", &["mul", "sub"])]).unwrap();
}

fn rows(outcome: &Outcome) -> Vec<serde_json::Value> {
    outcome.table(false).to_json().as_array().unwrap().clone()
}

fn text<'a>(row: &'a serde_json::Value, column: &str) -> &'a str {
    row[column].as_str().unwrap()
}

#[test]
fn nodes_that_differ_between_two_worlds_are_listed_and_the_rest_are_not() {
    let scratch = Scratch::new("worlds");
    let corpus = scratch.corpus();
    two_worlds(&corpus);

    let outcome = build(&corpus, "toy-fn", "left", "right", None, None).unwrap();
    assert_eq!((outcome.compared, outcome.identical), (2, 1), "f and g are on both sides, f is identical");

    let rows = rows(&outcome);
    let of = |name: &str| rows.iter().filter(|row| text(row, "name") == name).collect::<Vec<_>>();
    assert!(of("f").is_empty(), "an identical unit adds no rows: {rows:?}");

    let g = of("g");
    assert_eq!(g.len(), 2, "the changed leaf and the root above it: {g:?}");
    let leaf = g.iter().find(|row| text(row, "node").contains("op1")).expect("the changed op is listed");
    assert_eq!((text(leaf, "change"), text(leaf, "dimensions")), ("own facts", "structure"));
    let root = g.iter().find(|row| text(row, "node").contains("fn")).expect("the root is listed");
    assert_eq!((text(root, "change"), text(root, "dimensions")), ("reached content", "structure"));

    let h = of("h");
    assert_eq!(h.len(), 1);
    assert_eq!(text(h[0], "change"), "unit only in A");
}

#[test]
fn comparing_a_world_with_itself_finds_nothing() {
    let scratch = Scratch::new("same");
    let corpus = scratch.corpus();
    two_worlds(&corpus);

    let outcome = build(&corpus, "toy-fn", "left", "left", None, None).unwrap();
    assert!(rows(&outcome).is_empty());
    assert_eq!((outcome.compared, outcome.identical), (3, 3));
}

#[test]
fn a_facet_limits_the_dimensions_compared_and_must_be_filled_by_the_recipe() {
    let scratch = Scratch::new("facet");
    let corpus = scratch.corpus();
    two_worlds(&corpus);

    // The only change is in structure, so a names-only comparison finds none.
    let names = build(&corpus, "toy-fn", "left", "right", Some("g"), Some("names")).unwrap();
    assert!(rows(&names).is_empty());
    let structure = build(&corpus, "toy-fn", "left", "right", Some("g"), Some("structure")).unwrap();
    assert_eq!(rows(&structure).len(), 2);

    // The toy recipe never fills types, so naming it is refused ...
    let error = build(&corpus, "toy-fn", "left", "right", Some("g"), Some("types")).err().expect("refused");
    assert!(error.to_string().contains("does not fill dimension types"), "{error}");

    // ... while the shorthands mean the dimensions the recipe does fill.
    for shorthand in ["all", "names-blind"] {
        let outcome = build(&corpus, "toy-fn", "left", "right", Some("g"), Some(shorthand)).unwrap();
        assert_eq!(rows(&outcome).len(), 2, "{shorthand}");
    }
}

#[test]
fn readable_output_replaces_the_key_separator_and_exact_output_keeps_it() {
    let scratch = Scratch::new("readable");
    let corpus = scratch.corpus();
    two_worlds(&corpus);

    let node_of = |readable: bool| {
        let outcome = build(&corpus, "toy-fn", "left", "right", Some("g"), None).unwrap();
        let rows = outcome.table(readable).to_json().as_array().unwrap().clone();
        let leaf = rows.iter().find(|row| text(row, "node").contains("op1")).unwrap().clone();
        text(&leaf, "node").to_string()
    };
    assert!(node_of(false).contains('\u{1f}'));
    assert!(!node_of(true).contains('\u{1f}'));
}

#[test]
fn a_selection_with_no_rows_is_an_error() {
    let scratch = Scratch::new("none");
    let corpus = scratch.corpus();
    two_worlds(&corpus);
    let error = build(&corpus, "toy-fn", "nowhere", "elsewhere", None, None).err().expect("refused");
    assert!(error.to_string().contains("no matching rows"), "{error}");
}

/// Change one stored identity digest of `g` in the left world.
fn tamper_with_stored_digest(scratch: &Scratch) {
    let mut changed = 0;
    for entry in std::fs::read_dir(scratch.0.join("corpus")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "jsonl") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        // Lines are edited in place: the corpus finds graph records by the tag
        // being first on the line, which re-serializing would not keep.
        let mut out = Vec::new();
        for line in text.lines() {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            if value["record"] == "digest"
                && value["mode"] == "identity"
                && value["name"] == "g"
                && value["owner"] == "left"
            {
                let hex = value["digests"].as_object().unwrap().values().next().unwrap().as_str().unwrap();
                let flipped = if hex.starts_with('0') { '1' } else { '0' };
                out.push(line.replacen(hex, &format!("{flipped}{}", &hex[1..]), 1));
                changed += 1;
            } else {
                out.push(line.to_string());
            }
        }
        std::fs::write(&path, out.join("\n") + "\n").unwrap();
    }
    assert_eq!(changed, 1, "one record was altered");
}

#[test]
fn a_stored_digest_that_does_not_match_its_graph_is_refused() {
    let scratch = Scratch::new("tamper");
    let corpus = scratch.corpus();
    two_worlds(&corpus);

    tamper_with_stored_digest(&scratch);

    let error = build(&corpus, "toy-fn", "left", "right", Some("g"), None).err().expect("refused");
    assert!(error.to_string().contains("differs from the stored one"), "{error}");
}

/// Like [`toy`], with the key of each op made by `local(index, op)`.
fn toy_keyed(name: &str, ops: &[&str], local: impl Fn(usize, &str) -> String) -> Graph {
    let key = |local: String| NodeKey::entity(EntityKey::new("toy.node", name, local).unwrap());
    let mut graph = Graph::new(GraphKey::new(EntityKey::new("toy.fn", "program", name).unwrap(), "fn").unwrap());
    let root = key("fn".into());
    graph.add_node(root.clone(), "toy.fn").unwrap();
    graph.add_field(&root, Dimension::Names, "name", name).unwrap();
    for (index, op) in ops.iter().enumerate() {
        let node = key(local(index, op));
        graph.add_node(node.clone(), "toy.op").unwrap();
        graph.add_field(&node, Dimension::Structure, "op", *op).unwrap();
        graph.add_child(&root, "body", index as u32, &node).unwrap();
    }
    graph
}

fn unit_of(name: &str, graph: Graph) -> Unit {
    Unit {
        recipe: Name::new(RECIPE, "recipe").unwrap(),
        population: Name::new("toy-fn", "population").unwrap(),
        name: name.to_string(),
        status: Status::Final,
        graph,
    }
}

#[test]
fn a_moved_node_is_listed_as_reordered_and_its_parent_as_changed_in_links() {
    let scratch = Scratch::new("moved");
    let corpus = scratch.corpus();
    // The ops are keyed by their text, so a swap keeps every key.
    let by_text = |_: usize, op: &str| format!("op-{op}");
    let left = unit_of("f", toy_keyed("f", &["add", "mul", "sub"], by_text));
    let right = unit_of("f", toy_keyed("f", &["add", "sub", "mul"], by_text));
    admit_units(&corpus, "left", "batch", &[left]).unwrap();
    admit_units(&corpus, "right", "batch", &[right]).unwrap();

    let outcome = build(&corpus, "toy-fn", "left", "right", None, None).unwrap();
    let rows = rows(&outcome);
    assert_eq!(rows.len(), 2, "{rows:?}");
    let root = rows.iter().find(|row| text(row, "node").ends_with("fn")).expect("the root is listed");
    assert_eq!(text(root, "change"), "own links");
    let moved = rows.iter().find(|row| text(row, "node") != text(root, "node")).unwrap();
    assert_eq!((text(moved, "change"), text(moved, "dimensions")), ("reordered", ""));
    assert_eq!((text(moved, "partner"), text(moved, "matched by")), ("", ""), "the keys are equal");
}

#[test]
fn nodes_that_differ_only_in_key_are_paired_with_their_partner() {
    let scratch = Scratch::new("rekeyed");
    let corpus = scratch.corpus();
    let left = unit_of("f", toy_keyed("f", &["add", "mul"], |index, _| format!("op{index}")));
    let right = unit_of("f", toy_keyed("f", &["add", "mul"], |index, _| format!("x{index}")));
    admit_units(&corpus, "left", "batch", &[left]).unwrap();
    admit_units(&corpus, "right", "batch", &[right]).unwrap();

    let outcome = build(&corpus, "toy-fn", "left", "right", None, None).unwrap();
    let rows = rows(&outcome);
    assert_eq!(rows.len(), 2, "one row per op, none for the root or for a deletion and an insertion: {rows:?}");
    for (local, partner) in [("op0", "x0"), ("op1", "x1")] {
        let row = rows.iter().find(|row| text(row, "node").ends_with(local)).expect("listed");
        assert_eq!(text(row, "change"), "key differs");
        assert!(text(row, "partner").ends_with(partner), "{row:?}");
        assert_eq!(text(row, "matched by"), "inside identical subtree");
    }
}

/// One function `f` in each of two worlds, differing in its second operation.
fn worlds_of_f(corpus: &Corpus, right_ops: &[&str]) {
    admit_units(corpus, "left", "batch", &[unit("f", &["add", "mul"])]).unwrap();
    admit_units(corpus, "right", "batch", &[unit("f", right_ops)]).unwrap();
}

/// The files of the cache, in name order.
fn cache_files(scratch: &Scratch) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(scratch.0.join("corpus").join("node-digests"))
        .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
        .unwrap_or_default();
    files.sort();
    files
}

/// The first string of 64 hex digits inside a JSON value.
fn first_digest(value: &mut serde_json::Value) -> Option<&mut serde_json::Value> {
    match value {
        serde_json::Value::String(text) if text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Some(value)
        }
        serde_json::Value::Array(items) => items.iter_mut().find_map(first_digest),
        serde_json::Value::Object(map) => map.values_mut().find_map(first_digest),
        _ => None,
    }
}

#[test]
fn a_repeated_diff_hashes_nothing_and_says_the_same() {
    let scratch = Scratch::new("repeat");
    let corpus = scratch.corpus();
    worlds_of_f(&corpus, &["add", "sub"]);

    let before = hash_calls();
    let first = build(&corpus, "toy-fn", "left", "right", None, None).unwrap();
    let hashed = hash_calls() - before;
    assert_eq!(hashed, 4, "each graph once under bound keys and once for matching");
    assert_eq!(cache_files(&scratch).len(), 4);
    assert_eq!(rows(&first).len(), 2, "the changed op and the root above it");

    let second = build(&corpus, "toy-fn", "left", "right", None, None).unwrap();
    assert_eq!(hash_calls() - before, hashed, "the second diff hashed nothing");
    assert_eq!(second, first);
    assert_eq!(rows(&second), rows(&first));
}

#[test]
fn a_diff_after_one_graph_changed_hashes_only_that_graph() {
    let scratch = Scratch::new("one-side");
    let corpus = scratch.corpus();
    worlds_of_f(&corpus, &["add", "sub"]);
    build(&corpus, "toy-fn", "left", "right", None, None).unwrap();

    // The right world is replaced by another graph; the left graph is unchanged.
    admit_units(&corpus, "other", "batch", &[unit("f", &["add", "div"])]).unwrap();
    let before = hash_calls();
    let outcome = build(&corpus, "toy-fn", "left", "other", None, None).unwrap();
    assert_eq!(hash_calls() - before, 2, "the new graph under bound keys and for matching, the left graph kept");
    assert_eq!(rows(&outcome).len(), 2);

    let before = hash_calls();
    build(&corpus, "toy-fn", "left", "other", None, None).unwrap();
    build(&corpus, "toy-fn", "left", "right", None, None).unwrap();
    assert_eq!(hash_calls(), before, "both pairs are kept now");
}

#[test]
fn a_damaged_or_foreign_cache_entry_is_computed_again_and_gives_the_same_result() {
    let scratch = Scratch::new("damaged");
    let corpus = scratch.corpus();
    worlds_of_f(&corpus, &["add", "sub"]);
    let first = build(&corpus, "toy-fn", "left", "right", None, None).unwrap();
    let files = cache_files(&scratch);
    assert_eq!(files.len(), 4);

    // Not an entry at all.
    std::fs::write(&files[0], b"{ not json").unwrap();
    // An entry whose value changed under it: its check no longer agrees.
    let mut changed: serde_json::Value = serde_json::from_slice(&std::fs::read(&files[1]).unwrap()).unwrap();
    let digest = first_digest(&mut changed["value"]).expect("a digest to change");
    let hex = digest.as_str().unwrap().to_string();
    *digest = serde_json::Value::String(format!("{}{}", if hex.starts_with('0') { '1' } else { '0' }, &hex[1..]));
    std::fs::write(&files[1], serde_json::to_vec(&changed).unwrap()).unwrap();
    // A whole entry that belongs to another key.
    std::fs::copy(&files[3], &files[2]).unwrap();

    let before = hash_calls();
    let again = build(&corpus, "toy-fn", "left", "right", None, None).unwrap();
    assert_eq!(hash_calls() - before, 3, "the three bad entries were computed again, the fourth was kept");
    assert_eq!(again, first);

    let before = hash_calls();
    assert_eq!(build(&corpus, "toy-fn", "left", "right", None, None).unwrap(), first);
    assert_eq!(hash_calls(), before, "the entries were written over");
}

#[test]
fn a_deleted_cache_is_made_again() {
    let scratch = Scratch::new("deleted");
    let corpus = scratch.corpus();
    worlds_of_f(&corpus, &["add", "sub"]);
    let first = build(&corpus, "toy-fn", "left", "right", None, None).unwrap();
    std::fs::remove_dir_all(scratch.0.join("corpus").join("node-digests")).unwrap();

    let before = hash_calls();
    assert_eq!(build(&corpus, "toy-fn", "left", "right", None, None).unwrap(), first);
    assert_eq!(hash_calls() - before, 4);
}

#[test]
fn a_stored_digest_is_checked_against_the_graph_on_a_diff_that_hashes_nothing() {
    let scratch = Scratch::new("tamper-cached");
    let corpus = scratch.corpus();
    two_worlds(&corpus);
    build(&corpus, "toy-fn", "left", "right", Some("g"), None).unwrap();

    tamper_with_stored_digest(&scratch);
    let before = hash_calls();
    let error = build(&corpus, "toy-fn", "left", "right", Some("g"), None).err().expect("refused");
    assert!(error.to_string().contains("differs from the stored one"), "{error}");
    assert_eq!(hash_calls(), before, "the kept hash was compared with the stored digest, not computed again");
}

#[test]
fn the_outcome_serializes_with_numbers_node_keys_and_states() {
    let scratch = Scratch::new("json");
    let corpus = scratch.corpus();
    two_worlds(&corpus);
    let outcome = build(&corpus, "toy-fn", "left", "right", None, None).unwrap();

    let value = serde_json::to_value(&outcome).unwrap();
    assert_eq!((value["compared"].as_u64(), value["identical"].as_u64()), (Some(2), Some(1)));
    let units = value["units"].as_array().unwrap();
    let state = |name: &str| units.iter().find(|unit| unit["name"] == name).unwrap();
    assert_eq!(state("h")["state"], "only_left");
    assert_eq!(state("f")["state"], "compared");
    assert_eq!(state("f")["graph"], serde_json::json!([]));

    let g = state("g");
    assert_eq!(g["graph"], serde_json::json!(["structure"]));
    assert_eq!(g["differences"]["summary"]["own"], 1);
    let leaf = g["differences"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["change"]["matched"]["diff"]["own"] == serde_json::json!(["structure"]))
        .expect("the changed op");
    assert_eq!(leaf["node"], serde_json::to_value(NodeKey::entity(EntityKey::new("toy.node", "g", "op1").unwrap())).unwrap());

    assert_eq!(serde_json::from_value::<Outcome>(value).unwrap(), outcome);
    assert!(matches!(outcome.units.iter().find(|u| u.name == "h").unwrap().state, UnitState::OnlyLeft));
}
