#!/usr/bin/env bash
# Does a regression test really catch the bug? Runs it on a commit (green: must pass) and again with
# the fixed files put back to the base (red: must fail, and not because it no longer compiles).
#
#   tools/agents/red-green.sh <commit> <base> <crate> <test-name> <fixed-file>...
#
# Works in its own checkout, .cache/red-green, and never touches yours. It compiles, so run one at a
# time. When the test sits in the same file as the fix, the old file has no test to run: this says so,
# and you undo only the fix by hand. Workflow: docs/guides/agent-workflow.md.
set -euo pipefail

fail() { echo "RED-GREEN FAIL: $*" >&2; exit 1; }
[[ $# -ge 5 ]] || fail "usage: red-green.sh <commit> <base> <crate> <test-name> <fixed-file>..."

root=$(git rev-parse --show-toplevel)
commit=$(git rev-parse --verify --quiet "$1^{commit}") || fail "no commit $1"
base=$(git merge-base "$2" "$commit") || fail "no merge base of $2 and $1"
crate=$3 name=$4; shift 4

wt=$root/.cache/red-green
log=$(mktemp)
cleanup() { git -C "$root" worktree remove --force "$wt" 2>/dev/null || true; rm -f "$log"; }
trap cleanup EXIT
git -C "$root" worktree remove --force "$wt" 2>/dev/null || true
git -C "$root" worktree prune
git -C "$root" worktree add --quiet --detach "$wt" "$commit"
cd "$wt"
# Build data lives in submodules; take them from this clone instead of the network.
while read -r _ path; do
  key=$(git config -f .gitmodules --name-only --get-regexp '\.path$' "^$path\$" | head -n 1); key=${key%.path}
  if [[ -d $root/$path/.git || -f $root/$path/.git ]]; then
    git -c protocol.file.allow=always -c "submodule.$key.url=$root/$path" submodule --quiet update --init -- "$path"
  fi
done < <(git config -f .gitmodules --get-regexp '\.path$' 2>/dev/null || true)

run_test() { cargo test -p "$crate" --locked "$name" 2>&1 | tee "$log"; }
ran() { awk '/^test result:/ { n += $4 + $6 } END { print n + 0 }' "$log"; }   # passed + failed

run_test || fail "green: the test does not pass on $commit"
[[ $(ran) -gt 0 ]] || fail "green: no test matches '$name' in $crate"

for file in "$@"; do
  if git cat-file -e "$base:$file" 2>/dev/null; then git checkout --quiet "$base" -- "$file"
  else git rm --quiet --force -- "$file"; fi
done
if cargo test -p "$crate" --locked --no-run >"$log" 2>&1; then :; else
  tail -n 30 "$log" >&2
  fail "red: does not compile without the fix, which proves nothing; undo only the fix by hand"
fi
if run_test; then
  [[ $(ran) -gt 0 ]] || fail "red: the test is gone with the fix; it sits in a reverted file"
  fail "red: the test still passes without the fix"
fi
[[ $(ran) -gt 0 ]] || fail "red: cargo failed without running the test"
echo "RED-GREEN PASS commit=$commit base=$base test=$crate::$name"
