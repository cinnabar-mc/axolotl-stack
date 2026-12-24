#!/usr/bin/env bash
# Does a regression test really catch the bug? Runs it on a commit (green: must pass) and again with
# the fixed files put back to the base (red: must fail, and not because it no longer compiles).
#
#   tools/agents/red-green.sh <commit> <base> <crate> <test> <fixed-file>...
#
# <test> is the full name `cargo test` prints, such as `chunks::tests::far_columns_are_refused`; only
# that test counts, not others whose names contain it.
# A test behind a feature needs it named: CARGO_ARGS="--features discovery" tools/agents/red-green.sh ...
#
# Works in its own checkout, .cache/red-green, and never touches yours. It compiles, so run one at a
# time. When the test sits in the same file as the fix, the old file has no test to run: this says so,
# and you undo only the fix by hand. Workflow: docs/guides/agent-workflow.md.
set -euo pipefail

fail() { echo "RED-GREEN FAIL: $*" >&2; exit 1; }
[[ $# -ge 5 ]] || fail "usage: red-green.sh <commit> <base> <crate> <test> <fixed-file>..."

root=$(git rev-parse --show-toplevel)
commit=$(git rev-parse --verify --quiet "$1^{commit}") || fail "no commit $1"
base=$(git merge-base "$2" "$commit") || fail "no merge base of $2 and $1"
crate=$3 name=$4; shift 4

wt=$root/.cache/red-green
log=$(mktemp)
cleanup() { git -C "$root" worktree remove --force "$wt" 2>/dev/null || true; rm -f "$log"; }
trap cleanup EXIT
git -C "$root" worktree remove --force "$wt" 2>/dev/null || true
git -C "$root" worktree add --quiet --detach "$wt" "$commit"
cd "$wt"
# Build data lives in submodules; take them from this clone instead of the network.
while read -r _ path; do
  key=$(git config -f .gitmodules --name-only --get-regexp '\.path$' "^$path\$" | head -n 1); key=${key%.path}
  if [[ -e $root/$path/.git ]]; then
    git -c protocol.file.allow=always -c "$key.url=$root/$path" submodule --quiet update --init -- "$path"
  fi
done < <(git config -f .gitmodules --get-regexp '\.path$' 2>/dev/null || true)

# Runs the test and prints what happened to it: ok, FAILED, aborted (it started and took the process
# down, as a stack overflow does) or missing. One thread, so that an abort is this test's.
outcome() {
  cargo test -p "$crate" --locked ${CARGO_ARGS:-} -- --exact "$name" --test-threads=1 >"$log" 2>&1 || true
  tail -n 25 "$log" >&2
  awk -v want="$name" '
    $1 == "test" && $2 == want { started = 1; if ($NF == "ok" || $NF == "FAILED") result = $NF }
    # Output of the test itself can sit between its name and its result.
    started && !result && ($0 == "ok" || $0 == "FAILED") { result = $0 }
    /process didn.t exit successfully/ { died = 1 }
    END { print result ? result : started && died ? "aborted" : "missing" }' "$log"
}

green=$(outcome)
[[ $green != missing ]] || fail "green: $crate has no test named '$name' (give its full path)"
[[ $green == ok ]] || fail "green: the test does not pass on $commit ($green)"

for file in "$@"; do
  if git cat-file -e "$base:$file" 2>/dev/null; then git checkout --quiet "$base" -- "$file"
  else git rm --quiet --force -- "$file"; fi
done
if cargo test -p "$crate" --locked ${CARGO_ARGS:-} --no-run >"$log" 2>&1; then :; else
  tail -n 30 "$log" >&2
  fail "red: does not compile without the fix, which proves nothing; undo only the fix by hand"
fi
red=$(outcome)
case $red in
  FAILED | aborted) echo "RED-GREEN PASS commit=$commit base=$base test=$crate::$name red=$red" ;;
  ok) fail "red: the test still passes without the fix" ;;
  *) fail "red: the test is gone with the fix; it sits in a reverted file" ;;
esac
