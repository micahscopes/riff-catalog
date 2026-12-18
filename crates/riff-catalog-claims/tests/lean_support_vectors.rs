//! Golden vectors for the Lean port of the support rule, of `set_root` and of
//! the conjunction of two supports (see `lean/README.md`).
//!
//! Three kinds of case, each with the answer this crate computes:
//!
//! - support cases: a list of evidence records, a predicate match, an
//!   acceptance, a list of checks, and the result of `riff_catalog_claims::support`;
//! - set-root cases: a list of leaves and the result of `riff_catalog_core::set_root`;
//! - and cases: two supports and the result of `Support::and`, on every pair of
//!   a small table.
//!
//! The Lean executable (`lake exe check`) reads the cases back, recomputes each
//! answer with `Riffcat.Claims.support`, `Riffcat.setRoot` and
//! `Riffcat.Claims.Support.and`, and compares.
//!
//! Regenerate the file after a change to the support rule, `Support::and` or `set_root`:
//!   cargo test -p riff-catalog-claims --test lean_support_vectors -- --ignored
//!
//! An ordinary test in this file checks the other direction: the committed
//! file must be what the code produces now.

use riff_catalog_claims::*;
use riff_catalog_core::*;
use serde_json::{Value, json};

const VECTORS_PATH: &str = "../../lean/golden/support-vectors.json";

fn digest(byte: u8) -> Digest {
    Digest::from_bytes([byte; 32])
}

/// A digest that is `first` everywhere except for its last byte, so that two
/// ids can agree on 31 bytes and differ in the last.
fn id(first: u8, last: u8) -> Digest {
    let mut bytes = [first; 32];
    bytes[31] = last;
    Digest::from_bytes(bytes)
}

fn witness(kind: &str) -> Witness {
    Witness::new(kind, std::iter::empty::<(String, String)>()).unwrap()
}

fn predicate(name: &str, definition: u8) -> Predicate {
    Predicate::new(name, digest(definition)).unwrap()
}

/// The property most cases are about.
fn property() -> Predicate {
    predicate("equivm/spec-run-obs", 0x60)
}

fn assumed(byte: u8) -> Scope {
    Scope {
        assumptions: Some(set_root([digest(byte), digest(byte + 1)])),
        domain: Domain::All,
    }
}

fn assumed_root(byte: u8) -> Digest {
    set_root([digest(byte), digest(byte + 1)])
}

fn listed() -> Scope {
    Scope {
        assumptions: None,
        domain: Domain::Listed {
            root: set_root([digest(0x51), digest(0x52)]),
            count: 2,
        },
    }
}

fn generated() -> Scope {
    Scope {
        assumptions: None,
        domain: Domain::Generated {
            generator: digest(0x55),
            seed: 7,
            count: 100,
        },
    }
}

/// One record as the support rule reads it, with its own predicate and scope.
struct Record {
    kind: CheckTarget,
    id: Digest,
    predicate: Predicate,
    scope: Scope,
    verdict: Verdict,
    basis: Basis,
    subject_exact: bool,
}

impl Record {
    /// An attestation of `property()`, unconditional, about every input.
    fn new(id: Digest, verdict: Verdict, basis: Basis, subject_exact: bool) -> Self {
        Self {
            kind: CheckTarget::Attestation,
            id,
            predicate: property(),
            scope: Scope::unconditional(),
            verdict,
            basis,
            subject_exact,
        }
    }

    fn holds(id: Digest, basis: Basis, subject_exact: bool) -> Self {
        Self::new(id, Verdict::Holds, basis, subject_exact)
    }

    fn refutes(id: Digest, basis: Basis, subject_exact: bool) -> Self {
        Self::new(id, Verdict::Refuted, basis, subject_exact)
    }

    fn scoped(mut self, scope: Scope) -> Self {
        self.scope = scope;
        self
    }

    fn about(mut self, predicate: Predicate) -> Self {
        self.predicate = predicate;
        self
    }

