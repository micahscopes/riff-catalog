//! Claims records in a corpus: what the loader refuses, and that no record
//! kind changes what a unit's digest rows say.

use std::collections::BTreeSet;
use std::path::PathBuf;

use riff_catalog_claims::{
    Attestation, Basis, Check, CheckTarget, Claim, ContentAlgorithm, Domain, Link, Predicate,
    PredicateMatch, Scope, Subject, Verdict, Witness,
};
use riff_catalog_core::{
    Digest, Dimension, EntityKey, Facet, FacetAddress, Graph, GraphKey, Name, NodeKey, RecipeDecl,
    Status, Unit, set_root,
};
use riff_catalog_store::admit_units;
use riff_catalog_store::corpus::{Corpus, Record};
use riff_catalog_store::facet::{address_of, facet_address_of};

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

/// A record of the previous version, which has no fragment subjects, is
/// refused as the older ones are: its ids differ from the current layout.
#[test]
fn a_version_three_record_is_refused() {
    let scratch = Scratch::new("version-three");
    let directory = scratch.0.join("corpus");
    let corpus = Corpus::open(&directory).unwrap();
    let mut attestation = Attestation::new(
        Subject::content(
            riff_catalog_claims::ContentAlgorithm::Sha256,
            "evm-runtime/1",
            Digest::from_bytes([1; 32]),
        )
        .unwrap(),
        Predicate::new("verified-total", Digest::from_bytes([2; 32])).unwrap(),
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Test,
        Witness::new("note", []).unwrap(),
    );
    attestation.schema_version = 3;
    corpus
        .append(
            "attestations",
            &[Record::Attestation {
                attestation,
                subject_display: "bytes".into(),
            }],
        )
        .unwrap();
    let error = corpus.attestations().unwrap_err().to_string();
    assert!(error.contains("attestations.jsonl:1"), "{error}");
    assert!(error.contains("schema_version 3"), "{error}");
    assert!(error.contains("reads schema_version 4"), "{error}");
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

fn digest(byte: u8) -> Digest {
    Digest::from_bytes([byte; 32])
}

fn fragment(byte: u8) -> Subject {
    Subject::reached(Facet::structure_only(digest(0)), digest(byte))
}

fn content(byte: u8) -> Subject {
    Subject::content(ContentAlgorithm::Blake3, "residue/1", digest(byte)).unwrap()
}

fn link_of(relation: &str, definition: u8, left: Subject, right: Subject) -> Link {
    Link::new(
        Predicate::new(relation, digest(definition)).unwrap(),
        left,
        right,
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Test,
        Witness::new("note", []).unwrap(),
    )
}

fn ids(links: &[Link]) -> Vec<Digest> {
    links.iter().map(Link::link_id).collect()
}

fn files_in(directory: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn blob_round_trip() {
    let scratch = Scratch::new("blob-round-trip");
    let corpus = Corpus::open(&scratch.0.join("corpus")).unwrap();

    // The digests are the plain hashes of the bytes, so that anyone can
    // recompute them: known answers for the empty input and for "abc".
    let empty = corpus.put_blob(ContentAlgorithm::Blake3, b"").unwrap();
    assert_eq!(
        empty.to_hex(),
        "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
    let abc = corpus.put_blob(ContentAlgorithm::Sha256, b"abc").unwrap();
    assert_eq!(
        abc.to_hex(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let bytes = b"residue bytes".to_vec();
    let digest = corpus.put_blob(ContentAlgorithm::Blake3, &bytes).unwrap();
    assert_eq!(
        corpus.get_blob(ContentAlgorithm::Blake3, &digest).unwrap(),
        Some(bytes.clone())
    );
    assert_eq!(corpus.get_blob(ContentAlgorithm::Blake3, &empty).unwrap(), Some(Vec::new()));
    assert_eq!(
        corpus.get_blob(ContentAlgorithm::Sha256, &abc).unwrap(),
        Some(b"abc".to_vec())
    );

    // A digest is looked up under the algorithm it was made with only, and a
    // blob nobody stored is absent, not an error.
    assert_eq!(corpus.get_blob(ContentAlgorithm::Sha256, &digest).unwrap(), None);
    assert_eq!(corpus.get_blob(ContentAlgorithm::Blake3, &self::digest(9)).unwrap(), None);

    // Blobs are not claims records: the corpus still reads as empty.
    assert!(corpus.load_non_graph_records().unwrap().is_empty());
}

#[test]
fn the_same_bytes_twice_are_one_file() {
    let scratch = Scratch::new("blob-twice");
    let directory = scratch.0.join("corpus");
    let corpus = Corpus::open(&directory).unwrap();
    let first = corpus.put_blob(ContentAlgorithm::Blake3, b"same").unwrap();
    let second = corpus.put_blob(ContentAlgorithm::Blake3, b"same").unwrap();
    assert_eq!(first, second);
    // One file, named by the digest; no temporary file is left behind.
    assert_eq!(files_in(&directory.join("blobs").join("blake3")), vec![first.to_hex()]);

    // A second corpus value over the same directory (another process, in
    // effect) stores the same bytes without disturbing the file.
    let other = Corpus::open(&directory).unwrap();
    assert_eq!(other.put_blob(ContentAlgorithm::Blake3, b"same").unwrap(), first);
    assert_eq!(files_in(&directory.join("blobs").join("blake3")), vec![first.to_hex()]);
}

#[test]
fn a_damaged_or_misnamed_blob_is_an_error() {
    let scratch = Scratch::new("blob-damaged");
    let directory = scratch.0.join("corpus");
    let corpus = Corpus::open(&directory).unwrap();
    let digest = corpus.put_blob(ContentAlgorithm::Blake3, b"good bytes").unwrap();
    let path = directory.join("blobs").join("blake3").join(digest.to_hex());

    // Damaged in place.
    std::fs::write(&path, b"good bytez").unwrap();
    let error = corpus.get_blob(ContentAlgorithm::Blake3, &digest).unwrap_err().to_string();
    assert!(error.contains("damaged"), "{error}");
    assert!(error.contains(&digest.to_hex()), "{error}");

    // Storing the same bytes again repairs it.
    assert_eq!(corpus.put_blob(ContentAlgorithm::Blake3, b"good bytes").unwrap(), digest);
    assert_eq!(
        corpus.get_blob(ContentAlgorithm::Blake3, &digest).unwrap(),
        Some(b"good bytes".to_vec())
    );

    // Another blob's bytes under this blob's name.
    let other = corpus.put_blob(ContentAlgorithm::Blake3, b"other bytes").unwrap();
    std::fs::copy(
        directory.join("blobs").join("blake3").join(other.to_hex()),
        &path,
    )
    .unwrap();
    assert!(corpus.get_blob(ContentAlgorithm::Blake3, &digest).is_err());

    // A name that is not a readable file is an error too, not an absence.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(corpus.get_blob(ContentAlgorithm::Blake3, &digest).is_err());
}

#[test]
fn links_are_found_by_relation_name_and_by_definition() {
    let scratch = Scratch::new("link-match");
    let corpus = Corpus::open(&scratch.0.join("corpus")).unwrap();
    let (a, b, c) = (fragment(1), fragment(2), fragment(3));
    let refines_one = link_of("toy/refines", 1, a.clone(), b.clone());
    let refines_two = link_of("toy/refines", 2, a.clone(), c.clone());
    let lowers = link_of("toy/lowers", 1, a.clone(), b.clone());
    let elsewhere = link_of("toy/refines", 1, b.clone(), c.clone());
    corpus
        .append_links(&[refines_one.clone(), refines_two.clone(), lowers.clone(), elsewhere.clone()])
        .unwrap();

    let from_a = |wanted: PredicateMatch| corpus.links_from(&a.subject_id(), &wanted).unwrap();
    let mut by_name = vec![refines_one.link_id(), refines_two.link_id()];
    by_name.sort();
    assert_eq!(ids(&from_a(PredicateMatch::named("toy/refines"))), by_name);
    assert_eq!(
        ids(&from_a(PredicateMatch::named("toy/refines").defined_as(digest(2)))),
        vec![refines_two.link_id()]
    );
    assert_eq!(
        ids(&from_a(PredicateMatch::named("toy/refines").defined_as(digest(7)))),
        Vec::<Digest>::new()
    );
    assert_eq!(ids(&from_a(PredicateMatch::named("toy/lowers"))), vec![lowers.link_id()]);
    assert!(from_a(PredicateMatch::named("nothing")).is_empty());

    // Incoming: b is the right end of two links under two relations; a is the
    // right end of none.
    assert_eq!(
        ids(&corpus.links_to(&b.subject_id(), &PredicateMatch::named("toy/refines")).unwrap()),
        vec![refines_one.link_id()]
    );
    let to_b = corpus.links_to(&b.subject_id(), &PredicateMatch::named("toy/lowers")).unwrap();
    assert_eq!(ids(&to_b), vec![lowers.link_id()]);
    assert!(corpus
        .links_to(&a.subject_id(), &PredicateMatch::named("toy/refines"))
        .unwrap()
        .is_empty());
}

#[test]
fn a_fragment_to_blob_link_is_found_from_both_ends() {
    let scratch = Scratch::new("link-blob");
    let corpus = Corpus::open(&scratch.0.join("corpus")).unwrap();
    let bytes = b"derived residue";
    let blob = corpus.put_blob(ContentAlgorithm::Blake3, bytes).unwrap();
    let right = Subject::content(ContentAlgorithm::Blake3, "residue/1", blob).unwrap();
    let left = fragment(4);
    let link = link_of("toy/residue-of", 5, left.clone(), right.clone());
    corpus.append_links(std::slice::from_ref(&link)).unwrap();

    let relation = PredicateMatch::named("toy/residue-of");
    assert_eq!(
        corpus.links_from(&left.subject_id(), &relation).unwrap(),
        vec![link.clone()]
    );
    let found = corpus.links_to(&right.subject_id(), &relation).unwrap();
    assert_eq!(found, vec![link]);

    // The right end names the bytes, and the bytes are in the blob directory.
    let Subject::Content { algorithm, digest, .. } = &found[0].right else {
        panic!("the right end is a content subject");
    };
    assert_eq!(
        corpus.get_blob(*algorithm, digest).unwrap().as_deref(),
        Some(&bytes[..])
    );

    // Each end is not found from the other side.
    assert!(corpus.links_to(&left.subject_id(), &relation).unwrap().is_empty());
    assert!(corpus.links_from(&right.subject_id(), &relation).unwrap().is_empty());
}

#[test]
fn the_index_sees_every_append_and_each_append_keeps_the_earlier_ones() {
    let scratch = Scratch::new("index-refresh");
    let directory = scratch.0.join("corpus");
    let corpus = Corpus::open(&directory).unwrap();
    let (a, b, c) = (fragment(1), fragment(2), content(3));
    let relation = PredicateMatch::named("toy/refines");

    // Build the index while the corpus is empty, so that a stale one would show.
    assert!(corpus.links_from(&a.subject_id(), &relation).unwrap().is_empty());
    assert!(corpus.attestations_about(&a.subject_id()).unwrap().is_empty());

    let first = link_of("toy/refines", 1, a.clone(), b.clone());
    let attestation = |subject: &Subject, property: &str| {
        Attestation::new(
            subject.clone(),
            Predicate::new(property, digest(8)).unwrap(),
            Scope::unconditional(),
            Verdict::Holds,
            Basis::Test,
            Witness::new("note", []).unwrap(),
        )
    };
    let first_attestation = attestation(&a, "toy/total");
    corpus.append_links(std::slice::from_ref(&first)).unwrap();
    corpus
        .append(
            "attestations",
            &[Record::Attestation {
                attestation: first_attestation.clone(),
                subject_display: "a".into(),
            }],
        )
        .unwrap();
    assert_eq!(ids(&corpus.links_from(&a.subject_id(), &relation).unwrap()), vec![first.link_id()]);
    assert_eq!(
        corpus.attestations_about(&a.subject_id()).unwrap(),
        vec![first_attestation.clone()]
    );

    // A second append of each kind: both sets are kept, and the index (already
    // built once above) sees the new records.
    let second = link_of("toy/refines", 1, a.clone(), c.clone());
    let second_attestation = attestation(&a, "toy/pure");
    corpus.append_links(std::slice::from_ref(&second)).unwrap();
    corpus
        .append(
            "attestations",
            &[Record::Attestation {
                attestation: second_attestation.clone(),
                subject_display: "a".into(),
            }],
        )
        .unwrap();
    let mut both = vec![first.link_id(), second.link_id()];
    both.sort();
    assert_eq!(ids(&corpus.links_from(&a.subject_id(), &relation).unwrap()), both);
    assert_eq!(ids(&corpus.links_to(&c.subject_id(), &relation).unwrap()), vec![second.link_id()]);
    let mut attestations = vec![first_attestation, second_attestation];
    attestations.sort_by_key(Attestation::attestation_id);
    assert_eq!(corpus.attestations_about(&a.subject_id()).unwrap(), attestations);

    // On disk: one file per kind, one line per record.
    assert_eq!(corpus.links().unwrap().len(), 2);
    assert_eq!(corpus.attestations().unwrap().len(), 2);
    let text = std::fs::read_to_string(directory.join("links.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 2);

    // A link appended twice is one link in the index, and the same corpus
    // directory opened afresh reads the same index.
    corpus.append_links(std::slice::from_ref(&second)).unwrap();
    assert_eq!(corpus.links_from(&a.subject_id(), &relation).unwrap().len(), 2);
    let reopened = Corpus::open(&directory).unwrap();
    assert_eq!(ids(&reopened.links_from(&a.subject_id(), &relation).unwrap()), both);
}
