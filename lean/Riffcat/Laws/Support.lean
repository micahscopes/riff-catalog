/-
The join law of the support rule (no Mathlib).

`Riffcat.Claims.support` is a left fold over a list of evidence records. Two facts
follow from its shape, and both are proved here for the concrete `support`, not
for a model of it:

  - `support_append`:  `support (xs ++ ys) w a r = Support.join (support xs w a r) (support ys w a r)`
    for every predicate match `w`, acceptance `a` and refuted targets `r`. Evidence
    can be split between two readers, or two batches, and the results joined
    afterwards.
  - `Support.join_assoc`, `join_comm`, `join_idem`, `join_unsupported_left` and
    `join_unsupported_right`: `join` is the maximum in the order
    `unsupported < supported < refuted`, and of two refuted values the one with the
    smaller id. It is associative, commutative and idempotent, with `unsupported`
    as identity. This is what makes the order of the records, and the way a list
    is cut into batches, irrelevant to the answer.
  - `Support.and_assoc`, `and_comm`, `and_idem`, `and_supported_left`,
    `and_supported_right` and the `and_refuted_*` theorems: the conjunction used to
    combine the legs of a chain of links (Rust `Support::and`) is the minimum in the
    order `refuted < unsupported < supported`, and of two refuted values the one with
    the smaller id. It is associative, commutative and idempotent, with `supported`
    as identity, and a refuted part absorbs the other up to the smaller id.

Both rest on one fact about ids: `Digest.min` (Rust `Ord::min` on `Digest`) is
associative, commutative and idempotent. That needs the byte order to be a strict
total order, which is proved in `Riffcat.Laws.Bytes` for `bytesLt` on all byte arrays
(`bytesLt_eq_lexLt`, `lexLt_asymm`, `lexLt_trans`, `lexLt_trichotomy`). Here:

  - `omin_assoc`, `omin_comm`, `omin_idem` state the three laws for `if lt b a then
    b else a` over an abstract `lt` that is asymmetric, transitive and trichotomous;
    `Digest.min_assoc`, `Digest.min_comm` and `Digest.min_idem` instantiate them.

Nothing here is stated for only 32-byte digests: the order is total on all byte
arrays, so no length assumption is needed.
-/

import Riffcat.Support
import Riffcat.Laws.Bytes

namespace Riffcat
namespace Laws

open Claims

/-! ## `Digest.min` -/

theorem Digest.lt_asymm {a b : Digest} (h : Digest.lt a b = true) : Digest.lt b a = false := by
  simp only [Digest.lt, bytesLt_eq_lexLt] at h ⊢
  exact lexLt_asymm _ _ h

theorem Digest.lt_trans {a b c : Digest} (h1 : Digest.lt a b = true) (h2 : Digest.lt b c = true) :
    Digest.lt a c = true := by
  simp only [Digest.lt, bytesLt_eq_lexLt] at h1 h2 ⊢
  exact lexLt_trans _ _ _ h1 h2

theorem Digest.lt_trichotomy (a b : Digest) :
    Digest.lt a b = true ∨ Digest.lt b a = true ∨ a = b := by
  simp only [Digest.lt, bytesLt_eq_lexLt]
  rcases lexLt_trichotomy a.bytes.data.toList b.bytes.data.toList with h | h | h
  · exact Or.inl h
  · exact Or.inr (Or.inl h)
  · exact Or.inr (Or.inr (digest_ext h))

/-- The minimum of two elements under a strict order `lt`: `b` when `b < a`,
else `a`. This is the shape of Rust's `Ord::min`. -/
def omin {α : Type} (lt : α → α → Bool) (a b : α) : α := if lt b a then b else a

section
variable {α : Type} (lt : α → α → Bool)
  (asymm : ∀ a b, lt a b = true → lt b a = false)
  (trans : ∀ a b c, lt a b = true → lt b c = true → lt a c = true)
  (trich : ∀ a b, lt a b = true ∨ lt b a = true ∨ a = b)

include asymm in
theorem omin_idem (a : α) : omin lt a a = a := by
  unfold omin
  cases h : lt a a
  · simp
  · have := asymm a a h
    simp [h] at this

include asymm trich in
theorem omin_comm (a b : α) : omin lt a b = omin lt b a := by
  unfold omin
  cases h1 : lt b a
  · cases h2 : lt a b
    · rcases trich a b with h | h | h
      · simp [h] at h2
      · simp [h] at h1
      · simp [h]
    · simp
  · have := asymm b a h1
    simp [this]

