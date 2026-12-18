//! Extension records: a tool's own records kept beside the core ones, and the
//! record kinds core no longer reads.

use std::path::PathBuf;

use riff_catalog_core::{
    Dimension, EntityKey, Graph, GraphKey, Name, NodeKey, RecipeDecl, Status, Unit, set_root,
};
use riff_catalog_store::admit_units;
use riff_catalog_store::corpus::{Corpus, Record};
use riff_catalog_store::facet::address_of;
use serde_json::json;

const RECIPE: &str = "toy/1";

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("riffcat-extensions-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn toy(name: &str) -> Graph {
    let key = |local: &str| NodeKey::entity(EntityKey::new("toy.node", name, local).unwrap());
    let mut graph = Graph::new(GraphKey::new(EntityKey::new("toy.fn", "program", name).unwrap(), "fn").unwrap());
    let root = key("fn");
    graph.add_node(root.clone(), "toy.fn").unwrap();
    graph.add_field(&root, Dimension::Names, "name", name).unwrap();
    graph
}

fn unit(name: &str) -> Unit {
    Unit {
        recipe: Name::new(RECIPE, "recipe").unwrap(),
        population: Name::new("toy-fn", "population").unwrap(),
        name: name.to_string(),
        status: Status::Final,
        graph: toy(name),
    }
}

fn extension(kind: &str, artifact_id: Option<&str>, data: serde_json::Value) -> Record {
    Record::Extension { kind: kind.to_string(), artifact_id: artifact_id.map(str::to_string), data }
}

fn artifact(id: &str) -> Record {
    Record::Artifact {
        artifact_id: id.to_string(),
        owner: "w".to_string(),
        origin: id.to_string(),
        label: None,
    }
}

fn corpus_in(scratch: &Scratch) -> Corpus {
    let mut corpus = Corpus::open(&scratch.0.join("corpus")).unwrap();
    corpus.declare(RecipeDecl::infer(RECIPE, [toy("a")].iter()).unwrap()).unwrap();
    corpus
}

/// Records of a kind come back as written, in `data` untouched, and a reader
/// of another kind does not see them.
#[test]
fn an_extension_record_is_stored_and_read_back_by_kind() {
    let scratch = Scratch::new("round-trip");
    let corpus = corpus_in(&scratch);
    let data = json!({"n": 3, "nested": {"list": [1, "two", null]}});
    corpus
        .append(
            "tool",
            &[
                extension("acme.timing/1", Some("batch-1"), data.clone()),
                extension("acme.timing/1", None, json!(7)),
                extension("acme.other/1", Some("batch-1"), json!("x")),
            ],
        )
        .unwrap();

    let found = corpus.extensions("acme.timing/1").unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].kind, "acme.timing/1");
    assert_eq!(found[0].artifact_id.as_deref(), Some("batch-1"));
    assert_eq!(found[0].data, data);
    assert_eq!(found[1].artifact_id, None);
    assert_eq!(found[1].data, json!(7));
    assert_eq!(corpus.extensions("acme.other/1").unwrap().len(), 1);
    assert!(corpus.extensions("acme.missing/1").unwrap().is_empty());

    // The tag comes first on the line, and an absent batch is omitted.
    let text = std::fs::read_to_string(scratch.0.join("corpus/tool.jsonl")).unwrap();
    assert!(text.lines().all(|line| line.starts_with("{\"record\":\"extension\",\"kind\":")), "{text}");
    assert!(!text.lines().nth(1).unwrap().contains("artifact_id"), "{text}");
}

/// Whatever JSON `data` holds, the line is not taken for a graph record and
/// skipped: an object in it that looks like a record tag is only data.
#[test]
fn data_that_looks_like_a_graph_tag_is_still_an_extension_record() {
    let scratch = Scratch::new("graph-tag");
    let corpus = corpus_in(&scratch);
    let data = json!({"record": "graph"});
    corpus.append("tool", &[extension("k", None, data.clone())]).unwrap();
    let text = std::fs::read_to_string(scratch.0.join("corpus/tool.jsonl")).unwrap();
    assert!(text.contains("\"data\":{\"record\":\"graph\"}"), "{text}");
    let found = corpus.extensions("k").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].data, data);
}

/// A batch is replaced as a whole: its extension records go with the rest,
/// and another batch's records stay.
#[test]
fn replacing_a_batch_replaces_its_extension_records() {
    let scratch = Scratch::new("replace");
    let corpus = corpus_in(&scratch);
    corpus
        .replace("batch-a", &[artifact("a"), extension("acme.timing/1", Some("a"), json!({"run": 1}))])
        .unwrap();
    corpus
        .replace("batch-b", &[artifact("b"), extension("acme.timing/1", Some("b"), json!({"run": 1}))])
        .unwrap();
    corpus
        .replace("batch-a", &[artifact("a"), extension("acme.timing/1", Some("a"), json!({"run": 2}))])
        .unwrap();

    let mut found: Vec<_> = corpus
        .extensions("acme.timing/1")
        .unwrap()
        .into_iter()
        .map(|record| (record.artifact_id.unwrap(), record.data["run"].as_u64().unwrap()))
        .collect();
    found.sort();
    assert_eq!(found, [("a".to_string(), 2), ("b".to_string(), 1)]);
}

