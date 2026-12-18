#!/bin/sh
# Build a small corpus of links with the command line and ask `path` three
# questions about it. Usage: run.sh [path to riffcat-core]
#
# Each program has a source, two intermediate artifacts (`ir` and `asm`) and one
# bytecode. The source `compiles-to` both intermediates, and each intermediate
# `lowers-to` the bytecode: two routes that meet again, a diamond.
#
#   clean        every link holds
#   refuted      one link says the second route does not produce this bytecode
#   conditional  one link holds only if an assumption does
#
# Needs sha256sum (or shasum) to name the files by their bytes.
set -eu
tool=${1:-riffcat-core}
case $tool in /*) ;; *) tool=$(command -v "$tool") ;; esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
core() { "$tool" --corpus corpus "$@"; }

# The digest of a text, as 64 hex digits.
digest() {
    if command -v sha256sum >/dev/null 2>&1; then
        printf '%s' "$1" | sha256sum | cut -d' ' -f1
    else
        printf '%s' "$1" | shasum -a 256 | cut -d' ' -f1
    fi
}
# The subject of a file: its sha256 digest, read as MEDIA. A short text stands in for the bytes.
file_subject() { echo "content:sha256:$2:$(digest "$1")"; }

compiles=$(digest 'compiles-to, version 1')
lowers=$(digest 'lowers-to, version 1')
# Stands in for the root of a set of assumptions, here "the optimizer is sound".
assumption=$(digest 'the optimizer is sound')

link() { # relation definition left right basis [more link add options]
    relation=$1 definition=$2 left=$3 right=$4 basis=$5
    shift 5
    core link add --relation "$relation" --definition "$definition" \
        --left "$left" --right "$right" --basis "$basis" "$@" >/dev/null
}

# The four links of one program: source to each intermediate, each intermediate to bytecode.
program() { # name
    link compiles-to "$compiles" "$(file_subject "$1 source" source/1)" "$(file_subject "$1 ir" ir/1)" run
    link compiles-to "$compiles" "$(file_subject "$1 source" source/1)" "$(file_subject "$1 asm" asm/1)" run
    link lowers-to "$lowers" "$(file_subject "$1 ir" ir/1)" "$(file_subject "$1 bytecode" evm-runtime/1)" run
}

program clean
link lowers-to "$lowers" "$(file_subject 'clean asm' asm/1)" "$(file_subject 'clean bytecode' evm-runtime/1)" run

program refuted
link lowers-to "$lowers" "$(file_subject 'refuted asm' asm/1)" "$(file_subject 'refuted bytecode' evm-runtime/1)" test \
    --verdict refuted --note 'the assembler output differs'

program conditional
link lowers-to "$lowers" "$(file_subject 'conditional asm' asm/1)" "$(file_subject 'conditional bytecode' evm-runtime/1)" run \
    --assumptions "$assumption"

echo "== clean: two routes from the source to one bytecode"
core path --from "$(file_subject 'clean source' source/1)" --step compiles-to --step lowers-to
echo "== clean, read backwards from the bytecode"
core path --from "$(file_subject 'clean bytecode' evm-runtime/1)" --step lowers-to:back --step compiles-to:back
echo "== refuted: one link on the second route says the bytecode is wrong"
core path --from "$(file_subject 'refuted source' source/1)" --step compiles-to --step lowers-to
echo "== conditional: the second route holds only under an assumption"
core path --from "$(file_subject 'conditional source' source/1)" --step compiles-to --step lowers-to
echo "== conditional, with the assumption accepted"
core path --from "$(file_subject 'conditional source' source/1)" --step compiles-to --step lowers-to \
    --assume "$assumption"
