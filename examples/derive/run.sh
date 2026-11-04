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
cp "$here/app-1.json" "$here/left.jsonl" "$here/right.jsonl" "$work/"
cd "$work"
case $tool in /*) ;; *) tool=$(command -v "$tool") ;; esac
core() { "$tool" --corpus corpus "$@"; }

core add --declaration app-1.json --world left left.jsonl
core add --world right right.jsonl

echo "== as stored: calls are not part of a function's digest"
core diff left right --unit app --nodes
echo "== derived: calls count as dependencies"
core derive dependency-structure/1 app --level app/1 --role call
core diff left right --unit 'derive:dependency-structure/1[call]' --nodes
echo "== the derived units match their inputs"
core derive dependency-structure/1 app --level app/1 --role call --check
echo "== the right file is added again with another constant"
sed 's/"value":200}/"value":300}/' right.jsonl > right.new && mv right.new right.jsonl
core add --world right right.jsonl
core derive dependency-structure/1 app --level app/1 --role call --check || echo "(the check failed, as it should)"
