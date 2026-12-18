/-
Pure-Lean BLAKE3, default hashing mode only (no key, no derive-key, no XOF
beyond the 32-byte root output). This is the one external primitive of the
riffcat digest engine; implementing it in Lean (rather than binding a C
library) lets the lockstep harness assert true byte-for-byte equality with the
Rust `blake3` crate without any FFI or system library.

Scope and conformance:
- Implements only what riffcat uses: `blake3::hash(bytes).as_bytes()`, i.e. the
  unkeyed hash with the standard 32-byte (256-bit) root output.
- Checked against known-answer values in `Riffcat/Hash/Blake3Test.lean`. Those
  values are the output of the Rust `blake3` crate, read through
  `golden/vectors.json`; they were not compared with the reference
  `test_vectors.json`.
- Follows the BLAKE3 reference (the spec / reference Rust impl): 1024-byte
  chunks, 16 blocks of 64 bytes per chunk, the G mixing function, the 7-round
  message permutation schedule, chunk chaining values, and the left-complete
  binary tree of parent nodes with ROOT applied at the top.

All arithmetic is over 32-bit words modeled as `UInt32`; Lean's `UInt32` `+` is
wrapping (mod 2^32), matching Rust. Bitwise operations are written on `Nat`
(`/`, `%`, `*`, `^`) and through one byte table for xor, and every loop is a
fold or a structural recursion on a fuel argument, so that no definition in this
file depends on an axiom or on a partial function.
-/

namespace Riffcat.Blake3

/-! ## Constants -/

/-- The eight BLAKE3 IV words (same as the SHA-256 initial hash values). -/
def IV : Array UInt32 :=
  #[0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
    0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]

/-- Domain-separation flags. -/
def CHUNK_START : UInt32 := 1
def CHUNK_END   : UInt32 := 2
def PARENT      : UInt32 := 4
def ROOT        : UInt32 := 8

def BLOCK_LEN : Nat := 64
def CHUNK_LEN : Nat := 1024

/-- The message-word permutation applied between rounds. -/
def MSG_PERMUTATION : Array Nat :=
  #[2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8]

/-! ## Word/byte helpers -/

/-- Bitwise xor of two numbers below `2^fuel`, one bit per step. Only used to
fill `xorTable`. -/
def xorBits : Nat → Nat → Nat → Nat
  | 0, _, _ => 0
  | fuel + 1, x, y =>
      (if x % 2 == y % 2 then 0 else 1) + 2 * xorBits fuel (x / 2) (y / 2)

/-- Xor of two bytes: entry `256 * x + y` holds `x xor y`. -/
def xorTable : ByteArray :=
  (List.range 65536).foldl
    (fun acc i => acc.push (UInt8.ofNat (xorBits 8 (i / 256) (i % 256))))
    ByteArray.empty

/-- Bitwise xor of two words, one byte at a time through `xorTable`. -/
def xor32 (a b : UInt32) : UInt32 :=
  let x := a.toNat
  let y := b.toNat
  let byte (k : Nat) : Nat :=
    (xorTable[((x / 256 ^ k) % 256) * 256 + ((y / 256 ^ k) % 256)]!).toNat
  UInt32.ofNat (byte 0 + 256 * byte 1 + 65536 * byte 2 + 16777216 * byte 3)

/-- Rotate a word right by `n` bits (`0 < n < 32`). -/
def rotr (x : UInt32) (n : Nat) : UInt32 :=
  UInt32.ofNat ((x.toNat >>> n) + (x.toNat % 2 ^ n) * 2 ^ (32 - n))

/-- Read a little-endian `UInt32` from four bytes (indices `i .. i+3`). -/
def leU32 (b : ByteArray) (i : Nat) : UInt32 :=
  UInt32.ofNat ((b.get! i).toNat
    + 256 * (b.get! (i + 1)).toNat
    + 65536 * (b.get! (i + 2)).toNat
    + 16777216 * (b.get! (i + 3)).toNat)

/-- Little-endian bytes of a `UInt32`. -/
def u32le (x : UInt32) : Array UInt8 :=
  let n := x.toNat
  #[ UInt8.ofNat (n % 256),
     UInt8.ofNat ((n / 256) % 256),
     UInt8.ofNat ((n / 65536) % 256),
     UInt8.ofNat ((n / 16777216) % 256) ]

/-! ## The compression function

