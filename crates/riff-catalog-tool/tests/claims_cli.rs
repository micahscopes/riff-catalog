//! The `riffcat-core` program driven as a user would, over claims records:
//! `attest add`, and the query gate that counts attestations, checks and links.

use std::path::PathBuf;

use riff_catalog_claims::{
    Attestation, Basis, Check, CheckTarget, ContentAlgorithm, Domain, Link, Predicate,
    Scope, Subject, Verdict, Witness,
};
use riff_catalog_core::{
    Digest, Dimension, EdgeRole, EntityKey, Graph, GraphKey, Name, NodeKey, RecipeDecl,
    Status, Unit, write_units,
};
use riff_catalog_tool::corpus::{Corpus, Record};
use riff_catalog_tool::facet::facet_address_of;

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
