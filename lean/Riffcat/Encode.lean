/-
The canonical byte encoding, mirroring `crates/riff-catalog-core/src/encode.rs`.

This is invariant I1, the load-bearing piece: every digest in the system is
produced through `digestRecord` / `digestMeta`, so the domain-separation
discipline (magic, schema version, full policy context, record tag) is
reproduced here byte for byte. The structural-encoding equality the lockstep
harness checks is exactly the byte sequence these pushers build before it is
handed to blake3.

Byte layout, matching Rust:
  - push_str   : u64 little-endian length, then the UTF-8 bytes.
  - push_u32/64: little-endian, fixed width.
  - push_i64   : two's-complement little-endian (Rust `i64::to_le_bytes`).
  - push_digest: raw 32 bytes, no length prefix.
  - push_value : a tag string ("text"/"bool"/"u64"/"i64"/"bytes") then payload.
  - push_sorted_records: byte-lexicographic sort of the encoded records, then a
    u32 count, then the concatenation.

`Builder` is a thin wrapper over `ByteArray` so we read like the Rust `Vec<u8>`
pushers; the comparison harness uses `Builder` contents directly.
-/

import Riffcat.Core
import Riffcat.Sort
import Riffcat.Schema
import Riffcat.Policy
import Riffcat.Hash.Blake3

/-! ## Hashing computations

The set of byte strings a computation hands to BLAKE3 is a property of the
computation, and it has to be exactly the set the computation hashes. So the
pipeline records it itself: every function that hashes runs in `Hashing`, a
state monad over the list of byte strings given to BLAKE3 so far, and
`Encode.hashLogged` is the one place the pipeline calls BLAKE3. The plain result
the lockstep check and the laws use is the computation with the log dropped
(`Hashing.result`), by definition. -/

namespace Riffcat

/-- A computation that hashes. It fails with a message, or returns a value; the
state is the list of byte strings handed to BLAKE3 so far, in order. -/
abbrev Hashing := StateT (Array ByteArray) (Except String)

