//! The `riffcat-core` program driven as a user would, over claims records:
//! `attest add`, and the query gate that counts attestations, checks and links.

use std::path::PathBuf;

use riff_catalog_claims::{
    Attestation, Basis, Check, CheckTarget, ContentAlgorithm, Domain, Link, Predicate,
    Scope, Subject, Verdict, Witness,
};
use riff_catalog_core::{
    Digest, Dimension, EdgeRole, EntityKey, Facet, Graph, GraphKey, HashPolicy, Keys, Name,
    NodeKey, RecipeDecl, Status, Unit, blake3_content_digest, graph_address_with_exactness,
    write_units,
};
use riff_catalog_tool::corpus::{Corpus, Record};
use riff_catalog_tool::facet::{facet_address_of, facet_for_row};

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

/// A unit whose two `toy.op` nodes agree in every fact and are reached by the
/// same kind of edge from the root, so nothing tells them apart. Under free
/// keys its shape is not discrete, so its address at `structure` is not exact:
/// equal addresses do not prove the same graph.
fn symmetric_unit(name: &str) -> Unit {
    let key = |local: &str| NodeKey::entity(EntityKey::new("toy.node", name, local).unwrap());
    let mut graph = Graph::new(
        GraphKey::new(EntityKey::new("toy.fn", "program", name).unwrap(), "fn").unwrap(),
    );
    let root = key("fn");
    graph.add_node(root.clone(), "toy.fn").unwrap();
    graph
        .add_field(&root, Dimension::Names, "name", name)
        .unwrap();
    for local in ["left", "right"] {
        graph.add_node(key(local), "toy.op").unwrap();
        graph
            .add_field(&key(local), Dimension::Structure, "op", "add")
            .unwrap();
        graph
            .add_edge(&root, "uses", &key(local), EdgeRole::Data)
            .unwrap();
    }
    Unit {
        recipe: Name::new(RECIPE, "recipe").unwrap(),
        population: Name::new("toy-fn", "population").unwrap(),
        name: name.to_string(),
        status: Status::Final,
        graph,
    }
}

