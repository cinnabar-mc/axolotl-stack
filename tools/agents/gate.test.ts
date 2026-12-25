import { expect, test } from "bun:test";
import { current, parseCheckout, reasons, type PrState } from "./gate";

const [base, head, merge, other] = ["a", "b", "c", "d"].map((c) => c.repeat(40));

const ready: PrState = {
  state: "OPEN",
  isDraft: false,
  head,
  reviewed: head,
  baseTip: base,
  checks: [{ name: "test", result: "success" }, { name: "mutation-test", result: "skipped" }],
  files: ["crates/unastar/src/lib.rs", ".github/pull_request_template.md"],
  ciReviewed: false,
  built: { base, head, merge },
};

test("a reviewed head that CI built on today's base may merge", () => {
  expect(reasons(ready)).toEqual([]);
});

test.each([
  ["a push after the review", { head: other }, "head moved"],
  ["a base that moved on", { baseTip: other }, "base moved"],
  ["a failed check", { checks: [{ name: "test", result: "failure" }] }, "check test: failure"],
  ["a running check", { checks: [{ name: "test", result: "pending" }] }, "check test: pending"],
  ["a cancelled check", { checks: [{ name: "test", result: "cancelled" }] }, "check test: cancelled"],
  ["no checks at all", { checks: [] }, "no checks ran"],
  ["no finished run", { built: null }, "no finished Test run"],
  ["a build of another head", { built: { base, head: other, merge } }, "CI built head"],
  ["a draft", { isDraft: true }, "draft"],
  ["a closed PR", { state: "CLOSED" }, "CLOSED"],
])("%s blocks the merge", (_, change, reason) => {
  expect(reasons({ ...ready, ...change } as PrState).join("\n")).toContain(reason);
});

test("only a newer check of the same name replaces a cancelled one", () => {
  const run = (id: number, name: string, result: string) => ({ id, name, result });
  expect(current([run(1, "test", "cancelled"), run(2, "test", "success")])).toEqual([{ name: "test", result: "success" }]);
  expect(current([run(1, "test", "cancelled"), run(2, "test", "pending")])).toEqual([{ name: "test", result: "pending" }]);
  for (const kept of [
    [run(1, "test", "success"), run(2, "test", "cancelled")],
    [run(1, "test", "cancelled"), run(2, "lint", "success")],
    [run(1, "test", "failure"), run(2, "test", "success")],
  ]) {
    expect(current(kept)).toEqual(kept.map(({ name, result }) => ({ name, result })));
  }
});

test("a PR that changes its own checks needs someone to have read them", () => {
  for (const file of [".github/workflows/test.yml", ".github/actions/rust-setup/action.yml"]) {
    const pr = { ...ready, files: [file] };
    expect(reasons(pr).join("\n")).toContain("changes its own checks");
    expect(reasons({ ...pr, ciReviewed: true })).toEqual([]);
  }
});

const checkout = (merged: string, into = base) => [
  `2026-11-18T17:07:25.3Z [command]/usr/bin/git fetch --depth=1 origin +${merge}:refs/remotes/pull/127/merge`,
  `2026-11-18T17:07:28.5Z HEAD is now at ${merged} Merge ${head} into ${into}`,
].join("\r\n");

test("the checkout step says which merge was built, and later output cannot override it", () => {
  const log = `${checkout("ccccccc")}\r\n${checkout("ccccccc", other)}`;
  expect(parseCheckout(log)).toEqual({ merge, head, base });
});

test("a log without a matching merge checkout says nothing", () => {
  expect(parseCheckout("HEAD is now at ccccccc some commit")).toBeNull();
  expect(parseCheckout(checkout("ddddddd"))).toBeNull();
});
