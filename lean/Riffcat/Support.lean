/-
When records support a property, mirroring `crates/riff-catalog-claims/src/support.rs`
and the `Acceptance` type of `scope.rs`.

Mirrors: `Support`, `Acceptance` (with `Default` and `accepts`), `DomainKind`,
`PredicateMatch`, `RefutedTargets`, `Evidence`, `support` and `Support::and`.

Sets are lists. A member is found by an equality test that is clean on this
Lean version (digests compare by their bytes, the other element types by
`decide`), and a list with a repeated element means the same as the list
without it, as the Rust `BTreeSet`s do. Every function reads a list the way the
Rust code reads an iterator: left to right, once.

`support` is a left fold with a two-part state (some record holds and is counted,
the smallest id among the refuting records). `Riffcat.Laws.Support` proves what
follows from that shape: the fold over two lists joined is the join of the two
folds, and `Support.join` is a commutative idempotent monoid. `Support.and`, the
conjunction used to combine the legs of a chain of links, is the other operation
on `Support`; its laws are proved there too.
-/

import Riffcat.Claims

namespace Riffcat

/-- The order of Rust's `Ord for Digest`, which is derived on `[u8; 32]`:
lexicographic on the bytes. -/
def Digest.lt (a b : Digest) : Bool := bytesLt a.bytes b.bytes

/-- Rust's `Ord::min` on digests: `b` when `b < a`, else `a`. -/
def Digest.min (a b : Digest) : Digest := if Digest.lt b a then b else a

namespace Claims

/-! ## Acceptance -/

/-- Which kind of input set a record covers, without its root, generator or
count. Mirrors `DomainKind`. -/
inductive DomainKind where
  | all
  | listed
  | generated
deriving DecidableEq, Repr, Inhabited

def DomainKind.parse (s : String) : Option DomainKind :=
  match s with
  | "all" => some .all
  | "listed" => some .listed
  | "generated" => some .generated
  | _ => none

/-- Mirrors `Domain::kind`. -/
def Domain.kind : Domain → DomainKind
  | .all => .all
  | .listed _ _ => .listed
  | .generated _ _ _ => .generated

/-- What a reader is willing to rely on. Mirrors `Acceptance`; each `BTreeSet`
is a list. -/
structure Acceptance where
  /-- Assumption roots the reader takes responsibility for. -/
  assumedRoots : List Digest
  /-- The kinds of input set the reader counts. -/
  domains : List DomainKind
  /-- The bases the reader counts. -/
  bases : List Basis
  /-- The bases that count only for an exact subject. -/
  exactBases : List Basis

/-- Mirrors `impl Default for Acceptance`: no assumption roots, records about
every input only, every basis, and proofs only about exact subjects. -/
def Acceptance.default : Acceptance where
  assumedRoots := []
  domains := [.all]
  bases := [.proof, .proofWithEvaluation, .test, .run]
  exactBases := [.proof, .proofWithEvaluation]

/-- Mirrors `Acceptance::accepts`: whether a record with this scope, verdict and
basis counts as support. A basis in `exactBases` counts only when the subject
is exact. -/
def Acceptance.accepts (acc : Acceptance) (scope : Scope) (verdict : Verdict)
    (basis : Basis) (subjectExact : Bool) : Bool :=
  decide (verdict = .holds)
    && acc.bases.any (fun x => decide (x = basis))
    && (subjectExact || !(acc.exactBases.any (fun x => decide (x = basis))))
    && (match scope.assumptions with
        | none => true
        | some root => acc.assumedRoots.any (fun x => x == root))
    && acc.domains.any (fun x => decide (x = scope.domain.kind))

/-! ## The support rule -/

/-- What the records about one subject say about a property. Mirrors `Support`;
`refuted` carries the smallest id among the refuting records. -/
inductive Support where
  | supported
  | refuted (id : Digest)
  | unsupported
deriving Inhabited

/-- A predicate as a reader asks for it: a name, and optionally the digest of one
definition. Mirrors `PredicateMatch`. -/
structure PredicateMatch where
  name : String
  definition : Option Digest

/-- Mirrors `PredicateMatch::matches`. -/
def PredicateMatch.matches (m : PredicateMatch) (p : Predicate) : Bool :=
  decide (p.name = m.name)
    && (match m.definition with
        | none => true
        | some d => d == p.definition)

/-- The records that a refuting check points at, by kind and id. Mirrors
`RefutedTargets`. -/
structure RefutedTargets where
  targets : List (CheckTarget × Digest)

/-- Mirrors `RefutedTargets::none`. -/
def RefutedTargets.none : RefutedTargets := ⟨[]⟩

