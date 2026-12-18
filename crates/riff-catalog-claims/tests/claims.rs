//! M5b/M6 gates: claim identity, closure semantics, facet scoping, the
//! wrong-witness contract, conditional claims, and attestation gating.

use std::collections::BTreeSet;

use riff_catalog_claims::*;
use riff_catalog_core::*;

fn digest(byte: u8) -> Digest {
    Digest::from_hex(&format!("{:02x}", byte).repeat(32)).unwrap()
}

fn facet() -> Facet {
    Facet::structure_only(digest(0xee))
}

fn address(facet: &Facet, byte: u8) -> FacetAddress {
    FacetAddress::new(facet.clone(), [(Dimension::Structure, digest(byte))].into()).unwrap()
}

fn witness() -> Witness {
    Witness::new(
        "constructor-correspondence",
        [
            ("0".to_string(), "re".to_string()),
            ("1".to_string(), "im".to_string()),
        ],
    )
    .unwrap()
}

#[test]
fn claim_requires_consistent_facets() {
    let facet_a = facet();
    let facet_b = Facet::names_blind(digest(0xee));
    let left = address(&facet_a, 1);
    let right = FacetAddress::new(
        facet_b.clone(),
        Dimension::ALL
            .into_iter()
            .filter(|d| *d != Dimension::Names)
            .map(|d| (d, digest(2)))
            .collect(),
    )
    .unwrap();
    assert!(matches!(
        Claim::new(facet_a, left, right, witness(), None, None),
        Err(ClaimsError::FacetMismatch)
    ));
}

#[test]
fn claim_id_stable_and_note_excluded() {
    let facet = facet();
    let make = |note: Option<&str>| {
        Claim::new(
            facet.clone(),
            address(&facet, 1),
            address(&facet, 2),
            witness(),
            note.map(String::from),
            None,
        )
        .unwrap()
    };
    assert_eq!(make(None).claim_id(), make(Some("a note")).claim_id());

    // ...but the witness payload ORDER is identity: scrambling it is a
    // different claim.
    let scrambled = Claim::new(
        facet.clone(),
        address(&facet, 1),
        address(&facet, 2),
        Witness::new(
            "constructor-correspondence",
            [
                ("1".to_string(), "im".to_string()),
                ("0".to_string(), "re".to_string()),
            ],
        )
        .unwrap(),
        None,
        None,
    )
    .unwrap();
    assert_ne!(make(None).claim_id(), scrambled.claim_id());
}

#[test]
fn claim_set_dedups_by_id() {
    let facet = facet();
    let claim = Claim::new(
        facet.clone(),
        address(&facet, 1),
        address(&facet, 2),
        witness(),
        None,
        None,
    )
    .unwrap();
    let mut set = ClaimSet::new();
    assert!(set.insert(claim.clone()));
    assert!(!set.insert(claim));
    assert_eq!(set.len(), 1);
}

#[test]
fn closure_is_transitive_with_deterministic_representative() {
    let facet = facet();
    let mut set = ClaimSet::new();
    for (l, r) in [(1u8, 2u8), (2, 3)] {
        set.insert(
            Claim::new(
                facet.clone(),
                address(&facet, l),
                address(&facet, r),
                witness(),
                None,
                None,
            )
            .unwrap(),
        );
    }
    let mut closure = set.closure_for_facet(&facet);
    let a1 = address(&facet, 1).address_digest();
    let a3 = address(&facet, 3).address_digest();
    assert!(closure.same_class(&a1, &a3));
    assert_eq!(closure.class_members(&a1).len(), 3);
    // representative = min digest in class, same from any member
    assert_eq!(closure.representative(&a1), closure.representative(&a3));
    // both claims support the class
    assert_eq!(closure.supporting_claims(&a3).len(), 2);
}