    fn of_kind(mut self, kind: CheckTarget) -> Self {
        self.kind = kind;
        self
    }

    fn evidence(&self) -> Evidence<'_> {
        Evidence {
            kind: self.kind,
            id: self.id,
            predicate: &self.predicate,
            scope: &self.scope,
            verdict: self.verdict,
            basis: self.basis,
            subject_exact: self.subject_exact,
        }
    }

    fn json(&self) -> Value {
        json!({
            "kind": self.kind.as_str(),
            "id": self.id.to_hex(),
            "predicate": serde_json::to_value(&self.predicate).unwrap(),
            "scope": serde_json::to_value(&self.scope).unwrap(),
            "verdict": self.verdict.as_str(),
            "basis": self.basis.as_str(),
            "subject_exact": self.subject_exact,
        })
    }
}

fn check(kind: CheckTarget, target: Digest, verdict: Verdict) -> Check {
    Check::new(
        kind,
        target,
        "riffcat-runner/rerun",
        verdict,
        witness("rerun/1"),
    )
    .unwrap()
}

fn refuting_check(kind: CheckTarget, target: Digest) -> Check {
    check(kind, target, Verdict::Refuted)
}

fn confirming_check(kind: CheckTarget, target: Digest) -> Check {
    check(kind, target, Verdict::Holds)
}

/// One support case: everything `support` takes, and the name of the behaviour.
struct Case {
    name: &'static str,
    records: Vec<Record>,
    wanted: PredicateMatch,
    accept: Acceptance,
    checks: Vec<Check>,
}

impl Case {
    fn new(name: &'static str, records: Vec<Record>) -> Self {
        Self {
            name,
            records,
            wanted: PredicateMatch::named("equivm/spec-run-obs"),
            accept: Acceptance::default(),
            checks: Vec::new(),
        }
    }

    fn wanting(mut self, wanted: PredicateMatch) -> Self {
        self.wanted = wanted;
        self
    }

    fn accepting(mut self, accept: Acceptance) -> Self {
        self.accept = accept;
        self
    }

    fn checked(mut self, checks: Vec<Check>) -> Self {
        self.checks = checks;
        self
    }

    fn result(&self) -> Support {
        support(
            self.records.iter().map(Record::evidence),
            &self.wanted,
            &self.accept,
            &RefutedTargets::from_checks(&self.checks),
        )
    }

    fn json(&self) -> Value {
        let result = support_json(self.result());
        json!({
            "name": self.name,
            "records": self.records.iter().map(Record::json).collect::<Vec<_>>(),
            "wanted": {
                "name": self.wanted.name,
                "definition": self.wanted.definition.map(|definition| definition.to_hex()),
            },
            "acceptance": {
                "assumed_roots": self.accept.assumed_roots.iter().map(Digest::to_hex).collect::<Vec<_>>(),
                "domains": self.accept.domains.iter().map(|kind| kind.as_str()).collect::<Vec<_>>(),
                "bases": self.accept.bases.iter().map(|basis| basis.as_str()).collect::<Vec<_>>(),
                "exact_bases": self.accept.exact_bases.iter().map(|basis| basis.as_str()).collect::<Vec<_>>(),
            },
            "checks": self.checks.iter().map(|check| serde_json::to_value(check).unwrap()).collect::<Vec<_>>(),
            "expected": result,
        })
    }
}

/// A support as the vectors write it.
fn support_json(support: Support) -> Value {
    match support {
        Support::Supported => json!({"support": "supported"}),
        Support::Unsupported => json!({"support": "unsupported"}),
        Support::Refuted(id) => json!({"support": "refuted", "id": id.to_hex()}),
    }
}

/// The default acceptance with some fields replaced.
fn acceptance(
    assumed_roots: &[Digest],
    domains: &[DomainKind],
    bases: &[Basis],
    exact_bases: &[Basis],
) -> Acceptance {
    Acceptance {
        assumed_roots: assumed_roots.iter().copied().collect(),
        domains: domains.iter().copied().collect(),
        bases: bases.iter().copied().collect(),
        exact_bases: exact_bases.iter().copied().collect(),
    }
}

