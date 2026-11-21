//! Claims records in a corpus: what the loader refuses, and that no record
//! kind changes what a unit's digest rows say.

use std::collections::BTreeSet;
use std::path::PathBuf;

use riff_catalog_claims::{
    Attestation, Basis, Check, CheckTarget, Claim, ContentAlgorithm, Domain, Link, Predicate,
    Scope, Subject, Verdict, Witness,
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

/// A corpus of two toy units, `f` and `g`, driven through the `riffcat-core`
/// program as a user would.
struct Cli {
    _scratch: Scratch,
    corpus: PathBuf,
}

impl Cli {
    fn new(tag: &str) -> Self {
        let scratch = Scratch::new(tag);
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
        let cli = Self {
            _scratch: scratch,
            corpus,
        };
        cli.ok(&[
            "add",
            "--declaration",
            declaration_file.to_str().unwrap(),
            "--world",
            "w",
            units.to_str().unwrap(),
        ]);
        cli
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_riffcat-core"))
            .arg("--corpus")
            .arg(&self.corpus)
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr);
        (output.status.success(), text)
    }

    fn ok(&self, args: &[&str]) -> String {
        let (success, text) = self.run(args);
        assert!(success, "riffcat-core {args:?} failed:\n{text}");
        text
    }

    /// `attest add` about `f` with the property `verified`.
    fn attest_f(&self, extra: &[&str]) -> (bool, String) {
        self.attest("w::=f", extra)
    }

    /// `attest add` about a subject with the property `verified`.
    fn attest(&self, subject: &str, extra: &[&str]) -> (bool, String) {
        self.attest_property(subject, "verified", extra)
    }

    fn attest_property(&self, subject: &str, property: &str, extra: &[&str]) -> (bool, String) {
        let mut args = vec![
            "attest",
            "add",
            "--unit",
            "toy-fn",
            "--subject",
            subject,
            "--property",
            property,
        ];
        args.extend_from_slice(extra);
        self.run(&args)
    }

    /// `bucket --require verified` over the two units.
    fn bucket(&self, extra: &[&str]) -> String {
        self.bucket_for("verified", extra)
    }

    fn bucket_for(&self, property: &str, extra: &[&str]) -> String {
        let mut args = vec![
            "bucket",
            "--unit",
            "toy-fn",
            "--facet",
            "structure",
            "--require",
            property,
        ];
        args.extend_from_slice(extra);
        self.ok(&args)
    }
}

/// `attest add` takes the predicate's definition and the basis, and the query
/// gate counts an attestation only on a basis the querier accepts.
#[test]
fn attest_and_gate_through_the_command_line() {
    let cli = Cli::new("cli");

    // The definition and the basis are required, and the basis has a vocabulary.
    let definition = "ab".repeat(32);
    assert!(!cli.attest_f(&["--basis", "test"]).0, "no definition");
    assert!(!cli.attest_f(&["--definition", &definition]).0, "no basis");
    let (success, text) = cli.attest_f(&["--definition", &definition, "--basis", "magic"]);
    assert!(!success && text.contains("unknown basis"), "{text}");
    let (success, text) = cli.attest_f(&["--definition", &definition, "--basis", "test"]);
    assert!(success && text.contains("on basis test"), "{text}");

    let both = cli.bucket(&[]);
    assert!(
        both.contains("1 toy-fn graphs") && both.contains("1 rows excluded"),
        "{both}"
    );
    let tested = cli.bucket(&["--basis", "test,run"]);
    assert!(tested.contains("1 toy-fn graphs"), "{tested}");
    let proved = cli.bucket(&["--basis", "proof"]);
    assert!(
        proved.contains("0 toy-fn graphs") && proved.contains("2 rows excluded"),
        "{proved}"
    );

    let listed = cli.ok(&["attest", "list"]);
    assert!(
        listed.contains("carries `verified` holds test unconditional, all inputs"),
        "{listed}"
    );
}

