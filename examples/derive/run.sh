#!/bin/sh
# Compare two versions of a small program node by node, first as stored and then
# with its call edges treated as dependencies. Usage: run.sh [path to riffcat-core]
#
# `main` calls `parse`, which calls `limit`. The two versions differ in one
# constant, inside `limit`.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
tool=${1:-riffcat-core}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
core() { "$tool" --corpus "$work/corpus" "$@"; }

core add --declaration "$here/app-1.json" --world left "$here/left.jsonl"
core add --world right "$here/right.jsonl"

echo "== as stored: calls are not part of a function's digest"
core diff left right --unit app --nodes
echo "== derived: calls count as dependencies"
core derive dependency-structure/1 app --level app/1 --role call
core diff left right --unit 'derive:dependency-structure/1[call]' --nodes
