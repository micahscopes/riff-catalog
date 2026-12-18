//! Golden vectors for the Lean port of the claims record ids (see
//! `lean/README.md`).
//!
//! Each vector holds one record as this crate writes it to JSON and the id the
//! engine computes for it. The Lean executable (`lake exe check`) reads the
//! records back, recomputes each id with its own encoder and compares.
//!
//! Regenerate the file after a change to an id layout:
//!   cargo test -p riff-catalog-claims --test lean_vectors -- --ignored
//!
//! An ordinary test in this file checks the other direction: the committed
//! file must be what the code produces now. The vectors are kept apart from
//! `lean/golden/vectors.json` because the test that writes that file lives in
//! `riff-catalog-core`, which cannot depend on this crate.

use riff_catalog_claims::*;
use riff_catalog_core::*;
use serde_json::{Value, json};

const VECTORS_PATH: &str = "../../lean/golden/claims-vectors.json";

fn digest(byte: u8) -> Digest {
    Digest::from_bytes([byte; 32])
}

fn witness(kind: &str, pairs: &[(&str, &str)]) -> Witness {
    Witness::new(
        kind,
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string())),
    )
    .unwrap()
}

/// A names-blind address with a different digest per dimension.
fn address(seed: u8) -> FacetAddress {
    let facet = Facet::names_blind(digest(0xe0));
    let digests = facet
        .dimensions
        .iter()
        .enumerate()
        .map(|(index, dimension)| (*dimension, digest(seed + index as u8)))
        .collect();
    FacetAddress::new(facet, digests).unwrap()
}

fn relation(name: &str) -> Predicate {
    Predicate::new(name, digest(0x60)).unwrap()
}

fn content(algorithm: ContentAlgorithm, media: &str, byte: u8) -> Subject {
    Subject::content(algorithm, media, digest(byte)).unwrap()
}

fn assumptions() -> Scope {
    Scope {
        assumptions: Some(set_root([digest(0x41), digest(0x42)])),
        domain: Domain::All,
    }
}

fn listed() -> Scope {
    Scope {
        assumptions: None,
        domain: Domain::Listed {
            root: set_root([digest(0x51), digest(0x52), digest(0x53)]),
            count: 18,
        },
    }
}

fn generated() -> Scope {
    Scope {
        assumptions: None,
        domain: Domain::Generated {
            generator: digest(0x55),
            seed: 2026,
            count: 1300,
        },
    }
}

fn vector(name: &str, kind: &str, record: Value, id: Digest) -> Value {
    json!({"name": name, "kind": kind, "record": record, "id": id.to_hex()})
}

fn link_vector(name: &str, link: Link) -> Value {
    vector(
        name,
        "link",
        serde_json::to_value(&link).unwrap(),
        link.link_id(),
    )
}