/-- The result of a hashing computation, with the log dropped. -/
def Hashing.result {α : Type} (x : Hashing α) : Except String α := (x.run #[]).map (·.1)

/-- The byte strings a hashing computation handed to BLAKE3, in order; empty when
it fails. -/
def Hashing.hashed {α : Type} (x : Hashing α) : List ByteArray :=
  match x.run #[] with
  | .ok (_, log) => log.toList
  | .error _ => []

namespace Encode

def magic : String := "riffcat"

/-- A growable byte buffer; the `push*` functions append to it. -/
abbrev Builder := ByteArray

def empty : Builder := ByteArray.empty

/-- The `width` low bytes of `n`, least significant first. Bytes above `width`
are dropped, which is the truncation `UInt32.ofNat` and `UInt64.ofNat` apply. -/
def pushLe (b : Builder) : Nat → Nat → Builder
  | 0, _ => b
  | width + 1, n => pushLe (b.push (UInt8.ofNat (n % 256))) width (n / 256)

def pushU32 (b : Builder) (v : UInt32) : Builder := pushLe b 4 v.toNat

def pushU64 (b : Builder) (v : UInt64) : Builder := pushLe b 8 v.toNat

/-- Two's-complement little-endian of an `Int` as `i64` (Rust `to_le_bytes`).
The value is reduced mod 2^64 (the wrapping cast Rust does implicitly when the
value is held as `i64`) and written in the u64 layout, which is bit-identical. -/
def pushI64 (b : Builder) (v : Int) : Builder :=
  pushLe b 8 (v % Int.ofNat (2 ^ 64)).toNat

/-- A length-prefixed byte string: u64 little-endian byte length, then the
bytes. -/
def pushLenBytes (b : Builder) (raw : ByteArray) : Builder :=
  pushU64 b (UInt64.ofNat raw.size) ++ raw

/-- push_str: u64 little-endian byte length, then the UTF-8 bytes. -/
def pushStr (b : Builder) (s : String) : Builder :=
  pushLenBytes b s.toUTF8

/-- Raw 32 bytes, no length prefix. -/
def pushDigest (b : Builder) (d : Digest) : Builder :=
  b ++ d.bytes

/-- A node key is pushed as its canonical key string. -/
def pushNodeKey (b : Builder) (k : NodeKey) : Builder :=
  pushLenBytes b k.canonicalKeyBytes

/-- push_value: tag string then payload, matching the Rust match arms exactly. -/
def pushValue (b : Builder) (v : Value) : Builder :=
  match v with
  | .text s =>
      let b := pushStr b "text"
      pushStr b s
  | .bool x =>
      let b := pushStr b "bool"
      b.push (if x then 1 else 0)
  | .u64 n =>
      let b := pushStr b "u64"
      pushU64 b n
  | .i64 n =>
      let b := pushStr b "i64"
      pushI64 b n
  | .bytes raw =>
      let b := pushStr b "bytes"
      let b := pushU64 b (UInt64.ofNat raw.size)
      b ++ raw

/-- push_sorted_records: sort records byte-lexicographically (Rust `Vec<u8>` Ord),
push a u32 count, then concatenate. One ordering rule for every sorted multiset
(invariant I5). -/
def pushSortedRecords (b : Builder) (records : List ByteArray) : Builder :=
  let sorted := sortArray bytesLt records.toArray
  sorted.foldl (fun acc r => acc ++ r) (pushU32 b (UInt32.ofNat sorted.size))

/-! ## The two record wrappers (invariant I1) -/

/-- The pre-hash byte sequence of a record scoped to a named bin: the header
commits to the full policy context plus the bin label and record tag, then the
payload. The bin is a dimension's name, or `shape` for the bare skeleton.

Returned as the raw bytes so the lockstep harness can compare the *structural
encoding* (pre-hash bytes) independently of the hash. -/
def recordBytesIn (policy : HashPolicy) (bin : String) (recordTag : String)
    (writePayload : Builder → Builder) : Builder :=
  let b := empty
  let b := pushStr b magic
  let b := pushU32 b policy.schemaVersion
  let b := pushStr b policy.recipe.asStr
  let b := pushStr b bin
  let b := pushStr b policy.keys.asStr
  let b := pushStr b recordTag
  writePayload b

/-- The pre-hash byte sequence of a dimension-scoped record: `recordBytesIn`
with the dimension's name as the bin. -/
def recordBytes (policy : HashPolicy) (dimension : Dimension) (recordTag : String)
    (writePayload : Builder → Builder) : Builder :=
  recordBytesIn policy dimension.asStr recordTag writePayload

/-- The one place the pipeline calls BLAKE3: hash `bytes` and record them. -/
def hashLogged (bytes : ByteArray) : Hashing Digest :=
  fun log => .ok (⟨Blake3.hash bytes⟩, log.push bytes)

/-- A record scoped to a named bin: a dimension's name, or `shape` for the bare
skeleton (no facts at all). Mirrors `digest_record_in`, which calls
`check_supported` and then hashes the bytes of `recordBytesIn`. -/
def digestRecordIn (policy : HashPolicy) (bin : String) (recordTag : String)
    (writePayload : Builder → Builder) : Hashing Digest := do
  policy.checkSupported
  hashLogged (recordBytesIn policy bin recordTag writePayload)

/-- A dimension-scoped digest record. Mirrors `digest_record`, which calls
`digest_record_in` with the dimension's name. -/
def digestRecord (policy : HashPolicy) (dimension : Dimension) (recordTag : String)
    (writePayload : Builder → Builder) : Hashing Digest :=
  digestRecordIn policy dimension.asStr recordTag writePayload

/-- The pre-hash byte sequence of a meta record: magic + schema version + tag +
payload. -/
def metaBytes (tag : String) (writePayload : Builder → Builder) : Builder :=
  let b := empty
  let b := pushStr b magic
  let b := pushU32 b SCHEMA_VERSION
  let b := pushStr b tag
  writePayload b

/-- A policy-independent meta record. Mirrors `digest_meta`. -/
def digestMeta (tag : String) (writePayload : Builder → Builder) : Digest :=
  ⟨Blake3.hash (metaBytes tag writePayload)⟩

/-- A policy-independent meta record, hashed through `hashLogged` (the same bytes
as `digestMeta`, recorded). -/
def digestMetaLogged (tag : String) (writePayload : Builder → Builder) : Hashing Digest :=
  hashLogged (metaBytes tag writePayload)

/-- Hash an explicit byte buffer (mirrors `digest_bytes`). -/
def digestBytes (bytes : ByteArray) : Digest := ⟨Blake3.hash bytes⟩

end Encode

/-! ## policy_id (lives with the encoding, mirrors HashPolicy::policy_id) -/

/-- The payload of the policy id record. -/
def HashPolicy.policyPayload (p : HashPolicy) (b : Encode.Builder) : Encode.Builder :=
  let b := Encode.pushU32 b p.schemaVersion
  let b := Encode.pushStr b p.recipe.asStr
  Encode.pushStr b p.keys.asStr

def HashPolicy.policyId (p : HashPolicy) : Digest :=
  Encode.digestMeta "riffcat.policy" p.policyPayload

/-- The policy id as a hashing computation: the same record, recorded in the log.
Its value is `p.policyId` (`HashPolicy.policyIdH_eq`). -/
def HashPolicy.policyIdH (p : HashPolicy) : Hashing Digest :=
  Encode.digestMetaLogged "riffcat.policy" p.policyPayload

theorem HashPolicy.policyIdH_eq (p : HashPolicy) (log : Array ByteArray) :
    p.policyIdH log
      = .ok (p.policyId, log.push (Encode.metaBytes "riffcat.policy" p.policyPayload)) :=
  rfl

end Riffcat
