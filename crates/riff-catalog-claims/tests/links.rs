//! Claims schema 4: directed links, content subjects, scope, basis and verdict,
//! the gate that reads them, and checks. Invariants L1 to L7 of the design.

use std::collections::BTreeSet;

use riff_catalog_claims::*;
use riff_catalog_core::*;

fn digest(byte: u8) -> Digest {
    Digest::from_hex(&format!("{byte:02x}").repeat(32)).unwrap()
}

fn facet() -> Facet {
    Facet::structure_only(digest(0xee))
}

fn address(facet: &Facet, byte: u8) -> FacetAddress {
    FacetAddress::new(facet.clone(), [(Dimension::Structure, digest(byte))].into()).unwrap()
}

fn content(media: &str, byte: u8) -> Subject {
    Subject::content(ContentAlgorithm::Sha256, media, digest(byte)).unwrap()
}

fn relation(name: &str) -> Predicate {
    Predicate::new(name, digest(0x60)).unwrap()
}

fn witness() -> Witness {
    Witness::new(
        "lean-kernel-facts/1",
        [("program".to_string(), "add_word".to_string())],
    )
    .unwrap()
}

fn link(left: &Subject, right: &Subject) -> Link {
    Link::new(
        relation("solcore-bridges/linked-scalar"),
        left.clone(),
        right.clone(),
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Proof,
        witness(),
    )
}

fn listed(count: u64) -> Scope {
    Scope {
        assumptions: None,
        domain: Domain::Listed {
            root: digest(0x50),
            count,
        },
    }
}

/// The gate on a name alone, with no refuting check.
fn permits(set: &AttestationSet, property: &str, subject: &Digest, accept: &Acceptance) -> bool {
    set.permits(
        &PredicateMatch::named(property),
        subject,
        accept,
        &RefutedTargets::none(),
        &BTreeSet::new(),
    )
}

/// Every subject the name-only gate permits, with no refuting check.
fn permitted(set: &AttestationSet, property: &str, accept: &Acceptance) -> BTreeSet<Digest> {
    set.gate(
        &PredicateMatch::named(property),
        accept,
        &RefutedTargets::none(),
        &BTreeSet::new(),
    )
    .permitted
}

fn attestation(subject: &Subject, scope: Scope, verdict: Verdict, basis: Basis) -> Attestation {
    Attestation::new(
        subject.clone(),
        relation("equivm/spec-run-obs"),
        scope,
        verdict,
        basis,
        witness(),
    )
}

#[test]
fn link_id_is_directional() {
    let a = content("evm-runtime/1", 1);
    let b = content("stele-spec/1", 2);
    assert_ne!(link(&a, &b).link_id(), link(&b, &a).link_id());
    assert_eq!(link(&a, &b).link_id(), link(&a, &b).link_id());
}

#[test]
fn link_id_excludes_note() {
    let a = content("evm-runtime/1", 1);
    let b = content("stele-spec/1", 2);
    assert_eq!(
        link(&a, &b).link_id(),
        link(&a, &b).with_note("x").link_id()
    );
}

#[test]
fn scope_changes_link_id() {
    let a = content("evm-runtime/1", 1);
    let b = content("stele-spec/1", 2);
    let with_scope = |scope: Scope| {
        let mut changed = link(&a, &b);
        changed.scope = scope;
        changed.link_id()
    };
    let ids = [
        link(&a, &b).link_id(),
        with_scope(Scope {
            assumptions: Some(digest(0x40)),
            domain: Domain::All,
        }),
        with_scope(listed(1)),
        with_scope(listed(2)),
        with_scope(Scope {
            assumptions: None,
            domain: Domain::Listed {
                root: digest(0x51),
                count: 1,
            },
        }),
        with_scope(Scope {
            assumptions: None,
            domain: Domain::Generated {
                generator: digest(0x52),
                seed: 2026,
                count: 1300,
            },
        }),
        with_scope(Scope {
            assumptions: None,
            domain: Domain::Generated {
                generator: digest(0x52),
                seed: 2027,
                count: 1300,
            },
        }),
        with_scope(Scope {
            assumptions: None,
            domain: Domain::Generated {
                generator: digest(0x52),
                seed: 2026,
                count: 1301,
            },
        }),
    ];
    let distinct: BTreeSet<Digest> = ids.iter().copied().collect();
    assert_eq!(distinct.len(), ids.len(), "every scope gives its own id");
    assert_eq!(ids[0], link(&a, &b).link_id(), "the first is the original");
}

#[test]
fn basis_and_verdict_change_link_id() {
    let a = content("evm-runtime/1", 1);
    let b = content("stele-spec/1", 2);
    let mut ids = BTreeSet::new();
    for basis in Basis::ALL {
        for verdict in [Verdict::Holds, Verdict::Refuted] {
            let mut changed = link(&a, &b);
            changed.basis = basis;
            changed.verdict = verdict;
            ids.insert(changed.link_id());
        }
    }
    assert_eq!(ids.len(), 8);
}

#[test]
fn link_relation_and_definition_change_link_id() {
    let a = content("evm-runtime/1", 1);
    let b = content("stele-spec/1", 2);
    let mut renamed = link(&a, &b);
    renamed.relation = relation("solcore-bridges/linked-contract");
    let mut redefined = link(&a, &b);
    redefined.relation = Predicate::new("solcore-bridges/linked-scalar", digest(0x61)).unwrap();
    let ids: BTreeSet<Digest> = [
        link(&a, &b).link_id(),
        renamed.link_id(),
        redefined.link_id(),
    ]
    .into();
    assert_eq!(ids.len(), 3);
}

#[test]
fn subject_kinds_are_separated() {
    let facet = facet();
    let fa = address(&facet, 1);
    let as_address = Subject::Address(fa.clone());
    let as_content =
        Subject::content(ContentAlgorithm::Sha256, "x/1", fa.address_digest()).unwrap();
    assert_ne!(as_address.subject_id(), as_content.subject_id());

    let a = Subject::content(ContentAlgorithm::Sha256, "a/1", digest(7)).unwrap();
    let b = Subject::content(ContentAlgorithm::Sha256, "b/1", digest(7)).unwrap();
    assert_ne!(
        a.subject_id(),
        b.subject_id(),
        "media is part of the subject"
    );

    let sha = Subject::content(ContentAlgorithm::Sha256, "a/1", digest(7)).unwrap();
    let blake = Subject::content(ContentAlgorithm::Blake3, "a/1", digest(7)).unwrap();
    assert_ne!(
        sha.subject_id(),
        blake.subject_id(),
        "the algorithm is part of the subject"
    );

    // An address subject is the same subject exactly when the address agrees.
    assert_eq!(
        Subject::Address(address(&facet, 1)).subject_id(),
        as_address.subject_id()
    );
    assert_ne!(
        Subject::Address(address(&facet, 2)).subject_id(),
        as_address.subject_id()
    );
}