/// L6 at the tool: a check that refutes the holding record, or a refuting
/// record beside it, takes the row out of `bucket --require`, and the output
/// says when a refuting record is the reason. Catches a tool gate that does
/// not load checks, and one that counts a holding record beside a refuting
/// one.
#[test]
fn a_refuting_record_or_check_excludes_the_row_at_the_tool() {
    let cli = Cli::new("refuted");
    let definition = "ab".repeat(32);
    let (success, text) = cli.attest_f(&["--definition", &definition, "--basis", "proof"]);
    assert!(success, "{text}");

    // f is attested and g is not.
    let before = cli.bucket(&[]);
    assert!(
        before.contains("1 toy-fn graphs") && before.contains("1 rows excluded"),
        "{before}"
    );
    assert!(!before.contains("blocked"), "{before}");

    let corpus = Corpus::open(&cli.corpus).unwrap();
    let holding = corpus.attestations().unwrap().remove(0);
    let witness = Witness::new("note", []).unwrap();

    // A refuting check on the holding record: it no longer counts, so f is
    // unattested like g. Taking the check away restores f (the check is what
    // changed the answer).
    let check = Check::new(
        CheckTarget::Attestation,
        holding.attestation_id(),
        "rerun",
        Verdict::Refuted,
        witness,
    )
    .unwrap();
    corpus.append("checks", &[Record::Check { check }]).unwrap();
    let checked = cli.bucket(&[]);
    assert!(
        checked.contains("0 toy-fn graphs") && checked.contains("2 rows excluded"),
        "{checked}"
    );
    assert!(!checked.contains("blocked"), "{checked}");
    corpus.replace("checks", &[]).unwrap();
    assert!(cli.bucket(&[]).contains("1 toy-fn graphs"));

    // A refuting record beside the holding one: f is blocked, and it is said.
    let mut refuting = holding.clone();
    refuting.verdict = Verdict::Refuted;
    refuting.basis = Basis::Test;
    corpus
        .append(
            "attestations",
            &[Record::Attestation {
                attestation: refuting,
                subject_display: "f".into(),
            }],
        )
        .unwrap();
    let refuted = cli.bucket(&[]);
    assert!(
        refuted.contains("0 toy-fn graphs") && refuted.contains("2 rows excluded"),
        "{refuted}"
    );
    assert!(
        refuted.contains("1 of them blocked by a refuting record or check"),
        "{refuted}"
    );
}

/// A changed definition is a different record: `--definition` selects the
/// records under one definition of a property, for support and for refutation.
/// Catches a tool that matches the name only, and one that pins support but
/// lets a refutation under another definition block.
#[test]
fn the_query_can_pin_the_definition_of_a_property() {
    let cli = Cli::new("definition");
    let (old, new) = ("ab".repeat(32), "cd".repeat(32));
    let (success, text) = cli.attest_f(&["--definition", &old, "--basis", "proof"]);
    assert!(success, "{text}");

    // f is attested under the old definition: the name matches it, and so does
    // the old definition, and the new one does not.
    let held = |extra: &[&str]| cli.bucket(extra).contains("1 toy-fn graphs");
    assert!(held(&[]));
    assert!(held(&["--definition", &old]));
    let other = cli.bucket(&["--definition", &new]);
    assert!(
        other.contains("0 toy-fn graphs") && other.contains("2 rows excluded"),
        "{other}"
    );

    // A refutation under the new definition blocks the name alone, and leaves
    // the old definition's record standing.
    let corpus = Corpus::open(&cli.corpus).unwrap();
    let mut refuting = corpus.attestations().unwrap().remove(0);
    refuting.property = Predicate::new("verified", Digest::from_hex(&new).unwrap()).unwrap();
    refuting.verdict = Verdict::Refuted;
    corpus
        .append(
            "attestations",
            &[Record::Attestation {
                attestation: refuting,
                subject_display: "f".into(),
            }],
        )
        .unwrap();
    assert!(!held(&[]));
    assert!(held(&["--definition", &old]));
    assert!(!held(&["--definition", &new]));

    // The pin is a digest and belongs to a query that names a property.
    let (success, text) = cli.run(&[
        "bucket",
        "--unit",
        "toy-fn",
        "--facet",
        "structure",
        "--require",
        "verified",
        "--definition",
        "not-hex",
    ]);
    assert!(!success, "{text}");
    let (success, text) = cli.run(&[
        "bucket",
        "--unit",
        "toy-fn",
        "--facet",
        "structure",
        "--definition",
        &old,
    ]);
    assert!(!success && text.contains("--require"), "{text}");
}

