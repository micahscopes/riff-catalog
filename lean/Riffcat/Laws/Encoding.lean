/-
The byte-level facts behind Law 6 (the header is read back in one way).

`pushLe` writes the low `w` bytes of a number, least significant first. `pushStr`
writes the byte length of a string reduced modulo 2^64, then the bytes. This file
proves, on the byte lists (`ByteArray.data.toList`):

  - `pushLe_toList`, `pushLenBytes_toList`: what the pushers append, as lists;
  - `leBytes_inj`: a number below `256 ^ w` is determined by its `w` low bytes;
  - `lenBytes_cancel`: a length prefix, the bytes it counts, and whatever
    follows can be read back in one way, provided both lengths are below 2^64;
  - `recordBytesIn_toList`: the bytes of a record header, field by field.

The bound is needed: a field of 2^64 bytes or more has its length written
modulo 2^64, so a field list whose lengths differ by 2^64 can write the same
bytes as one that does not. `header_separates` in `Riffcat.Laws` takes the
bound as a hypothesis for that reason.
-/

import Riffcat.Encode

namespace Riffcat
namespace Laws

open Encode

/-- The `w` low bytes of `n`, least significant first, as a list. This is what
`pushLe` appends (`pushLe_toList`). -/
def leBytes : Nat → Nat → List UInt8
  | 0, _ => []
  | w + 1, n => UInt8.ofNat (n % 256) :: leBytes w (n / 256)

theorem leBytes_length : ∀ (w n : Nat), (leBytes w n).length = w
  | 0, _ => rfl
  | w + 1, n => by
    simp only [leBytes, List.length_cons]
    rw [leBytes_length w (n / 256)]

theorem pushLe_toList : ∀ (w : Nat) (b : ByteArray) (n : Nat),
    (pushLe b w n).data.toList = b.data.toList ++ leBytes w n
  | 0, b, n => by simp [pushLe, leBytes]
  | w + 1, b, n => by
    simp only [pushLe, leBytes]
    rw [pushLe_toList w (b.push (UInt8.ofNat (n % 256))) (n / 256), ByteArray.data_push,
      Array.toList_push, List.append_assoc]
    rfl

theorem leBytes_inj : ∀ (w n m : Nat), n < 256 ^ w → m < 256 ^ w →
    leBytes w n = leBytes w m → n = m
  | 0, n, m, hn, hm, _ => by
    simp only [Nat.pow_zero] at hn hm
    omega
  | w + 1, n, m, hn, hm, h => by
    simp only [leBytes, List.cons.injEq] at h
    obtain ⟨h1, h2⟩ := h
    have h1' : n % 256 = m % 256 := by
      have := congrArg UInt8.toNat h1
      simpa [UInt8.toNat_ofNat, Nat.mod_mod] using this
    have hpow : 256 ^ (w + 1) = 256 * 256 ^ w := by
      rw [Nat.pow_succ, Nat.mul_comm]
    rw [hpow] at hn hm
    have hn' : n / 256 < 256 ^ w := by omega
    have hm' : m / 256 < 256 ^ w := by omega
    have h2' := leBytes_inj w _ _ hn' hm' h2
    omega

theorem pushLenBytes_toList (b raw : ByteArray) :
    (pushLenBytes b raw).data.toList
      = b.data.toList ++ leBytes 8 (raw.size % 2 ^ 64) ++ raw.data.toList := by
  unfold pushLenBytes pushU64
  rw [ByteArray.data_append, Array.toList_append, pushLe_toList, List.append_assoc]
  simp [UInt64.toNat_ofNat', List.append_assoc]

theorem lenBytes_cancel {x y r r' : List UInt8}
    (hx : x.length < 2 ^ 64) (hy : y.length < 2 ^ 64)
    (h : leBytes 8 x.length ++ x ++ r = leBytes 8 y.length ++ y ++ r') :
    x = y ∧ r = r' := by
  rw [List.append_assoc, List.append_assoc] at h
  obtain ⟨h1, h2⟩ := List.append_inj h (by rw [leBytes_length, leBytes_length])
  have hlen : x.length = y.length :=
    leBytes_inj 8 _ _ (by simpa using hx) (by simpa using hy) h1
  exact List.append_inj h2 hlen

/-- The bytes `pushStr` appends: the byte length of the string modulo 2^64 as
eight bytes, then the UTF-8 bytes. -/
def strBytes (s : String) : List UInt8 :=
  leBytes 8 (s.utf8ByteSize % 2 ^ 64) ++ s.toUTF8.data.toList

theorem pushStr_toList (b : ByteArray) (s : String) :
    (pushStr b s).data.toList = b.data.toList ++ strBytes s := by
  unfold pushStr strBytes
  rw [pushLenBytes_toList, List.append_assoc]
  rfl

theorem utf8ByteSize_eq_length (s : String) : s.utf8ByteSize = s.toUTF8.data.toList.length :=
  (Array.length_toList.trans ByteArray.size_data).symm

theorem toUTF8_eq_of_toList_eq {s t : String}
    (h : s.toUTF8.data.toList = t.toUTF8.data.toList) : s.toUTF8 = t.toUTF8 :=
  ByteArray.ext (Array.toList_inj.1 h)

theorem leBytes_cancel {w a b : Nat} {r r' : List UInt8}
    (ha : a < 256 ^ w) (hb : b < 256 ^ w)
    (h : leBytes w a ++ r = leBytes w b ++ r') : a = b ∧ r = r' := by
  obtain ⟨h1, h2⟩ := List.append_inj h (by rw [leBytes_length, leBytes_length])
  exact ⟨leBytes_inj w a b ha hb h1, h2⟩

/-- A length-prefixed string, followed by anything, is read back in one way when
both byte lengths are below 2^64. -/
theorem strBytes_cancel {s s' : String} {r r' : List UInt8}
    (hs : s.utf8ByteSize < 2 ^ 64) (hs' : s'.utf8ByteSize < 2 ^ 64)
    (h : strBytes s ++ r = strBytes s' ++ r') :
    s.toUTF8.data.toList = s'.toUTF8.data.toList ∧ r = r' := by
  unfold strBytes at h
  rw [Nat.mod_eq_of_lt hs, Nat.mod_eq_of_lt hs'] at h
  have e := utf8ByteSize_eq_length s
  have e' := utf8ByteSize_eq_length s'
  rw [e, e'] at h
  rw [e] at hs
  rw [e'] at hs'
  exact lenBytes_cancel hs hs' h

/-- The bytes of a record whose payload is empty (the header alone), field by
field: magic, schema version (four bytes), recipe, bin, keys mode, record tag. -/
theorem recordBytesIn_toList (p : HashPolicy) (bin tag : String) :
    (recordBytesIn p bin tag id).data.toList
      = strBytes magic ++ (leBytes 4 p.schemaVersion.toNat ++ (strBytes p.recipe.asStr
          ++ (strBytes bin ++ (strBytes p.keys.asStr ++ strBytes tag)))) := by
  simp only [recordBytesIn, id, pushU32, pushStr_toList, pushLe_toList]
  have : empty.data.toList = [] := rfl
  rw [this]
  simp only [List.nil_append, List.append_assoc]

end Laws
end Riffcat