/// A link is navigated in one direction, whatever its relation is called. L2
/// itself (a link merges no classes and filters no rows) holds by the types in
/// this crate: a `LinkSet` has no closure and a `ClaimSet` cannot hold a link.
/// Where it could break is the tool, which turns corpus lines into a closure
/// and a gate; `links_never_merge_or_filter_at_the_tool` checks it there.
#[test]
fn links_are_navigated_in_one_direction() {
    let facet = facet();
    let a = address(&facet, 1);
    let b = address(&facet, 2);
    let mut links = LinkSet::new();
    assert!(links.insert(Link::new(
        Predicate::new("equivalent", digest(0x62)).unwrap(),
        Subject::Address(a.clone()),
        Subject::Address(b.clone()),
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Proof,
        witness(),
    )));
    assert_eq!(links.len(), 1);

    // The link is there to navigate, in one direction only.
    let a_id = Subject::Address(a).subject_id();
    let b_id = Subject::Address(b).subject_id();
    assert_eq!(links.from_subject(&a_id).len(), 1);
    assert_eq!(links.to_subject(&b_id).len(), 1);
    assert!(links.from_subject(&b_id).is_empty());
    assert!(links.to_subject(&a_id).is_empty());

    // Inserting the same link again adds nothing.
    let again = links.iter().next().unwrap().1.clone();
    assert!(!links.insert(again));
}

#[test]
fn gate_refuses_conditional_listed_and_refuted() {
    let subject = content("stele-spec/1", 2);
    let id = subject.subject_id();
    let root = set_root([digest(0x41)]);
    let conditional = attestation(
        &subject,
        Scope {
            assumptions: Some(root),
            domain: Domain::All,
        },
        Verdict::Holds,
        Basis::Proof,
    );
    let listed_only = attestation(&subject, listed(18), Verdict::Holds, Basis::Proof);
    let refuted = attestation(
        &subject,
        Scope::unconditional(),
        Verdict::Refuted,
        Basis::Proof,
    );
    let generated = attestation(
        &subject,
        Scope {
            assumptions: None,
            domain: Domain::Generated {
                generator: digest(0x52),
                seed: 2026,
                count: 1300,
            },
        },
        Verdict::Holds,
        Basis::Test,
    );
    let set_of = |records: &[&Attestation]| {
        let mut set = AttestationSet::new();
        for record in records {
            set.insert((*record).clone());
        }
        set
    };
    let property = "equivm/spec-run-obs";

    let default = Acceptance::default();
    let with_root = Acceptance {
        assumed_roots: [root].into(),
        ..Acceptance::default()
    };
    let with_listed = Acceptance {
        domains: [DomainKind::All, DomainKind::Listed].into(),
        ..Acceptance::default()
    };
    let with_generated = Acceptance {
        domains: [DomainKind::All, DomainKind::Generated].into(),
        ..Acceptance::default()
    };

    let all = set_of(&[&conditional, &listed_only, &generated]);
    assert!(!permits(&all, property, &id, &default));
    assert!(permitted(&all, property, &default).is_empty());

    // The root alone admits the conditional record, and nothing else.
    assert!(permits(&all, property, &id, &with_root));
    assert!(permits(&set_of(&[&conditional]), property, &id, &with_root));
    assert!(!permits(&set_of(&[&conditional]), property, &id, &default));
    for other in [&listed_only, &refuted, &generated] {
        assert!(!permits(&set_of(&[other]), property, &id, &with_root));
    }

    // Accepting listed domains admits the listed record, not the generated one.
    assert!(permits(&all, property, &id, &with_listed));
    assert!(permits(
        &set_of(&[&listed_only]),
        property,
        &id,
        &with_listed
    ));
    assert!(!permits(&set_of(&[&listed_only]), property, &id, &default));
    assert!(!permits(
        &set_of(&[&conditional]),
        property,
        &id,
        &with_listed
    ));
    assert!(!permits(
        &set_of(&[&generated]),
        property,
        &id,
        &with_listed
    ));

    // Accepting generated domains admits the generated record, not the listed one.
    assert!(permits(
        &set_of(&[&generated]),
        property,
        &id,
        &with_generated
    ));
    assert!(!permits(
        &set_of(&[&listed_only]),
        property,
        &id,
        &with_generated
    ));
    assert!(!permits(&set_of(&[&generated]), property, &id, &default));

    // The accepted kinds are exactly the ones named: a record about every input
    // counts only when `all` is among them.
    let universal = attestation(
        &subject,
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Proof,
    );
    let only_listed = Acceptance {
        domains: [DomainKind::Listed].into(),
        ..Acceptance::default()
    };
    assert!(permits(&set_of(&[&universal]), property, &id, &default));
    assert!(!permits(
        &set_of(&[&universal]),
        property,
        &id,
        &only_listed
    ));
    assert!(permits(
        &set_of(&[&listed_only]),
        property,
        &id,
        &only_listed
    ));

    // A conditional record over a listed domain needs both acceptances.
    let both = attestation(
        &subject,
        Scope {
            assumptions: Some(root),
            domain: Domain::Listed {
                root: digest(0x50),
                count: 18,
            },
        },
        Verdict::Holds,
        Basis::Proof,
    );
    let one = set_of(&[&both]);
    assert!(!permits(&one, property, &id, &with_root));
    assert!(!permits(&one, property, &id, &with_listed));
    let everything = Acceptance {
        assumed_roots: [root].into(),
        domains: [DomainKind::All, DomainKind::Listed, DomainKind::Generated].into(),
        ..Acceptance::default()
    };
    assert!(permits(&one, property, &id, &everything));

    // A refuted record never permits, whatever the reader accepts.
    let refuted_only = set_of(&[&refuted]);
    assert!(!permits(&refuted_only, property, &id, &everything));
    assert!(!permits(&refuted_only, property, &id, &default));
    assert!(permitted(&refuted_only, property, &everything).is_empty());

    // Beside every holding record it blocks them all (a holding record does not
    // outvote it), whatever the reader accepts.
    let outvoted = set_of(&[&conditional, &listed_only, &generated, &both, &refuted]);
    assert!(!permits(&outvoted, property, &id, &everything));
    assert!(!permits(&outvoted, property, &id, &default));
    assert!(permitted(&outvoted, property, &everything).is_empty());
}