/// The declaration inferred from two sample graphs and the units to be added.
fn declaration(units: &[Unit]) -> RecipeDecl {
    let samples = [toy("a", &["add", "mul"]), toy("b", &[])];
    RecipeDecl::infer(
        RECIPE,
        samples.iter().chain(units.iter().map(|unit| &unit.graph)),
    )
    .unwrap()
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

/// A corpus of two toy units, `f` and `g`, driven through the `riffcat-core`
/// program as a user would.
struct Cli {
    _scratch: Scratch,
    corpus: PathBuf,
}

impl Cli {
    fn new(tag: &str) -> Self {
        Self::with_units(tag, &[unit("f", &["add", "mul"]), unit("g", &["mul"])])
    }

    fn with_units(tag: &str, units: &[Unit]) -> Self {
        let scratch = Scratch::new(tag);
        let units_file = scratch.0.join("units.jsonl");
        std::fs::write(&units_file, write_units(units)).unwrap();
        let declaration_file = scratch.0.join("declaration.json");
        std::fs::write(
            &declaration_file,
            serde_json::to_string(&declaration(units)).unwrap(),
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
            units_file.to_str().unwrap(),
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

/// A refuting check that points at a claim stops that claim from merging under
/// `--claims`, in `bucket` and `overlap`, and the summary counts the claims left
/// out. A confirming check, or a refuting check of another kind of record with
/// the same id, changes nothing. Catches a query that merges a refuted claim,
/// and one that drops the claim without saying so.
#[test]
fn a_refuting_check_on_a_claim_stops_it_merging_at_the_tool() {
    let cli = Cli::new("refuted-claim");
    let query = |command: &str, selectors: &[&str]| {
        let mut args = vec![command];
        args.extend_from_slice(selectors);
        args.extend_from_slice(&["--unit", "toy-fn", "--facet", "structure", "--claims"]);
        cli.ok(&args)
    };
    let bucket = || query("bucket", &[]);
    let overlap = || query("overlap", &["w::=f", "w::=g"]);
    cli.ok(&[
        "claim", "add", "--unit", "toy-fn", "--left", "w::=f", "--right", "w::=g",
    ]);
    let left_out = "1 claim left out (refuted by a check)";

    // The claim merges f and g, and nothing is left out.
    let merged = bucket();
    assert_eq!(classes_found(&merged), 1, "{merged}");
    assert!(!merged.contains("left out"), "{merged}");
    let merged = overlap();
    assert!(merged.contains("shared: 1,"), "{merged}");
    assert!(!merged.contains("left out"), "{merged}");

    let corpus = Corpus::open(&cli.corpus).unwrap();
    let claim_id = corpus.claims().unwrap().remove(0).claim_id();
    let check = |target_kind, verdict| Record::Check {
        check: Check::new(
            target_kind,
            claim_id,
            "rerun",
            verdict,
            Witness::new("note", []).unwrap(),
        )
        .unwrap(),
    };

    // Checks that do not refute this claim change nothing.
    corpus
        .append(
            "checks",
            &[
                check(CheckTarget::Claim, Verdict::Holds),
                check(CheckTarget::Attestation, Verdict::Refuted),
                check(CheckTarget::Link, Verdict::Refuted),
            ],
        )
        .unwrap();
    let unchanged = bucket();
    assert_eq!(classes_found(&unchanged), 1, "{unchanged}");
    assert!(!unchanged.contains("left out"), "{unchanged}");

    // A refuting check on the claim: f and g are apart, and it is said.
    corpus
        .append("checks", &[check(CheckTarget::Claim, Verdict::Refuted)])
        .unwrap();
    let apart = bucket();
    assert_eq!(classes_found(&apart), 2, "{apart}");
    assert!(apart.contains(left_out), "{apart}");
    let apart = overlap();
    assert!(apart.contains("shared: 0,"), "{apart}");
    assert!(apart.contains(left_out), "{apart}");

    // The merge is back when the check is taken away.
    corpus.replace("checks", &[]).unwrap();
    assert_eq!(classes_found(&bucket()), 1);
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

/// A proof is about every graph with the address, so `--require` counts it
/// only for an exact address: `f` has a rigid shape and `h` has two
/// indistinguishable nodes. A test record carries both, and
/// `--allow-inexact-proof` counts the proof about `h`. Catches a gate that
/// counts a proof about an address that equal graphs may not share, one that
/// leaves out a test record for the same reason, and an output that does not
/// say why the row is gone.
#[test]
fn exactness_proof_counts_only_for_an_exact_address_at_the_tool() {
    let note = "1 of them have only proof-basis records about an inexact address";
    let definition = "ab".repeat(32);
    let setup = |tag: &str, basis: &str| {
        let cli = Cli::with_units(
            tag,
            &[unit("f", &["add", "mul"]), symmetric_unit("h")],
        );
        for subject in ["w::=f", "w::=h"] {
            let (success, text) =
                cli.attest(subject, &["--definition", &definition, "--basis", basis]);
            assert!(success, "{text}");
        }
        cli
    };
    let overlap = |cli: &Cli, extra: &[&str]| {
        let mut args = vec![
            "overlap", "w::=f", "w::=h", "--unit", "toy-fn", "--facet", "structure",
            "--require", "verified",
        ];
        args.extend_from_slice(extra);
        cli.ok(&args)
    };

    let cli = setup("exactness-proof", "proof");
    let kept = cli.bucket(&[]);
    assert!(
        kept.contains("1 toy-fn graphs") && kept.contains("1 rows excluded"),
        "{kept}"
    );
    assert!(kept.contains(note), "{kept}");
    assert!(!kept.contains("blocked"), "{kept}");
    let seen = overlap(&cli, &[]);
    assert!(
        seen.contains("1 rows excluded by --require verified") && seen.contains(note),
        "{seen}"
    );
    assert!(seen.contains("A: 1 classes, B: 0 classes"), "{seen}");

    // With the opt-out both rows count and nothing is said.
    let both = cli.bucket(&["--allow-inexact-proof"]);
    assert!(
        both.contains("2 toy-fn graphs") && both.contains("0 rows excluded"),
        "{both}"
    );
    assert!(!both.contains("inexact"), "{both}");
    let seen = overlap(&cli, &["--allow-inexact-proof"]);
    assert!(seen.contains("A: 1 classes, B: 1 classes"), "{seen}");
    assert!(!seen.contains("inexact") && !seen.contains("excluded"), "{seen}");

    // The proof about `h` is the only thing the flag changes: it needs
    // `--require`, and `--basis` still narrows what counts.
    let (success, text) = cli.run(&[
        "bucket", "--unit", "toy-fn", "--facet", "structure", "--allow-inexact-proof",
    ]);
    assert!(!success && text.contains("--require"), "{text}");
    let narrowed = cli.bucket(&["--allow-inexact-proof", "--basis", "test"]);
    assert!(narrowed.contains("0 toy-fn graphs"), "{narrowed}");

    // A test record names the inputs it covers and needs no exact address.
    let cli = setup("exactness-test", "test");
    let kept = cli.bucket(&[]);
    assert!(
        kept.contains("2 toy-fn graphs") && kept.contains("0 rows excluded"),
        "{kept}"
    );
    assert!(!kept.contains("inexact"), "{kept}");
    let seen = overlap(&cli, &[]);
    assert!(seen.contains("A: 1 classes, B: 1 classes"), "{seen}");
    assert!(!seen.contains("inexact") && !seen.contains("excluded"), "{seen}");
}

/// Rows that share an address count as exact only when every one of them says
/// so. The same unit graph is admitted into two worlds, so two rows have one
/// address at the facet. In the second corpus the second world's file is then
/// rewritten with the exactness bits removed, as a corpus written by an older
/// tool holds them (the program always writes the bits, so the record is
/// edited by hand here). That row claims nothing, so the address is not exact
/// for the gate even though the other row says it is. Catches a gate that
/// trusts one row's claim over another's silence.
#[test]
fn exactness_rows_sharing_an_address_must_all_claim_it() {
    let note = "2 of them have only proof-basis records about an inexact address";
    let definition = "ab".repeat(32);
    let setup = |tag: &str, strip_second_world: bool| {
        let cli = Cli::with_units(tag, &[unit("f", &["add", "mul"])]);
        let dir = &cli._scratch.0;
        cli.ok(&[
            "add",
            "--declaration",
            dir.join("declaration.json").to_str().unwrap(),
            "--world",
            "w2",
            dir.join("units.jsonl").to_str().unwrap(),
        ]);
        if strip_second_world {
            let file = std::fs::read_dir(&cli.corpus)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with("units-w2"))
                })
                .expect("the second world's records");
            let text = std::fs::read_to_string(&file).unwrap();
            let mut stripped = 0;
            let rewritten: Vec<String> = text
                .lines()
                .map(|line| {
                    let mut record: serde_json::Value = serde_json::from_str(line).unwrap();
                    if record["record"] == "digest" {
                        record.as_object_mut().unwrap().remove("exactness").unwrap();
                        stripped += 1;
                    }
                    record.to_string()
                })
                .collect();
            assert_eq!(stripped, 2, "an identity and a shape row");
            std::fs::write(&file, rewritten.join("\n") + "\n").unwrap();
        }
        let (success, text) =
            cli.attest("w2::=f", &["--definition", &definition, "--basis", "proof"]);
        assert!(success, "{text}");
        cli
    };

    // One row claims the address and one claims nothing: both are left out.
    let cli = setup("exactness-disagree", true);
    let kept = cli.bucket(&[]);
    assert!(
        kept.contains("0 toy-fn graphs") && kept.contains("2 rows excluded"),
        "{kept}"
    );
    assert!(kept.contains(note), "{kept}");
    assert!(!kept.contains("blocked"), "{kept}");

    // With the opt-out both rows are kept.
    let both = cli.bucket(&["--allow-inexact-proof"]);
    assert!(
        both.contains("2 toy-fn graphs") && both.contains("0 rows excluded"),
        "{both}"
    );
    assert!(!both.contains("inexact"), "{both}");

    // Control: both rows say the address is exact, and the proof counts.
    let cli = setup("exactness-agree", false);
    let kept = cli.bucket(&[]);
    assert!(
        kept.contains("2 toy-fn graphs") && kept.contains("0 rows excluded"),
        "{kept}"
    );
    assert!(!kept.contains("inexact"), "{kept}");
}

/// `addresses` prints each row's own full address and exactness bit. The
/// expectation is computed here from the graph with `riff_catalog_core`, under
/// the policy ingest uses for mode `shape` (the recipe and free keys), not read
/// back from the corpus. Catches an address cut short, an address that differs
/// from the one the library computes for the graph, an exactness bit that is
/// missing, inverted or taken from another row, and a text form that disagrees
/// with the JSON form or with the classes `bucket` prints.
#[test]
fn addresses_prints_the_full_address_and_exactness_of_each_row() {
    let units = [unit("f", &["add", "mul"]), symmetric_unit("s")];
    let cli = Cli::with_units("addresses", &units);
    let policy = HashPolicy::new(RECIPE, Keys::Free).unwrap();
    // The toy recipe fills `names` and `structure` only, which is what the
    // `all` facet means for its rows.
    for (spec, dimensions) in [
        ("structure", vec![Dimension::Structure]),
        ("all", vec![Dimension::Names, Dimension::Structure]),
    ] {
        let facet = Facet::new(policy.policy_id(), dimensions).unwrap();
        let expected: Vec<(String, String, bool)> = ["f", "s"]
            .iter()
            .map(|name| {
                let unit = units.iter().find(|unit| unit.name == *name).unwrap();
                let address = graph_address_with_exactness(&policy, &unit.graph, &facet).unwrap();
                (
                    name.to_string(),
                    address.address.address_digest().to_hex(),
                    address.exact,
                )
            })
            .collect();

        let json = cli.ok(&["--json", "addresses", "--unit", "toy-fn", "--facet", spec]);
        let rows: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        assert_eq!(rows.len(), 2, "{json}");
        for (row, (name, address, exact)) in rows.iter().zip(&expected) {
            assert_eq!(row["name"], name.as_str(), "{json}");
            let printed = row["address"].as_str().unwrap();
            assert_eq!(printed.len(), 64, "{json}");
            assert!(
                printed.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')),
                "{json}"
            );
            assert_eq!(printed, address, "{spec} {name}: {json}");
            assert_eq!(row["exact"], serde_json::Value::Bool(*exact), "{spec} {name}: {json}");
            let artifact = row["artifact"].as_str().unwrap();
            assert!(artifact.starts_with("w:") && artifact.ends_with("units.jsonl"), "{json}");
        }
        if spec == "structure" {
            assert_eq!(
                expected.iter().map(|(_, _, exact)| *exact).collect::<Vec<_>>(),
                [true, false],
                "`f` is rigid and `s` has two indistinguishable nodes"
            );
        }

        // The classes `bucket` prints start with the first 16 characters.
        let bucket = cli.ok(&[
            "bucket", "--unit", "toy-fn", "--facet", spec, "--min-size", "1",
        ]);
        let classes: Vec<&str> = bucket
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .collect();
        for (name, address, _) in &expected {
            assert!(
                classes.contains(&&address[..16]),
                "{spec} {name}: {} not among the classes of\n{bucket}",
                &address[..16]
            );
        }

        // The text form prints the same values.
        let text = cli.ok(&["addresses", "--unit", "toy-fn", "--facet", spec]);
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().unwrap().split_whitespace().collect();
        assert_eq!(header, ["address", "exact", "artifact", "name"], "{text}");
        lines.next().expect("the rule under the header");
        for (line, (name, address, exact)) in lines.zip(&expected) {
            let cells: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(cells.len(), 4, "{text}");
            assert_eq!(cells[0], address, "{text}");
            assert_eq!(cells[1], if *exact { "yes" } else { "no" }, "{text}");
            assert_eq!(cells[3], name, "{text}");
        }
    }

    // `--name` keeps the rows with exactly that name, and a name that
    // matches nothing is an error rather than an empty table.
    let one = cli.ok(&["--json", "addresses", "--unit", "toy-fn", "--name", "s"]);
    let rows: Vec<serde_json::Value> = serde_json::from_str(&one).unwrap();
    assert_eq!(rows.len(), 1, "{one}");
    assert_eq!(rows[0]["name"], "s", "{one}");
    let (success, text) = cli.run(&["addresses", "--unit", "toy-fn", "--name", "missing"]);
    assert!(!success && text.contains("no digest rows"), "{text}");
}

/// The text of a content subject of `blake3`, media `evm-runtime/1`.
fn content_text(digest: &Digest) -> String {
    format!("content:blake3:evm-runtime/1:{}", digest.to_hex())
}

fn content_subject(digest: Digest) -> Subject {
    Subject::content(ContentAlgorithm::Blake3, "evm-runtime/1", digest).unwrap()
}

/// The `link list --json` document, as a list of entries.
fn link_entries(cli: &Cli, extra: &[&str]) -> Vec<serde_json::Value> {
    let mut args = vec!["--json", "link", "list"];
    args.extend_from_slice(extra);
    let entries: serde_json::Value = serde_json::from_str(&cli.ok(&args)).unwrap();
    entries.as_array().unwrap().clone()
}

/// `link add` between two stored rows (by `row:` subjects), with the flags
/// every link needs.
fn link_rows(cli: &Cli, left: &str, right: &str, relation: &str) -> String {
    cli.ok(&[
        "link",
        "add",
        "--unit",
        "toy-fn",
        "--left",
        left,
        "--right",
        right,
        "--relation",
        relation,
        "--definition",
        &"ab".repeat(32),
        "--basis",
        "proof",
    ])
}

/// The id a `link add` printed: the last word of its line.
fn printed_link_id(output: &str) -> String {
    let line = output.lines().find(|line| line.starts_with("linked: ")).unwrap();
    line.rsplit(' ').next().unwrap().to_string()
}

/// A link written by `link add` is read back by `link list`, in text and in
/// JSON, with the id `link add` printed and the subject ids the library
/// computes for the two rows.
#[test]
fn link_add_then_list_round_trips_in_text_and_json() {
    let cli = Cli::new("link-round-trip");
    let out = cli.ok(&[
        "link", "add", "--unit", "toy-fn", "--left", "row:w::=f", "--right", "row:w::=g",
        "--relation", "refines", "--definition", &"ab".repeat(32), "--basis", "test",
        "--witness", "run=7", "--note", "by hand",
    ]);
    let id = printed_link_id(&out);
    assert_eq!(id.len(), 64, "{out}");
    assert!(out.contains("f (") && out.contains("[refines] holds test unconditional"), "{out}");

    let text = cli.ok(&["link", "list"]);
    assert!(
        text.contains(&format!("link {}:", &id[..16]))
            && text.contains("[refines] holds test unconditional, all inputs: by hand"),
        "{text}"
    );

    let corpus = Corpus::open(&cli.corpus).unwrap();
    let rows = corpus.digest_rows("toy-fn", "shape").unwrap();
    let address = |name: &str| {
        let row = rows.iter().find(|row| row.name == name).unwrap();
        Subject::Address(facet_address_of(row, &[Dimension::Structure].into()).unwrap()).subject_id()
    };
    let entries = link_entries(&cli, &[]);
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry["link_id"], id.as_str());
    assert_eq!(entry["left_subject_id"], address("f").to_hex().as_str());
    assert_eq!(entry["right_subject_id"], address("g").to_hex().as_str());
    assert_eq!(entry["link"]["relation"]["name"], "refines");
    assert_eq!(entry["link"]["verdict"], "holds");
    assert_eq!(entry["link"]["basis"], "test");
    assert_eq!(entry["link"]["note"], "by hand");
    assert_eq!(entry["link"]["witness"]["payload"][0][1], "7");
    assert_eq!(corpus.links().unwrap().len(), 1);

    // No links of another relation, and the empty list is still a document.
    assert!(link_entries(&cli, &["--relation", "lowers"]).is_empty());
    assert!(cli.ok(&["link", "list", "--relation", "lowers"]).contains("no links match"));
}

/// `--from`, `--to` and `--relation` (with its definition) each narrow the
/// list, and together they narrow it to the links that satisfy all of them.
#[test]
fn link_list_filters_by_from_to_and_relation() {
    let cli = Cli::new("link-filters");
    let blob = content_text(&Digest::from_bytes([9; 32]));
    link_rows(&cli, "row:w::=f", "row:w::=g", "refines");
    link_rows(&cli, "row:w::=g", "row:w::=f", "refines");
    cli.ok(&[
        "link", "add", "--unit", "toy-fn", "--left", "row:w::=f", "--right", &blob, "--relation",
        "lowers", "--definition", &"cd".repeat(32), "--basis", "run",
    ]);
    assert_eq!(link_entries(&cli, &[]).len(), 3);
    assert_eq!(link_entries(&cli, &["--unit", "toy-fn", "--from", "row:w::=f"]).len(), 2);
    assert_eq!(link_entries(&cli, &["--unit", "toy-fn", "--to", "row:w::=f"]).len(), 1);
    assert_eq!(link_entries(&cli, &["--to", &blob]).len(), 1);
    assert_eq!(link_entries(&cli, &["--relation", "refines"]).len(), 2);
    assert_eq!(link_entries(&cli, &["--relation", "lowers"]).len(), 1);
    let one = link_entries(
        &cli,
        &["--unit", "toy-fn", "--from", "row:w::=f", "--relation", "refines"],
    );
    assert_eq!(one.len(), 1);
    assert_eq!(one[0]["right"], "g (w)");
    // The definition pins the relation: another definition of the name is another relation.
    let defined = |definition: &str| {
        link_entries(&cli, &["--relation", "lowers", "--definition", definition]).len()
    };
    assert_eq!(defined(&"cd".repeat(32)), 1);
    assert_eq!(defined(&"ee".repeat(32)), 0);
    // A definition names a relation, so it needs one.
    let (success, text) = cli.run(&["link", "list", "--definition", &"cd".repeat(32)]);
    assert!(!success && text.contains("--relation"), "{text}");
}

/// `--right-blob` stores the file in the corpus and makes its content subject
/// the right end; the bytes are read back by their digest.
#[test]
fn link_right_blob_stores_the_file_and_links_its_content_subject() {
    let cli = Cli::new("link-blob");
    let bytes = b"\x60\x80\x60\x40 residue".to_vec();
    let file = cli._scratch.0.join("residue.bin");
    std::fs::write(&file, &bytes).unwrap();
    let digest = blake3_content_digest(&bytes);
    let out = cli.ok(&[
        "link", "add", "--unit", "toy-fn", "--left", "row:w::=f", "--right-blob",
        file.to_str().unwrap(), "--media", "evm-runtime/1", "--relation", "lowers",
        "--definition", &"ab".repeat(32), "--basis", "run",
    ]);
    assert!(out.contains(&format!("stored blob blake3:{}", digest.to_hex())), "{out}");

    let entries = link_entries(&cli, &[]);
    assert_eq!(
        entries[0]["right_subject_id"],
        content_subject(digest).subject_id().to_hex().as_str()
    );
    let corpus = Corpus::open(&cli.corpus).unwrap();
    assert_eq!(corpus.get_blob(ContentAlgorithm::Blake3, &digest).unwrap(), Some(bytes));
    // The link is found from the blob's subject.
    assert_eq!(link_entries(&cli, &["--to", &content_text(&digest)]).len(), 1);

    // A blob needs its media, and is another way to give the right end.
    let (success, text) = cli.run(&[
        "link", "add", "--left", "content:blake3:a/1:00", "--right-blob", file.to_str().unwrap(),
        "--relation", "r", "--definition", &"ab".repeat(32), "--basis", "run",
    ]);
    assert!(!success && text.contains("--media"), "{text}");
    let (success, text) = cli.run(&[
        "link", "add", "--left", &content_text(&digest), "--right", &content_text(&digest),
        "--right-blob", file.to_str().unwrap(), "--media", "a/1", "--relation", "r",
        "--definition", &"ab".repeat(32), "--basis", "run",
    ]);
    assert!(!success && text.contains("cannot be used with"), "{text}");
}

/// A fragment is the left end of a link to a blob, and is found from both ends
/// by its text form. Its facet takes the policy of the unit's stored rows.
#[test]
fn link_fragment_to_blob_is_found_from_both_ends() {
    let cli = Cli::new("link-fragment");
    let bytes = b"derived unit".to_vec();
    let file = cli._scratch.0.join("derived.bin");
    std::fs::write(&file, &bytes).unwrap();
    let node = "cd".repeat(32);
    let fragment = format!("reached:structure:{node}");
    cli.ok(&[
        "link", "add", "--unit", "toy-fn", "--left", &fragment, "--right-blob",
        file.to_str().unwrap(), "--media", "toy-unit/1", "--relation", "derives",
        "--definition", &"ab".repeat(32), "--basis", "run",
    ]);

    let corpus = Corpus::open(&cli.corpus).unwrap();
    let row = corpus.digest_rows("toy-fn", "shape").unwrap().remove(0);
    let facet = facet_for_row(&row, &[Dimension::Structure].into()).unwrap();
    let expected = Subject::reached(facet, Digest::from_hex(&node).unwrap()).subject_id();
    let from = link_entries(&cli, &["--unit", "toy-fn", "--from", &fragment]);
    assert_eq!(from.len(), 1);
    assert_eq!(from[0]["left_subject_id"], expected.to_hex().as_str());
    assert_eq!(from[0]["left"], format!("fragment reached {}", &node[..16]).as_str());
    let digest = blake3_content_digest(&bytes);
    let to = format!("content:blake3:toy-unit/1:{}", digest.to_hex());
    assert_eq!(link_entries(&cli, &["--to", &to]).len(), 1);

    // `scoped` is another subject than `reached` at the same digest, and needs
    // exactly one dimension.
    let scoped = format!("scoped:structure:{node}");
    assert!(link_entries(&cli, &["--unit", "toy-fn", "--from", &scoped]).is_empty());
    let (success, text) = cli.run(&["link", "list", "--unit", "toy-fn", "--from", &format!("scoped:all:{node}")]);
    assert!(!success && text.contains("one dimension"), "{text}");
}

/// A subject that is not one of the four forms is refused with the forms, and
/// nothing is written.
#[test]
fn link_malformed_subject_is_refused_with_a_plain_message() {
    let cli = Cli::new("link-malformed");
    let hex = "ab".repeat(32);
    let cases = [
        ("w::=f", "is not a subject"),
        ("row:", "nothing after `row:`"),
        ("row:no-such-row", "matches nothing"),
        ("content:md5:evm-runtime/1:00", "unknown content algorithm"),
        ("content:blake3:evm-runtime/1", "content:ALGORITHM:MEDIA:HEX"),
        ("content:blake3:evm-runtime/1:xyz", "64 lowercase hex digits"),
        ("reached:structure", "reached:FACET:HEX"),
        ("reached:bogus:abababababababababababababababababababababababababababababababab", "unknown dimension"),
    ];
    for (subject, expected) in cases {
        let (success, text) = cli.run(&[
            "link", "add", "--unit", "toy-fn", "--left", subject, "--right",
            &content_text(&Digest::from_bytes([1; 32])), "--relation", "r", "--definition", &hex,
            "--basis", "run",
        ]);
        assert!(!success && text.contains(expected), "{subject}: {text}");
    }
    // A fragment is read under the policy of stored rows, so it needs a unit.
    let (success, text) = cli.run(&[
        "link", "add", "--left", "scoped:structure:abababababababababababababababababababababababababababababababab",
        "--right", &content_text(&Digest::from_bytes([1; 32])), "--relation", "r",
        "--definition", &hex, "--basis", "run",
    ]);
    assert!(!success && text.contains("give --unit"), "{text}");
    assert!(cli.ok(&["link", "list"]).contains("no links match"));
}

/// The scope flags write the scope they name, and a set of no inputs is
/// refused where it is given.
#[test]
fn link_add_writes_the_scope_and_verdict_it_is_given() {
    let cli = Cli::new("link-scope");
    let blob = content_text(&Digest::from_bytes([5; 32]));
    let root = "12".repeat(32);
    let add = |extra: &[&str]| {
        let mut args = vec![
            "link", "add", "--left", &blob, "--right", &blob, "--relation", "same",
            "--definition", &root, "--basis", "test",
        ];
        args.extend_from_slice(extra);
        cli.run(&args)
    };
    let (success, text) = add(&["--assumptions", &root, "--listed", &format!("{root}:3"), "--verdict", "refuted"]);
    assert!(success && text.contains("modulo") && text.contains("3 listed inputs") && text.contains("refuted"), "{text}");
    let (success, text) = add(&["--generated", &format!("{root}:7:5")]);
    assert!(success && text.contains("5 generated inputs (seed 7)"), "{text}");
    for (flags, expected) in [
        (["--listed", &format!("{root}:0")], "at least 1"),
        (["--listed", "nonsense"], "ROOT:COUNT"),
        (["--generated", "a:b"], "GENERATOR:SEED:COUNT"),
        (["--verdict", "maybe"], "unknown verdict"),
    ] {
        let (success, text) = add(&flags);
        assert!(!success && text.contains(expected), "{flags:?}: {text}");
    }
    assert_eq!(link_entries(&cli, &[]).len(), 2);
}

/// An attestation record about `subject`, written as a producer would.
fn attestation(subject: Subject, property: &str, verdict: Verdict, basis: Basis, scope: Scope) -> Attestation {
    Attestation::new(
        subject,
        Predicate::new(property, Digest::from_bytes([7; 32])).unwrap(),
        scope,
        verdict,
        basis,
        Witness::new("note", [("n".to_string(), format!("{verdict}{basis}"))]).unwrap(),
    )
}

fn write_attestation(corpus: &Corpus, attestation: &Attestation) -> Digest {
    corpus
        .append(
            "attestations",
            &[Record::Attestation { attestation: attestation.clone(), subject_display: "s".into() }],
        )
        .unwrap();
    attestation.attestation_id()
}

fn support_json(cli: &Cli, subject: &str, extra: &[&str]) -> serde_json::Value {
    let mut args = vec!["--json", "support", "--subject", subject, "--require", "total"];
    args.extend_from_slice(extra);
    serde_json::from_str(&cli.ok(&args)).unwrap()
}

fn ids(value: &serde_json::Value) -> Vec<String> {
    value.as_array().unwrap().iter().map(|id| id.as_str().unwrap().to_string()).collect()
}

fn reasons(report: &serde_json::Value) -> Vec<(String, String)> {
    report["left_out"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| (entry["id"].as_str().unwrap().to_string(), entry["reason"].as_str().unwrap().to_string()))
        .collect()
}

/// `support --subject` over a content subject: a holding proof counts (a content
/// subject is exact), and each record that does not is left out with the first
/// condition it fails. Catches a reason that names the wrong condition and a
/// counted list that disagrees with the verdict.
#[test]
fn support_subject_counts_a_content_subject_and_says_why_others_did_not() {
    let cli = Cli::new("support-content");
    let digest = Digest::from_bytes([4; 32]);
    let text = content_text(&digest);
    let corpus = Corpus::open(&cli.corpus).unwrap();

    let none = cli.ok(&["support", "--subject", &text, "--require", "total"]);
    assert!(none.contains("`total` unsupported; 0 counted, 0 left out"), "{none}");

    let subject = content_subject(digest);
    let holds = write_attestation(&corpus, &attestation(subject.clone(), "total", Verdict::Holds, Basis::Proof, Scope::unconditional()));
    let root = Digest::from_bytes([8; 32]);
    let conditional = write_attestation(
        &corpus,
        &attestation(subject.clone(), "total", Verdict::Holds, Basis::Test, Scope { assumptions: Some(root), domain: Domain::All }),
    );
    let listed = write_attestation(
        &corpus,
        &attestation(subject.clone(), "total", Verdict::Holds, Basis::Run, Scope { assumptions: None, domain: Domain::Listed { root, count: 2 } }),
    );
    // Another property, ignored: it is not listed at all.
    write_attestation(&corpus, &attestation(subject.clone(), "other", Verdict::Holds, Basis::Run, Scope::unconditional()));

    let line = cli.ok(&["support", "--subject", &text, "--require", "total"]);
    assert!(
        line.contains("`total` supported; 1 counted, 2 left out (1 assumptions_not_assumed, 1 domain_not_accepted)"),
        "{line}"
    );
    let report = support_json(&cli, &text, &[]);
    assert_eq!(report["subject_id"], subject.subject_id().to_hex().as_str());
    assert_eq!(report["support"], "supported");
    assert_eq!(report["property"], "total");
    assert_eq!(ids(&report["counted"]), vec![holds.to_hex()]);
    let mut left_out = reasons(&report);
    left_out.sort();
    let mut expected = vec![
        (conditional.to_hex(), "assumptions_not_assumed".to_string()),
        (listed.to_hex(), "domain_not_accepted".to_string()),
    ];
    expected.sort();
    assert_eq!(left_out, expected);

    // The reader's choices move records between the lists.
    let assumed = support_json(&cli, &text, &["--assume", &root.to_hex()]);
    assert_eq!(ids(&assumed["counted"]).len(), 2);
    let domains = support_json(&cli, &text, &["--domains", "listed"]);
    assert_eq!(domains["support"], "supported");
    assert_eq!(ids(&domains["counted"]), vec![listed.to_hex()]);
    assert!(reasons(&domains).iter().any(|(id, reason)| *id == holds.to_hex() && reason == "domain_not_accepted"));
    let tests_only = support_json(&cli, &text, &["--basis", "test", "--assume", &root.to_hex()]);
    assert_eq!(ids(&tests_only["counted"]), vec![conditional.to_hex()]);
    assert!(reasons(&tests_only).contains(&(holds.to_hex(), "basis_not_accepted".to_string())));
    // A definition pins the property: records under another definition are not about it.
    let pinned = support_json(&cli, &text, &["--definition", &"01".repeat(32)]);
    assert_eq!(pinned["support"], "unsupported");
    assert!(ids(&pinned["counted"]).is_empty() && reasons(&pinned).is_empty());
}

/// A refuting record blocks support and names itself; a refuting check removes
/// the record it points at from the evidence, whether it held or refuted.
#[test]
fn support_subject_refuted_record_and_refuting_check() {
    let cli = Cli::new("support-refuted");
    let digest = Digest::from_bytes([6; 32]);
    let text = content_text(&digest);
    let corpus = Corpus::open(&cli.corpus).unwrap();
    let subject = content_subject(digest);
    let holds = write_attestation(&corpus, &attestation(subject.clone(), "total", Verdict::Holds, Basis::Proof, Scope::unconditional()));
    assert_eq!(support_json(&cli, &text, &[])["support"], "supported");

    // A check that refutes the holding record: it no longer counts.
    let witness = Witness::new("note", []).unwrap();
    let check = Check::new(CheckTarget::Attestation, holds, "rerun", Verdict::Refuted, witness).unwrap();
    corpus.append("checks", &[Record::Check { check }]).unwrap();
    let checked = support_json(&cli, &text, &[]);
    assert_eq!(checked["support"], "unsupported");
    assert!(ids(&checked["counted"]).is_empty());
    assert_eq!(reasons(&checked), vec![(holds.to_hex(), "removed_by_check".to_string())]);
    corpus.replace("checks", &[]).unwrap();
    assert_eq!(support_json(&cli, &text, &[])["support"], "supported");

    // A refuting record beside it: the answer is the refutation, by id.
    let refuting = write_attestation(&corpus, &attestation(subject, "total", Verdict::Refuted, Basis::Test, Scope::unconditional()));
    let report = support_json(&cli, &text, &[]);
    assert_eq!(report["support"], serde_json::json!({"refuted": refuting.to_hex()}));
    assert_eq!(ids(&report["counted"]), vec![holds.to_hex()]);
    assert_eq!(reasons(&report), vec![(refuting.to_hex(), "refutes".to_string())]);
    let line = cli.ok(&["support", "--subject", &text, "--require", "total"]);
    assert!(line.contains(&format!("refuted by {}", &refuting.to_hex()[..16])), "{line}");
}

/// A proof about a fragment counts only when the caller says the fragment is
/// exact; `--allow-inexact-proof` is the other way to count it. A test record
/// about the same fragment counts either way.
#[test]
fn support_subject_proof_on_a_fragment_needs_exact() {
    let cli = Cli::new("support-fragment");
    let node = Digest::from_bytes([3; 32]);
    let text = format!("reached:structure:{}", node.to_hex());
    let corpus = Corpus::open(&cli.corpus).unwrap();
    let row = corpus.digest_rows("toy-fn", "shape").unwrap().remove(0);
    let facet = facet_for_row(&row, &[Dimension::Structure].into()).unwrap();
    let subject = Subject::reached(facet, node);
    let proof = write_attestation(&corpus, &attestation(subject.clone(), "total", Verdict::Holds, Basis::Proof, Scope::unconditional()));

    let with = |extra: &[&str]| {
        let mut args = vec!["--unit", "toy-fn"];
        args.extend_from_slice(extra);
        support_json(&cli, &text, &args)
    };
    let inexact = with(&[]);
    assert_eq!(inexact["subject_id"], subject.subject_id().to_hex().as_str());
    assert_eq!(inexact["support"], "unsupported");
    assert_eq!(reasons(&inexact), vec![(proof.to_hex(), "needs_exact_subject".to_string())]);
    let line = cli.ok(&["support", "--unit", "toy-fn", "--subject", &text, "--require", "total"]);
    assert!(line.contains("unsupported; 0 counted, 1 left out (1 needs_exact_subject)"), "{line}");

    let exact = with(&["--exact"]);
    assert_eq!(exact["support"], "supported");
    assert_eq!(ids(&exact["counted"]), vec![proof.to_hex()]);
    assert!(reasons(&exact).is_empty());
    assert_eq!(with(&["--allow-inexact-proof"])["support"], "supported");

    // Another fragment of the same digest (scoped) is another subject: nothing about it.
    let scoped = format!("scoped:structure:{}", node.to_hex());
    let other = support_json(&cli, &scoped, &["--unit", "toy-fn", "--exact"]);
    assert_eq!(other["support"], "unsupported");
    assert!(ids(&other["counted"]).is_empty() && reasons(&other).is_empty());

    // A test record counts without the statement.
    let test = write_attestation(&corpus, &attestation(subject, "total", Verdict::Holds, Basis::Test, Scope::unconditional()));
    let tested = with(&[]);
    assert_eq!(tested["support"], "supported");
    assert_eq!(ids(&tested["counted"]), vec![test.to_hex()]);
}

/// The JSON of `support --subject` has exactly the documented fields, and a
/// subject that is malformed is refused before anything is read.
#[test]
fn support_subject_json_has_the_documented_fields() {
    let cli = Cli::new("support-shape");
    let digest = Digest::from_bytes([2; 32]);
    let corpus = Corpus::open(&cli.corpus).unwrap();
    write_attestation(&corpus, &attestation(content_subject(digest), "total", Verdict::Holds, Basis::Test, Scope::unconditional()));
    let report = support_json(&cli, &content_text(&digest), &[]);
    let mut keys: Vec<&str> = report.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["counted", "left_out", "property", "subject_id", "support"]);
    assert_eq!(report["support"], "supported");
    assert!(report["left_out"].as_array().unwrap().is_empty());

    let (success, text) = cli.run(&["support", "--subject", "nonsense", "--require", "total"]);
    assert!(!success && text.contains("is not a subject"), "{text}");
}