`compress` mixes a 16-word block into the chaining value, producing the
16-word output state. For chaining values and parent nodes we keep the first 8
words; for the ROOT output we also use words 8..15 (the XOF feed-forward), but
riffcat only needs the first 32 bytes so words 0..7 suffice. -/

/-- One application of the G mixing function to a 16-word state, mixing in two
message words. Indices `a b c d` select the columns/diagonals. -/
def g (s : Array UInt32) (a b c d : Nat) (mx my : UInt32) : Array UInt32 :=
  let va := s[a]!
  let vb := s[b]!
  let vc := s[c]!
  let vd := s[d]!
  let va := va + vb + mx
  let vd := rotr (xor32 vd va) 16
  let vc := vc + vd
  let vb := rotr (xor32 vb vc) 12
  let va := va + vb + my
  let vd := rotr (xor32 vd va) 8
  let vc := vc + vd
  let vb := rotr (xor32 vb vc) 7
  (((s.set! a va).set! b vb).set! c vc).set! d vd

/-- One round: four column mixes then four diagonal mixes. `m` is the current
(permuted) 16-word message schedule. -/
def round (s : Array UInt32) (m : Array UInt32) : Array UInt32 :=
  -- columns
  let s := g s 0 4 8 12 m[0]! m[1]!
  let s := g s 1 5 9 13 m[2]! m[3]!
  let s := g s 2 6 10 14 m[4]! m[5]!
  let s := g s 3 7 11 15 m[6]! m[7]!
  -- diagonals
  let s := g s 0 5 10 15 m[8]! m[9]!
  let s := g s 1 6 11 12 m[10]! m[11]!
  let s := g s 2 7 8 13 m[12]! m[13]!
  g s 3 4 9 14 m[14]! m[15]!

/-- Permute the message schedule by `MSG_PERMUTATION`. -/
def permute (m : Array UInt32) : Array UInt32 :=
  (List.range 16).foldl (fun acc i => acc.push m[MSG_PERMUTATION[i]!]!) #[]

/-- The compression function. `cv` is the 8-word chaining value, `block` the
16 message words, `counter` the 64-bit chunk counter, `blockLen` the number of
input bytes in this block, `flags` the domain flags. Returns the full 16-word
output state. -/
def compress (cv : Array UInt32) (block : Array UInt32)
    (counter : UInt64) (blockLen : UInt32) (flags : UInt32) : Array UInt32 :=
  let counterLo : UInt32 := UInt32.ofNat (counter.toNat % 2 ^ 32)
  let counterHi : UInt32 := UInt32.ofNat (counter.toNat / 2 ^ 32)
  let s0 : Array UInt32 :=
    #[ cv[0]!, cv[1]!, cv[2]!, cv[3]!,
       cv[4]!, cv[5]!, cv[6]!, cv[7]!,
       IV[0]!, IV[1]!, IV[2]!, IV[3]!,
       counterLo, counterHi, blockLen, flags ]
  -- 7 rounds, permuting the message between rounds.
  let rounds : Array UInt32 × Array UInt32 :=
    (List.range 7).foldl
      (fun st r =>
        let s := round st.1 st.2
        (s, if r == 6 then st.2 else permute st.2))
      (s0, block)
  -- Feed-forward: first 8 words XOR the IV-half words; the upper 8 words
  -- XOR the original chaining value (only needed for XOF, kept for fidelity).
  (List.range 8).foldl
    (fun s i =>
      let s := s.set! i (xor32 s[i]! s[i + 8]!)
      s.set! (i + 8) (xor32 s[i + 8]! cv[i]!))
    rounds.1

/-! ## Chunk and tree processing

We process the whole input into a flat list of chunk chaining values, then fold
them into a left-complete binary tree, applying ROOT to the final compression.

riffcat inputs are tiny (well under one 1024-byte chunk in practice), but the
implementation handles arbitrary length so the KATs at 1024+ bytes pass. -/

/-- The 16 message words of `block` taken from `b` at byte offset `off`,
zero-padding the tail if fewer than 64 bytes remain. -/
def blockWords (b : ByteArray) (off : Nat) (len : Nat) : Array UInt32 :=
  (List.range 16).foldl
    (fun words w =>
      let base := off + w * 4
      let byteAt (k : Nat) : Nat :=
        if base + k < off + len then (b.get! (base + k)).toNat else 0
      words.push
        (UInt32.ofNat (byteAt 0 + 256 * byteAt 1 + 65536 * byteAt 2
          + 16777216 * byteAt 3)))
    #[]