#[test]
fn gate_filters_by_basis() {
    let subject = content("stele-spec/1", 2);
    let id = subject.subject_id();
    let mut set = AttestationSet::new();
    set.insert(attestation(
        &subject,
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Test,
    ));
    let only = |basis: Basis| Acceptance {
        bases: [basis].into(),
        ..Acceptance::default()
    };
    let property = "equivm/spec-run-obs";
    assert!(!permits(&set, property, &id, &only(Basis::Proof)));
    assert!(permits(&set, property, &id, &only(Basis::Test)));
    assert!(permits(&set, property, &id, &Acceptance::default()));
    assert!(
        !permits(
            &set,
            property,
            &id,
            &Acceptance {
                bases: BTreeSet::new(),
                ..Acceptance::default()
            }
        ),
        "no accepted basis, nothing permitted"
    );
}

fn attestations(records: &[&Attestation]) -> AttestationSet {
    let mut set = AttestationSet::new();
    for record in records {
        set.insert((*record).clone());
    }
    set
}

fn check_of(kind: CheckTarget, target: Digest, verdict: Verdict) -> Check {
    Check::new(kind, target, "riffcat-runner/rerun", verdict, witness()).unwrap()
}

/// L6, situation A: a refuting record about the same subject and property is
/// not outvoted by a holding one. Catches a gate that permits as soon as one
/// accepted record holds, and one that lets the reader's acceptance decide
/// which refutations count.
#[test]
fn a_refuting_record_blocks_a_holding_one() {
    let subject = content("stele-spec/1", 2);
    let id = subject.subject_id();
    let holding = attestation(
        &subject,
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Proof,
    );
    let refuting = attestation(
        &subject,
        Scope::unconditional(),
        Verdict::Refuted,
        Basis::Test,
    );
    let wanted = PredicateMatch::named("equivm/spec-run-obs");
    let none = RefutedTargets::none();
    let default = Acceptance::default();

    // The holding record alone permits; beside the refuting one it does not,
    // and the gate says the subject is blocked, not merely unattested.
    assert!(attestations(&[&holding]).permits(&wanted, &id, &default, &none, &BTreeSet::new()));
    let both = attestations(&[&holding, &refuting]);
    assert!(!both.permits(&wanted, &id, &default, &none, &BTreeSet::new()));
    assert_eq!(
        both.support_for(&wanted, &id, &default, &none, &BTreeSet::new()),
        Support::Refuted(refuting.attestation_id())
    );
    let gate = both.gate(&wanted, &default, &none, &BTreeSet::new());
    assert!(gate.permitted.is_empty());
    assert_eq!(gate.blocked, [id].into());
    assert!(
        attestations(&[&holding])
            .gate(&wanted, &default, &none, &BTreeSet::new())
            .blocked
            .is_empty()
    );

    // A refutation blocks whatever the reader counts as support: a basis the
    // reader does not count, and a scope the reader has not accepted.
    let proof_only = Acceptance {
        bases: [Basis::Proof].into(),
        ..Acceptance::default()
    };
    assert!(!both.permits(&wanted, &id, &proof_only, &none, &BTreeSet::new()));
    let root = set_root([digest(0x41)]);
    let conditional = Scope {
        assumptions: Some(root),
        domain: Domain::All,
    };
    for scope in [conditional, listed(3)] {
        let elsewhere = attestation(&subject, scope, Verdict::Refuted, Basis::Test);
        assert!(!attestations(&[&holding, &elsewhere]).permits(
            &wanted,
            &id,
            &default,
            &none,
            &BTreeSet::new()
        ));
    }

    // It blocks only its own subject and its own property.
    let other_subject = attestation(
        &content("stele-spec/1", 3),
        Scope::unconditional(),
        Verdict::Refuted,
        Basis::Test,
    );
    let mut other_property = refuting.clone();
    other_property.property = Predicate::new("equivm/other", digest(0x60)).unwrap();
    for unrelated in [&other_subject, &other_property] {
        assert!(attestations(&[&holding, unrelated]).permits(
            &wanted,
            &id,
            &default,
            &none,
            &BTreeSet::new()
        ));
    }
}

/// L6, situation B: a check that refutes an attestation removes it from the
/// evidence. Catches a gate that never reads checks, one that lets any check
/// remove a record, one that ignores the check's target kind, and one that
/// applies the removal only to holding records.
#[test]
fn a_refuting_check_removes_the_record_it_points_at() {
    let subject = content("stele-spec/1", 2);
    let id = subject.subject_id();
    let by_proof = attestation(
        &subject,
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Proof,
    );
    let by_test = attestation(
        &subject,
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Test,
    );
    let refuting = attestation(
        &subject,
        Scope::unconditional(),
        Verdict::Refuted,
        Basis::Test,
    );
    let wanted = PredicateMatch::named("equivm/spec-run-obs");
    let default = Acceptance::default();
    let none = RefutedTargets::none();
    let after = |kind: CheckTarget, target: Digest, verdict: Verdict| {
        RefutedTargets::from_checks(&[check_of(kind, target, verdict)])
    };
    let proof_id = by_proof.attestation_id();

    // Without the check the proof record permits; with a refuting check on it,
    // nothing is left, and the subject is unattested rather than blocked.
    let alone = attestations(&[&by_proof]);
    assert!(alone.permits(&wanted, &id, &default, &none, &BTreeSet::new()));
    let refuted = after(CheckTarget::Attestation, proof_id, Verdict::Refuted);
    assert!(!alone.permits(&wanted, &id, &default, &refuted, &BTreeSet::new()));
    assert_eq!(
        alone.support_for(&wanted, &id, &default, &refuted, &BTreeSet::new()),
        Support::Unsupported
    );
    let gate = alone.gate(&wanted, &default, &refuted, &BTreeSet::new());
    assert!(gate.permitted.is_empty() && gate.blocked.is_empty());

    // It removes that record only: another holding record still stands.
    assert!(attestations(&[&by_proof, &by_test]).permits(
        &wanted,
        &id,
        &default,
        &refuted,
        &BTreeSet::new()
    ));

    // A confirming check, a check of another kind, and a check of another
    // record change nothing.
    for unchanged in [
        after(CheckTarget::Attestation, proof_id, Verdict::Holds),
        after(CheckTarget::Link, proof_id, Verdict::Refuted),
        after(
            CheckTarget::Attestation,
            by_test.attestation_id(),
            Verdict::Refuted,
        ),
    ] {
        assert!(alone.permits(&wanted, &id, &default, &unchanged, &BTreeSet::new()));
    }

    // A refuting record that a refuting check points at no longer blocks.
    let with_refuting = attestations(&[&by_proof, &refuting]);
    assert!(!with_refuting.permits(&wanted, &id, &default, &none, &BTreeSet::new()));
    let refutation_refuted = after(
        CheckTarget::Attestation,
        refuting.attestation_id(),
        Verdict::Refuted,
    );
    assert!(with_refuting.permits(
        &wanted,
        &id,
        &default,
        &refutation_refuted,
        &BTreeSet::new()
    ));
}