/// `link add` between two content subjects, with the relation definition
/// `ab..ab` that `path` steps are pinned to below.
fn link_content(cli: &Cli, left: u8, right: u8, relation: &str, extra: &[&str]) {
    let (left, right) = (content_text(&Digest::from_bytes([left; 32])), content_text(&Digest::from_bytes([right; 32])));
    let mut args = vec![
        "link", "add", "--left", &left, "--right", &right, "--relation", relation, "--definition",
    ];
    let definition = "ab".repeat(32);
    args.push(&definition);
    args.extend_from_slice(&["--basis", "run"]);
    args.extend_from_slice(extra);
    cli.ok(&args);
}

/// The `path --json` document.
fn path_report(cli: &Cli, args: &[&str]) -> serde_json::Value {
    let mut all = vec!["--json", "path"];
    all.extend_from_slice(args);
    serde_json::from_str(&cli.ok(&all)).unwrap()
}

/// `path` follows a pattern over stored links, says how well each chain is
/// supported, and treats a diamond whose second route holds only under an
/// assumption as unsupported until the root is assumed.
#[test]
fn path_reports_chains_diamonds_and_assumptions() {
    let cli = Cli::new("path-diamond");
    let root = "5e".repeat(32);
    link_content(&cli, 1, 2, "compiles-to", &[]);
    link_content(&cli, 1, 3, "compiles-to", &[]);
    link_content(&cli, 2, 4, "lowers-to", &[]);
    link_content(&cli, 3, 4, "lowers-to", &["--assumptions", &root]);
    let start = content_text(&Digest::from_bytes([1; 32]));
    let end = Digest::from_bytes([4; 32]);
    let end_id = content_subject(end).subject_id().to_hex();
    fn pattern<'a>(start: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
        let mut args = vec!["--from", start, "--step", "compiles-to", "--step", "lowers-to"];
        args.extend_from_slice(extra);
        args
    }

    // The second route is conditional: one path is supported, one is not, and the
    // diamond they make is unsupported.
    let report = path_report(&cli, &pattern(&start, &[]));
    let paths = report["paths"].as_array().unwrap();
    assert_eq!(paths.len(), 2);
    let supports: Vec<&str> = paths.iter().map(|path| path["support"].as_str().unwrap()).collect();
    assert_eq!(supports.iter().filter(|support| **support == "supported").count(), 1, "{report}");
    assert_eq!(supports.iter().filter(|support| **support == "unsupported").count(), 1, "{report}");
    assert!(paths.iter().all(|path| path["end"] == end_id.as_str() && path["legs"].as_array().unwrap().len() == 2));
    assert!(paths.iter().all(|path| path["assumptions"].as_array().unwrap().is_empty()));
    assert_eq!(paths[0]["legs"][0]["relation"], "compiles-to");
    assert_eq!(paths[0]["legs"][0]["direction"], "forward");
    assert_eq!(report["diamonds"][0]["paths"], 2);
    assert_eq!(report["diamonds"][0]["support"], "unsupported");
    let text = cli.ok(&[&["path"][..], &pattern(&start, &[])].concat());
    assert!(text.contains("2 paths from") && text.contains("diamond at") && text.contains("2 paths, unsupported"), "{text}");

    // Assumed: both paths hold, and the one that leans on the root says so.
    let report = path_report(&cli, &pattern(&start, &["--assume", &root]));
    let paths = report["paths"].as_array().unwrap();
    assert!(paths.iter().all(|path| path["support"] == "supported"), "{report}");
    let leaning = paths.iter().filter(|path| path["assumptions"][0] == root.as_str()).count();
    assert_eq!(leaning, 1, "{report}");
    assert_eq!(report["diamonds"][0]["support"], "supported");

    // A backward step reads the links from their right subject.
    let back = path_report(
        &cli,
        &["--from", &content_text(&end), "--step", "lowers-to:back", "--step", "compiles-to:back", "--assume", &root],
    );
    assert_eq!(back["paths"].as_array().unwrap().len(), 2);
    assert_eq!(back["paths"][0]["legs"][0]["direction"], "backward");

    // The definition pins a relation, and a pattern no link fits is an empty list.
    let pinned = |definition: &str| {
        let step = format!("compiles-to@{definition}");
        path_report(&cli, &["--from", &start, "--step", &step])["paths"].as_array().unwrap().len()
    };
    assert_eq!(pinned(&"ab".repeat(32)), 2);
    assert_eq!(pinned(&"cd".repeat(32)), 0);
    assert!(cli.ok(&["path", "--from", &start, "--step", "lowers-to"]).contains("no path fits"));
}