fn with_bases(bases: &[Basis]) -> Acceptance {
    Acceptance {
        bases: bases.iter().copied().collect(),
        ..Acceptance::default()
    }
}

fn with_domains(domains: &[DomainKind]) -> Acceptance {
    Acceptance {
        domains: domains.iter().copied().collect(),
        ..Acceptance::default()
    }
}

fn with_exact_bases(exact_bases: &[Basis]) -> Acceptance {
    Acceptance {
        exact_bases: exact_bases.iter().copied().collect(),
        ..Acceptance::default()
    }
}

fn with_assumed_roots(roots: &[Digest]) -> Acceptance {
    Acceptance {
        assumed_roots: roots.iter().copied().collect(),
        ..Acceptance::default()
    }
}

fn support_cases() -> Vec<Case> {
    use Basis::{Proof, ProofWithEvaluation, Run, Test};
    use CheckTarget::{Attestation, Claim, Link};
    use DomainKind::{All, Generated, Listed};

    let a = digest(0x10);
    let b = digest(0x20);
    let c = digest(0x30);
    let other_definition = predicate("equivm/spec-run-obs", 0x61);
    let other_name = predicate("equivm/other-property", 0x60);

    vec![
        // No evidence, and the acceptance rules of one holding record.
        Case::new("no_records", vec![]),
        Case::new("holds_proof_exact", vec![Record::holds(a, Proof, true)]),
        Case::new(
            "holds_proof_inexact_is_not_counted",
            vec![Record::holds(a, Proof, false)],
        ),
        Case::new(
            "holds_proof_with_evaluation_exact",
            vec![Record::holds(a, ProofWithEvaluation, true)],
        ),
        Case::new(
            "holds_proof_with_evaluation_inexact_is_not_counted",
            vec![Record::holds(a, ProofWithEvaluation, false)],
        ),
        Case::new("holds_test_inexact", vec![Record::holds(a, Test, false)]),
        Case::new("holds_run_inexact", vec![Record::holds(a, Run, false)]),
        Case::new(
            "holds_proof_inexact_with_no_exact_bases",
            vec![Record::holds(a, Proof, false)],
        )
        .accepting(with_exact_bases(&[])),
        Case::new(
            "holds_proof_with_evaluation_inexact_with_no_exact_bases",
            vec![Record::holds(a, ProofWithEvaluation, false)],
        )
        .accepting(with_exact_bases(&[])),
        Case::new(
            "holds_proof_inexact_when_only_evaluation_needs_exactness",
            vec![Record::holds(a, Proof, false)],
        )
        .accepting(with_exact_bases(&[ProofWithEvaluation])),
        Case::new(
            "holds_proof_with_evaluation_inexact_when_only_evaluation_needs_exactness",
            vec![Record::holds(a, ProofWithEvaluation, false)],
        )
        .accepting(with_exact_bases(&[ProofWithEvaluation])),
        Case::new(
            "holds_test_inexact_when_test_needs_exactness",
            vec![Record::holds(a, Test, false)],
        )
        .accepting(with_exact_bases(&[Test])),
        Case::new(
            "holds_test_exact_when_test_needs_exactness",
            vec![Record::holds(a, Test, true)],
        )
        .accepting(with_exact_bases(&[Test])),
        // The reader's bases.
        Case::new("basis_not_accepted", vec![Record::holds(a, Test, true)])
            .accepting(with_bases(&[Proof])),
        Case::new("no_bases_accepted", vec![Record::holds(a, Proof, true)])
            .accepting(with_bases(&[])),
        Case::new(
            "one_basis_of_two_accepted",
            vec![Record::holds(a, Proof, true), Record::holds(b, Test, false)],
        )
        .accepting(with_bases(&[Test])),
        Case::new(
            "first_holding_record_not_counted_second_is",
            vec![
                Record::holds(a, Proof, false),
                Record::holds(b, Test, false),
            ],
        ),
        // The reader's domains.
        Case::new(
            "listed_domain_not_accepted_by_default",
            vec![Record::holds(a, Test, false).scoped(listed())],
        ),
        Case::new(
            "listed_domain_accepted",
            vec![Record::holds(a, Test, false).scoped(listed())],
        )
        .accepting(with_domains(&[Listed])),
        Case::new(
            "generated_domain_accepted",
            vec![Record::holds(a, Test, false).scoped(generated())],
        )
        .accepting(with_domains(&[Generated])),
        Case::new(
            "every_input_not_accepted_when_only_listed_is",
            vec![Record::holds(a, Test, false)],
        )
        .accepting(with_domains(&[Listed])),
        Case::new("no_domains_accepted", vec![Record::holds(a, Test, false)])
            .accepting(with_domains(&[])),
        Case::new(
            "generated_domain_accepted_among_all_three",
            vec![Record::holds(a, Run, false).scoped(generated())],
        )
        .accepting(with_domains(&[All, Listed, Generated])),
        // The reader's assumption roots.
        Case::new(
            "assumptions_not_assumed",
            vec![Record::holds(a, Test, false).scoped(assumed(0x70))],
        ),
        Case::new(
            "assumptions_assumed",
            vec![Record::holds(a, Test, false).scoped(assumed(0x70))],
        )
        .accepting(with_assumed_roots(&[assumed_root(0x70)])),
        Case::new(
            "other_assumptions_assumed",
            vec![Record::holds(a, Test, false).scoped(assumed(0x70))],
        )
        .accepting(with_assumed_roots(&[assumed_root(0x80)])),
        Case::new(
            "assumptions_assumed_among_two",
            vec![Record::holds(a, Test, false).scoped(assumed(0x70))],
        )
        .accepting(with_assumed_roots(&[
            assumed_root(0x80),
            assumed_root(0x70),
        ])),
        Case::new(
            "unconditional_record_with_assumed_roots_listed",
            vec![Record::holds(a, Test, false)],
        )
        .accepting(with_assumed_roots(&[assumed_root(0x70)])),
        Case::new(
            "all_four_fields_set",
            vec![Record::holds(a, ProofWithEvaluation, false).scoped(Scope {
                assumptions: Some(assumed_root(0x70)),
                domain: Domain::Listed {
                    root: digest(0x51),
                    count: 3,
                },
            })],
        )
        .accepting(acceptance(
            &[assumed_root(0x70)],
            &[Listed],
            &[ProofWithEvaluation],
            &[],
        )),
        Case::new(
            "all_four_fields_set_but_exactness_required",
            vec![Record::holds(a, ProofWithEvaluation, false).scoped(Scope {
                assumptions: Some(assumed_root(0x70)),
                domain: Domain::Listed {
                    root: digest(0x51),
                    count: 3,
                },
            })],
        )
        .accepting(acceptance(
            &[assumed_root(0x70)],
            &[Listed],
            &[ProofWithEvaluation],
            &[ProofWithEvaluation],
        )),
        // Refuting records.
        Case::new("refuted_alone", vec![Record::refutes(a, Test, false)]),
        Case::new(
            "refuted_wins_over_holds",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Test, false),
            ],
        ),
        Case::new(
            "refuted_before_holds_in_the_list",
            vec![
                Record::refutes(b, Test, false),
                Record::holds(a, Proof, true),
            ],
        ),
        Case::new(
            "refuted_blocks_though_its_basis_is_not_accepted",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Run, false),
            ],
        )
        .accepting(with_bases(&[Proof])),
        Case::new(
            "refuted_blocks_though_its_domain_is_not_accepted",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Test, false).scoped(listed()),
            ],
        ),
        Case::new(
            "refuted_blocks_though_its_assumptions_are_not_assumed",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Test, false).scoped(assumed(0x70)),
            ],
        ),
        Case::new(
            "refuted_blocks_though_its_subject_is_inexact",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Proof, false),
            ],
        ),
        Case::new(
            "refuted_alone_with_nothing_accepted",
            vec![Record::refutes(a, Proof, true)],
        )
        .accepting(acceptance(&[], &[], &[], &[])),
        Case::new(
            "two_refuting_records_smallest_id_listed_second",
            vec![
                Record::refutes(b, Test, false),
                Record::refutes(a, Test, false),
            ],
        ),
        Case::new(
            "two_refuting_records_smallest_id_listed_first",
            vec![
                Record::refutes(a, Test, false),
                Record::refutes(b, Test, false),
            ],
        ),
        Case::new(
            "two_refuting_records_ids_differ_in_the_last_byte",
            vec![
                Record::refutes(id(0x44, 0xfe), Test, false),
                Record::refutes(id(0x44, 0x02), Test, false),
            ],
        ),
        Case::new(
            "three_refuting_records_and_a_holding_one",
            vec![
                Record::refutes(c, Test, false),
                Record::holds(digest(0x05), Proof, true),
                Record::refutes(a, Run, false),
                Record::refutes(b, Test, true),
            ],
        ),
        // Checks.
        Case::new(
            "refuting_check_removes_the_holding_record",
            vec![Record::holds(a, Proof, true)],
        )
        .checked(vec![refuting_check(Attestation, a)]),
        Case::new(
            "refuting_check_removes_the_refuting_record",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Test, false),
            ],
        )
        .checked(vec![refuting_check(Attestation, b)]),
        Case::new(
            "refuting_check_removes_one_of_two_refuting_records",
            vec![
                Record::refutes(a, Test, false),
                Record::refutes(b, Test, false),
            ],
        )
        .checked(vec![refuting_check(Attestation, a)]),
        Case::new(
            "refuting_check_removes_the_holding_record_beside_a_refuting_one",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Test, false),
            ],
        )
        .checked(vec![refuting_check(Attestation, a)]),
        Case::new(
            "refuting_check_removes_one_of_two_holding_records",
            vec![Record::holds(a, Proof, true), Record::holds(b, Test, false)],
        )
        .checked(vec![refuting_check(Attestation, a)]),
        Case::new(
            "refuting_checks_remove_both_holding_records",
            vec![Record::holds(a, Proof, true), Record::holds(b, Test, false)],
        )
        .checked(vec![
            refuting_check(Attestation, a),
            refuting_check(Attestation, b),
        ]),
        Case::new(
            "confirming_check_changes_nothing_for_a_refuting_record",
            vec![Record::refutes(a, Test, false)],
        )
        .checked(vec![confirming_check(Attestation, a)]),
        Case::new(
            "confirming_check_changes_nothing_for_a_holding_record",
            vec![Record::holds(a, Proof, true)],
        )
        .checked(vec![confirming_check(Attestation, a)]),
        Case::new(
            "confirming_check_does_not_undo_a_refuting_check",
            vec![Record::holds(a, Proof, true)],
        )
        .checked(vec![
            confirming_check(Attestation, a),
            refuting_check(Attestation, a),
        ]),
        Case::new(
            "check_of_another_kind_with_the_same_id_changes_nothing",
            vec![Record::holds(a, Proof, true)],
        )
        .checked(vec![refuting_check(Link, a), refuting_check(Claim, a)]),
        Case::new(
            "check_of_a_link_removes_a_link_record",
            vec![Record::holds(a, Proof, true).of_kind(Link)],
        )
        .checked(vec![refuting_check(Link, a)]),
        Case::new(
            "check_of_an_attestation_leaves_a_link_record_with_the_same_id",
            vec![Record::refutes(a, Test, false).of_kind(Link)],
        )
        .checked(vec![refuting_check(Attestation, a)]),
        Case::new(
            "check_of_an_unknown_id_changes_nothing",
            vec![Record::holds(a, Proof, true)],
        )
        .checked(vec![refuting_check(Attestation, digest(0x99))]),
        Case::new(
            "check_ids_differing_in_the_last_byte_are_different_records",
            vec![Record::holds(id(0x44, 0x01), Proof, true)],
        )
        .checked(vec![refuting_check(Attestation, id(0x44, 0x02))]),
        // Which predicate a record is about.
        Case::new(
            "other_property_name_is_ignored",
            vec![Record::holds(a, Proof, true).about(other_name.clone())],
        ),
        Case::new(
            "refutation_of_another_property_name_does_not_block",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Test, false).about(other_name.clone()),
            ],
        ),
        Case::new(
            "by_name_every_definition_counts",
            vec![Record::holds(a, Proof, true).about(other_definition.clone())],
        ),
        Case::new(
            "definition_mismatch_is_ignored",
            vec![Record::holds(a, Proof, true).about(other_definition.clone())],
        )
        .wanting(PredicateMatch::named("equivm/spec-run-obs").defined_as(digest(0x60))),
        Case::new(
            "definition_match_counts",
            vec![Record::holds(a, Proof, true)],
        )
        .wanting(PredicateMatch::named("equivm/spec-run-obs").defined_as(digest(0x60))),
        Case::new(
            "refutation_of_another_definition_does_not_block_a_defined_reader",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Test, false).about(other_definition.clone()),
            ],
        )
        .wanting(PredicateMatch::named("equivm/spec-run-obs").defined_as(digest(0x60))),
        Case::new(
            "refutation_of_another_definition_blocks_a_reader_by_name",
            vec![
                Record::holds(a, Proof, true),
                Record::refutes(b, Test, false).about(other_definition),
            ],
        ),
        Case::new(
            "definition_wanted_with_the_wrong_name",
            vec![Record::holds(a, Proof, true)],
        )
        .wanting(PredicateMatch::named("equivm/other-property").defined_as(digest(0x60))),
    ]
}

