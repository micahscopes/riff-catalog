# source-tree example

A package manager wants to know whether two packages with the same name and
version hold the same code, dependencies included. This example gives a package
directory one address built from its name, version, source files and the
addresses of its dependencies, and lists what differs when two addresses differ.

From the workspace root, print the two addresses of the sample app (the second ignores names), then
compare it with a copy that has one edit in its source and one in a dependency:

    cargo run -p source-tree-example -- examples/source-tree/sample/app
    address:               72f3ac38e0e4fdd6c47b60b8235413470120ca9d1626256fecffc613aa78fa7d
    ignoring names:        7db50f57a648f9a011863b1374e73a0f3fc38245734bc3f0646a958e4b599eae

    cp -r examples/source-tree/sample /tmp/edited
    sed -i 's/21/22/' /tmp/edited/app/src/main.fe
    sed -i 's/\* 2/* 3/' /tmp/edited/util/src/lib.fe
    cargo run -p source-tree-example -- examples/source-tree/sample/app /tmp/edited/app
    different address
      file changed: src/main.fe
      dependency changed: util

What changes the address:

1. A byte in a source file, after line endings are normalized.
2. Adding, removing or renaming a file.
3. The package name or version in `package.toml`.
4. Adding or removing a dependency.
5. Any change inside a dependency, however deep.

What does not:

1. Comments, blank lines and key order in `package.toml`.
2. Manifest fields other than name, version and dependencies.
3. `\r\n` against `\n` line endings.
4. Hidden files, `target` directories and the manifest file itself.
5. Where the package directory lives on disk.

A project's own rules for what counts as the same content belong in `normalize`
in `src/lib.rs`. `cargo test -p source-tree-example` checks the lists above.