/-- Mirrors `RefutedTargets::from_checks`: the targets of the checks whose
verdict is `refuted`. -/
def RefutedTargets.fromChecks (checks : List Check) : RefutedTargets :=
  ⟨(checks.filter (fun c => decide (c.verdict = .refuted))).map
    (fun c => (c.targetKind, c.target))⟩

/-- Mirrors `RefutedTargets::contains`. -/
def RefutedTargets.contains (r : RefutedTargets) (kind : CheckTarget) (id : Digest) : Bool :=
  r.targets.any (fun t => decide (t.1 = kind) && t.2 == id)

/-- What the support rule reads of a record. Mirrors `Evidence`. -/
structure Evidence where
  /-- What kind of record this is, to match a check's `targetKind`. -/
  kind : CheckTarget
  /-- The record's own id, which a check points at. -/
  id : Digest
  predicate : Predicate
  scope : Scope
  verdict : Verdict
  basis : Basis
  /-- Whether the record's subject is exact. -/
  subjectExact : Bool

/-- The state of the fold in `support`: whether some counted record holds, and
the smallest id among the refuting records seen so far. -/
structure Tally where
  holds : Bool
  refuting : Option Digest

/-- The state before any record. -/
def Tally.start : Tally := ⟨false, none⟩

/-- One iteration of the loop in Rust `support`. A record whose predicate is not
wanted, or which a refuting check points at, changes nothing. -/
def Tally.step (wanted : PredicateMatch) (accept : Acceptance) (refuted : RefutedTargets)
    (t : Tally) (r : Evidence) : Tally :=
  if !(wanted.matches r.predicate) || refuted.contains r.kind r.id then t
  else
    match r.verdict with
    | .refuted =>
      { t with refuting := some (match t.refuting with
                                 | none => r.id
                                 | some first => Digest.min first r.id) }
    | .holds =>
      { t with holds := t.holds || accept.accepts r.scope r.verdict r.basis r.subjectExact }

/-- The result the Rust code reads off the state after the loop. -/
def Tally.result (t : Tally) : Support :=
  match t.refuting with
  | some id => .refuted id
  | none => if t.holds then .supported else .unsupported

/-- Mirrors `support`: the rule over `records`, which the caller has limited to
one subject. A refuting record wins over a holding one. -/
def support (records : List Evidence) (wanted : PredicateMatch) (accept : Acceptance)
    (refuted : RefutedTargets) : Support :=
  (records.foldl (Tally.step wanted accept refuted) Tally.start).result

/-- The combination of two supports, as the evidence of two lists combines: the
maximum in the order `unsupported < supported < refuted`, and of two refuted
values the one with the smaller id. `Riffcat.Laws.Support` proves that
`support (xs ++ ys) = join (support xs) (support ys)`. -/
def Support.join : Support → Support → Support
  | .refuted a, .refuted b => .refuted (Digest.min a b)
  | .refuted a, .supported => .refuted a
  | .refuted a, .unsupported => .refuted a
  | .supported, .refuted b => .refuted b
  | .supported, .supported => .supported
  | .supported, .unsupported => .supported
  | .unsupported, .refuted b => .refuted b
  | .unsupported, .supported => .supported
  | .unsupported, .unsupported => .unsupported

/-- The conjunction of two supports, as the legs of a chain combine (Rust
`Support::and`): the minimum in the order `refuted < unsupported < supported`, and
of two refuted values the one with the smaller id. One refuted part refutes the
chain, otherwise one unsupported part leaves it unsupported. This is the second
operation beside `Support.join`: evidence for one statement accumulates (the
maximum, a refutation outweighs support), the parts of one chain must all hold
(the minimum, a refutation of any part refutes the chain).
`Riffcat.Laws.Support` proves that `and` is associative, commutative and
idempotent, that `supported` is its identity and that `refuted` absorbs the
rest up to the smaller id. -/
def Support.and : Support → Support → Support
  | .refuted a, .refuted b => .refuted (Digest.min a b)
  | .refuted a, .supported => .refuted a
  | .refuted a, .unsupported => .refuted a
  | .supported, .refuted b => .refuted b
  | .supported, .supported => .supported
  | .supported, .unsupported => .unsupported
  | .unsupported, .refuted b => .refuted b
  | .unsupported, .supported => .unsupported
  | .unsupported, .unsupported => .unsupported

/-- A rendering for reports: `supported`, `unsupported`, or `refuted <hex>`. -/
def Support.render : Support → String
  | .supported => "supported"
  | .unsupported => "unsupported"
  | .refuted id => strCat ["refuted ", id.toHex]

end Claims
end Riffcat