/// How many graphs a `bucket` summary line says it considered.
fn graphs_considered(output: &str) -> usize {
    let line = output
        .lines()
        .find(|line| line.contains(" toy-fn graphs -> "))
        .unwrap_or_else(|| panic!("no summary line in:\n{output}"));
    line.split_whitespace().next().unwrap().parse().unwrap()
}

/// `--domains` chooses the kinds of input set the gate counts, as `--basis`
/// chooses the bases: listed and generated records count only when asked for,
/// each kind separately, and exactly the kinds named count. The old
/// `--accept-listed` is gone. Catches a flag that treats listed and generated
/// alike, one that always counts records about every input, and one that
/// counts a kind not named.
#[test]
fn domains_choose_the_input_sets_the_gate_counts() {
    let cli = Cli::new("domains");
    let definition = "ab".repeat(32);
    let (success, text) = cli.attest_f(&["--definition", &definition, "--basis", "proof"]);
    assert!(success, "{text}");

    // g is attested by library calls: `verified` at a listed set of inputs,
    // `sampled` at inputs drawn by a generator.
    let corpus = Corpus::open(&cli.corpus).unwrap();
    let rows = corpus.digest_rows("toy-fn", "shape").unwrap();
    let g_row = rows.iter().find(|row| row.name == "g").unwrap();
    let g = Subject::Address(facet_address_of(g_row, &[Dimension::Structure].into()).unwrap());
    let digest = Digest::from_hex(&definition).unwrap();
    let on_g = |property: &str, domain: Domain, basis: Basis| Record::Attestation {
        attestation: Attestation::new(
            g.clone(),
            Predicate::new(property, digest).unwrap(),
            Scope {
                assumptions: None,
                domain,
            },
            Verdict::Holds,
            basis,
            Witness::new("note", []).unwrap(),
        ),
        subject_display: "g".into(),
    };
    corpus
        .append(
            "attestations",
            &[
                on_g(
                    "verified",
                    Domain::Listed {
                        root: digest,
                        count: 18,
                    },
                    Basis::Proof,
                ),
                on_g(
                    "sampled",
                    Domain::Generated {
                        generator: digest,
                        seed: 2026,
                        count: 1300,
                    },
                    Basis::Test,
                ),
            ],
        )
        .unwrap();

    let verified = |domains: &[&str]| {
        let mut extra = vec!["--domains"];
        extra.extend_from_slice(domains);
        graphs_considered(&cli.bucket(&extra))
    };
    let sampled = |domains: &[&str]| {
        let mut extra = vec!["--domains"];
        extra.extend_from_slice(domains);
        graphs_considered(&cli.bucket_for("sampled", &extra))
    };

    // By default only f (every input) counts.
    assert_eq!(graphs_considered(&cli.bucket(&[])), 1);
    assert_eq!(graphs_considered(&cli.bucket_for("sampled", &[])), 0);
    // Listed adds g's listed record; generated does not.
    assert_eq!(verified(&["all,listed"]), 2);
    assert_eq!(verified(&["all,generated"]), 1);
    // The kinds named are the kinds counted: not f's record about every input.
    assert_eq!(verified(&["listed"]), 1);
    assert_eq!(verified(&["generated"]), 0);
    // A generated record counts under `generated`, not under `listed`.
    assert_eq!(sampled(&["generated"]), 1);
    assert_eq!(sampled(&["all,listed"]), 0);
    assert_eq!(sampled(&["all,listed,generated"]), 1);

    // The flag has a vocabulary, belongs to a query that names a property, and
    // replaces `--accept-listed`.
    let query = |extra: &[&str]| {
        let mut args = vec!["bucket", "--unit", "toy-fn", "--facet", "structure"];
        args.extend_from_slice(extra);
        cli.run(&args)
    };
    let (success, text) = query(&["--require", "verified", "--domains", "magic"]);
    assert!(!success && text.contains("unknown domain"), "{text}");
    let (success, text) = query(&["--domains", "listed"]);
    assert!(!success && text.contains("--require"), "{text}");
    let (success, _) = query(&["--require", "verified", "--accept-listed"]);
    assert!(!success, "the old flag is gone");
}