/// A predicate with another definition is another record: pinning the
/// definition selects the records under it, for support and for refutation.
/// Catches a matcher that compares names only, and a refutation compared on
/// the name while support is compared on the definition.
#[test]
fn the_gate_can_pin_a_definition() {
    let subject = content("stele-spec/1", 2);
    let id = subject.subject_id();
    let (old, new) = (digest(0x60), digest(0x61));
    let under = |definition: Digest, verdict: Verdict| {
        let mut record = attestation(&subject, Scope::unconditional(), verdict, Basis::Proof);
        record.property = Predicate::new("equivm/spec-run-obs", definition).unwrap();
        record
    };
    let name = || PredicateMatch::named("equivm/spec-run-obs");
    let default = Acceptance::default();
    let none = RefutedTargets::none();

    // A record under the old definition supports the name, not the new one.
    let old_holds = attestations(&[&under(old, Verdict::Holds)]);
    assert!(old_holds.permits(&name(), &id, &default, &none, &BTreeSet::new()));
    assert!(old_holds.permits(
        &name().defined_as(old),
        &id,
        &default,
        &none,
        &BTreeSet::new()
    ));
    assert!(!old_holds.permits(
        &name().defined_as(new),
        &id,
        &default,
        &none,
        &BTreeSet::new()
    ));

    // A refutation under the new definition blocks the name and the new
    // definition, and leaves a holding record under the old one alone.
    let mixed = attestations(&[&under(old, Verdict::Holds), &under(new, Verdict::Refuted)]);
    assert!(!mixed.permits(&name(), &id, &default, &none, &BTreeSet::new()));
    assert!(!mixed.permits(
        &name().defined_as(new),
        &id,
        &default,
        &none,
        &BTreeSet::new()
    ));
    assert!(mixed.permits(
        &name().defined_as(old),
        &id,
        &default,
        &none,
        &BTreeSet::new()
    ));
    assert!(
        mixed
            .gate(&name().defined_as(old), &default, &none, &BTreeSet::new())
            .blocked
            .is_empty()
    );
}

/// The rule that gates attestations also reads links, which is how a status
/// reports on them (a refuted link is a divergence; a holding one is
/// support). Catches a rule that is written for attestations only.
#[test]
fn the_same_rule_reads_links() {
    let (a, b) = (content("evm-runtime/1", 1), content("stele-spec/1", 2));
    let holds = link(&a, &b);
    let mut refuted = link(&a, &b);
    refuted.verdict = Verdict::Refuted;
    refuted.basis = Basis::Test;
    let wanted = PredicateMatch::named("solcore-bridges/linked-scalar");
    let rule = |links: &[&Link], refuted: &RefutedTargets| {
        support(
            // Content subjects are exact.
            links.iter().map(|link| link.evidence(true)),
            &wanted,
            &Acceptance::default(),
            refuted,
        )
    };
    let none = RefutedTargets::none();
    assert_eq!(rule(&[&holds], &none), Support::Supported);
    assert_eq!(
        rule(&[&holds, &refuted], &none),
        Support::Refuted(refuted.link_id())
    );
    let check_on = |link: &Link| {
        RefutedTargets::from_checks(&[check_of(
            CheckTarget::Link,
            link.link_id(),
            Verdict::Refuted,
        )])
    };
    assert_eq!(
        rule(&[&holds, &refuted], &check_on(&refuted)),
        Support::Supported
    );
    assert_eq!(rule(&[&holds], &check_on(&holds)), Support::Unsupported);
}

#[test]
fn check_points_at_target() {
    let make = |kind: CheckTarget, target: u8| {
        Check::new(
            kind,
            digest(target),
            "riffcat-runner/rerun",
            Verdict::Holds,
            witness(),
        )
        .unwrap()
    };
    let base = make(CheckTarget::Link, 1);
    assert_eq!(base.check_id(), make(CheckTarget::Link, 1).check_id());
    assert_ne!(base.check_id(), make(CheckTarget::Link, 2).check_id());
    assert_ne!(
        base.check_id(),
        make(CheckTarget::Attestation, 1).check_id()
    );
    assert_ne!(base.check_id(), make(CheckTarget::Claim, 1).check_id());
    assert_eq!(
        base.check_id(),
        base.clone().with_note("x").check_id(),
        "the note is not part of the id"
    );

    let mut refuted = base.clone();
    refuted.verdict = Verdict::Refuted;
    assert_ne!(base.check_id(), refuted.check_id());
    let mut other_checker = base.clone();
    other_checker.checker = Name::new("another", "checker").unwrap();
    assert_ne!(base.check_id(), other_checker.check_id());
}