include trans trich in
theorem omin_assoc (a b c : α) : omin lt (omin lt a b) c = omin lt a (omin lt b c) := by
  unfold omin
  cases h1 : lt b a <;> cases h2 : lt c b
  · -- `b` is not below `a`, `c` is not below `b`: `c` is not below `a` either
    have h3 : lt c a = false := by
      cases h : lt c a
      · rfl
      · exfalso
        rcases trich b c with hbc | hcb | hbc
        · have := trans b c a hbc h
          simp [h1] at this
        · simp [h2] at hcb
        · subst hbc
          simp [h1] at h
    simp [h1, h3]
  · simp
  · simp [h1, h2]
  · have h3 := trans c b a h2 h1
    simp [h2, h3]

end

theorem Digest.min_idem (a : Digest) : Digest.min a a = a :=
  omin_idem Digest.lt (fun _ _ h => Digest.lt_asymm h) a

theorem Digest.min_comm (a b : Digest) : Digest.min a b = Digest.min b a :=
  omin_comm Digest.lt (fun _ _ h => Digest.lt_asymm h) Digest.lt_trichotomy a b

theorem Digest.min_assoc (a b c : Digest) :
    Digest.min (Digest.min a b) c = Digest.min a (Digest.min b c) :=
  omin_assoc Digest.lt (fun _ _ _ h1 h2 => Digest.lt_trans h1 h2) Digest.lt_trichotomy a b c

end Laws

/-! ## The join law -/

namespace Claims

open Riffcat.Laws

theorem Support.join_assoc (x y z : Support) :
    Support.join (Support.join x y) z = Support.join x (Support.join y z) := by
  cases x <;> cases y <;> cases z <;> simp [Support.join, Laws.Digest.min_assoc]

theorem Support.join_comm (x y : Support) : Support.join x y = Support.join y x := by
  cases x <;> cases y <;> first
    | rfl
    | exact congrArg Support.refuted (Laws.Digest.min_comm _ _)

theorem Support.join_idem (x : Support) : Support.join x x = x := by
  cases x <;> simp [Support.join, Laws.Digest.min_idem]

theorem Support.join_unsupported_left (x : Support) : Support.join .unsupported x = x := by
  cases x <;> rfl

theorem Support.join_unsupported_right (x : Support) : Support.join x .unsupported = x := by
  cases x <;> rfl

/-! ### The conjunction

`Support.and` combines the legs of a chain: the minimum in the order
`refuted < unsupported < supported`, and of two refuted values the one with the
smaller id. It is the second operation on `Support`, beside `join`. -/

theorem Support.and_assoc (x y z : Support) :
    Support.and (Support.and x y) z = Support.and x (Support.and y z) := by
  cases x <;> cases y <;> cases z <;> simp [Support.and, Laws.Digest.min_assoc]

theorem Support.and_comm (x y : Support) : Support.and x y = Support.and y x := by
  cases x <;> cases y <;> first
    | rfl
    | exact congrArg Support.refuted (Laws.Digest.min_comm _ _)

theorem Support.and_idem (x : Support) : Support.and x x = x := by
  cases x <;> simp [Support.and, Laws.Digest.min_idem]

/-- `supported` is the identity of `and`. -/
theorem Support.and_supported_left (x : Support) : Support.and .supported x = x := by
  cases x <;> rfl

theorem Support.and_supported_right (x : Support) : Support.and x .supported = x := by
  cases x <;> rfl

/-- `refuted` absorbs the other part, up to the smaller id: two refutations keep
the smaller id, and a part that is not refuted changes nothing. -/
theorem Support.and_refuted_refuted (a b : Digest) :
    Support.and (.refuted a) (.refuted b) = .refuted (Digest.min a b) := rfl

theorem Support.and_refuted_supported (a : Digest) :
    Support.and (.refuted a) .supported = .refuted a := rfl

theorem Support.and_refuted_unsupported (a : Digest) :
    Support.and (.refuted a) .unsupported = .refuted a := rfl

theorem Support.and_supported_refuted (b : Digest) :
    Support.and .supported (.refuted b) = .refuted b := rfl

theorem Support.and_unsupported_refuted (b : Digest) :
    Support.and .unsupported (.refuted b) = .refuted b := rfl