/// The leaf at position `index`: its first byte scrambles the order, so a list
/// of leaves in index order is not sorted.
fn leaf(index: u8) -> Digest {
    let mut bytes = [index; 32];
    bytes[0] = index.wrapping_mul(151).wrapping_add(11);
    Digest::from_bytes(bytes)
}

fn leaves(count: u8) -> Vec<Digest> {
    (0..count).map(leaf).collect()
}

fn set_root_cases() -> Vec<(&'static str, Vec<Digest>)> {
    let mut reversed = leaves(5);
    reversed.reverse();
    let rotated: Vec<Digest> = [2, 4, 0, 3, 1].into_iter().map(leaf).collect();
    vec![
        ("empty", vec![]),
        ("one_leaf", leaves(1)),
        ("two_leaves", leaves(2)),
        ("three_leaves", leaves(3)),
        ("four_leaves", leaves(4)),
        ("five_leaves", leaves(5)),
        ("six_leaves", leaves(6)),
        ("seven_leaves", leaves(7)),
        ("eight_leaves", leaves(8)),
        ("nine_leaves", leaves(9)),
        ("seventeen_leaves", leaves(17)),
        (
            "duplicate_leaves",
            vec![leaf(3), leaf(1), leaf(3), leaf(2), leaf(1), leaf(3)],
        ),
        ("one_leaf_repeated", vec![leaf(4), leaf(4), leaf(4)]),
        ("five_leaves_in_order", leaves(5)),
        ("five_leaves_reversed", reversed),
        ("five_leaves_rotated", rotated),
        (
            "leaves_that_differ_in_the_last_byte",
            vec![
                id(0x44, 0xfe),
                id(0x44, 0x02),
                id(0x44, 0x80),
                id(0x44, 0x00),
            ],
        ),
        (
            "leaves_that_differ_in_the_first_byte",
            vec![id(0xf0, 0x01), id(0x0f, 0x01), id(0x80, 0x01)],
        ),
    ]
}

