# diamond example

A compiler turns a source file into bytecode by two routes: the source compiles to an intermediate form and to an
assembly listing, and each of those lowers to the same bytecode. Each step is a recorded link. This example stores
those links with `riffcat-core link add` and asks `riffcat-core path` how well the routes are supported.

`path` reads links and infers nothing. Two links that share a subject do not make a third link between the ends of
the chain; the reader names the pattern (`compiles-to`, then `lowers-to`) and `path` finds the chains of stored links
that fit it. See [claims](../../docs/claims.md#paths-and-diamonds) for the rule.

From the workspace root (needs `sha256sum` or `shasum`, to name the files by their bytes):

    cargo build -p riff-catalog-tool
    sh examples/diamond/run.sh target/debug/riffcat-core

The script works in a temporary directory and removes it. It stores three programs, `clean`, `refuted` and
`conditional`, each with a source, two intermediate files (`ir` and `asm`) and a bytecode, and runs five `path`
commands. The files are short texts standing in for bytes; a subject is `content:sha256:MEDIA:DIGEST`, shown below as
`sha256 MEDIA` and the first 16 hex digits of its subject id.

## What each command shows

1. **A diamond that closes by equal ends.** From the source, the pattern `--step compiles-to --step lowers-to` finds
   two paths, one through `ir` and one through `asm`, and both end at the same bytecode. Every leg is held by one
   link, so both paths are supported and so is the diamond (the last line). The two paths are listed in the order of
   their link ids, so which one comes first is not meaningful.
2. **The same links read backwards.** A step ending in `:back` follows a link from its right subject to its left
   one. From the bytecode, `--step lowers-to:back --step compiles-to:back` finds the same two routes and ends at the
   source. Links are directed, so the forward pattern from the bytecode would find nothing.
3. **One leg refuted.** For the `refuted` program, the link from `asm` to the bytecode has verdict `refuted` (a test
   found the assembler output differs). The path through `asm` is refuted, naming that link, and so is the diamond:
   a refutation of any leg refutes the chain, even though the other route is fine.
4. **One leg conditional on an assumption.** For the `conditional` program, the link from `asm` to the bytecode is
   recorded as holding only if an assumption does (`--assumptions ROOT`). Without `--assume ROOT` it is not counted:
   that leg, its path and the diamond are `unsupported`, and no link is refuted.
5. **The same, with the assumption accepted.** With `--assume ROOT` the leg counts, both paths are supported, the
   diamond is supported, and the path through `asm` says which root it relies on (`relies on assumptions`, the first
   16 hex digits of the root). The other path does not rely on it.

Add `--json` before `path` for typed output (`riffcat-core --corpus DIR --json path ...`); its fields are listed in
[claims](../../docs/claims.md#paths-and-diamonds).

## Expected output

```
== clean: two routes from the source to one bytecode
2 paths from sha256 source/1 98f004db3f9322eb
path 1: to sha256 evm-runtime/1 1b2b45c5f4de31f8: supported
  sha256 source/1 98f004db3f9322eb -[compiles-to]-> sha256 ir/1 1e6e49362d64291d: supported; 1 link
  sha256 ir/1 1e6e49362d64291d -[lowers-to]-> sha256 evm-runtime/1 1b2b45c5f4de31f8: supported; 1 link
path 2: to sha256 evm-runtime/1 1b2b45c5f4de31f8: supported
  sha256 source/1 98f004db3f9322eb -[compiles-to]-> sha256 asm/1 62238cbf60b95dfc: supported; 1 link
  sha256 asm/1 62238cbf60b95dfc -[lowers-to]-> sha256 evm-runtime/1 1b2b45c5f4de31f8: supported; 1 link
diamond at sha256 evm-runtime/1 1b2b45c5f4de31f8: 2 paths, supported
== clean, read backwards from the bytecode
2 paths from sha256 evm-runtime/1 1b2b45c5f4de31f8
path 1: to sha256 source/1 98f004db3f9322eb: supported
  sha256 evm-runtime/1 1b2b45c5f4de31f8 <-[lowers-to]- sha256 ir/1 1e6e49362d64291d: supported; 1 link
  sha256 ir/1 1e6e49362d64291d <-[compiles-to]- sha256 source/1 98f004db3f9322eb: supported; 1 link
path 2: to sha256 source/1 98f004db3f9322eb: supported
  sha256 evm-runtime/1 1b2b45c5f4de31f8 <-[lowers-to]- sha256 asm/1 62238cbf60b95dfc: supported; 1 link
  sha256 asm/1 62238cbf60b95dfc <-[compiles-to]- sha256 source/1 98f004db3f9322eb: supported; 1 link
diamond at sha256 source/1 98f004db3f9322eb: 2 paths, supported
== refuted: one link on the second route says the bytecode is wrong
2 paths from sha256 source/1 133d5e07b7173c3d
path 1: to sha256 evm-runtime/1 3e1c44b57dc47e42: supported
  sha256 source/1 133d5e07b7173c3d -[compiles-to]-> sha256 ir/1 85783a9025a83c31: supported; 1 link
  sha256 ir/1 85783a9025a83c31 -[lowers-to]-> sha256 evm-runtime/1 3e1c44b57dc47e42: supported; 1 link
path 2: to sha256 evm-runtime/1 3e1c44b57dc47e42: refuted by link 3ada650b750a33f1
  sha256 source/1 133d5e07b7173c3d -[compiles-to]-> sha256 asm/1 f360fd4e6e3cdc30: supported; 1 link
  sha256 asm/1 f360fd4e6e3cdc30 -[lowers-to]-> sha256 evm-runtime/1 3e1c44b57dc47e42: refuted by link 3ada650b750a33f1; 1 link
diamond at sha256 evm-runtime/1 3e1c44b57dc47e42: 2 paths, refuted by link 3ada650b750a33f1
== conditional: the second route holds only under an assumption
2 paths from sha256 source/1 3988732793a46636
path 1: to sha256 evm-runtime/1 7f90a5d03e205a2c: unsupported
  sha256 source/1 3988732793a46636 -[compiles-to]-> sha256 asm/1 ae77315703764572: supported; 1 link
  sha256 asm/1 ae77315703764572 -[lowers-to]-> sha256 evm-runtime/1 7f90a5d03e205a2c: unsupported; 1 link
path 2: to sha256 evm-runtime/1 7f90a5d03e205a2c: supported
  sha256 source/1 3988732793a46636 -[compiles-to]-> sha256 ir/1 91befe3b162e3e48: supported; 1 link
  sha256 ir/1 91befe3b162e3e48 -[lowers-to]-> sha256 evm-runtime/1 7f90a5d03e205a2c: supported; 1 link
diamond at sha256 evm-runtime/1 7f90a5d03e205a2c: 2 paths, unsupported
== conditional, with the assumption accepted
2 paths from sha256 source/1 3988732793a46636
path 1: to sha256 evm-runtime/1 7f90a5d03e205a2c: supported; relies on assumptions b96ca000f1ef3300
  sha256 source/1 3988732793a46636 -[compiles-to]-> sha256 asm/1 ae77315703764572: supported; 1 link
  sha256 asm/1 ae77315703764572 -[lowers-to]-> sha256 evm-runtime/1 7f90a5d03e205a2c: supported; 1 link
path 2: to sha256 evm-runtime/1 7f90a5d03e205a2c: supported
  sha256 source/1 3988732793a46636 -[compiles-to]-> sha256 ir/1 91befe3b162e3e48: supported; 1 link
  sha256 ir/1 91befe3b162e3e48 -[lowers-to]-> sha256 evm-runtime/1 7f90a5d03e205a2c: supported; 1 link
diamond at sha256 evm-runtime/1 7f90a5d03e205a2c: 2 paths, supported
```

The digests are those of the short texts in the script, so the same script prints the same lines. The `==` lines
are printed by the script; the others are the output of `path`.

## Limits

- A diamond whose two paths end at different subjects closes only if a link joins the two ends, and no such link is
  inferred. The command reports diamonds by equal ends; a joining link is read with the library function
  `riff_catalog_claims::closing_leg` and passed to `riff_catalog_claims::diamond`.
- The tool has no node-level rows, so it cannot tell whether an address or fragment is exact. A content subject is
  exact. For other subjects the caller says so with `--exact SUBJECT`; a proof-basis link counts only when both of its
  ends are exact. The links in this example are `run` and `test` records between content subjects.