#[test]
fn serde_round_trip() {
    let facet = facet();
    let a = Subject::Address(address(&facet, 1));
    let b = content("stele-spec/1", 2);
    let l = Link::new(
        relation("solcore-bridges/linked-scalar"),
        a.clone(),
        b.clone(),
        listed(18),
        Verdict::Holds,
        Basis::Proof,
        witness(),
    )
    .with_note("one program");
    let at = attestation(&b, Scope::unconditional(), Verdict::Holds, Basis::Run);
    let ch = Check::new(
        CheckTarget::Link,
        l.link_id(),
        "rerun",
        Verdict::Refuted,
        witness(),
    )
    .unwrap();
    let cl = Claim::new(
        facet.clone(),
        address(&facet, 1),
        address(&facet, 2),
        witness(),
        None,
        Some(digest(0x40)),
    )
    .unwrap();

    fn round<T>(value: &T) -> T
    where
        T: serde::Serialize + serde::de::DeserializeOwned,
    {
        serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
    }
    assert_eq!(round(&l), l);
    assert_eq!(round(&at), at);
    assert_eq!(round(&ch), ch);
    assert_eq!(round(&cl), cl);
    assert_eq!(round(&a), a);
    assert_eq!(round(&b), b);
    let mut links = LinkSet::new();
    links.insert(l.clone());
    assert_eq!(round(&links), links);
    // The ids survive the trip: they cover the record, not its encoding.
    assert_eq!(round(&l).link_id(), l.link_id());

    // The wire form of a link, as the tool corpus writes it.
    let value = serde_json::to_value(&l).unwrap();
    assert_eq!(value["schema_version"], 4);
    assert_eq!(value["relation"]["name"], "solcore-bridges/linked-scalar");
    assert_eq!(value["right"]["content"]["algorithm"], "sha256");
    assert_eq!(value["right"]["content"]["media"], "stele-spec/1");
    assert_eq!(value["scope"]["assumptions"], serde_json::Value::Null);
    assert_eq!(value["scope"]["domain"]["listed"]["count"], 18);
    assert_eq!(value["verdict"], "holds");
    assert_eq!(value["basis"], "proof");
    assert_eq!(value["note"], "one program");
    assert_eq!(
        serde_json::to_value(Basis::ProofWithEvaluation).unwrap(),
        "proof_with_evaluation"
    );
    assert_eq!(
        serde_json::to_value(ContentAlgorithm::Blake3).unwrap(),
        "blake3"
    );
    assert_eq!(serde_json::to_value(Domain::All).unwrap(), "all");

    // An unknown field is refused in a subject, a scope and a record.
    let mut bad_subject = serde_json::to_value(&b).unwrap();
    bad_subject["content"]["extra"] = 1.into();
    assert!(serde_json::from_value::<Subject>(bad_subject).is_err());
    let mut bad_scope = serde_json::to_value(Scope::unconditional()).unwrap();
    bad_scope["extra"] = 1.into();
    assert!(serde_json::from_value::<Scope>(bad_scope).is_err());
    let mut bad_link = value.clone();
    bad_link["extra"] = 1.into();
    assert!(serde_json::from_value::<Link>(bad_link).is_err());
    let mut bad_domain = serde_json::to_value(listed(1)).unwrap();
    bad_domain["domain"]["listed"]["extra"] = 1.into();
    assert!(serde_json::from_value::<Scope>(bad_domain).is_err());

    // The same holds for every record kind and for a witness. A claim has no
    // scope or verdict: one written onto it is refused, not dropped (a dropped
    // scope would leave an unconditional equivalence).
    let mut bad_claim = serde_json::to_value(&cl).unwrap();
    bad_claim["scope"] = serde_json::to_value(listed(1)).unwrap();
    assert!(serde_json::from_value::<Claim>(bad_claim).is_err());
    let mut bad_claim = serde_json::to_value(&cl).unwrap();
    bad_claim["verdict"] = "refuted".into();
    assert!(serde_json::from_value::<Claim>(bad_claim).is_err());
    let mut bad_attestation = serde_json::to_value(&at).unwrap();
    bad_attestation["extra"] = 1.into();
    assert!(serde_json::from_value::<Attestation>(bad_attestation).is_err());
    let mut bad_check = serde_json::to_value(&ch).unwrap();
    bad_check["extra"] = 1.into();
    assert!(serde_json::from_value::<Check>(bad_check).is_err());
    let mut bad_witness = serde_json::to_value(witness()).unwrap();
    bad_witness["extra"] = 1.into();
    assert!(serde_json::from_value::<Witness>(bad_witness).is_err());
    let mut bad_link_witness = value.clone();
    bad_link_witness["witness"]["extra"] = 1.into();
    assert!(serde_json::from_value::<Link>(bad_link_witness).is_err());

    // A listed or generated domain covers at least one input; the same
    // domains with a count of 1 are read.
    for domain in [
        Domain::Listed {
            root: digest(0x50),
            count: 0,
        },
        Domain::Generated {
            generator: digest(0x52),
            seed: 2026,
            count: 0,
        },
    ] {
        let error = serde_json::from_value::<Domain>(serde_json::to_value(&domain).unwrap())
            .unwrap_err()
            .to_string();
        assert!(error.contains("at least one input"), "{error}");
        let scope = Scope {
            assumptions: None,
            domain,
        };
        assert!(serde_json::from_value::<Scope>(serde_json::to_value(&scope).unwrap()).is_err());
    }
    for domain in [
        Domain::Listed {
            root: digest(0x50),
            count: 1,
        },
        Domain::Generated {
            generator: digest(0x52),
            seed: 0,
            count: 1,
        },
    ] {
        assert_eq!(round(&domain), domain);
    }

    // A name or algorithm outside the vocabulary is refused too.
    let mut bad_algorithm = serde_json::to_value(&b).unwrap();
    bad_algorithm["content"]["algorithm"] = "md5".into();
    assert!(serde_json::from_value::<Subject>(bad_algorithm).is_err());
}

// ---------------------------------------------------------------------------
// Paths and diamonds: chains of links that fit a declared pattern.
// ---------------------------------------------------------------------------

/// A holding, unconditional proof link of the named relation, with the same
/// definition digest every time.
fn related(name: &str, left: &Subject, right: &Subject) -> Link {
    Link::new(
        relation(name),
        left.clone(),
        right.clone(),
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Proof,
        witness(),
    )
}

fn link_set(links: &[&Link]) -> LinkSet {
    let mut set = LinkSet::new();
    for link in links {
        set.insert((*link).clone());
    }
    set
}

fn forward(name: &str) -> Step {
    Step::forward(PredicateMatch::named(name))
}

fn backward(name: &str) -> Step {
    Step::backward(PredicateMatch::named(name))
}

/// The paths from `start` under the default acceptance, no refuting check, and
/// no subject listed as exact.
fn walk_default(set: &LinkSet, start: &Subject, pattern: &[Step], limit: usize) -> Vec<Path> {
    paths(
        set,
        &start.subject_id(),
        pattern,
        &Acceptance::default(),
        &RefutedTargets::none(),
        &BTreeSet::new(),
        limit,
    )
    .unwrap()
}

/// One source, two intermediate artifacts and one bytecode: the source
/// `compiles-to` each intermediate, and each intermediate `lowers-to` the
/// bytecode. The links are returned in the order source-to-a, source-to-b,
/// a-to-bytecode, b-to-bytecode.
struct Diamond {
    source: Subject,
    mid_a: Subject,
    mid_b: Subject,
    bytecode: Subject,
    links: [Link; 4],
}