/-- A chain with a refuted part is refuted, whatever the other part is. -/
theorem Support.and_refuted_left (a : Digest) (x : Support) :
    ∃ c, Support.and (.refuted a) x = .refuted c := by
  cases x with
  | supported => exact ⟨a, rfl⟩
  | unsupported => exact ⟨a, rfl⟩
  | refuted b => exact ⟨Digest.min a b, rfl⟩

theorem Support.and_refuted_right (x : Support) (b : Digest) :
    ∃ c, Support.and x (.refuted b) = .refuted c := by
  cases x with
  | supported => exact ⟨b, rfl⟩
  | unsupported => exact ⟨b, rfl⟩
  | refuted a => exact ⟨Digest.min a b, rfl⟩

/-- Without a refutation, one unsupported part leaves the chain unsupported. -/
theorem Support.and_unsupported_supported :
    Support.and .unsupported .supported = .unsupported := rfl

theorem Support.and_supported_unsupported :
    Support.and .supported .unsupported = .unsupported := rfl

/-- The smaller of two optional ids, with `none` the identity: the refuting id
the fold keeps, combined across two lists. -/
def optMin : Option Digest → Option Digest → Option Digest
  | none, y => y
  | some a, none => some a
  | some a, some b => some (Digest.min a b)

/-- The state a fold over a longer list reaches from the states of its parts. -/
def Tally.combine (s t : Tally) : Tally := ⟨s.holds || t.holds, optMin s.refuting t.refuting⟩

theorem optMin_none_right (x : Option Digest) : optMin x none = x := by
  cases x <;> rfl

theorem optMin_assoc (x y z : Option Digest) :
    optMin (optMin x y) z = optMin x (optMin y z) := by
  cases x <;> cases y <;> cases z <;> simp [optMin, Laws.Digest.min_assoc]

theorem Tally.combine_assoc (s t u : Tally) :
    Tally.combine (Tally.combine s t) u = Tally.combine s (Tally.combine t u) := by
  cases s; cases t; cases u
  simp [Tally.combine, optMin_assoc, Bool.or_assoc]

theorem Tally.combine_start_right (s : Tally) : Tally.combine s Tally.start = s := by
  cases s
  simp [Tally.combine, Tally.start, optMin_none_right]

/-- One record moves a state exactly as it would move the empty state, combined
with the state it started from. -/
theorem Tally.step_eq (w : PredicateMatch) (a : Acceptance) (r : RefutedTargets)
    (t : Tally) (e : Evidence) :
    Tally.step w a r t e = Tally.combine t (Tally.step w a r Tally.start e) := by
  unfold Tally.step
  split
  · exact (Tally.combine_start_right t).symm
  · split
    · cases t with
      | mk h f =>
        cases f <;> simp [Tally.combine, Tally.start, optMin]
    · cases t with
      | mk h f =>
        simp [Tally.combine, Tally.start, optMin_none_right]

theorem Tally.foldl_eq (w : PredicateMatch) (a : Acceptance) (r : RefutedTargets)
    (l : List Evidence) :
    ∀ t : Tally, l.foldl (Tally.step w a r) t
      = Tally.combine t (l.foldl (Tally.step w a r) Tally.start) := by
  induction l with
  | nil => intro t; exact (Tally.combine_start_right t).symm
  | cons e l ih =>
    intro t
    simp only [List.foldl]
    rw [ih (Tally.step w a r t e), Tally.step_eq w a r t e, Tally.combine_assoc,
      ← ih (Tally.step w a r Tally.start e)]

theorem Tally.result_combine (s t : Tally) :
    (Tally.combine s t).result = Support.join s.result t.result := by
  cases s with
  | mk hs rs =>
    cases t with
    | mk ht rt =>
      cases rs <;> cases rt <;> cases hs <;> cases ht <;>
        simp [Tally.combine, Tally.result, optMin, Support.join]

/-- No evidence supports nothing. -/
theorem support_nil (w : PredicateMatch) (a : Acceptance) (r : RefutedTargets) :
    support [] w a r = .unsupported := rfl

/-- THE JOIN LAW: the support of two lists of evidence put together is the join
of their supports, for every predicate match, acceptance and set of refuted
targets. -/
theorem support_append (xs ys : List Evidence) (w : PredicateMatch) (a : Acceptance)
    (r : RefutedTargets) :
    support (xs ++ ys) w a r = Support.join (support xs w a r) (support ys w a r) := by
  unfold support
  rw [List.foldl_append, Tally.foldl_eq w a r ys]
  exact Tally.result_combine _ _

end Claims
end Riffcat
