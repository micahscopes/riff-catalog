//! Claims schema 4: fragment subjects, a node of a graph at a facet named by
//! its node address (`reached`) or its scoped digest (`scoped`).

use std::collections::BTreeSet;

use riff_catalog_claims::*;
use riff_catalog_core::*;

fn digest(byte: u8) -> Digest {
    Digest::from_hex(&format!("{byte:02x}").repeat(32)).unwrap()
}

fn structure() -> Facet {
    Facet::structure_only(digest(0xee))
}

fn types() -> Facet {
    Facet::new(digest(0xee), [Dimension::Types]).unwrap()
}

fn two_dimensions() -> Facet {
    Facet::new(digest(0xee), [Dimension::Names, Dimension::Types]).unwrap()
}

fn witness() -> Witness {
    Witness::new(
        "lean-kernel-facts/1",
        [("program".to_string(), "add_word".to_string())],
    )
    .unwrap()
}

fn relation(name: &str) -> Predicate {
    Predicate::new(name, digest(0x60)).unwrap()
}

#[test]
fn fragment_ids_are_separated_from_address_and_content() {
    let facet = structure();
    let d = digest(7);
    let reached = Subject::reached(facet.clone(), d);
    let scoped = Subject::scoped(facet.clone(), d).unwrap();
    let content = Subject::content(ContentAlgorithm::Sha256, "x/1", d).unwrap();
    let address = Subject::Address(
        FacetAddress::new(facet.clone(), [(Dimension::Structure, d)].into()).unwrap(),
    );
    let joint = Subject::Address(FacetAddress::joint(facet, d));
    let ids: BTreeSet<Digest> = [&reached, &scoped, &content, &address, &joint]
        .into_iter()
        .map(Subject::subject_id)
        .collect();
    assert_eq!(ids.len(), 5, "the same digest names five different subjects");
}

#[test]
fn reached_and_scoped_with_the_same_facet_and_digest_differ() {
    let d = digest(7);
    assert_ne!(
        Subject::reached(structure(), d).subject_id(),
        Subject::scoped(structure(), d).unwrap().subject_id()
    );
}

#[test]
fn the_same_fragment_at_two_facets_differs() {
    let d = digest(7);
    assert_ne!(
        Subject::reached(structure(), d).subject_id(),
        Subject::reached(types(), d).subject_id()
    );
    assert_ne!(
        Subject::scoped(structure(), d).unwrap().subject_id(),
        Subject::scoped(types(), d).unwrap().subject_id()
    );
    // The policy is part of the facet.
    assert_ne!(
        Subject::reached(Facet::structure_only(digest(0xef)), d).subject_id(),
        Subject::reached(structure(), d).subject_id()
    );
    // The digest is part of the subject, and the same inputs give one id.
    assert_ne!(
        Subject::reached(structure(), digest(8)).subject_id(),
        Subject::reached(structure(), d).subject_id()
    );
    assert_eq!(
        Subject::reached(structure(), d).subject_id(),
        Subject::reached(structure(), d).subject_id()
    );
}

#[test]
fn a_scoped_fragment_needs_a_facet_of_one_dimension() {
    let d = digest(7);
    assert!(Subject::scoped(structure(), d).is_ok());
    assert_eq!(
        Subject::scoped(two_dimensions(), d),
        Err(ClaimsError::ScopedFragmentFacet { dimensions: 2 })
    );
    assert!(Subject::scoped(Facet::full(digest(0xee)), d).is_err());
    // A reached fragment is named at any facet, as a node address is.
    let reached = Subject::reached(two_dimensions(), d);
    assert_ne!(reached.subject_id(), Subject::reached(structure(), d).subject_id());

    // Reading a record applies the same rule as the constructor.
    let mut wire = serde_json::to_value(Subject::scoped(structure(), d).unwrap()).unwrap();
    wire["fragment"]["facet"] = serde_json::to_value(two_dimensions()).unwrap();
    assert!(serde_json::from_value::<Subject>(wire).is_err());
}

#[test]
fn a_fragment_is_exact_when_the_caller_says_so() {
    let d = digest(7);
    for fragment in [
        Subject::reached(structure(), d),
        Subject::scoped(structure(), d).unwrap(),
    ] {
        let none = BTreeSet::new();
        assert!(!fragment.is_exact_given(&none));
        // Another subject's id does not make it exact.
        let other = BTreeSet::from([Subject::reached(structure(), digest(8)).subject_id()]);
        assert!(!fragment.is_exact_given(&other));
        let listed = BTreeSet::from([fragment.subject_id()]);
        assert!(fragment.is_exact_given(&listed));
    }
    // A reached fragment's id does not make the scoped one exact.
    let reached = Subject::reached(structure(), d);
    let scoped = Subject::scoped(structure(), d).unwrap();
    assert!(!scoped.is_exact_given(&BTreeSet::from([reached.subject_id()])));
}

#[test]
fn fragment_records_survive_serde_and_refuse_junk() {
    fn round<T>(value: &T) -> T
    where
        T: serde::Serialize + serde::de::DeserializeOwned,
    {
        serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap()
    }
    let reached = Subject::reached(two_dimensions(), digest(3));
    let scoped = Subject::scoped(structure(), digest(4)).unwrap();
    let blob = Subject::content(ContentAlgorithm::Blake3, "residue/1", digest(5)).unwrap();

    let attestation = Attestation::new(
        reached.clone(),
        relation("equivm/spec-run-obs"),
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Test,
        witness(),
    );
    let link = Link::new(
        relation("tool/residue"),
        scoped.clone(),
        blob.clone(),
        Scope::unconditional(),
        Verdict::Holds,
        Basis::Run,
        witness(),
    );
    assert_eq!(round(&reached), reached);
    assert_eq!(round(&scoped), scoped);
    assert_eq!(round(&attestation), attestation);
    assert_eq!(round(&link), link);
    assert_eq!(round(&attestation).attestation_id(), attestation.attestation_id());
    assert_eq!(round(&link).link_id(), link.link_id());
    assert_eq!(round(&link).left.subject_id(), scoped.subject_id());

    // The wire form.
    let value = serde_json::to_value(&link).unwrap();
    assert_eq!(value["schema_version"], 4);
    assert_eq!(value["left"]["fragment"]["kind"], "scoped");
    assert_eq!(
        value["left"]["fragment"]["digest"],
        digest(4).to_hex().as_str()
    );
    assert_eq!(
        serde_json::to_value(FragmentKind::Reached).unwrap(),
        "reached"
    );

    // An unknown field is refused in the subject, and in a record holding one.
    let mut bad_subject = serde_json::to_value(&reached).unwrap();
    bad_subject["fragment"]["extra"] = 1.into();
    assert!(serde_json::from_value::<Subject>(bad_subject).is_err());
    let mut bad_link = value.clone();
    bad_link["left"]["fragment"]["extra"] = 1.into();
    assert!(serde_json::from_value::<Link>(bad_link).is_err());
    let mut bad_attestation = serde_json::to_value(&attestation).unwrap();
    bad_attestation["subject"]["fragment"]["extra"] = 1.into();
    assert!(serde_json::from_value::<Attestation>(bad_attestation).is_err());
    // An unknown kind is refused too.
    let mut bad_kind = serde_json::to_value(&reached).unwrap();
    bad_kind["fragment"]["kind"] = "residual".into();
    assert!(serde_json::from_value::<Subject>(bad_kind).is_err());
}
