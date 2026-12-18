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
total order, which is proved here for `bytesLt` on all byte arrays:

  - `bytesLt` equals the lexicographic order `lexLt` on the byte lists
    (`bytesLt_eq_lexLt`), and `lexLt` is asymmetric, transitive and trichotomous
    (`lexLt_asymm`, `lexLt_trans`, `lexLt_trichotomy`);
  - `omin_assoc`, `omin_comm`, `omin_idem` state the three laws for `if lt b a then
    b else a` over an abstract `lt` that is asymmetric, transitive and trichotomous;
    `Digest.min_assoc`, `Digest.min_comm` and `Digest.min_idem` instantiate them.

Nothing here is stated for only 32-byte digests: the order is total on all byte
arrays, so no length assumption is needed.
-/

import Riffcat.Support

namespace Riffcat
namespace Laws

open Claims

/-! ## The byte order is a strict total order -/

/-- Lexicographic order on lists of bytes: the first differing byte decides, and
a proper prefix is smaller. -/
def lexLt : List UInt8 → List UInt8 → Bool
  | [], [] => false
  | [], _ :: _ => true
  | _ :: _, [] => false
  | x :: xs, y :: ys => if x < y then true else if y < x then false else lexLt xs ys

theorem u8_asymm {x y : UInt8} (h : x < y) : ¬ y < x := by
  rw [UInt8.lt_iff_toNat_lt] at h ⊢
  omega

theorem u8_trans {x y z : UInt8} (h1 : x < y) (h2 : y < z) : x < z := by
  rw [UInt8.lt_iff_toNat_lt] at h1 h2 ⊢
  omega

theorem u8_eq_of_not_lt {x y : UInt8} (h1 : ¬ x < y) (h2 : ¬ y < x) : x = y := by
  rw [UInt8.lt_iff_toNat_lt] at h1 h2
  exact UInt8.toNat_inj.1 (by omega)

theorem lexLt_asymm : ∀ (a b : List UInt8), lexLt a b = true → lexLt b a = false
  | [], [], h => by simp [lexLt] at h
  | [], _ :: _, _ => by simp [lexLt]
  | _ :: _, [], h => by simp [lexLt] at h
  | x :: xs, y :: ys, h => by
    simp only [lexLt] at h ⊢
    by_cases hxy : x < y
    · simp [hxy, u8_asymm hxy]
    · by_cases hyx : y < x
      · simp [hxy, hyx] at h
      · simp only [hxy, hyx, ite_false] at h ⊢
        exact lexLt_asymm xs ys h

theorem lexLt_trans : ∀ (a b c : List UInt8),
    lexLt a b = true → lexLt b c = true → lexLt a c = true
  | [], [], _, h, _ => by simp [lexLt] at h
  | [], _ :: _, [], _, h => by simp [lexLt] at h
  | [], _ :: _, _ :: _, _, _ => by simp [lexLt]
  | _ :: _, [], _, h, _ => by simp [lexLt] at h
  | _ :: _, _ :: _, [], _, h => by simp [lexLt] at h
  | x :: xs, y :: ys, z :: zs, h1, h2 => by
    simp only [lexLt] at h1 h2 ⊢
    by_cases hxy : x < y
    · by_cases hyz : y < z
      · simp [u8_trans hxy hyz]
      · by_cases hzy : z < y
        · simp [hyz, hzy] at h2
        · have := u8_eq_of_not_lt hyz hzy
          subst this
          simp [hxy]
    · by_cases hyx : y < x
      · simp [hxy, hyx] at h1
      · have hxy' := u8_eq_of_not_lt hxy hyx
        subst hxy'
        by_cases hyz : x < z
        · simp [hyz]
        · by_cases hzy : z < x
          · simp [hyz, hzy] at h2
          · simp only [hxy, hyz, hzy, ite_false] at h1 h2 ⊢
            exact lexLt_trans xs ys zs h1 h2