/// I12: a claim at facet F is invisible to the closure at facet G.
#[test]
fn closure_scopes_to_exact_facet() {
    let facet_full = Facet::full(digest(0xee));
    let mut set = ClaimSet::new();
    set.insert(
        Claim::new(
            facet_full.clone(),
            FacetAddress::new(
                facet_full.clone(),
                Dimension::ALL.into_iter().map(|d| (d, digest(1))).collect(),
            )
            .unwrap(),
            FacetAddress::new(
                facet_full.clone(),
                Dimension::ALL.into_iter().map(|d| (d, digest(2))).collect(),
            )
            .unwrap(),
            witness(),
            None,
            None,
        )
        .unwrap(),
    );
    let other = facet();
    let mut closure = set.closure_for_facet(&other);
    let a = address(&other, 1).address_digest();
    let b = address(&other, 2).address_digest();
    assert!(!closure.same_class(&a, &b));
}

/// I11: the closure never validates witnesses — a wrong witness merges, and
/// the merge is attributable.
#[test]
fn wrong_witness_still_merges_attributably() {
    let facet = facet();
    let wrong = Witness::new(
        "constructor-correspondence",
        // im,re instead of re,im: a wrong-but-valid-looking witness
        [
            ("0".to_string(), "im".to_string()),
            ("1".to_string(), "re".to_string()),
        ],
    )
    .unwrap();
    let claim = Claim::new(
        facet.clone(),
        address(&facet, 1),
        address(&facet, 2),
        wrong,
        None,
        None,
    )
    .unwrap();
    let claim_id = claim.claim_id();
    let mut set = ClaimSet::new();
    set.insert(claim);

    let mut closure = set.closure_for_facet(&facet);
    let a = address(&facet, 1).address_digest();
    let b = address(&facet, 2).address_digest();
    assert!(
        closure.same_class(&a, &b),
        "merge happens regardless of witness content"
    );
    assert_eq!(
        closure.supporting_claims(&a),
        vec![claim_id],
        "and is attributable"
    );
}

#[test]
fn claim_set_serde_round_trip() {
    let facet = facet();
    let mut set = ClaimSet::new();
    set.insert(
        Claim::new(
            facet.clone(),
            address(&facet, 1),
            address(&facet, 2),
            witness(),
            Some("demo".into()),
            None,
        )
        .unwrap(),
    );
    let json = serde_json::to_string(&set).unwrap();
    let back: ClaimSet = serde_json::from_str(&json).unwrap();
    assert_eq!(back, set);
}

/// I18: a conditional claim is a different claim — and it never merges
/// unless its assumption root is explicitly accepted.
#[test]
fn conditional_claim_is_distinct_and_gated() {
    let facet = facet();
    let root = set_root([digest(0x40), digest(0x41)]);
    let make = |assumptions: Option<Digest>| {
        Claim::new(
            facet.clone(),
            address(&facet, 1),
            address(&facet, 2),
            witness(),
            None,
            assumptions,
        )
        .unwrap()
    };

    // Identity: conditional ≠ unconditional, and the root is identity.
    assert_ne!(make(None).claim_id(), make(Some(root)).claim_id());
    assert_ne!(
        make(Some(root)).claim_id(),
        make(Some(set_root([digest(0x42)]))).claim_id()
    );

    let mut set = ClaimSet::new();
    set.insert(make(Some(root)));
    let a = address(&facet, 1).address_digest();
    let b = address(&facet, 2).address_digest();

    // Default closure: the conditional claim is invisible.
    let mut unassumed = set.closure_for_facet(&facet);
    assert!(!unassumed.same_class(&a, &b));

    // Wrong root accepted: still invisible.
    let wrong: BTreeSet<Digest> = [set_root([digest(0x42)])].into();
    let mut wrong_assumed = set.closure_for_facet_assuming(&facet, &wrong, &RefutedTargets::none());
    assert!(!wrong_assumed.same_class(&a, &b));

    // The claim's own root accepted: merges, attributably.
    let right: BTreeSet<Digest> = [root].into();
    let mut assumed = set.closure_for_facet_assuming(&facet, &right, &RefutedTargets::none());
    assert!(assumed.same_class(&a, &b));
    assert_eq!(assumed.supporting_claims(&a).len(), 1);
}