impl Diamond {
    fn new() -> Self {
        let source = content("source/1", 1);
        let mid_a = content("mid-a/1", 2);
        let mid_b = content("mid-b/1", 3);
        let bytecode = content("evm-runtime/1", 4);
        let links = [
            related("compiles-to", &source, &mid_a),
            related("compiles-to", &source, &mid_b),
            related("lowers-to", &mid_a, &bytecode),
            related("lowers-to", &mid_b, &bytecode),
        ];
        Self {
            source,
            mid_a,
            mid_b,
            bytecode,
            links,
        }
    }

    fn set(&self) -> LinkSet {
        link_set(&self.links.iter().collect::<Vec<_>>())
    }

    fn pattern() -> [Step; 2] {
        [forward("compiles-to"), forward("lowers-to")]
    }
}

#[test]
fn path_diamond_closes_by_equal_ends() {
    let d = Diamond::new();
    let found = walk_default(&d.set(), &d.source, &Diamond::pattern(), 10);
    assert_eq!(found.len(), 2, "one path through each intermediate");
    for path in &found {
        assert_eq!(path.end, d.bytecode.subject_id());
        assert_eq!(path.start(), d.source.subject_id());
        assert_eq!(path.legs.len(), 2);
        assert_eq!(path.support, Support::Supported);
        assert!(path.assumptions.is_empty());
    }
    let through: BTreeSet<Digest> = found.iter().map(|path| path.legs[0].to).collect();
    assert_eq!(through, [d.mid_a.subject_id(), d.mid_b.subject_id()].into());
    assert_eq!(diamond(&found[0], &found[1], None), Support::Supported);
}

#[test]
fn path_results_are_ordered_by_end_then_leg_link_ids() {
    let d = Diamond::new();
    let found = walk_default(&d.set(), &d.source, &Diamond::pattern(), 10);
    assert!(found[0].legs[0].links < found[1].legs[0].links);

    // Two different ends: ordered by end subject id, whatever the link ids are.
    let other = content("evm-runtime/1", 5);
    let more = related("lowers-to", &d.mid_a, &other);
    let mut set = d.set();
    set.insert(more);
    let found = walk_default(&set, &d.source, &Diamond::pattern(), 10);
    assert_eq!(found.len(), 3);
    assert!(found.windows(2).all(|pair| pair[0].end <= pair[1].end));
    let ends: BTreeSet<Digest> = found.iter().map(|path| path.end).collect();
    assert_eq!(ends.len(), 2);
    // Within one end the leg link ids decide.
    let same_end: Vec<&Path> = found
        .iter()
        .filter(|path| path.end == d.bytecode.subject_id())
        .collect();
    assert!(same_end[0].legs[0].links < same_end[1].legs[0].links);
}

#[test]
fn diamond_closes_by_a_third_link() {
    let d = Diamond::new();
    let bytecode_b = content("evm-runtime/1", 6);
    let lower_b = related("lowers-to", &d.mid_b, &bytecode_b);
    let same_behavior = related("same-behavior", &d.bytecode, &bytecode_b);
    let mut set = link_set(&[&d.links[0], &d.links[1], &d.links[2], &lower_b]);
    set.insert(same_behavior.clone());

    let found = walk_default(&set, &d.source, &Diamond::pattern(), 10);
    assert_eq!(found.len(), 2);
    assert_ne!(found[0].end, found[1].end, "the sides end at two bytecodes");
    let (a, b) = (&found[0], &found[1]);
    let close = |set: &LinkSet, from: &Digest, to: &Digest, step: &Step| {
        closing_leg(
            set,
            from,
            to,
            step,
            &Acceptance::default(),
            &RefutedTargets::none(),
            &BTreeSet::new(),
        )
    };

    // With no closing leg the two sides are not a diamond: nothing is inferred.
    assert_eq!(diamond(a, b, None), Support::Unsupported);

    // The step chooses the direction the stored link is read in.
    let bytecode = d.bytecode.subject_id();
    let other = bytecode_b.subject_id();
    let step = forward("same-behavior");
    assert!(
        close(&set, &other, &bytecode, &step).is_none(),
        "the link goes the other way"
    );
    let leg = close(&set, &bytecode, &other, &step).expect("link from bytecode to the other");
    assert_eq!(leg.links, vec![same_behavior.link_id()]);
    assert_eq!((leg.from, leg.to), (bytecode, other));
    let back = close(&set, &other, &bytecode, &backward("same-behavior")).expect("read backwards");
    assert_eq!((back.from, back.to), (other, bytecode));
    assert_eq!(back.links, leg.links);

    assert_eq!(diamond(a, b, Some(&leg)), Support::Supported);
    assert_eq!(diamond(b, a, Some(&leg)), Support::Supported);
    assert_eq!(diamond(a, b, Some(&back)), Support::Supported);

    // A leg that does not join the two ends closes nothing.
    let stray = close(&set, &d.mid_b.subject_id(), &other, &forward("lowers-to")).unwrap();
    assert_eq!(diamond(a, b, Some(&stray)), Support::Unsupported);

    // The closing leg's own support counts: a refuted link refutes the diamond.
    let mut refuting = related("same-behavior", &d.bytecode, &bytecode_b);
    refuting.verdict = Verdict::Refuted;
    refuting.basis = Basis::Test;
    set.insert(refuting.clone());
    let leg = close(&set, &bytecode, &other, &step).unwrap();
    assert_eq!(leg.links.len(), 2, "both links are in the leg");
    assert_eq!(leg.support, Support::Refuted(refuting.link_id()));
    assert_eq!(
        diamond(a, b, Some(&leg)),
        Support::Refuted(refuting.link_id())
    );
}

#[test]
fn diamond_ignores_a_closing_leg_when_the_ends_are_equal_and_needs_one_start() {
    let d = Diamond::new();
    let set = d.set();
    let found = walk_default(&set, &d.source, &Diamond::pattern(), 10);
    // Equal ends close by themselves: a refuted leg offered as a closing leg is
    // not read, since there is nothing to join.
    let mut refuting = related("same-behavior", &d.bytecode, &d.bytecode);
    refuting.verdict = Verdict::Refuted;
    let with_loop = link_set(&[
        &d.links[0],
        &d.links[1],
        &d.links[2],
        &d.links[3],
        &refuting,
    ]);
    let looped = closing_leg(
        &with_loop,
        &d.bytecode.subject_id(),
        &d.bytecode.subject_id(),
        &forward("same-behavior"),
        &Acceptance::default(),
        &RefutedTargets::none(),
        &BTreeSet::new(),
    )
    .unwrap();
    assert_eq!(looped.support, Support::Refuted(refuting.link_id()));
    assert_eq!(
        diamond(&found[0], &found[1], Some(&looped)),
        Support::Supported
    );
    let unrelated = walk_default(&set, &d.mid_a, &[forward("lowers-to")], 10);
    assert_eq!(unrelated.len(), 1);
    assert_eq!(unrelated[0].end, found[0].end);
    // Equal ends, but the paths do not start at one subject.
    assert_eq!(
        diamond(&found[0], &unrelated[0], None),
        Support::Unsupported
    );
}

