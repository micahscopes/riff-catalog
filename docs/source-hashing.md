# Hashing a package's sources

A note for anyone weighing this library for package identity: "do two packages with the same name and version
really hold the same code, dependencies included?"

## What exists today

[`examples/source-tree`](../examples/source-tree) gives a package directory one address, built from its name,
version, source files and the addresses of its dependencies.

| Changes the address | Does not |
|---|---|
| a byte in a source file | comments, blank lines, key order in the manifest |
| adding, removing or renaming a file | manifest fields other than name, version, dependencies |
| the package name or version | `\r\n` against `\n` line endings |
| adding or removing a dependency | hidden files, build output |
| any change inside a dependency, however deep | where the directory lives on disk |

- The rules for "same content" sit in one function, `normalize`. Today it only evens out line endings.
- A second address ignores names, so a renamed file is still recognised as the same content.
- `changed(a, b)` lists what differs: file added, removed or changed, dependency changed.
- The hashing crates read no files and keep no state. They depend on `blake3`, `serde` and `thiserror`.

```sh
cargo run -p source-tree-example -- examples/source-tree/sample/app
cargo test -p source-tree-example
```

## What to know before relying on it

- **Addresses will change.** A format change is in progress. Do not write addresses into lock files or
  anything that persists until there is a tagged pre-release.
- **Not on crates.io.** Use a git dependency pinned to a commit.
- **The example is a sketch.** It reads its own small manifest format, walks the disk itself and follows path
  dependencies only. Inside a compiler, the files would come from the compiler's own inputs.
- **Dependencies are included by value.** A dependency's address is stored as a field of the package. A direct
  "this unit refers to that unit" link in the format is planned, not built.
- **One hash function.** Graph hashing uses BLAKE3 throughout.
- **Not yet tried inside an incremental query system.** Nothing in the design stands in the way; it has not
  been done.
- **Building a graph takes more bookkeeping than it should.** Known, and being reduced.

## When a plain hash is enough

If the only need is one hash over the sorted file paths and contents, a few lines of BLAKE3 do that without a
library. This library earns its place when any of these is also wanted:

- leaving chosen things out of the comparison (names, formatting, manifest noise) without hashing again;
- a report of what changed, not only that something did;
- the same kind of address for parsed code, compiler output or debug information later on.

## Questions that decide the fit

1. Which manifest fields count toward identity?
2. Must an address stay the same across compiler versions?
3. Is a particular hash function required?
4. Is "same or not" enough, or is "what differs" wanted too?