/-- Compress one chunk (`len` ≤ 1024 bytes, starting at byte `off`) at chunk
index `counter`, returning its 8-word chaining value. `isRootChunk` adds ROOT
when the whole message is a single chunk. -/
def chunkChainingValue (b : ByteArray) (off : Nat) (len : Nat)
    (counter : UInt64) (rootFlag : UInt32) : Array UInt32 :=
  -- Number of 64-byte blocks (a non-empty chunk has at least one block; an
  -- empty input still compresses a single zero-length block).
  let nBlocks := if len == 0 then 1 else (len + BLOCK_LEN - 1) / BLOCK_LEN
  (List.range nBlocks).foldl
    (fun cv bi =>
      let blockOff := off + bi * BLOCK_LEN
      let blockLen : Nat :=
        if len == 0 then 0
        else min BLOCK_LEN (len - bi * BLOCK_LEN)
      let words := blockWords b blockOff blockLen
      -- The flags are distinct bits, so `+` is the same as bitwise or.
      let flags : UInt32 :=
        (if bi == 0 then CHUNK_START else 0)
          + (if bi == nBlocks - 1 then CHUNK_END + rootFlag else 0)
      let out := compress cv words counter (UInt32.ofNat blockLen) flags
      out.extract 0 8)
    IV

/-- Compress a parent node from two child chaining values. -/
def parentChainingValue (left right : Array UInt32) (rootFlag : UInt32) : Array UInt32 :=
  let block := left ++ right
  let out := compress IV block 0 (UInt32.ofNat BLOCK_LEN) (PARENT + rootFlag)
  out.extract 0 8

/-- The largest power of two strictly less than `n` (n ≥ 2). Used to split a
subtree into a left-complete part and a remainder, per the BLAKE3 tree shape. -/
def leftLen (n : Nat) : Nat := 2 ^ ((n - 1).log2)

/-- Chaining value of a span of `nChunks` chunks starting at chunk index
`startChunk` (byte offset `off`, total `len` bytes). `rootFlag` is ROOT only for
the top-level call when it covers the whole input. The leading `fuel` bounds the
recursion depth; each split gives two strictly smaller chunk counts, so a caller
passes `nChunks`. At fuel 0 the span is treated as a single chunk. -/
def cvOfChunks : Nat → ByteArray → Nat → Nat → UInt64 → Nat → UInt32 → Array UInt32
  | 0, b, off, len, startChunk, _, rootFlag =>
      chunkChainingValue b off len startChunk rootFlag
  | fuel + 1, b, off, len, startChunk, nChunks, rootFlag =>
      if nChunks ≤ 1 then
        chunkChainingValue b off len startChunk rootFlag
      else
        let leftChunks := leftLen nChunks
        let leftBytes := leftChunks * CHUNK_LEN
        let leftLenActual := min leftBytes len
        let left := cvOfChunks fuel b off leftLenActual startChunk leftChunks 0
        let right := cvOfChunks fuel b (off + leftBytes) (len - leftLenActual)
          (startChunk + UInt64.ofNat leftChunks) (nChunks - leftChunks) 0
        parentChainingValue left right rootFlag

/-- The 32-byte BLAKE3 hash of `input` in default (unkeyed) mode. -/
def hash (input : ByteArray) : ByteArray :=
  let len := input.size
  let nChunks := if len == 0 then 1 else (len + CHUNK_LEN - 1) / CHUNK_LEN
  let cv := cvOfChunks nChunks input 0 len 0 nChunks ROOT
  (List.range 8).foldl
    (fun out w => (u32le cv[w]!).foldl (fun o byte => o.push byte) out)
    ByteArray.empty

/-- Hash and render as 64 lowercase hex characters (riffcat's canonical digest
text). -/
def hexDigits : Array Char :=
  #['0','1','2','3','4','5','6','7','8','9','a','b','c','d','e','f']

def hashHex (input : ByteArray) : String :=
  String.ofList
    ((hash input).data.toList.foldr
      (fun byte acc =>
        hexDigits[byte.toNat / 16]! :: hexDigits[byte.toNat % 16]! :: acc)
      [])

end Riffcat.Blake3
