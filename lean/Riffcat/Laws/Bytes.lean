/-
The byte order of `bytesLt` is a strict total order (no Mathlib).

  - `bytesLt` equals the lexicographic order `lexLt` on the byte lists
    (`bytesLt_eq_lexLt`), and `lexLt` is asymmetric, transitive and trichotomous
    (`lexLt_asymm`, `lexLt_trans`, `lexLt_trichotomy`);
  - `digest_ext`: two digests with the same bytes are equal.

Nothing here is stated for only 32-byte digests: the order is total on all byte
arrays, so no length assumption is needed. The support laws
(`Riffcat.Laws.Support`) and the colour-order law (`Riffcat.Laws`) both use it.
-/

import Riffcat.Schema

namespace Riffcat
namespace Laws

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

theorem digest_ext {a b : Digest} (h : a.bytes.data.toList = b.bytes.data.toList) : a = b := by
  cases a with
  | mk x =>
    cases b with
    | mk y =>
      have : x = y := ByteArray.ext (Array.toList_inj.1 h)
      subst this
      rfl

end Laws
end Riffcat