/// How many classes a `bucket` summary line says it found.
fn classes_found(output: &str) -> usize {
    let line = output
        .lines()
        .find(|line| line.contains(" toy-fn graphs -> "))
        .unwrap_or_else(|| panic!("no summary line in:\n{output}"));
    let after = line.split(" -> ").nth(1).unwrap();
    after.split_whitespace().next().unwrap().parse().unwrap()
}

/// `--assume ROOT` says which roots the reader accepts; it does not switch on
/// claim merging, and with nothing to apply to it is an error. Catches an
/// `--assume` that implies `--claims`, one that is silently ignored without
/// `--claims` or `--require`, and `--basis` without `--require` being ignored.
#[test]
fn assume_accepts_a_root_without_switching_on_merging() {
    let cli = Cli::new("assume");
    let definition = "ab".repeat(32);
    for subject in ["w::=f", "w::=g"] {
        let (success, text) =
            cli.attest(subject, &["--definition", &definition, "--basis", "proof"]);
        assert!(success, "{text}");
    }
    // One claim, f and g equivalent, conditional on a root.
    let root = "cd".repeat(32);
    cli.ok(&[
        "claim",
        "add",
        "--unit",
        "toy-fn",
        "--left",
        "w::=f",
        "--right",
        "w::=g",
        "--assumptions",
        &root,
    ]);
    let query = |extra: &[&str]| {
        let mut args = vec!["bucket", "--unit", "toy-fn", "--facet", "structure"];
        args.extend_from_slice(extra);
        cli.run(&args)
    };
    let classes = |extra: &[&str]| {
        let (success, text) = query(extra);
        assert!(success, "{extra:?}: {text}");
        classes_found(&text)
    };

    // Without the root the conditional claim merges nothing.
    assert_eq!(classes(&["--claims"]), 2);
    assert_eq!(classes(&["--claims", "--assume", &root]), 1);
    // The root accepted for the gate does not merge: the classes stay apart
    // unless `--claims` asks for the merge as well.
    assert_eq!(classes(&["--require", "verified", "--assume", &root]), 2);
    assert_eq!(
        classes(&["--require", "verified", "--assume", &root, "--claims"]),
        1
    );

    // A root with nothing to apply to is refused, in `bucket` and `overlap`.
    let (success, text) = query(&["--assume", &root]);
    assert!(
        !success && text.contains("--assume applies to --claims or --require"),
        "{text}"
    );
    let (success, text) = cli.run(&[
        "overlap",
        "f",
        "g",
        "--unit",
        "toy-fn",
        "--facet",
        "structure",
        "--assume",
        &root,
    ]);
    assert!(
        !success && text.contains("--assume applies to --claims or --require"),
        "{text}"
    );

    // `--basis` names bases for the gate, so it needs one.
    let (success, text) = query(&["--basis", "proof"]);
    assert!(!success && text.contains("--require"), "{text}");
}