/// More paths than `--limit` is an error, never a shorter list; a step that is
/// not `RELATION[@DEFINITION][:back]` is refused.
#[test]
fn path_limit_and_step_syntax_are_enforced() {
    let cli = Cli::new("path-limit");
    link_content(&cli, 1, 2, "compiles-to", &[]);
    link_content(&cli, 1, 3, "compiles-to", &[]);
    let start = content_text(&Digest::from_bytes([1; 32]));
    let (success, text) = cli.run(&["path", "--from", &start, "--step", "compiles-to", "--limit", "1"]);
    assert!(!success && text.contains("more than 1 paths"), "{text}");
    assert!(cli.ok(&["path", "--from", &start, "--step", "compiles-to", "--limit", "2"]).contains("2 paths from"));
    // The default limit is generous: this is the same pattern with no flag.
    assert!(cli.ok(&["path", "--from", &start, "--step", "compiles-to"]).contains("2 paths from"));
    for bad in ["compiles-to@zz", ":back", "@", ""] {
        let (success, text) = cli.run(&["path", "--from", &start, "--step", bad]);
        assert!(!success, "step `{bad}` was accepted: {text}");
    }
    let (_, text) = cli.run(&["path", "--from", &start, "--step", "compiles-to@zz"]);
    assert!(text.contains("not a definition"), "{text}");
    // A path needs at least one step.
    let (success, _) = cli.run(&["path", "--from", &start]);
    assert!(!success);
}

