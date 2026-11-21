//! Claims records in a corpus: what the loader refuses, and that no record
//! kind changes what a unit's digest rows say.

use std::collections::BTreeSet;
use std::path::PathBuf;

use riff_catalog_claims::{
    Attestation, Basis, Check, CheckTarget, Claim, Domain, Link, Predicate, Scope, Subject,
    Verdict, Witness,
};
use riff_catalog_core::{
    Digest, Dimension, EntityKey, Facet, FacetAddress, Graph, GraphKey, Name, NodeKey, RecipeDecl,
    Status, Unit, set_root, write_units,
};
use riff_catalog_tool::admit_units;
use riff_catalog_tool::corpus::{Corpus, Record};
use riff_catalog_tool::facet::{address_of, facet_address_of};

const RECIPE: &str = "toy/1";

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("riffcat-claims-{tag}-{}", std::process::id()));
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

fn toy(name: &str, ops: &[&str]) -> Graph {
    let key = |local: String| NodeKey::entity(EntityKey::new("toy.node", name, local).unwrap());
    let mut graph = Graph::new(
        GraphKey::new(EntityKey::new("toy.fn", "program", name).unwrap(), "fn").unwrap(),
    );
    let root = key("fn".into());
    graph.add_node(root.clone(), "toy.fn").unwrap();
    graph
        .add_field(&root, Dimension::Names, "name", name)
        .unwrap();
    for (index, op) in ops.iter().enumerate() {
        let node = key(format!("op{index}"));
        graph.add_node(node.clone(), "toy.op").unwrap();
        graph
            .add_field(&node, Dimension::Structure, "op", *op)
            .unwrap();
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

fn all_dimensions() -> BTreeSet<Dimension> {
    Dimension::ALL.into_iter().collect()
}

/// A line of the pre-version-3 attestation format: a graph address as the
/// subject, a bare property name, no scope, basis or verdict.
fn version_two_attestation_line() -> String {
    let zero = "00".repeat(32);
    serde_json::json!({
        "record": "attestation",
        "attestation": {
            "schema_version": 2,
            "subject": {
                "facet": {"policy_id": zero, "dimensions": ["structure"]},
                "value": {"combined": {"structure": zero}},
            },
            "property": "verified-total",
            "witness": {"kind": "lean-proof", "payload": []},
            "note": null,
        },
        "subject_display": "f (owner)",
    })
    .to_string()
}

#[test]
fn older_versions_are_refused() {
    let scratch = Scratch::new("older");
    let directory = scratch.0.join("corpus");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("attestations.jsonl"),
        version_two_attestation_line() + "\n",
    )
    .unwrap();

    // The corpus opens, and what is not a claims record still reads.
    let corpus = Corpus::open(&directory).unwrap();
    assert!(corpus.digest_rows_filtered(None, None).unwrap().is_empty());

    let error = corpus.attestations().unwrap_err().to_string();
    assert!(error.contains("schema_version 2"), "{error}");
    assert!(error.contains("attestations.jsonl:1"), "{error}");
    assert!(error.contains("re-assert from receipts"), "{error}");

    // Every claims reader refuses it, not only the one that names its kind.
    assert!(corpus.claims().is_err());
    assert!(corpus.links().is_err());
    assert!(corpus.checks().is_err());
    assert!(corpus.load_non_graph_records().is_err());
}

#[test]
fn a_current_claim_line_of_another_version_is_refused_too() {
    let scratch = Scratch::new("claim-version");
    let directory = scratch.0.join("corpus");
    let corpus = Corpus::open(&directory).unwrap();
    let zero = Digest::from_bytes([0; 32]);
    let facet = Facet::structure_only(zero);
    let address = FacetAddress::new(facet.clone(), [(Dimension::Structure, zero)].into()).unwrap();
    let mut claim = Claim::new(
        facet,
        address.clone(),
        address,
        Witness::new("note", []).unwrap(),
        None,
        None,
    )
    .unwrap();
    claim.schema_version = 2;
    corpus
        .append(
            "claims",
            &[Record::Claim {
                claim,
                left_display: "l".into(),
                right_display: "r".into(),
            }],
        )
        .unwrap();
    let error = corpus.claims().unwrap_err().to_string();
    assert!(error.contains("claims.jsonl:1"), "{error}");
    assert!(error.contains("schema_version 2"), "{error}");
}

/// A claim has no scope: a line that carries one is refused with its file and
/// line, not read as an unconditional equivalence.
#[test]
fn a_claim_line_with_an_unknown_field_is_refused() {
    let scratch = Scratch::new("claim-extra");
    let directory = scratch.0.join("corpus");
    std::fs::create_dir_all(&directory).unwrap();
    let zero = Digest::from_bytes([0; 32]);
    let facet = Facet::structure_only(zero);
    let address = FacetAddress::new(facet.clone(), [(Dimension::Structure, zero)].into()).unwrap();
    let claim = Claim::new(
        facet,
        address.clone(),
        address,
        Witness::new("note", []).unwrap(),
        None,
        None,
    )
    .unwrap();
    let mut line = serde_json::to_value(Record::Claim {
        claim,
        left_display: "l".into(),
        right_display: "r".into(),
    })
    .unwrap();
    let file = directory.join("claims.jsonl");

    // The line as written reads.
    std::fs::write(&file, line.to_string() + "\n").unwrap();
    let corpus = Corpus::open(&directory).unwrap();
    assert_eq!(corpus.claims().unwrap().len(), 1);

    // The same line with a scope on the claim does not.
    line["claim"]["scope"] = serde_json::json!({
        "assumptions": null,
        "domain": {"listed": {"root": "00".repeat(32), "count": 3}},
    });
    std::fs::write(&file, line.to_string() + "\n").unwrap();
    let error = format!("{:#}", corpus.claims().unwrap_err());
    assert!(error.contains("claims.jsonl:1"), "{error}");
    assert!(error.contains("scope"), "{error}");
}

/// L1: claims, attestations, links and checks never reach a unit's digest rows
/// or the corpus root.
#[test]
fn records_do_not_change_digest_rows() {
    let scratch = Scratch::new("rows");
    let mut corpus = Corpus::open(&scratch.0.join("corpus")).unwrap();
    corpus.declare(declaration()).unwrap();
    admit_units(&corpus, "w", "batch", &[unit("f", &["add", "mul"])]).unwrap();

    let dimensions = all_dimensions();
    let snapshot = |corpus: &Corpus| {
        let rows = corpus.digest_rows_filtered(None, None).unwrap();
        let addresses: Vec<_> = rows
            .iter()
            .map(|row| address_of(row, &dimensions).unwrap())
            .collect();
        (format!("{rows:?}"), set_root(addresses), rows)
    };
    let (before, root_before, rows) = snapshot(&corpus);
    assert_eq!(rows.len(), 2, "one row per keys mode");

    let address = facet_address_of(&rows[0], &dimensions).unwrap();
    let other = FacetAddress::new(
        Facet::structure_only(address.facet.policy_id),
        [(Dimension::Structure, Digest::from_bytes([9; 32]))].into(),
    )
    .unwrap();
    let witness = Witness::new("note", [("why".to_string(), "test".to_string())]).unwrap();
    let definition = Digest::from_bytes([3; 32]);
    let subject = Subject::Address(address.clone());

    let claim = Claim::new(
        other.facet.clone(),
        other.clone(),
        other.clone(),
        witness.clone(),
        None,
        None,
    )
    .unwrap();
    let attestation = Attestation::new(
        subject.clone(),
        Predicate::new("verified-total", definition).unwrap(),
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Proof,
        witness.clone(),
    );
    let link = Link::new(
        Predicate::new("toy/refines", definition).unwrap(),
        subject,
        Subject::Address(other),
        Scope {
            assumptions: Some(definition),
            domain: Domain::Listed {
                root: definition,
                count: 1,
            },
        },
        Verdict::Holds,
        Basis::Test,
        witness.clone(),
    );
    let check = Check::new(
        CheckTarget::Link,
        link.link_id(),
        "rerun",
        Verdict::Holds,
        witness,
    )
    .unwrap();

    corpus
        .append(
            "claims",
            &[Record::Claim {
                claim,
                left_display: "l".into(),
                right_display: "r".into(),
            }],
        )
        .unwrap();
    corpus
        .append(
            "attestations",
            &[Record::Attestation {
                attestation,
                subject_display: "f".into(),
            }],
        )
        .unwrap();
    corpus
        .append(
            "links",
            &[Record::Link {
                link,
                left_display: "f".into(),
                right_display: "g".into(),
            }],
        )
        .unwrap();
    corpus.append("checks", &[Record::Check { check }]).unwrap();

    // The records are there, and every digest row and the root are as before.
    assert_eq!(corpus.claims().unwrap().len(), 1);
    assert_eq!(corpus.attestations().unwrap().len(), 1);
    assert_eq!(corpus.links().unwrap().len(), 1);
    assert_eq!(corpus.checks().unwrap().len(), 1);
    let (after, root_after, _) = snapshot(&corpus);
    assert_eq!(before, after);
    assert_eq!(root_before, root_after);
}

/// `attest add` takes the predicate's definition and the basis, and the query
/// gate counts an attestation only on a basis the querier accepts.
#[test]
fn attest_and_gate_through_the_command_line() {
    use std::process::Command;

    let scratch = Scratch::new("cli");
    let units = scratch.0.join("units.jsonl");
    std::fs::write(
        &units,
        write_units(&[unit("f", &["add", "mul"]), unit("g", &["mul"])]),
    )
    .unwrap();
    let declaration_file = scratch.0.join("declaration.json");
    std::fs::write(
        &declaration_file,
        serde_json::to_string(&declaration()).unwrap(),
    )
    .unwrap();
    let corpus = scratch.0.join("corpus");

    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_riffcat-core"))
            .arg("--corpus")
            .arg(&corpus)
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr);
        (output.status.success(), text)
    };
    let ok = |args: &[&str]| {
        let (success, text) = run(args);
        assert!(success, "riffcat-core {args:?} failed:\n{text}");
        text
    };
    ok(&[
        "add",
        "--declaration",
        declaration_file.to_str().unwrap(),
        "--world",
        "w",
        units.to_str().unwrap(),
    ]);

    // The definition and the basis are required, and the basis has a vocabulary.
    let definition = "ab".repeat(32);
    let attest = |extra: &[&str]| {
        let mut args = vec![
            "attest",
            "add",
            "--unit",
            "toy-fn",
            "--subject",
            "w::=f",
            "--property",
            "verified",
        ];
        args.extend_from_slice(extra);
        run(&args)
    };
    assert!(!attest(&["--basis", "test"]).0, "no definition");
    assert!(!attest(&["--definition", &definition]).0, "no basis");
    let (success, text) = attest(&["--definition", &definition, "--basis", "magic"]);
    assert!(!success && text.contains("unknown basis"), "{text}");
    let (success, text) = attest(&["--definition", &definition, "--basis", "test"]);
    assert!(success && text.contains("on basis test"), "{text}");

    let bucket = |extra: &[&str]| {
        let mut args = vec![
            "bucket",
            "--unit",
            "toy-fn",
            "--facet",
            "structure",
            "--require",
            "verified",
        ];
        args.extend_from_slice(extra);
        ok(&args)
    };
    let both = bucket(&[]);
    assert!(
        both.contains("1 toy-fn graphs") && both.contains("1 rows excluded"),
        "{both}"
    );
    let tested = bucket(&["--basis", "test,run"]);
    assert!(tested.contains("1 toy-fn graphs"), "{tested}");
    let proved = bucket(&["--basis", "proof"]);
    assert!(
        proved.contains("0 toy-fn graphs") && proved.contains("2 rows excluded"),
        "{proved}"
    );

    let listed = ok(&["attest", "list"]);
    assert!(
        listed.contains("carries `verified` holds test unconditional, all inputs"),
        "{listed}"
    );
}