/// A listed or generated domain with no inputs is refused when a record is
/// read, with its file and line, so a record with nothing behind it cannot
/// pass a reader that accepts such sets. Catches a loader that reads count 0.
#[test]
fn an_empty_input_set_is_refused_when_read() {
    let scratch = Scratch::new("empty-domain");
    let corpus = Corpus::open(&scratch.0.join("corpus")).unwrap();
    let zero = Digest::from_bytes([0; 32]);
    let record = |domain: Domain| Record::Attestation {
        attestation: Attestation::new(
            Subject::content(ContentAlgorithm::Sha256, "stele-spec/1", zero).unwrap(),
            Predicate::new("verified", zero).unwrap(),
            Scope {
                assumptions: None,
                domain,
            },
            Verdict::Holds,
            Basis::Proof,
            Witness::new("note", []).unwrap(),
        ),
        subject_display: "s".into(),
    };

    // One input is read.
    corpus
        .append(
            "attestations",
            &[record(Domain::Listed {
                root: zero,
                count: 1,
            })],
        )
        .unwrap();
    assert_eq!(corpus.attestations().unwrap().len(), 1);

    // None is not.
    corpus
        .append(
            "attestations",
            &[record(Domain::Listed {
                root: zero,
                count: 0,
            })],
        )
        .unwrap();
    let error = format!("{:#}", corpus.attestations().unwrap_err());
    assert!(error.contains("attestations.jsonl:2"), "{error}");
    assert!(error.contains("at least one input"), "{error}");
}

/// L2 at the tool: a link whose relation is named `equivalent` merges no
/// classes under `--claims` and filters no rows under `--require equivalent`,
/// while a claim and an attestation about the same rows do (so the setup can
/// show a merge and an admission). Catches a tool that feeds links to the
/// closure or to the gate.
#[test]
fn links_never_merge_or_filter_at_the_tool() {
    let cli = Cli::new("links");
    let corpus = Corpus::open(&cli.corpus).unwrap();
    let rows = corpus.digest_rows("toy-fn", "shape").unwrap();
    let subject = |name: &str| {
        let row = rows.iter().find(|row| row.name == name).unwrap();
        Subject::Address(facet_address_of(row, &[Dimension::Structure].into()).unwrap())
    };
    let definition = Digest::from_bytes([3; 32]);
    let link = Link::new(
        Predicate::new("equivalent", definition).unwrap(),
        subject("f"),
        subject("g"),
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Proof,
        Witness::new("note", []).unwrap(),
    );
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
    assert_eq!(corpus.links().unwrap().len(), 1);

    let merged = |cli: &Cli| {
        let output = cli.ok(&[
            "bucket",
            "--unit",
            "toy-fn",
            "--facet",
            "structure",
            "--claims",
        ]);
        assert_eq!(graphs_considered(&output), 2);
        classes_found(&output)
    };
    let admitted = |cli: &Cli| graphs_considered(&cli.bucket_for("equivalent", &[]));

    // The link alone: two classes, and both rows excluded by the gate.
    assert_eq!(merged(&cli), 2);
    assert_eq!(admitted(&cli), 0);
    assert!(
        cli.bucket_for("equivalent", &[])
            .contains("2 rows excluded")
    );

    // A claim and an attestation of the same rows do act.
    cli.ok(&[
        "claim", "add", "--unit", "toy-fn", "--left", "w::=f", "--right", "w::=g",
    ]);
    assert_eq!(merged(&cli), 1);
    let (success, text) = cli.attest_property(
        "w::=f",
        "equivalent",
        &["--definition", &"ab".repeat(32), "--basis", "proof"],
    );
    assert!(success, "{text}");
    assert_eq!(admitted(&cli), 1);
}

/// A record the loader refuses stops the gate with its file and line; it is
/// not skipped, so a corpus that holds one never answers a gated query as if
/// the record were absent or as if it counted.
#[test]
fn a_refused_record_stops_the_gate() {
    let cli = Cli::new("refused");
    let definition = "ab".repeat(32);
    let (success, text) = cli.attest_f(&["--definition", &definition, "--basis", "proof"]);
    assert!(success, "{text}");
    assert_eq!(graphs_considered(&cli.bucket(&[])), 1);

    let file = cli.corpus.join("attestations.jsonl");
    let mut lines = std::fs::read_to_string(&file).unwrap();
    lines.push_str(&version_two_attestation_line());
    lines.push('\n');
    std::fs::write(&file, lines).unwrap();

    let (success, text) = cli.run(&[
        "bucket",
        "--unit",
        "toy-fn",
        "--facet",
        "structure",
        "--require",
        "verified",
    ]);
    assert!(!success, "{text}");
    assert!(text.contains("attestations.jsonl:2"), "{text}");
    assert!(text.contains("re-assert from receipts"), "{text}");
}