/// The supports the conjunction is tried on, every pair of them: the three
/// shapes, and three refutations whose ids order differently in the last byte
/// and in the first byte.
fn and_table() -> Vec<(&'static str, Support)> {
    vec![
        ("supported", Support::Supported),
        ("unsupported", Support::Unsupported),
        ("refuted_low_last_byte", Support::Refuted(id(0x44, 0x01))),
        ("refuted_high_last_byte", Support::Refuted(id(0x44, 0x80))),
        ("refuted_low_first_byte", Support::Refuted(id(0x0f, 0xf0))),
    ]
}

fn and_cases() -> Vec<Value> {
    let table = and_table();
    let mut cases = Vec::new();
    for (left_name, left) in &table {
        for (right_name, right) in &table {
            cases.push(json!({
                "name": format!("{left_name}_and_{right_name}"),
                "left": support_json(*left),
                "right": support_json(*right),
                "expected": support_json(left.and(*right)),
            }));
        }
    }
    cases
}

fn vectors() -> Value {
    let set_roots: Vec<Value> = set_root_cases()
        .into_iter()
        .map(|(name, leaves)| {
            json!({
                "name": name,
                "leaves": leaves.iter().map(Digest::to_hex).collect::<Vec<_>>(),
                "root": set_root(leaves.iter().copied()).to_hex(),
            })
        })
        .collect();
    json!({
        "format": 1,
        "claims_schema_version": CLAIMS_SCHEMA_VERSION,
        "support_cases": support_cases().iter().map(Case::json).collect::<Vec<_>>(),
        "set_root_cases": set_roots,
        "and_cases": and_cases(),
    })
}