/// Extension records change no digest row, no root and no reading of the
/// claims-family records.
#[test]
fn extension_records_do_not_change_digest_rows_or_the_root() {
    let scratch = Scratch::new("rows");
    let corpus = corpus_in(&scratch);
    admit_units(&corpus, "w", "batch", &[unit("f")]).unwrap();
    let dimensions = [Dimension::Names].into_iter().collect();
    let snapshot = |corpus: &Corpus| {
        let rows = corpus.digest_rows_filtered(None, None).unwrap();
        let addresses: Vec<_> = rows.iter().map(|row| address_of(row, &dimensions).unwrap()).collect();
        (format!("{rows:?}"), set_root(addresses))
    };
    let before = snapshot(&corpus);
    corpus.append("tool", &[extension("acme.timing/1", Some("w:batch"), json!({"ms": 4}))]).unwrap();
    assert_eq!(corpus.extensions("acme.timing/1").unwrap().len(), 1);
    assert_eq!(snapshot(&corpus), before);
    assert!(corpus.claims().unwrap().is_empty());
    assert!(corpus.links().unwrap().is_empty());
}

/// A kind is a name: not empty, no control characters. A bad one is refused
/// when written and when asked for, and nothing is written.
#[test]
fn an_extension_kind_must_be_a_name() {
    let scratch = Scratch::new("kind");
    let corpus = corpus_in(&scratch);
    for kind in ["", "acme\ntiming/1", "acme\u{7}"] {
        assert!(corpus.append("tool", &[extension(kind, None, json!(1))]).is_err(), "{kind:?}");
        assert!(corpus.extensions(kind).is_err(), "{kind:?}");
    }
    assert!(!scratch.0.join("corpus/tool.jsonl").exists());
}

/// A line that an older tool wrote for an `Artifact` still reads: the three
/// fields it carried are not part of the record any more and are ignored.
#[test]
fn an_artifact_line_with_the_retired_fields_still_reads() {
    let scratch = Scratch::new("artifact");
    let directory = scratch.0.join("corpus");
    std::fs::create_dir_all(&directory).unwrap();
    let line = json!({
        "record": "artifact",
        "artifact_id": "a1",
        "owner": "w",
        "origin": "o",
        "pipeline": "legacy",
        "optimize": true,
        "compiler": "1.2.3",
        "label": "l",
    });
    std::fs::write(directory.join("old.jsonl"), format!("{line}\n")).unwrap();

    let records = Corpus::open(&directory).unwrap().load_non_graph_records().unwrap();
    assert_eq!(records.len(), 1);
    assert!(matches!(
        &records[0],
        Record::Artifact { artifact_id, owner, origin, label, .. }
            if artifact_id == "a1" && owner == "w" && origin == "o" && label.as_deref() == Some("l")
    ));
    let rewritten = serde_json::to_value(&records[0]).unwrap();
    for field in ["pipeline", "optimize", "compiler"] {
        assert!(rewritten.get(field).is_none(), "{rewritten}");
    }
}

/// An `observation` line is a record kind core no longer has. Reading in full
/// says so, naming the file, the line, the kind, the tool that wrote it and
/// what to do; a read that needs only digest rows goes on.
#[test]
fn an_old_observation_line_is_refused_in_plain_words() {
    let scratch = Scratch::new("observation");
    let directory = scratch.0.join("corpus");
    std::fs::create_dir_all(&directory).unwrap();
    let artifact_line = serde_json::to_string(&artifact("a1")).unwrap();
    let observation_line = json!({
        "record": "observation",
        "artifact_id": "a1",
        "owner": "w",
        "unit": "u",
        "level": "l",
        "name": "n",
        "schema": "s",
        "stage_kind": "k",
        "stage": "s",
        "ordinal": 0,
        "function_graph_id": 0,
        "duration_us": 5,
        "metrics": {},
        "identity_address": "i",
        "shape_address": "s",
    });
    std::fs::write(directory.join("old.jsonl"), format!("{artifact_line}\n{observation_line}\n")).unwrap();

    let corpus = Corpus::open(&directory).unwrap();
    assert!(corpus.digest_rows_filtered(None, None).unwrap().is_empty());
    for error in [
        corpus.load_non_graph_records().unwrap_err().to_string(),
        corpus.extensions("lab.observation/1").unwrap_err().to_string(),
    ] {
        assert!(error.contains("old.jsonl:2"), "{error}");
        assert!(error.contains("observation record"), "{error}");
        assert!(error.contains("riff-catalog-lab"), "{error}");
        assert!(error.contains("ingest the corpus again"), "{error}");
        assert!(!error.contains("unknown variant"), "{error}");
    }
}
