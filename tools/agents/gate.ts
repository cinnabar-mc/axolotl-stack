// The merge gate, checked from outside: did CI build exactly what a merge would land?
//
//   bun tools/agents/gate.ts pr <number> <reviewed-sha>
//       Before merging. Passes when the PR's head is the reviewed commit, every check on it
//       succeeded, and CI built that head merged into today's base branch.
//   bun tools/agents/gate.ts landed <number> <tree>
//       After merging. Passes when the PR is merged and its merge commit has the gated tree.
//
// Prints one `GATE PASS` or `LANDED` line and exits 0, or says why not and exits 1. It only
// reads. Workflow: docs/guides/agent-workflow.md.

/** The merge of a PR into its base that a CI run checked out. */
export interface Built {
  merge: string;
  head: string;
  base: string;
}

export interface Check {
  name: string;
  /** Lower case: success, failure, skipped, ... or "pending". */
  result: string;
}

export interface PrState {
  state: string;
  isDraft: boolean;
  head: string;
  reviewed: string;
  /** Tip of the base branch now. */
  baseTip: string;
  checks: Check[];
  built: Built | null;
}

const SHA = "[0-9a-f]{40}";

/**
 * What a job of a `pull_request` run built, from its log. GitHub makes the merge commit when the run
 * starts and never reports it in the API, but the checkout step prints it. The first match counts:
 * checkout runs before anything from the PR can print.
 */
export function parseCheckout(log: string): Built | null {
  const fetched = log.match(new RegExp(`\\+(${SHA}):refs/remotes/pull/\\d+/merge`));
  const merged = log.match(new RegExp(`HEAD is now at ([0-9a-f]+) Merge (${SHA}) into (${SHA})`));
  if (!fetched || !merged || !fetched[1].startsWith(merged[1])) return null;
  return { merge: fetched[1], head: merged[2], base: merged[3] };
}

/** Every reason this PR must not merge yet; empty when it may. */
export function reasons(pr: PrState): string[] {
  const out: string[] = [];
  if (pr.state !== "OPEN") out.push(`the PR is ${pr.state}`);
  if (pr.isDraft) out.push("the PR is a draft");
  if (pr.head !== pr.reviewed) out.push(`head moved: reviewed ${pr.reviewed}, now ${pr.head}`);
  if (pr.checks.length === 0) out.push("no checks ran on this head");
  for (const check of pr.checks) {
    if (!["success", "skipped", "neutral"].includes(check.result)) out.push(`check ${check.name}: ${check.result}`);
  }
  if (!pr.built) {
    out.push("no finished Test run on this head says what it built");
  } else {
    if (pr.built.head !== pr.head) out.push(`CI built head ${pr.built.head}`);
    if (pr.built.base !== pr.baseTip) {
      out.push(`base moved: CI built on ${pr.built.base}, now ${pr.baseTip}; merge the base in and let CI run again`);
    }
  }
  return out;
}

function run(cmd: string[]): string {
  const result = Bun.spawnSync(cmd, { stdout: "pipe", stderr: "pipe" });
  if (result.exitCode !== 0) {
    throw new Error(`\`${cmd.slice(0, 3).join(" ")}\` exited ${result.exitCode}: ${result.stderr.toString().trim()}`);
  }
  return result.stdout.toString();
}

const json = (cmd: string[]) => JSON.parse(run(cmd));

function checkPr(number: string, reviewed: string): number {
  const repo = json(["gh", "repo", "view", "--json", "nameWithOwner"]).nameWithOwner;
  const pr = json(["gh", "pr", "view", number, "--json", "state,isDraft,headRefOid,baseRefName,files"]);
  const baseTip = json(["gh", "api", `repos/${repo}/git/ref/heads/${pr.baseRefName}`]).object.sha;
  const runs = run([
    "gh", "api", "--paginate", `repos/${repo}/commits/${pr.headRefOid}/check-runs?filter=latest&per_page=100`,
    "--jq", ".check_runs[] | {name, result: (.conclusion // \"pending\")}",
  ]).split("\n").filter(Boolean).map((line) => JSON.parse(line));

  // Every job of a run builds the same merge commit, so one log is enough. A head can have several
  // runs (reopened, retargeted): take the newest.
  const testRun = json(["gh", "api", `repos/${repo}/actions/workflows/test.yml/runs?head_sha=${pr.headRefOid}&event=pull_request`])
    .workflow_runs.sort((a: { id: number }, b: { id: number }) => b.id - a.id)[0];
  let built: Built | null = null;
  if (testRun?.conclusion === "success") {
    const jobs = json(["gh", "api", `repos/${repo}/actions/runs/${testRun.id}/jobs`]).jobs;
    const job = jobs.find((job: { conclusion: string }) => job.conclusion === "success");
    built = parseCheckout(run(["gh", "api", `repos/${repo}/actions/jobs/${job.id}/logs`]));
  }

  const why = reasons({
    state: pr.state, isDraft: pr.isDraft, head: pr.headRefOid, reviewed, baseTip, checks: runs, built,
  });
  // A PR runs its own copy of the workflow, so a change there can fake the result.
  const workflows = pr.files.map((file: { path: string }) => file.path).filter((path: string) => path.startsWith(".github/"));
  if (workflows.length > 0) console.log(`READ FIRST: this PR changes its own CI: ${workflows.join(", ")}`);
  for (const reason of why) console.error(`NOT YET: ${reason}`);
  if (why.length > 0 || !built) return 1;
  const tree = json(["gh", "api", `repos/${repo}/git/commits/${built.merge}`]).tree.sha;
  console.log(`GATE PASS pr=${number} base=${built.base} head=${built.head} tree=${tree}`);
  return 0;
}

function checkLanded(number: string, tree: string): number {
  const repo = json(["gh", "repo", "view", "--json", "nameWithOwner"]).nameWithOwner;
  const pr = json(["gh", "pr", "view", number, "--json", "state,mergeCommit"]);
  // `gh pr merge` can exit 0 for a merge that is only queued.
  if (pr.state !== "MERGED" || !pr.mergeCommit) {
    console.error(`NOT MERGED: the PR is ${pr.state}; keep its branch`);
    return 1;
  }
  const commit = pr.mergeCommit.oid;
  const landed = json(["gh", "api", `repos/${repo}/git/commits/${commit}`]).tree.sha;
  if (landed !== tree) {
    console.error(`WRONG TREE: ${commit} has tree ${landed}, CI built ${tree}. Something landed in between: watch CI on the branch tip.`);
    return 1;
  }
  console.log(`LANDED pr=${number} commit=${commit} tree=${tree}`);
  return 0;
}

if (import.meta.main) {
  const [mode, number, value, ...rest] = process.argv.slice(2);
  const full = new RegExp(`^${SHA}$`);
  if (!["pr", "landed"].includes(mode) || !/^\d+$/.test(number ?? "") || !full.test(value ?? "") || rest.length > 0) {
    console.error("usage: gate.ts pr <number> <reviewed-sha> | gate.ts landed <number> <tree>   (full 40-character ids)");
    process.exit(2);
  }
  try {
    process.exit(mode === "pr" ? checkPr(number, value) : checkLanded(number, value));
  } catch (error) {
    console.error(`GATE ERROR: ${error instanceof Error ? error.message : error}`);
    process.exit(1);
  }
}