fn rendered() -> String {
    let mut text = serde_json::to_string_pretty(&vectors()).unwrap();
    text.push('\n');
    text
}

#[test]
#[ignore = "writes lean/golden/support-vectors.json; run it after changing the support rule or set_root"]
fn regenerate_support_vectors() {
    std::fs::write(VECTORS_PATH, rendered()).unwrap();
    eprintln!("wrote {VECTORS_PATH}");
}

#[test]
fn committed_support_vectors_are_current() {
    let committed = std::fs::read_to_string(VECTORS_PATH)
        .unwrap_or_else(|error| panic!("reading {VECTORS_PATH}: {error}"));
    assert!(
        committed == rendered(),
        "lean/golden/support-vectors.json is stale: run `cargo test -p riff-catalog-claims \
         --test lean_support_vectors -- --ignored` and then `(cd lean/check && lake exe check)`"
    );
}

#[test]
fn the_cases_cover_every_result_and_the_set_root_shapes() {
    let cases = support_cases();
    assert!(cases.len() >= 40, "only {} support cases", cases.len());
    let results: Vec<Support> = cases.iter().map(Case::result).collect();
    assert!(results.contains(&Support::Supported));
    assert!(results.contains(&Support::Unsupported));
    assert!(
        results
            .iter()
            .any(|result| matches!(result, Support::Refuted(_)))
    );
    let mut names: Vec<&str> = cases.iter().map(|case| case.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), cases.len(), "two cases share a name");

    assert_eq!(and_cases().len(), 25, "every pair of five supports");
    let roots = set_root_cases();
    for count in [0usize, 1, 2, 3, 4, 5, 8, 9] {
        assert!(
            roots.iter().any(|(_, leaves)| leaves.len() == count),
            "no set-root case with {count} leaves"
        );
    }
    // The three orders of the same five leaves give one root.
    let five: Vec<Digest> = roots
        .iter()
        .filter(|(name, _)| name.starts_with("five_leaves_"))
        .map(|(_, leaves)| set_root(leaves.iter().copied()))
        .collect();
    assert_eq!(five.len(), 3);
    assert!(five.windows(2).all(|pair| pair[0] == pair[1]));
}