theorem lexLt_trichotomy : ∀ (a b : List UInt8), lexLt a b = true ∨ lexLt b a = true ∨ a = b
  | [], [] => Or.inr (Or.inr rfl)
  | [], _ :: _ => Or.inl (by simp [lexLt])
  | _ :: _, [] => Or.inr (Or.inl (by simp [lexLt]))
  | x :: xs, y :: ys => by
    by_cases hxy : x < y
    · exact Or.inl (by simp [lexLt, hxy])
    · by_cases hyx : y < x
      · exact Or.inr (Or.inl (by simp [lexLt, hyx]))
      · have hxy' := u8_eq_of_not_lt hxy hyx
        subst hxy'
        rcases lexLt_trichotomy xs ys with h | h | h
        · exact Or.inl (by simp [lexLt, hxy, h])
        · exact Or.inr (Or.inl (by simp [lexLt, hxy, h]))
        · subst h
          exact Or.inr (Or.inr rfl)

/-! ## `bytesLt` is `lexLt` -/

theorem get!_eq (a : ByteArray) (i : Nat) (h : i < a.data.toList.length) :
    a.get! i = a.data.toList[i] := by
  simp only [ByteArray.get!, Array.getElem!_toList.symm]
  simp [List.getElem!_eq_getElem?_getD, List.getElem?_eq_getElem h]

theorem bytesLt_go_eq (a b : ByteArray) : ∀ (fuel i : Nat), fuel + i = min a.size b.size →
    bytesLt.go a b fuel i = lexLt (a.data.toList.drop i) (b.data.toList.drop i) := by
  intro fuel
  induction fuel with
  | zero =>
    intro i hi
    have ha : a.data.toList.length = a.size := by simp
    have hb : b.data.toList.length = b.size := by simp
    simp only [bytesLt.go]
    rcases Nat.lt_trichotomy a.size b.size with h | h | h
    · have hi' : i = a.size := by omega
      have h1 : a.data.toList.drop i = [] := List.drop_eq_nil_of_le (by omega)
      rw [List.drop_eq_getElem_cons (by omega : i < b.data.toList.length), h1]
      simp [lexLt, h]
    · have hi' : i = a.size := by omega
      rw [List.drop_eq_nil_of_le (by omega : a.data.toList.length ≤ i),
        List.drop_eq_nil_of_le (by omega : b.data.toList.length ≤ i)]
      simp [lexLt, h]
    · have hi' : i = b.size := by omega
      have h1 : b.data.toList.drop i = [] := List.drop_eq_nil_of_le (by omega)
      rw [List.drop_eq_getElem_cons (by omega : i < a.data.toList.length), h1]
      have : ¬ a.size < b.size := by omega
      simp [lexLt, this]
  | succ fuel ih =>
    intro i hi
    have ha : a.data.toList.length = a.size := by simp
    have hb : b.data.toList.length = b.size := by simp
    have hia : i < a.data.toList.length := by omega
    have hib : i < b.data.toList.length := by omega
    rw [List.drop_eq_getElem_cons hia, List.drop_eq_getElem_cons hib]
    have e : bytesLt.go a b (fuel + 1) i =
        (if a.get! i < b.get! i then true
         else if b.get! i < a.get! i then false
         else bytesLt.go a b fuel (i + 1)) := rfl
    rw [e, get!_eq a i hia, get!_eq b i hib, ih (i + 1) (by omega)]
    rfl

theorem bytesLt_eq_lexLt (a b : ByteArray) :
    bytesLt a b = lexLt a.data.toList b.data.toList := by
  have := bytesLt_go_eq a b (min a.size b.size) 0 (by omega)
  simpa [bytesLt] using this

/-! ## `Digest.min` -/

theorem digest_ext {a b : Digest} (h : a.bytes.data.toList = b.bytes.data.toList) : a = b := by
  cases a with
  | mk x =>
    cases b with
    | mk y =>
      have : x = y := ByteArray.ext (Array.toList_inj.1 h)
      subst this
      rfl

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