/// A claim carries the current schema version, and its id covers it.
#[test]
fn claim_carries_the_current_schema_version() {
    let facet = facet();
    let claim = Claim::new(
        facet.clone(),
        address(&facet, 1),
        address(&facet, 2),
        witness(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(claim.schema_version, 4);
    assert_eq!(CLAIMS_SCHEMA_VERSION, 4);
    let mut older = claim.clone();
    older.schema_version = 3;
    assert_ne!(claim.claim_id(), older.claim_id());

    // An unconditional claim's serialization carries no `assumptions` key.
    let json = serde_json::to_string(&claim).unwrap();
    assert!(!json.contains("assumptions"));
}

fn attest(
    subject: &Subject,
    property: &str,
    scope: Scope,
    verdict: Verdict,
    basis: Basis,
) -> Attestation {
    Attestation::new(
        subject.clone(),
        Predicate::new(property, digest(0x70)).unwrap(),
        scope,
        verdict,
        basis,
        Witness::new(
            "lean-proof",
            [("theorem".to_string(), "total_f".to_string())],
        )
        .unwrap(),
    )
}

/// I13 gating direction: unattested subjects are correctly excluded.
#[test]
fn attestation_gates_by_property() {
    let facet = facet();
    let verified = Subject::Address(address(&facet, 1));
    let unverified = Subject::Address(address(&facet, 2));

    let mut set = AttestationSet::new();
    set.insert(attest(
        &verified,
        "verified-total",
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Test,
    ));

    let accept = Acceptance::default();
    let none = RefutedTargets::none();
    let wanted = |name: &str| PredicateMatch::named(name);
    assert!(set.permits(
        &wanted("verified-total"),
        &verified.subject_id(),
        &accept,
        &none,
        &BTreeSet::new(),
    ));
    assert!(!set.permits(
        &wanted("verified-total"),
        &unverified.subject_id(),
        &accept,
        &none,
        &BTreeSet::new(),
    ));
    assert!(!set.permits(
        &wanted("memory-safe"),
        &verified.subject_id(),
        &accept,
        &none,
        &BTreeSet::new(),
    ));
    assert_eq!(
        set.gate(&wanted("verified-total"), &accept, &none, &BTreeSet::new())
            .permitted,
        [verified.subject_id()].into()
    );
}

#[test]
fn attestation_id_excludes_note_and_covers_the_rest() {
    let facet = facet();
    let subject = Subject::Address(address(&facet, 1));
    let make = || {
        attest(
            &subject,
            "tested",
            Scope::unconditional(),
            Verdict::Holds,
            Basis::Test,
        )
    };
    assert_eq!(
        make().attestation_id(),
        make().with_note("ran in CI").attestation_id()
    );

    // The predicate's definition is part of the id: a record under another
    // definition is a different record. Whether a reader counts it is the
    // reader's choice (`PredicateMatch`, tested in links.rs).
    let mut redefined = make();
    redefined.property = Predicate::new("tested", digest(0x71)).unwrap();
    assert_ne!(make().attestation_id(), redefined.attestation_id());

    // So is the witness.
    let mut other_witness = make();
    other_witness.witness = Witness::new("test-vector", []).unwrap();
    assert_ne!(make().attestation_id(), other_witness.attestation_id());

    // The name of the predicate is covered too.
    let mut renamed = make();
    renamed.property = Predicate::new("other", digest(0x70)).unwrap();
    assert_ne!(make().attestation_id(), renamed.attestation_id());
}

fn claim_between(facet: &Facet, left: u8, right: u8, note: &str) -> Claim {
    Claim::new(
        facet.clone(),
        address(facet, left),
        address(facet, right),
        witness(),
        Some(note.into()),
        None,
    )
    .unwrap()
}

/// A check of `kind` on the record `target`, with the given verdict.
fn check_of(kind: CheckTarget, target: Digest, verdict: Verdict) -> Check {
    Check::new(kind, target, "rerun", verdict, witness()).unwrap()
}

fn closure_with_checks(
    set: &ClaimSet,
    facet: &Facet,
    assumed: &BTreeSet<Digest>,
    checks: &[Check],
) -> FacetClosure {
    set.closure_for_facet_assuming(facet, assumed, &RefutedTargets::from_checks(checks))
}

/// A refuting check that points at a claim stops that claim from merging, and
/// the claim is reported as left out. Without the check the same claim merges.
#[test]
fn refuted_check_stops_a_claim_from_merging() {
    let facet = facet();
    let claim = claim_between(&facet, 1, 2, "only");
    let claim_id = claim.claim_id();
    let mut set = ClaimSet::new();
    set.insert(claim);
    let a = address(&facet, 1).address_digest();
    let b = address(&facet, 2).address_digest();
    let none = BTreeSet::new();

    let mut control = closure_with_checks(&set, &facet, &none, &[]);
    assert!(control.same_class(&a, &b));
    assert!(control.refuted_claims().is_empty());
    assert_eq!(control.supporting_claims(&a), vec![claim_id]);

    let refuting = [check_of(CheckTarget::Claim, claim_id, Verdict::Refuted)];
    let mut closure = closure_with_checks(&set, &facet, &none, &refuting);
    assert!(!closure.same_class(&a, &b));
    assert_eq!(closure.refuted_claims(), [claim_id]);
    assert!(closure.supporting_claims(&a).is_empty());
    assert!(closure.supporting_claims(&b).is_empty());
    assert_eq!(closure.class_members(&a), BTreeSet::from([a]));
}

/// A confirming check changes nothing.
#[test]
fn refuted_check_confirming_check_still_merges() {
    let facet = facet();
    let claim = claim_between(&facet, 1, 2, "only");
    let claim_id = claim.claim_id();
    let mut set = ClaimSet::new();
    set.insert(claim);
    let a = address(&facet, 1).address_digest();
    let b = address(&facet, 2).address_digest();

    let holding = [check_of(CheckTarget::Claim, claim_id, Verdict::Holds)];
    let mut closure = closure_with_checks(&set, &facet, &BTreeSet::new(), &holding);
    assert!(closure.same_class(&a, &b));
    assert!(closure.refuted_claims().is_empty());
    assert_eq!(closure.supporting_claims(&a), vec![claim_id]);
}

/// A refuting check names a kind of record and an id. The same digest under
/// the attestation or link kind is not a claim.
#[test]
fn refuted_check_of_another_kind_does_not_stop_the_merge() {
    let facet = facet();
    let claim = claim_between(&facet, 1, 2, "only");
    let claim_id = claim.claim_id();
    let mut set = ClaimSet::new();
    set.insert(claim);
    let a = address(&facet, 1).address_digest();
    let b = address(&facet, 2).address_digest();

    for kind in [CheckTarget::Attestation, CheckTarget::Link] {
        let refuting = [check_of(kind, claim_id, Verdict::Refuted)];
        let mut closure = closure_with_checks(&set, &facet, &BTreeSet::new(), &refuting);
        assert!(closure.same_class(&a, &b), "{kind:?}");
        assert!(closure.refuted_claims().is_empty(), "{kind:?}");
    }
}

/// Only the refuted claim is left out: another claim that joins the same
/// addresses, directly or through a chain, still merges them.
#[test]
fn refuted_check_leaves_other_claims_merging() {
    let facet = facet();
    let a = address(&facet, 1).address_digest();
    let b = address(&facet, 2).address_digest();
    let none = BTreeSet::new();

    // A second, distinct claim for the same pair (the note is not identity, so
    // the witness differs).
    let refuted = claim_between(&facet, 1, 2, "refuted");
    let second = Claim::new(
        facet.clone(),
        address(&facet, 1),
        address(&facet, 2),
        Witness::new("constructor-correspondence", []).unwrap(),
        None,
        None,
    )
    .unwrap();
    assert_ne!(refuted.claim_id(), second.claim_id());
    let (refuted_id, second_id) = (refuted.claim_id(), second.claim_id());
    let mut set = ClaimSet::new();
    set.insert(refuted);
    set.insert(second);
    let refuting = [check_of(CheckTarget::Claim, refuted_id, Verdict::Refuted)];
    let mut closure = closure_with_checks(&set, &facet, &none, &refuting);
    assert!(closure.same_class(&a, &b));
    assert_eq!(closure.refuted_claims(), [refuted_id]);
    assert_eq!(closure.supporting_claims(&a), vec![second_id]);

    // A chain A~C, C~B joins them as well.
    let refuted = claim_between(&facet, 1, 2, "refuted");
    let first_leg = claim_between(&facet, 1, 3, "leg");
    let second_leg = claim_between(&facet, 3, 2, "leg");
    let refuted_id = refuted.claim_id();
    let mut set = ClaimSet::new();
    for claim in [refuted, first_leg.clone(), second_leg.clone()] {
        set.insert(claim);
    }
    let refuting = [check_of(CheckTarget::Claim, refuted_id, Verdict::Refuted)];
    let mut closure = closure_with_checks(&set, &facet, &none, &refuting);
    assert!(closure.same_class(&a, &b));
    assert_eq!(closure.refuted_claims(), [refuted_id]);
    let mut supporting = closure.supporting_claims(&a);
    supporting.sort();
    let mut expected = vec![first_leg.claim_id(), second_leg.claim_id()];
    expected.sort();
    assert_eq!(supporting, expected);
}

/// A refuted claim is counted only when it would otherwise have merged at the
/// queried facet: not one at another facet, and not a conditional one whose
/// root is not accepted. Several are listed in id order.
#[test]
fn refuted_check_counts_only_claims_that_would_have_merged() {
    let facet = facet();
    let other = Facet::names_blind(digest(0xee));
    let root = set_root([digest(0x40)]);
    let none = BTreeSet::new();

    let here = claim_between(&facet, 1, 2, "here");
    let also_here = claim_between(&facet, 3, 4, "also here");
    let elsewhere = Claim::new(
        other.clone(),
        FacetAddress::new(
            other.clone(),
            Dimension::ALL
                .into_iter()
                .filter(|d| *d != Dimension::Names)
                .map(|d| (d, digest(5)))
                .collect(),
        )
        .unwrap(),
        FacetAddress::new(
            other.clone(),
            Dimension::ALL
                .into_iter()
                .filter(|d| *d != Dimension::Names)
                .map(|d| (d, digest(6)))
                .collect(),
        )
        .unwrap(),
        witness(),
        None,
        None,
    )
    .unwrap();
    let conditional = Claim::new(
        facet.clone(),
        address(&facet, 7),
        address(&facet, 8),
        witness(),
        None,
        Some(root),
    )
    .unwrap();
    let ids = [
        here.claim_id(),
        also_here.claim_id(),
        elsewhere.claim_id(),
        conditional.claim_id(),
    ];
    let mut set = ClaimSet::new();
    for claim in [here, also_here, elsewhere, conditional] {
        set.insert(claim);
    }
    let refuting: Vec<Check> = ids
        .iter()
        .map(|id| check_of(CheckTarget::Claim, *id, Verdict::Refuted))
        .collect();

    // The root is not accepted: the conditional claim is not counted.
    let closure = closure_with_checks(&set, &facet, &none, &refuting);
    let mut expected = vec![ids[0], ids[1]];
    expected.sort();
    assert_eq!(closure.refuted_claims(), expected);

    // The root is accepted: now it would have merged, so it is counted.
    let accepted = BTreeSet::from([root]);
    let closure = closure_with_checks(&set, &facet, &accepted, &refuting);
    let mut expected = vec![ids[0], ids[1], ids[3]];
    expected.sort();
    assert_eq!(closure.refuted_claims(), expected);
}

/// What the support rule says about one subject's records for the property
/// `p`, given the ids of the address subjects known to be exact.
fn support_of(records: &[Attestation], exact: &BTreeSet<Digest>, accept: &Acceptance) -> Support {
    let mut set = AttestationSet::new();
    for record in records {
        set.insert(record.clone());
    }
    set.support_for(
        &PredicateMatch::named("p"),
        &records[0].subject.subject_id(),
        accept,
        &RefutedTargets::none(),
        exact,
    )
}

fn holds(subject: &Subject, basis: Basis) -> Attestation {
    attest(subject, "p", Scope::unconditional(), Verdict::Holds, basis)
}

/// A proof is about every graph with the address, so it counts only where the
/// address is exact. Catches a gate that counts a proof about an address whose
/// equal addresses may be different graphs.
#[test]
fn exactness_proof_counts_only_for_an_exact_address() {
    let facet = facet();
    let subject = Subject::Address(address(&facet, 1));
    let listed: BTreeSet<Digest> = [subject.subject_id()].into();
    let default = Acceptance::default();
    for basis in [Basis::Proof, Basis::ProofWithEvaluation] {
        let record = [holds(&subject, basis)];
        assert_eq!(
            support_of(&record, &BTreeSet::new(), &default),
            Support::Unsupported,
            "{basis}"
        );
        assert_eq!(
            support_of(&record, &listed, &default),
            Support::Supported,
            "{basis}"
        );
    }
}

/// A test or a run names the inputs it covers and takes no step from one graph
/// to all graphs with the address.
#[test]
fn exactness_test_and_run_need_no_exact_address() {
    let facet = facet();
    let subject = Subject::Address(address(&facet, 1));
    for basis in [Basis::Test, Basis::Run] {
        assert_eq!(
            support_of(
                &[holds(&subject, basis)],
                &BTreeSet::new(),
                &Acceptance::default()
            ),
            Support::Supported,
            "{basis}"
        );
    }
}

#[test]
fn exactness_content_subject_is_exact_without_being_listed() {
    let subject = Subject::content(ContentAlgorithm::Sha256, "evm-runtime/1", digest(9)).unwrap();
    for basis in [Basis::Proof, Basis::ProofWithEvaluation] {
        assert_eq!(
            support_of(
                &[holds(&subject, basis)],
                &BTreeSet::new(),
                &Acceptance::default()
            ),
            Support::Supported,
            "{basis}"
        );
    }
}

#[test]
fn exactness_empty_exact_bases_counts_every_proof() {
    let facet = facet();
    let subject = Subject::Address(address(&facet, 1));
    let anything = Acceptance {
        exact_bases: BTreeSet::new(),
        ..Acceptance::default()
    };
    for basis in [Basis::Proof, Basis::ProofWithEvaluation] {
        assert_eq!(
            support_of(&[holds(&subject, basis)], &BTreeSet::new(), &anything),
            Support::Supported,
            "{basis}"
        );
    }
}

/// Exactness limits what counts as support, never what refutes.
#[test]
fn exactness_does_not_weaken_a_refutation() {
    let facet = facet();
    let subject = Subject::Address(address(&facet, 1));
    let refuting = attest(
        &subject,
        "p",
        Scope::unconditional(),
        Verdict::Refuted,
        Basis::Proof,
    );
    let id = refuting.attestation_id();
    let listed: BTreeSet<Digest> = [subject.subject_id()].into();
    for exact in [BTreeSet::new(), listed] {
        assert_eq!(
            support_of(
                &[refuting.clone(), holds(&subject, Basis::Test)],
                &exact,
                &Acceptance::default()
            ),
            Support::Refuted(id)
        );
    }
}

/// A test record carries the subject by itself, so the inexact proof beside it
/// is not what stands in the way.
#[test]
fn exactness_a_test_record_carries_an_inexact_address() {
    let facet = facet();
    let subject = Subject::Address(address(&facet, 1));
    let mut set = AttestationSet::new();
    set.insert(holds(&subject, Basis::Proof));
    set.insert(holds(&subject, Basis::Test));
    let wanted = PredicateMatch::named("p");
    let none = RefutedTargets::none();
    let gate = set.gate(&wanted, &Acceptance::default(), &none, &BTreeSet::new());
    assert_eq!(gate.permitted, [subject.subject_id()].into());
    assert!(gate.blocked.is_empty() && gate.inexact.is_empty());
}

/// `Gate::inexact` holds the subjects that only the exactness rule keeps out:
/// not the permitted, not the blocked, not the unattested.
#[test]
fn exactness_gate_lists_the_subjects_only_inexactness_excludes() {
    let facet = facet();
    let proof_only = Subject::Address(address(&facet, 1));
    let proof_only_too = Subject::Address(address(&facet, 2));
    let with_test = Subject::Address(address(&facet, 3));
    let refuted = Subject::Address(address(&facet, 4));
    let exact_proof = Subject::Address(address(&facet, 5));
    let content = Subject::content(ContentAlgorithm::Sha256, "evm-runtime/1", digest(9)).unwrap();
    let unattested = Subject::Address(address(&facet, 6));

    let mut set = AttestationSet::new();
    set.insert(holds(&proof_only, Basis::Proof));
    set.insert(holds(&proof_only_too, Basis::ProofWithEvaluation));
    set.insert(holds(&with_test, Basis::Proof));
    set.insert(holds(&with_test, Basis::Run));
    set.insert(holds(&refuted, Basis::Proof));
    set.insert(attest(
        &refuted,
        "p",
        Scope::unconditional(),
        Verdict::Refuted,
        Basis::Test,
    ));
    set.insert(holds(&exact_proof, Basis::Proof));
    set.insert(holds(&content, Basis::Proof));

    let exact: BTreeSet<Digest> = [exact_proof.subject_id(), unattested.subject_id()].into();
    let wanted = PredicateMatch::named("p");
    let none = RefutedTargets::none();
    let gate = set.gate(&wanted, &Acceptance::default(), &none, &exact);
    assert_eq!(
        gate.inexact,
        [proof_only.subject_id(), proof_only_too.subject_id()].into()
    );
    assert_eq!(
        gate.permitted,
        [
            with_test.subject_id(),
            exact_proof.subject_id(),
            content.subject_id()
        ]
        .into()
    );
    assert_eq!(gate.blocked, [refuted.subject_id()].into());

    // With the rule off, the same subjects are permitted and none is inexact.
    let anything = Acceptance {
        exact_bases: BTreeSet::new(),
        ..Acceptance::default()
    };
    let gate = set.gate(&wanted, &anything, &none, &exact);
    assert!(gate.inexact.is_empty());
    assert!(gate.permitted.contains(&proof_only.subject_id()));
}

/// The result over a union of record sets is the maximum of the results, with
/// `Unsupported < Supported < Refuted`, for every pair of subsets of a table
/// that mixes bases, verdicts and both values of the bit.
#[test]
fn exactness_support_obeys_the_join_law() {
    let predicate = Predicate::new("p", digest(0x70)).unwrap();
    let scope = Scope::unconditional();
    let table: Vec<(Basis, Verdict, bool)> = vec![
        (Basis::Proof, Verdict::Holds, false),
        (Basis::Proof, Verdict::Holds, true),
        (Basis::ProofWithEvaluation, Verdict::Holds, false),
        (Basis::Test, Verdict::Holds, false),
        (Basis::Run, Verdict::Holds, true),
        (Basis::Proof, Verdict::Refuted, false),
        (Basis::Test, Verdict::Refuted, true),
    ];
    let rank = |support: Support| match support {
        Support::Unsupported => 0,
        Support::Supported => 1,
        Support::Refuted(_) => 2,
    };
    let wanted = PredicateMatch::named("p");
    let none = RefutedTargets::none();
    let anything = Acceptance {
        exact_bases: BTreeSet::new(),
        ..Acceptance::default()
    };
    for accept in [Acceptance::default(), anything] {
        let result = |mask: u32| {
            let records = table
                .iter()
                .enumerate()
                .filter(|(index, _)| mask & (1 << index) != 0)
                .map(|(index, (basis, verdict, subject_exact))| Evidence {
                    kind: CheckTarget::Attestation,
                    id: digest(index as u8 + 1),
                    predicate: &predicate,
                    scope: &scope,
                    verdict: *verdict,
                    basis: *basis,
                    subject_exact: *subject_exact,
                });
            support(records, &wanted, &accept, &none)
        };
        for a in 0..1u32 << table.len() {
            for b in 0..1u32 << table.len() {
                let (left, right, joined) = (result(a), result(b), result(a | b));
                assert_eq!(rank(joined), rank(left).max(rank(right)), "{a:b} {b:b}");
                if let (Support::Refuted(x), Support::Refuted(y), Support::Refuted(z)) =
                    (left, right, joined)
                {
                    assert_eq!(z, x.min(y), "{a:b} {b:b}");
                }
            }
        }
    }
}