#[test]
fn diamond_with_one_refuted_leg_is_refuted() {
    let d = Diamond::new();
    let mut bad = related("lowers-to", &d.mid_b, &d.bytecode);
    bad.verdict = Verdict::Refuted;
    bad.basis = Basis::Test;
    let mut set = d.set();
    set.insert(bad.clone());

    let found = walk_default(&set, &d.source, &Diamond::pattern(), 10);
    assert_eq!(found.len(), 2);
    let through_b = found
        .iter()
        .find(|path| path.legs[0].to == d.mid_b.subject_id())
        .unwrap();
    let through_a = found
        .iter()
        .find(|path| path.legs[0].to == d.mid_a.subject_id())
        .unwrap();
    // The leg holds one link that holds and one that refutes: the refutation
    // stands, as it does for the links about any one subject.
    assert_eq!(through_b.legs[1].links.len(), 2);
    assert_eq!(through_b.legs[1].support, Support::Refuted(bad.link_id()));
    assert_eq!(through_b.legs[0].support, Support::Supported);
    assert_eq!(through_b.support, Support::Refuted(bad.link_id()));
    assert_eq!(through_a.support, Support::Supported);
    assert_eq!(
        diamond(through_a, through_b, None),
        Support::Refuted(bad.link_id())
    );

    // Two refuted legs: the smaller id is kept, whichever side it is on.
    let mut also_bad = related("lowers-to", &d.mid_a, &d.bytecode);
    also_bad.verdict = Verdict::Refuted;
    also_bad.basis = Basis::Test;
    set.insert(also_bad.clone());
    let found = walk_default(&set, &d.source, &Diamond::pattern(), 10);
    let smaller = bad.link_id().min(also_bad.link_id());
    assert_eq!(
        diamond(&found[0], &found[1], None),
        Support::Refuted(smaller)
    );
    assert_eq!(
        diamond(&found[1], &found[0], None),
        Support::Refuted(smaller)
    );
}

#[test]
fn diamond_leg_held_only_by_a_conditional_link_needs_its_root_assumed() {
    let d = Diamond::new();
    let root = digest(0x44);
    let mut conditional = related("lowers-to", &d.mid_b, &d.bytecode);
    conditional.scope.assumptions = Some(root);
    let set = link_set(&[&d.links[0], &d.links[1], &d.links[2], &conditional]);

    // Not assumed: the leg is unsupported, so is the path and the diamond, and
    // the root is not one the path leans on.
    let found = walk_default(&set, &d.source, &Diamond::pattern(), 10);
    let (held, conditioned) = if found[0].support == Support::Supported {
        (&found[0], &found[1])
    } else {
        (&found[1], &found[0])
    };
    assert_eq!(held.support, Support::Supported);
    assert_eq!(conditioned.support, Support::Unsupported);
    assert_eq!(conditioned.legs[1].support, Support::Unsupported);
    assert!(conditioned.assumptions.is_empty());
    assert_eq!(diamond(held, conditioned, None), Support::Unsupported);

    // Assumed: the leg holds and the root appears in the path's assumptions,
    // and only in the path that uses it.
    let accept = Acceptance {
        assumed_roots: [root].into(),
        ..Acceptance::default()
    };
    let found = paths(
        &set,
        &d.source.subject_id(),
        &Diamond::pattern(),
        &accept,
        &RefutedTargets::none(),
        &BTreeSet::new(),
        10,
    )
    .unwrap();
    let uses_root: Vec<&Path> = found
        .iter()
        .filter(|path| path.assumptions.contains(&root))
        .collect();
    assert_eq!(uses_root.len(), 1);
    assert_eq!(uses_root[0].legs[0].to, d.mid_b.subject_id());
    assert!(found.iter().all(|path| path.support == Support::Supported));
    assert_eq!(diamond(&found[0], &found[1], None), Support::Supported);
}

#[test]
fn diamond_leg_refuted_by_a_check() {
    let d = Diamond::new();
    let set = d.set();
    let refute = |target: &Link| {
        RefutedTargets::from_checks([&Check::new(
            CheckTarget::Link,
            target.link_id(),
            "riffcat-runner/rerun",
            Verdict::Refuted,
            witness(),
        )
        .unwrap()])
    };
    let read = |set: &LinkSet, refuted: &RefutedTargets| {
        paths(
            set,
            &d.source.subject_id(),
            &Diamond::pattern(),
            &Acceptance::default(),
            refuted,
            &BTreeSet::new(),
            10,
        )
        .unwrap()
    };

    // The only link of a leg is checked and fails: it is not evidence, so the
    // leg is unsupported, still lists the link, and the diamond is unsupported.
    let found = read(&set, &refute(&d.links[3]));
    let through_b = found
        .iter()
        .find(|path| path.legs[0].to == d.mid_b.subject_id())
        .unwrap();
    assert_eq!(through_b.legs[1].support, Support::Unsupported);
    assert_eq!(through_b.legs[1].links, vec![d.links[3].link_id()]);
    assert_eq!(diamond(&found[0], &found[1], None), Support::Unsupported);

    // A check that points at a refuting link removes the refutation: the
    // holding link of the same leg then carries it.
    let mut bad = related("lowers-to", &d.mid_b, &d.bytecode);
    bad.verdict = Verdict::Refuted;
    bad.basis = Basis::Test;
    let mut with_bad = set.clone();
    with_bad.insert(bad.clone());
    let found = read(&with_bad, &RefutedTargets::none());
    assert_eq!(
        diamond(&found[0], &found[1], None),
        Support::Refuted(bad.link_id())
    );
    let found = read(&with_bad, &refute(&bad));
    assert_eq!(found.len(), 2);
    assert_eq!(diamond(&found[0], &found[1], None), Support::Supported);
}

