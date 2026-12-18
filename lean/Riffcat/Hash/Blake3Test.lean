/-
Known-answer tests for the pure-Lean BLAKE3, default (unkeyed) hashing mode.

The input of length `n` has byte `i` equal to `i mod 251`, the input family of the
reference `test_vectors.json`. Each expected value below is the 32-byte (64 hex char)
unkeyed output of the Rust `blake3` crate, as written to `lean/golden/vectors.json`.
Every length here except 16385 also occurs in the reference list. The values were not
compared with the reference file when they were added, so 16385 is the one length known
not to be in it. The lengths exercise:
  - the empty input,
  - sub-block (1 byte) and exact-block (64 byte) inputs,
  - a multi-block single chunk (1023 and 1024 bytes),
  - multi-chunk trees, exercising the parent-node and left-complete-tree logic:
    2 chunks (1025, 2048), 3 chunks (2049, 3072), 4 chunks (3073, 4096), 5 chunks
    (4097), 6 chunks (5121), 9 chunks (8193) and 17 chunks (16385). 3072 and 4096
    end exactly on a chunk boundary; 3073, 4097, 5121, 8193 and 16385 are one byte
    past one, so the last chunk holds a single byte. 3, 5, 6, 9 and 17 chunks have
    an unbalanced left subtree (the left side is the largest power of two below the
    chunk count).

Run `#eval Riffcat.Blake3.runKats` (or `lake exe check` in `lean/check`, which calls it) to
verify all vectors pass.
-/

import Riffcat.Hash.Blake3

namespace Riffcat.Blake3

/-- The standard test input of length `n`: byte `i` is `i mod 251`. -/
def katInput (n : Nat) : ByteArray :=
  Id.run do
    let mut b := ByteArray.empty
    for i in [0:n] do
      b := b.push (UInt8.ofNat (i % 251))
    return b

/-- (input length, expected unkeyed 32-byte hash as 64 hex chars). -/
def kats : List (Nat × String) :=
  [ (0,    "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"),
    (1,    "2d3adedff11b61f14c886e35afa036736dcd87a74d27b5c1510225d0f592e213"),
    (64,   "4eed7141ea4a5cd4b788606bd23f46e212af9cacebacdc7d1f4c6dc7f2511b98"),
    (1023, "10108970eeda3eb932baac1428c7a2163b0e924c9a9e25b35bba72b28f70bd11"),
    (1024, "42214739f095a406f3fc83deb889744ac00df831c10daa55189b5d121c855af7"),
    (1025, "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444"),
    (2048, "e776b6028c7cd22a4d0ba182a8bf62205d2ef576467e838ed6f2529b85fba24a"),
    (2049, "5f4d72f40d7a5f82b15ca2b2e44b1de3c2ef86c426c95c1af0b6879522563030"),
    (3072, "b98cb0ff3623be03326b373de6b9095218513e64f1ee2edd2525c7ad1e5cffd2"),
    (3073, "7124b49501012f81cc7f11ca069ec9226cecb8a2c850cfe644e327d22d3e1cd3"),
    (4096, "015094013f57a5277b59d8475c0501042c0b642e531b0a1c8f58d2163229e969"),
    (4097, "9b4052b38f1c5fc8b1f9ff7ac7b27cd242487b3d890d15c96a1c25b8aa0fb995"),
    (5121, "628bd2cb2004694adaab7bbd778a25df25c47b9d4155a55f8fbd79f2fe154cff"),
    (8193, "bab6c09cb8ce8cf459261398d2e7aef35700bf488116ceb94a36d0f5f1b7bc3b"),
    (16385, "1dabe216be2578830263b049de1639f39f05a4da616b9b78c7a5e4e41662fd1f") ]

/-- Run every KAT, returning the list of failures as
`(length, expected, got)`. Empty list means all passed. -/
def runKats : List (Nat × String × String) :=
  kats.filterMap fun (n, expected) =>
    let got := hashHex (katInput n)
    if got == expected then none else some (n, expected, got)

end Riffcat.Blake3
