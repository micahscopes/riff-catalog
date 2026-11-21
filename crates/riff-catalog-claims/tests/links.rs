//! Claims schema 3: directed links, content subjects, scope, basis and verdict,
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

/// L2: a link never merges two classes, whatever its relation is called.
#[test]
fn links_never_merge() {
    let facet = facet();
    let a = address(&facet, 1);
    let b = address(&facet, 2);
    let claims = ClaimSet::new();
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

    let mut closure = claims.closure_for_facet(&facet);
    assert!(!closure.same_class(&a.address_digest(), &b.address_digest()));
    assert_eq!(closure.class_members(&a.address_digest()).len(), 1);

    // The link is still there to navigate, in one direction only.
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
        listed_domains: true,
        ..Acceptance::default()
    };

    let all = set_of(&[&conditional, &listed_only, &refuted, &generated]);
    assert!(!all.permits(property, &id, &default));
    assert!(all.subjects_with(property, &default).is_empty());

    // The root alone admits the conditional record, and nothing else.
    assert!(all.permits(property, &id, &with_root));
    assert!(set_of(&[&conditional]).permits(property, &id, &with_root));
    assert!(!set_of(&[&conditional]).permits(property, &id, &default));
    for other in [&listed_only, &refuted, &generated] {
        assert!(!set_of(&[other]).permits(property, &id, &with_root));
    }

    // Accepting listed domains admits the listed record.
    assert!(all.permits(property, &id, &with_listed));
    assert!(set_of(&[&listed_only]).permits(property, &id, &with_listed));
    assert!(!set_of(&[&listed_only]).permits(property, &id, &default));
    assert!(!set_of(&[&conditional]).permits(property, &id, &with_listed));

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
    assert!(!one.permits(property, &id, &with_root));
    assert!(!one.permits(property, &id, &with_listed));
    let everything = Acceptance {
        assumed_roots: [root].into(),
        listed_domains: true,
        ..Acceptance::default()
    };
    assert!(one.permits(property, &id, &everything));

    // A refuted record never permits, whatever the reader accepts.
    let refuted_only = set_of(&[&refuted]);
    assert!(!refuted_only.permits(property, &id, &everything));
    assert!(!refuted_only.permits(property, &id, &default));
    assert!(refuted_only.subjects_with(property, &everything).is_empty());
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
    assert!(!set.permits(property, &id, &only(Basis::Proof)));
    assert!(set.permits(property, &id, &only(Basis::Test)));
    assert!(set.permits(property, &id, &Acceptance::default()));
    assert!(
        !set.permits(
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
    assert_eq!(value["schema_version"], 3);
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

    // A name or algorithm outside the vocabulary is refused too.
    let mut bad_algorithm = serde_json::to_value(&b).unwrap();
    bad_algorithm["content"]["algorithm"] = "md5".into();
    assert!(serde_json::from_value::<Subject>(bad_algorithm).is_err());
}
