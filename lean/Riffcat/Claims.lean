/-
The ids of the claims records, mirroring `crates/riff-catalog-claims`.

Mirrors: `Subject::subject_id`, `Link::link_id`, `Attestation::attestation_id`,
`Check::check_id`, `Claim::claim_id`, and the shared pieces they are built from
(`Predicate`, `Scope`, `Witness`).

Only the identity of a record is ported: the fields the id covers, and the
byte layout that turns them into a digest. Display-only fields (`note`, the
display strings stored with a record in a corpus) are left out on purpose; the
Rust id excludes them too. Every id goes through `digestMeta`, so the header
(magic, core schema version, record tag) is the one the Rust `MetaRecord`
writes. Nothing here is a theorem: the layouts are checked byte for byte
against `golden/claims-vectors.json`, which the Rust test
`crates/riff-catalog-claims/tests/lean_vectors.rs` writes.
-/

import Riffcat.Schema
import Riffcat.Policy
import Riffcat.Encode
import Riffcat.Reference

namespace Riffcat
namespace Claims

open Encode

/-- Version of the claims records. Must equal the Rust `CLAIMS_SCHEMA_VERSION`. -/
def CLAIMS_SCHEMA_VERSION : UInt32 := 4

/-- The value of one lowercase hex digit, given as a byte. -/
private def hexVal (n : Nat) : Option Nat :=
  if 48 ≤ n && n ≤ 57 then some (n - 48)
  else if 97 ≤ n && n ≤ 102 then some (n - 97 + 10)
  else none

/-- Read 64 lowercase hex digits as a digest, as the Rust `Digest::from_hex`
does (uppercase and any other length are refused). The text is read as UTF-8
bytes; a text of 64 characters that is not all ASCII is refused as not hex. -/
def digestOfHex (hex : String) : Except String Digest :=
  let raw := hex.toUTF8
  let count := (utf8Chars raw).length
  if count != 64 then .error (strCat ["a digest has 64 hex digits, got ", toString count])
  else
    let out : Option ByteArray :=
      if raw.size != 64 then none
      else
        (List.range 32).foldl (fun acc i =>
          match acc with
          | none => none
          | some out =>
            match hexVal raw[2 * i]!.toNat with
            | none => none
            | some hi =>
              match hexVal raw[2 * i + 1]!.toNat with
              | none => none
              | some lo => some (out.push (UInt8.ofNat (hi * 16 + lo))))
          (some ByteArray.empty)
    match out with
    | some bytes => .ok ⟨bytes⟩
    | none => .error (strCat ["not lowercase hex: ", hex])

/-! ## Subjects -/

/-- The hash function a content subject's digest was computed with. -/
inductive ContentAlgorithm where
  | sha256
  | blake3
deriving DecidableEq, Repr, Inhabited

def ContentAlgorithm.asStr : ContentAlgorithm → String
  | .sha256 => "sha256"
  | .blake3 => "blake3"

def ContentAlgorithm.parse (s : String) : Option ContentAlgorithm :=
  match s with
  | "sha256" => some .sha256
  | "blake3" => some .blake3
  | _ => none

/-- Which digest names a fragment subject: a node address (`reached`) or a
scoped digest (`scoped`, at a facet of exactly one dimension). -/
inductive FragmentKind where
  | reached
  | scoped
deriving DecidableEq, Repr, Inhabited

def FragmentKind.asStr : FragmentKind → String
  | .reached => "reached"
  | .scoped => "scoped"

def FragmentKind.parse (s : String) : Option FragmentKind :=
  match s with
  | "reached" => some .reached
  | "scoped" => some .scoped
  | _ => none

/-- What a record is about: a graph address at a facet, the exact bytes of
a file (algorithm, media name, digest), or a fragment: a node of a graph at a
facet, named by a digest of the given kind. -/
inductive Subject where
  | address (a : FacetAddress)
  | content (algorithm : ContentAlgorithm) (media : String) (digest : Digest)
  | fragment (facet : Facet) (kind : FragmentKind) (digest : Digest)