#[test]
fn path_follows_a_backward_step() {
    let d = Diamond::new();
    let set = d.set();
    let pattern = [backward("lowers-to"), backward("compiles-to")];
    let found = walk_default(&set, &d.bytecode, &pattern, 10);
    assert_eq!(found.len(), 2);
    for path in &found {
        assert_eq!(path.end, d.source.subject_id());
        assert_eq!(path.start(), d.bytecode.subject_id());
        assert_eq!(path.support, Support::Supported);
    }
    assert_eq!(diamond(&found[0], &found[1], None), Support::Supported);
    let first = &found[0].legs[0];
    assert_eq!(first.from, d.bytecode.subject_id());
    assert!([d.mid_a.subject_id(), d.mid_b.subject_id()].contains(&first.to));

    // Links are directed: the forward pattern from the bytecode finds nothing.
    assert!(walk_default(&set, &d.bytecode, &Diamond::pattern(), 10).is_empty());
    // A mixed pattern: down to a bytecode, back up to every intermediate.
    let mixed = walk_default(
        &set,
        &d.mid_a,
        &[forward("lowers-to"), backward("lowers-to")],
        10,
    );
    let ends: BTreeSet<Digest> = mixed.iter().map(|path| path.end).collect();
    assert_eq!(
        ends,
        [d.mid_a.subject_id(), d.mid_b.subject_id()].into(),
        "a chain may come back to where it started"
    );
}

#[test]
fn path_over_the_limit_is_an_error_not_a_cut() {
    let d = Diamond::new();
    let set = d.set();
    let run = |limit: usize| {
        paths(
            &set,
            &d.source.subject_id(),
            &Diamond::pattern(),
            &Acceptance::default(),
            &RefutedTargets::none(),
            &BTreeSet::new(),
            limit,
        )
    };
    assert_eq!(run(2).unwrap().len(), 2, "exactly the limit is allowed");
    assert_eq!(run(1), Err(ClaimsError::PathLimit { limit: 1 }));
    assert_eq!(run(0), Err(ClaimsError::PathLimit { limit: 0 }));
    assert!(
        run(1)
            .unwrap_err()
            .to_string()
            .contains("more than 1 paths")
    );
}

#[test]
fn path_with_the_empty_pattern_ends_at_the_start() {
    let d = Diamond::new();
    let found = walk_default(&d.set(), &d.source, &[], 1);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].end, d.source.subject_id());
    assert_eq!(found[0].support, Support::Supported);
    assert!(found[0].legs.is_empty());
    assert!(found[0].assumptions.is_empty());
    assert_eq!(found[0].start(), d.source.subject_id());
    // A start that no link mentions is still a path of no steps.
    let lone = content("lone/1", 9);
    assert_eq!(walk_default(&LinkSet::new(), &lone, &[], 1).len(), 1);
    assert!(walk_default(&LinkSet::new(), &lone, &[forward("compiles-to")], 1).is_empty());
}

#[test]
fn path_reads_links_and_infers_none() {
    let d = Diamond::new();
    let set = d.set();
    // Only the relation named, in the order asked: no closure over relations.
    assert!(walk_default(&set, &d.source, &[forward("lowers-to")], 10).is_empty());
    assert!(
        walk_default(
            &set,
            &d.source,
            &[forward("compiles-to"), forward("compiles-to")],
            10
        )
        .is_empty()
    );
    // A definition pins the relation as it does for the support rule.
    let pinned = |definition: u8| {
        [Step::forward(
            PredicateMatch::named("compiles-to").defined_as(digest(definition)),
        )]
    };
    assert_eq!(walk_default(&set, &d.source, &pinned(0x60), 10).len(), 2);
    assert!(walk_default(&set, &d.source, &pinned(0x61), 10).is_empty());
    assert_eq!(set.len(), 4, "reading stores nothing");
}

#[test]
fn path_leg_is_exact_only_when_both_ends_are() {
    let facet = facet();
    let from = Subject::Address(address(&facet, 1));
    let to = Subject::Address(address(&facet, 2));
    let proved = related("compiles-to", &from, &to);
    let set = link_set(&[&proved]);
    let run = |exact: BTreeSet<Digest>, accept: &Acceptance| {
        paths(
            &set,
            &from.subject_id(),
            &[forward("compiles-to")],
            accept,
            &RefutedTargets::none(),
            &exact,
            10,
        )
        .unwrap()[0]
            .support
    };
    let default = Acceptance::default();
    assert_eq!(run(BTreeSet::new(), &default), Support::Unsupported);
    assert_eq!(
        run([from.subject_id()].into(), &default),
        Support::Unsupported,
        "one exact end is not enough"
    );
    assert_eq!(
        run([to.subject_id()].into(), &default),
        Support::Unsupported
    );
    assert_eq!(
        run([from.subject_id(), to.subject_id()].into(), &default),
        Support::Supported
    );
    let lenient = Acceptance {
        exact_bases: BTreeSet::new(),
        ..Acceptance::default()
    };
    assert_eq!(run(BTreeSet::new(), &lenient), Support::Supported);
    // A content end needs no listing.
    let file = content("evm-runtime/1", 3);
    let to_file = related("compiles-to", &from, &file);
    let set = link_set(&[&to_file]);
    let supported = paths(
        &set,
        &from.subject_id(),
        &[forward("compiles-to")],
        &default,
        &RefutedTargets::none(),
        &[from.subject_id()].into(),
        10,
    )
    .unwrap();
    assert_eq!(supported[0].support, Support::Supported);
}

#[test]
fn path_and_laws_hold_on_all_pairs_and_triples() {
    let table = [
        Support::Supported,
        Support::Unsupported,
        Support::Refuted(digest(1)),
        Support::Refuted(digest(2)),
        Support::Refuted(digest(3)),
    ];
    for x in table {
        assert_eq!(x.and(x), x, "idempotent: {x:?}");
        assert_eq!(Support::Supported.and(x), x, "supported is the identity");
        assert_eq!(x.and(Support::Supported), x, "supported is the identity");
        for y in table {
            assert_eq!(x.and(y), y.and(x), "commutative: {x:?} {y:?}");
            for z in table {
                assert_eq!(
                    x.and(y).and(z),
                    x.and(y.and(z)),
                    "associative: {x:?} {y:?} {z:?}"
                );
            }
        }
    }
    // The order refuted < unsupported < supported, and the smaller id of two
    // refutations; refuted absorbs the rest.
    let (small, large) = (Support::Refuted(digest(1)), Support::Refuted(digest(3)));
    assert_eq!(small.and(large), small);
    assert_eq!(large.and(small), small);
    for x in [Support::Supported, Support::Unsupported] {
        assert_eq!(large.and(x), large);
        assert_eq!(x.and(large), large);
    }
    assert_eq!(
        Support::Unsupported.and(Support::Supported),
        Support::Unsupported
    );
    assert_eq!(
        Support::Unsupported.and(Support::Unsupported),
        Support::Unsupported
    );
}