/// The seventeen vectors: five subjects, seven links, three attestations, one
/// check and one claim. Between them every basis, both verdicts, both
/// assumption states, every domain and every subject kind occur at least once,
/// and both kinds of fragment (a reached one at a facet of two dimensions, a
/// scoped one at a facet of one). One link
/// holds the edge cases of the encoding that the others do not reach: an address
/// that is a joint digest, a media name with characters of two and three bytes
/// (so a count of characters and a count of bytes differ), an empty witness
/// payload, and a seed and a count above 2^32 (so a 32-bit write would differ).
fn vectors() -> Value {
    let a = content(ContentAlgorithm::Sha256, "evm-runtime/1", 0x11);
    let b = content(ContentAlgorithm::Sha256, "stele-spec/1", 0x12);
    let facts = witness(
        "lean-kernel-facts/1",
        &[("program", "add_word"), ("axioms", "propext,Quot.sound")],
    );
    let link = |relation: &str, left: &Subject, right: &Subject, scope, verdict, basis| {
        Link::new(
            self::relation(relation),
            left.clone(),
            right.clone(),
            scope,
            verdict,
            basis,
            facts.clone(),
        )
    };

    let subject_vector = |name: &str, subject: &Subject| {
        vector(
            name,
            "subject",
            serde_json::to_value(subject).unwrap(),
            subject.subject_id(),
        )
    };

    let basic_link = link(
        "solcore-bridges/linked-scalar",
        &a,
        &b,
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Proof,
    );
    let attestation = |subject: &Subject, scope, basis| {
        let record = Attestation::new(
            subject.clone(),
            relation("equivm/spec-run-obs"),
            scope,
            Verdict::Holds,
            basis,
            witness("lean-proof", &[("theorem", "spec_run_obs")]),
        );
        let id = record.attestation_id();
        (record, id)
    };
    let (plain, plain_id) = attestation(&b, Scope::unconditional(), Basis::Test);
    let (conditional, conditional_id) = attestation(
        &Subject::Address(address(0x20)),
        assumptions(),
        Basis::ProofWithEvaluation,
    );
    let edge_cases = Link::new(
        relation("solcore-bridges/edge-cases"),
        Subject::Address(FacetAddress::joint(
            Facet::names_blind(digest(0xe0)),
            digest(0x24),
        )),
        content(ContentAlgorithm::Blake3, "bytecode/ü-変換/1", 0x14),
        Scope {
            assumptions: None,
            domain: Domain::Generated {
                generator: digest(0x56),
                seed: u64::MAX - 1,
                count: (1 << 40) + 7,
            },
        },
        Verdict::Holds,
        Basis::Test,
        witness("rerun/1", &[]),
    );
    let check = Check::new(
        CheckTarget::Link,
        basic_link.link_id(),
        "riffcat-runner/rerun",
        Verdict::Refuted,
        witness("rerun/1", &[("receipt", "r-0042")]),
    )
    .unwrap();

    let reached = Subject::reached(
        Facet::new(digest(0xe0), [Dimension::Names, Dimension::Types]).unwrap(),
        digest(0x70),
    );
    let scoped = Subject::scoped(Facet::structure_only(digest(0xe0)), digest(0x71)).unwrap();
    let residue = link(
        "tool/residue",
        &scoped,
        &content(ContentAlgorithm::Blake3, "residue/1", 0x72),
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Run,
    );
    let (fragment_attestation, fragment_attestation_id) =
        attestation(&reached, assumptions(), Basis::Test);

    let facet = Facet::names_blind(digest(0xe0));
    let claim = |assumptions| {
        Claim::new(
            facet.clone(),
            address(0x30),
            address(0x40),
            witness("constructor-correspondence", &[("0", "re"), ("1", "im")]),
            None,
            assumptions,
        )
        .unwrap()
    };
    let conditional_claim = claim(Some(digest(0x45)));
    let unconditional_claim_id = claim(None).claim_id();

    let mut claim_vector = vector(
        "claim_equivalent",
        "claim",
        serde_json::to_value(&conditional_claim).unwrap(),
        conditional_claim.claim_id(),
    );
    // The same claim without assumptions: Lean checks both ids in one check.
    claim_vector["unconditional_id"] = json!(unconditional_claim_id.to_hex());

    json!({
        "format": 1,
        "claims_schema_version": CLAIMS_SCHEMA_VERSION,
        "vectors": [
            subject_vector("subject_address", &Subject::Address(address(0x10))),
            subject_vector("subject_content_sha256", &a),
            subject_vector(
                "subject_content_blake3",
                &content(ContentAlgorithm::Blake3, "sha256sum-bundle/1:contract", 0x13),
            ),
            link_vector("link_unconditional_all", basic_link.clone()),
            link_vector(
                "link_with_assumptions",
                link(
                    "equivm/refines-runtime",
                    &a,
                    &b,
                    assumptions(),
                    Verdict::Holds,
                    Basis::ProofWithEvaluation,
                ),
            ),
            link_vector(
                "link_listed",
                link(
                    "solcore-bridges/linked-contract",
                    &a,
                    &Subject::Address(address(0x20)),
                    listed(),
                    Verdict::Holds,
                    Basis::Proof,
                ),
            ),
            link_vector(
                "link_generated",
                link(
                    "equivm/difftest-agree",
                    &b,
                    &a,
                    generated(),
                    Verdict::Holds,
                    Basis::Test,
                ),
            ),
            link_vector("link_encoding_edge_cases", edge_cases),
            subject_vector("subject_fragment_reached", &reached),
            subject_vector("subject_fragment_scoped", &scoped),
            link_vector("link_fragment_to_content", residue),
            vector(
                "attestation_about_a_fragment",
                "attestation",
                serde_json::to_value(&fragment_attestation).unwrap(),
                fragment_attestation_id,
            ),
            link_vector(
                "link_refuted",
                link(
                    "derives:print",
                    &a,
                    &b,
                    Scope::unconditional(),
                    Verdict::Refuted,
                    Basis::Run,
                )
                .with_note("a note is not part of the id"),
            ),
            vector(
                "attestation_basis_test",
                "attestation",
                serde_json::to_value(&plain).unwrap(),
                plain_id,
            ),
            vector(
                "attestation_with_assumptions",
                "attestation",
                serde_json::to_value(&conditional).unwrap(),
                conditional_id,
            ),
            vector(
                "check_of_a_link",
                "check",
                serde_json::to_value(&check).unwrap(),
                check.check_id(),
            ),
            claim_vector,
        ],
    })
}

fn rendered() -> String {
    let mut text = serde_json::to_string_pretty(&vectors()).unwrap();
    text.push('\n');
    text
}

#[test]
#[ignore = "writes lean/golden/claims-vectors.json; run it after changing an id layout"]
fn regenerate_claims_vectors() {
    std::fs::write(VECTORS_PATH, rendered()).unwrap();
    eprintln!("wrote {VECTORS_PATH}");
}

#[test]
fn committed_claims_vectors_are_current() {
    let committed = std::fs::read_to_string(VECTORS_PATH)
        .unwrap_or_else(|error| panic!("reading {VECTORS_PATH}: {error}"));
    assert!(
        committed == rendered(),
        "lean/golden/claims-vectors.json is stale: run `cargo test -p riff-catalog-claims \
         --test lean_vectors -- --ignored` and then `(cd lean/check && lake exe check)`"
    );
}

#[test]
fn the_vectors_cover_every_basis_domain_and_subject_kind() {
    let text = rendered();
    for needle in [
        "\"proof\"",
        "\"proof_with_evaluation\"",
        "\"test\"",
        "\"run\"",
        "\"holds\"",
        "\"refuted\"",
        "\"all\"",
        "\"listed\"",
        "\"generated\"",
        "\"address\"",
        "\"content\"",
        "\"fragment\"",
        "\"reached\"",
        "\"scoped\"",
        "\"sha256\"",
        "\"blake3\"",
        "\"joint\"",
        "18446744073709551614",
        "変",
        "\"payload\": []",
    ] {
        assert!(text.contains(needle), "no vector mentions {needle}");
    }
    let count = vectors()["vectors"].as_array().unwrap().len();
    assert_eq!(count, 17);
}