deriving Inhabited

/-- `meta("riffcat.subject.address", facet_id, address_digest)`,
`meta("riffcat.subject.content", algorithm, media, digest)` and
`meta("riffcat.subject.fragment", facet_id, kind, digest)`. The three tags keep
an address, a content digest and a fragment digest apart even when their 32
bytes coincide. -/
def Subject.subjectId : Subject → Digest
  | .address a =>
    digestMeta "riffcat.subject.address" fun b =>
      pushDigest (pushDigest b a.facet.facetId) a.addressDigest
  | .content algorithm media digest =>
    digestMeta "riffcat.subject.content" fun b =>
      pushDigest (pushStr (pushStr b algorithm.asStr) media) digest
  | .fragment facet kind digest =>
    digestMeta "riffcat.subject.fragment" fun b =>
      pushDigest (pushStr (pushDigest b facet.facetId) kind.asStr) digest

/-! ## Predicates, scopes, bases, verdicts, witnesses -/

/-- A named relation or property and the digest of its definition. -/
structure Predicate where
  name : String
  definition : Digest
deriving Inhabited

/-- `str(name) digest(definition)` -/
def pushPredicate (b : Builder) (p : Predicate) : Builder :=
  pushDigest (pushStr b p.name) p.definition

/-- The inputs a record covers. -/
inductive Domain where
  | all
  | listed (root : Digest) (count : UInt64)
  | generated (generator : Digest) (seed : UInt64) (count : UInt64)
deriving Inhabited

/-- Assumptions and inputs: the conditions under which a record holds. -/
structure Scope where
  assumptions : Option Digest
  domain : Domain
deriving Inhabited

/-- `str("scope")`, then `str("assumptions") digest(root)` or
`str("unconditional")`, then `str("all")`, `str("listed") digest u64`, or
`str("generated") digest u64 u64`. -/
def pushScope (b : Builder) (s : Scope) : Builder :=
  let b := pushStr b "scope"
  let b := match s.assumptions with
    | some root => pushDigest (pushStr b "assumptions") root
    | none => pushStr b "unconditional"
  match s.domain with
  | .all => pushStr b "all"
  | .listed root count => pushU64 (pushDigest (pushStr b "listed") root) count
  | .generated generator seed count =>
    pushU64 (pushU64 (pushDigest (pushStr b "generated") generator) seed) count

/-- How a record was established. -/
inductive Basis where
  | proof
  | proofWithEvaluation
  | test
  | run
deriving DecidableEq, Repr, Inhabited

def Basis.asStr : Basis → String
  | .proof => "proof"
  | .proofWithEvaluation => "proof_with_evaluation"
  | .test => "test"
  | .run => "run"

def Basis.parse (s : String) : Option Basis :=
  match s with
  | "proof" => some .proof
  | "proof_with_evaluation" => some .proofWithEvaluation
  | "test" => some .test
  | "run" => some .run
  | _ => none

/-- Whether the evidence supports the statement or contradicts it. -/
inductive Verdict where
  | holds
  | refuted
deriving DecidableEq, Repr, Inhabited

def Verdict.asStr : Verdict → String
  | .holds => "holds"
  | .refuted => "refuted"

def Verdict.parse (s : String) : Option Verdict :=
  match s with
  | "holds" => some .holds
  | "refuted" => some .refuted
  | _ => none

/-- Who or what backs a record. The payload is ordered; the order is part of
the identity. -/
structure Witness where
  kind : String
  payload : List (String × String)
deriving Inhabited

/-- `str(kind) u32(len)` then `str(key) str(value)` for each pair, in order. -/
def pushWitness (b : Builder) (w : Witness) : Builder :=
  let b := pushU32 (pushStr b w.kind) (UInt32.ofNat w.payload.length)
  w.payload.foldl (fun b (key, value) => pushStr (pushStr b key) value) b