/// A proof-basis link between two addresses counts for `path` only when the
/// caller says both are exact, as `support --exact` does for one subject.
#[test]
fn path_exactness_is_stated_by_the_caller_for_each_end() {
    let cli = Cli::new("path-exact");
    cli.ok(&[
        "link", "add", "--unit", "toy-fn", "--left", "row:w::=f", "--right", "row:w::=g",
        "--relation", "refines", "--definition", &"ab".repeat(32), "--basis", "proof",
    ]);
    let support_of = |extra: &[&str]| {
        let mut args = vec!["--from", "row:w::=f", "--step", "refines", "--unit", "toy-fn"];
        args.extend_from_slice(extra);
        path_report(&cli, &args)["paths"][0]["support"].clone()
    };
    assert_eq!(support_of(&[]), "unsupported");
    assert_eq!(support_of(&["--exact", "row:w::=f"]), "unsupported", "one end is not enough");
    assert_eq!(support_of(&["--exact", "row:w::=f", "--exact", "row:w::=g"]), "supported");
    assert_eq!(support_of(&["--allow-inexact-proof"]), "supported");
}

/// `diff` pairs units by their exact names: `step_1` and `step_2` are two
/// units, one present on each side only, and a name is never reduced by
/// removing a trailing number. Catches a pairing rule that treats a numeric
/// suffix as decoration.
#[test]
fn diff_pairs_units_by_exact_name() {
    let cli = Cli::with_units("pairing", &[unit("step_1", &["add"]), unit("step_2", &["add"])]);
    let text = cli.ok(&["--json", "diff", "w::=step_1", "w::=step_2", "--unit", "toy-fn"]);
    let rows: serde_json::Value = serde_json::from_str(&text).unwrap();
    let rows = rows.as_array().unwrap();
    let names: std::collections::BTreeSet<&str> = rows.iter().map(|row| row["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["step_1", "step_2"].into(), "{text}");
    for row in rows {
        assert_eq!(row["same"], "DIFF", "{row}");
        let (a, b) = if row["name"] == "step_1" { ("present", "absent") } else { ("absent", "present") };
        assert_eq!((row["A"].as_str().unwrap(), row["B"].as_str().unwrap()), (a, b), "{row}");
    }
    // The same name on both sides is paired and compared dimension by dimension.
    let text = cli.ok(&["--json", "diff", "w::=step_1", "w::=step_1", "--unit", "toy-fn"]);
    assert!(text.contains("\"dimension\":\"structure\"") && !text.contains("absent"), "{text}");
}