/-! ## Records -/

/-- `left` is related to `right` by `relation`, within `scope`, on `basis`. -/
structure Link where
  version : UInt32
  relation : Predicate
  left : Subject
  right : Subject
  scope : Scope
  verdict : Verdict
  basis : Basis
  witness : Witness
deriving Inhabited

/-- `meta("riffcat.link") u32(version) predicate(relation) digest(left id)
digest(right id) scope verdict basis witness` -/
def Link.linkId (l : Link) : Digest :=
  digestMeta "riffcat.link" fun b =>
    let b := pushU32 b l.version
    let b := pushPredicate b l.relation
    let b := pushDigest b l.left.subjectId
    let b := pushDigest b l.right.subjectId
    let b := pushScope b l.scope
    let b := pushStr (pushStr b l.verdict.asStr) l.basis.asStr
    pushWitness b l.witness

/-- A unary link: one subject has a property, within a scope, on a basis. -/
structure Attestation where
  version : UInt32
  subject : Subject
  property : Predicate
  scope : Scope
  verdict : Verdict
  basis : Basis
  witness : Witness
deriving Inhabited

/-- `meta("riffcat.attestation") u32(version) digest(subject id)
predicate(property) scope verdict basis witness` -/
def Attestation.attestationId (a : Attestation) : Digest :=
  digestMeta "riffcat.attestation" fun b =>
    let b := pushU32 b a.version
    let b := pushDigest b a.subject.subjectId
    let b := pushPredicate b a.property
    let b := pushScope b a.scope
    let b := pushStr (pushStr b a.verdict.asStr) a.basis.asStr
    pushWitness b a.witness

/-- The kind of record a check points at. -/
inductive CheckTarget where
  | claim
  | attestation
  | link
deriving DecidableEq, Repr, Inhabited

def CheckTarget.asStr : CheckTarget → String
  | .claim => "claim"
  | .attestation => "attestation"
  | .link => "link"

def CheckTarget.parse (s : String) : Option CheckTarget :=
  match s with
  | "claim" => some .claim
  | "attestation" => some .attestation
  | "link" => some .link
  | _ => none

/-- A later check of an earlier record, by its id. -/
structure Check where
  version : UInt32
  targetKind : CheckTarget
  target : Digest
  checker : String
  verdict : Verdict
  witness : Witness
deriving Inhabited

/-- `meta("riffcat.check") u32(version) str(target kind) digest(target)
str(checker) verdict witness` -/
def Check.checkId (c : Check) : Digest :=
  digestMeta "riffcat.check" fun b =>
    let b := pushU32 b c.version
    let b := pushStr b c.targetKind.asStr
    let b := pushDigest b c.target
    let b := pushStr (pushStr b c.checker) c.verdict.asStr
    pushWitness b c.witness

/-- An equivalence of two addresses at one facet. Only the relation
`equivalent` exists, so it is not a field. -/
structure Claim where
  version : UInt32
  facet : Facet
  left : FacetAddress
  right : FacetAddress
  witness : Witness
  assumptions : Option Digest
deriving Inhabited

/-- `meta("riffcat.claim") u32(version) str("equivalent") digest(facet id)
digest(left address) digest(right address) witness`, then
`str("assumptions") digest(root)` only when the claim is conditional. -/
def Claim.claimId (c : Claim) : Digest :=
  digestMeta "riffcat.claim" fun b =>
    let b := pushU32 b c.version
    let b := pushStr b "equivalent"
    let b := pushDigest b c.facet.facetId
    let b := pushDigest b c.left.addressDigest
    let b := pushDigest b c.right.addressDigest
    let b := pushWitness b c.witness
    match c.assumptions with
    | some root => pushDigest (pushStr b "assumptions") root
    | none => b

end Claims
end Riffcat
