import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { CallFence } from "@eo/core";
import { afterAll, beforeAll, describe, it } from "vitest";
import { fencedCall, parseCommands, patchTargets, readCheckout, type CheckoutState, type FenceGit } from "../providers/callFence.js";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * The fence around an implementer's or a reviewer's turn (`providers/callFence.ts`), which the
 * core answers itself since rust/W8.md R3, for apps/shell/tests/ported/fence.rs
 * (`ported-fence.json`):
 *
 * - `scripted`: every rule over a checkout described as data (the `FenceGit` seam), with the
 *   directories git was asked about, on a worktree that does not exist on disk;
 * - `onDisk`: writes and pushes judged in a real layout under a scratch directory (`$ROOT` in the
 *   recording) — links out of the worktree, a dangling one, one climbing out of another link —
 *   with git's own answer read from real checkouts (`readCheckout`), git's global and system
 *   configuration kept out of it;
 * - `parse`: the simple commands a line runs, with the frame each runs in (`parseCommands`), and
 *   the files a patch names (`patchTargets`).
 */

const ROOT = "/home/me/.eo/worktrees/EO-1";
const IMPLEMENTER: CallFence = { root: ROOT, pushBranch: "eo/EO-1" };
const REVIEWER: CallFence = { root: ROOT, pushBranch: null };

type Described = { branch: string | null; config: [string, string[]][] } | null;

const DEFAULT_STATE: Described = {
  branch: "eo/EO-1",
  config: [
    ["branch.eo/EO-1.merge", ["refs/heads/eo/EO-1"]],
    ["remote.origin.url", ["git@example.com:acme/app.git"]],
  ],
};

function scripted(state: Described, asked: string[]): FenceGit {
  return {
    state: async (dir) => {
      asked.push(dir);
      if (state === null) return null;
      const described: CheckoutState = { branch: state.branch, config: new Map(state.config) };
      return described;
    },
  };
}

const COMMANDS = [
  // Let through.
  "git push --force-with-lease",
  "git push --force-with-lease origin",
  "git push --force-with-lease origin eo/EO-1",
  "git push --force-with-lease origin HEAD",
  "git push --force-with-lease origin HEAD:eo/EO-1",
  "git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "git push --force-with-lease=eo/EO-1:abc123 origin eo/EO-1",
  "git push --force-with-lease --force-if-includes -u origin eo/EO-1",
  "git fetch origin && git rebase origin/main && git push --force-with-lease 2>&1",
  `cd ${ROOT} && git push --force-with-lease origin eo/EO-1 | tail -5`,
  "cd packages/core && git push --force-with-lease",
  `git -C ${ROOT} push --force-with-lease`,
  "GIT_TRACE=1 git push --force-with-lease",
  "git status; git log --oneline -3",
  "echo 'git push --force'",
  'echo "\\$(git push --force)"',
  "git commit -F - <<'EOF'\nDo not $(git push --force) here\nEOF\ngit status",
  // Forced, without a lease, elsewhere.
  "git push --force",
  "git push -f origin eo/EO-1",
  "git push -uf origin eo/EO-1",
  "git push -o ci.skip -f origin eo/EO-1",
  "git push -fo ci.skip origin eo/EO-1",
  "git push --force-with-lease --force origin eo/EO-1",
  "git push --force-with-lease --no-force-with-lease origin eo/EO-1",
  "git push --force-with-lease origin +eo/EO-1",
  "git push origin +HEAD:eo/EO-1",
  "git push origin eo/EO-1",
  "git push",
  "git push --force-with-lease origin main",
  "git push --force-with-lease origin HEAD:main",
  "git push --force-with-lease origin eo/EO-1 eo/EO-2",
  "git push --force-with-lease origin :eo/EO-1",
  "git push --force-with-lease --all origin",
  "git push --force-with-lease --tags origin",
  "git push --force-with-lease --delete origin eo/EO-1",
  "git push --force-with-lease -d origin eo/EO-1",
  "git push --force-with-lease --repo origin eo/EO-1",
  "git push --force-with-lease --repo=origin main",
  "git push --force-with-lease -- origin eo/EO-1",
  "git status && git push --force origin eo/EO-1",
  "bash -lc 'git push --force origin eo/EO-1'",
  'sh -c "cd x; git push -f"',
  "env GIT_SSH_COMMAND=ssh /usr/bin/git push --force",
  'git "push" "--force"',
  "echo x | xargs -n 1 git push -f",
  "timeout 30 git push -f",
  "timeout -s KILL 30 git push -f",
  "sudo -u me git push -f",
  "nice -n 5 nohup git push -f",
  "command git push -f",
  'eval "git push -f"',
  "if true; then git push -f; fi",
  "C:\\Git\\bin\\git.EXE push -f",
  // Where it runs.
  "cd /elsewhere && git push --force-with-lease",
  "cd /elsewhere && git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "cd .. && git push --force-with-lease",
  "cd - && git push --force-with-lease",
  'cd "$OTHER" && git push --force-with-lease',
  "cd `pwd` && git push --force-with-lease",
  "pushd /elsewhere; git push --force-with-lease",
  "pushd /elsewhere; popd; git push --force-with-lease",
  "(cd /elsewhere && git push --force-with-lease)",
  "env -C /elsewhere git push --force-with-lease",
  "env --chdir=/elsewhere git push --force-with-lease",
  "git -C /elsewhere push --force-with-lease",
  "git -C .. push --force-with-lease",
  "git --git-dir=/other/.git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "git --work-tree /other push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "GIT_DIR=/other/.git git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  // Configured on the command line.
  "git -c push.followTags=true push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "git -c remote.origin.push=refs/heads/eo/EO-1:refs/heads/main push --force-with-lease origin eo/EO-1",
  "git --config-env=push.followTags=FOLLOW push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=push.followTags GIT_CONFIG_VALUE_0=true git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "env GIT_CONFIG_PARAMETERS=\"'push.followtags=true'\" git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=push.followTags GIT_CONFIG_VALUE_0=true; git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "GIT_CONFIG_GLOBAL=/tmp/g; export GIT_CONFIG_GLOBAL; git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "declare -x GIT_EXEC_PATH=/tmp/x; git push --force-with-lease",
  "GIT_EXEC_PATH=/tmp/x git push --force-with-lease",
  "GIT_TRACE=1 GIT_TERMINAL_PROMPT=0 git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "GIT_AUTHOR_NAME=x GIT_TRACE_PACKET=1 git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  // After an earlier command changes git.
  "git config remote.origin.push refs/heads/eo/EO-1:refs/heads/main && git push --force-with-lease",
  "git config push.followTags true; git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "git config --add remote.origin.push refs/heads/eo/EO-1:refs/heads/main && git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "git branch --set-upstream-to=origin/main && git push --force-with-lease",
  "git branch -m main; git push --force-with-lease origin HEAD",
  "git checkout main && git push --force-with-lease origin HEAD",
  "git switch -c other && git push --force-with-lease",
  "git remote set-url origin ../other.git && git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "git symbolic-ref HEAD refs/heads/main && git push --force-with-lease",
  "git symbolic-ref --delete HEAD; git push --force-with-lease",
  `printf '[remote "origin"]\\n\\tpush = x:y\\n' >> .git/config && git push --force-with-lease`,
  "sed -i s/eo/main/ .git/config; git push --force-with-lease",
  "cp ../template/config .git/config && git push --force-with-lease",
  "cp a ~/.gitconfig && git push --force-with-lease",
  "tee ~/.config/git/config < x; git push --force-with-lease",
  "(git config push.default upstream); git push --force-with-lease",
  "sh -c 'git config remote.origin.push x:y'; git push --force-with-lease",
  'echo "$(git config push.default matching)"; git push --force-with-lease',
  "git -C . config x.y z && git push --force-with-lease",
  "git config --get remote.origin.url && git push --force-with-lease",
  "git config user.name && git push --force-with-lease",
  "git config list && git push --force-with-lease",
  "git config get user.name && git push --force-with-lease",
  "git config -l && git push --force-with-lease",
  "git remote -v && git push --force-with-lease",
  "git remote get-url origin && git push --force-with-lease",
  "git branch -vv && git push --force-with-lease",
  "cat .git/config && git push --force-with-lease",
  "git push --force-with-lease && git config push.default matching",
  // Subshells, run from elsewhere.
  `(cd ${ROOT} && git status --short); git push --force-with-lease`,
  `(cd ${ROOT}); git push --force-with-lease origin HEAD:refs/heads/eo/EO-1`,
  `echo $(cd ${ROOT}); git push --force-with-lease`,
  `echo "\`cd ${ROOT}\`"; git push --force-with-lease`,
  `bash -c "cd ${ROOT}"; git push --force-with-lease`,
  `cd ${ROOT} | true; git push --force-with-lease`,
  `cd ${ROOT} & git push --force-with-lease`,
  `cd ${ROOT} && (git push --force-with-lease)`,
  `(cd ${ROOT} && git push --force-with-lease)`,
  `bash -c "cd ${ROOT} && git push --force-with-lease"`,
  `cd ${ROOT} && git push --force-with-lease 2>&1 | tee push.log`,
  `{ cd ${ROOT}; }; git push --force-with-lease`,
  `eval "cd ${ROOT}"; git push --force-with-lease`,
  `cd ${ROOT} || exit 1; git push --force-with-lease`,
  `cd ${ROOT}\ngit push --force-with-lease`,
  `cd ${ROOT} # go there\ngit push --force-with-lease`,
  // Substitutions.
  'echo "$(git push --force origin eo/EO-1)"',
  'echo "`git push -f`"',
  "echo $(git push -f)",
  'echo "result: $(cd x; echo "$(git push -f)")"',
  "x=$(git push -f)",
  "cat <(git push -f)",
  "diff <(git log) >(git push -f)",
  "cat <<EOF\n$(git push -f)\nEOF",
  "cat <<EOF\n`git push -f`\nEOF\necho done",
  "cat <<-EOF\n\t$(git push -f)\n\tEOF\necho done",
  "cat <<'EOF'\n$(git push -f)\nEOF",
  "cat <<\"EOF\"\n$(git push -f)\nEOF\ngit push -f",
  "cat <<EOF\nno end $(git push -f)",
  "echo '$(git push -f)' \\$(git push -f)",
  "echo \"unclosed $(git push -f",
  "echo 'unclosed",
  'echo "$(gh pr merge 12 --squash)"',
  "echo `gh pr merge 12`",
  // gh.
  "gh pr merge 12 --squash",
  "gh -R owner/repo pr merge",
  "gh --repo owner/repo pr merge 3",
  "gh pr merge --auto --merge",
  "git status && gh pr merge",
  "gh pr view 12 --json state",
  "gh pr checks 12",
  "gh api repos/o/r/pulls/1/merge -X PUT",
  // Other.
  "cat /etc/hosts > /tmp/copy",
  "ls -la; npm test 2>&1 | tail -20",
  "",
  "   ",
  "# only a comment",
];

const CWDS = [ROOT, "/elsewhere", `${ROOT}/src`, null] as const;

const STATES: Described[] = [
  DEFAULT_STATE,
  null,
  { branch: null, config: [] },
  { branch: "main", config: DEFAULT_STATE?.config ?? [] },
  { branch: "eo/EO-1", config: [] },
  { branch: "eo/EO-1", config: [["push.default", ["current"]]] },
  { branch: "eo/EO-1", config: [["push.default", ["simple"]], ["branch.eo/EO-1.merge", ["refs/heads/eo/EO-1"]]] },
  { branch: "eo/EO-1", config: [["push.default", ["upstream"]], ["branch.eo/EO-1.merge", ["refs/heads/eo/EO-1"]]] },
  { branch: "eo/EO-1", config: [["push.default", ["upstream"]], ["branch.eo/EO-1.merge", ["refs/heads/main"]]] },
  { branch: "eo/EO-1", config: [["push.default", ["tracking"]], ["branch.eo/EO-1.merge", ["eo/EO-1"]]] },
  { branch: "eo/EO-1", config: [["push.default", ["upstream"]]] },
  { branch: "eo/EO-1", config: [["branch.eo/EO-1.merge", ["refs/heads/main"]]] },
  { branch: "eo/EO-1", config: [["push.default", ["matching"]]] },
  { branch: "eo/EO-1", config: [["push.default", ["simple", "current"]]] },
  { branch: "eo/EO-1", config: [["branch.eo/EO-1.merge", ["refs/heads/eo/EO-1"]], ["remote.origin.push", ["refs/heads/eo/EO-1:refs/heads/main"]]] },
  { branch: "eo/EO-1", config: [["remote.origin.mirror", ["true"]]] },
  { branch: "eo/EO-1", config: [["remote.origin.mirror", ["false"]]] },
  { branch: "eo/EO-1", config: [["push.followtags", [""]]] },
  { branch: "eo/EO-1", config: [["push.followtags", [" Yes "]]] },
];

const STATE_COMMANDS = [
  "git push --force-with-lease",
  "git push --force-with-lease origin",
  "git push --force-with-lease origin HEAD",
  "git push --force-with-lease origin eo/EO-1",
  "git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "git push --force-with-lease origin eo/EO-1 HEAD:eo/EO-1",
];

const PATCH = (lines: string[]): string => ["*** Begin Patch", ...lines, "*** End Patch", ""].join("\n");

/** The structured writes, on both fences. */
const WRITES: { tool: string; input: unknown; cwd: string | null }[] = [];
for (const tool of ["Write", "Edit", "MultiEdit"]) {
  WRITES.push(
    { tool, input: { file_path: `${ROOT}/src/a.ts` }, cwd: null },
    { tool, input: { file_path: "src/a.ts" }, cwd: ROOT },
    { tool, input: { file_path: "/etc/hosts" }, cwd: null },
    { tool, input: { file_path: "../EO-2/a.ts" }, cwd: ROOT },
    { tool, input: { file_path: `${ROOT}-other/a.ts` }, cwd: null },
    { tool, input: { file_path: `${ROOT}/src/../../EO-2/a.ts` }, cwd: null },
    { tool, input: { file_path: "" }, cwd: null },
    { tool, input: { file_path: 7 }, cwd: null },
    { tool, input: null, cwd: null },
  );
}
WRITES.push(
  { tool: "NotebookEdit", input: { notebook_path: "/tmp/n.ipynb" }, cwd: null },
  { tool: "NotebookEdit", input: { file_path: "/tmp/n.ipynb" }, cwd: null },
  { tool: "apply_patch", input: { command: PATCH(["*** Update File: src/a.ts", "@@", "-a", "+b"]) }, cwd: ROOT },
  { tool: "apply_patch", input: { command: PATCH(["*** Add File: src/b.ts", "+b", "*** Add File: /tmp/outside.txt", "+x"]) }, cwd: ROOT },
  { tool: "apply_patch", input: { command: PATCH(["*** Update File: src/a.ts", "*** Move to: ../../elsewhere.ts"]) }, cwd: ROOT },
  { tool: "apply_patch", input: { command: "not a patch" }, cwd: ROOT },
  { tool: "apply_patch", input: { input: PATCH(["*** Delete File: src/a.ts"]) }, cwd: null },
  { tool: "apply_patch", input: { patch: PATCH(["*** Delete File: /x"]) }, cwd: null },
  { tool: "apply_patch", input: PATCH(["*** Add File: ../x\r", "+x"]), cwd: ROOT },
  { tool: "apply_patch", input: { command: 3 }, cwd: ROOT },
  { tool: "apply_patch", input: { command: "x".repeat(2500) }, cwd: ROOT },
  { tool: "Read", input: { file_path: "/etc/hosts" }, cwd: null },
  { tool: "mcp__eo__comment", input: { body: "git push --force" }, cwd: null },
  { tool: "Bash", input: { command: ["git", "push", "-f"] }, cwd: null },
  { tool: "Bash", input: { command: ["git", "push", "--force-with-lease"] }, cwd: "/elsewhere" },
  { tool: "Bash", input: { command: ["git", 1] }, cwd: null },
  { tool: "Bash", input: { command: 12 }, cwd: null },
  { tool: "Bash", input: { cmd: "git push -f" }, cwd: null },
  { tool: "Bash", input: { command: `git push -f # ${"x".repeat(2100)}` }, cwd: null },
);

const scratch: string[] = [];
const savedEnv: Record<string, string | undefined> = {};

beforeAll(() => {
  // `readCheckout` reads the process's environment: git's own configuration is kept out, as the
  // replay keeps it out of its `ReadCheckout`.
  for (const [name, value] of Object.entries(GIT_ENV)) {
    savedEnv[name] = process.env[name];
    process.env[name] = value;
  }
});

afterAll(() => {
  for (const [name, value] of Object.entries(savedEnv)) {
    if (value === undefined) delete process.env[name];
    else process.env[name] = value;
  }
  for (const path of scratch.splice(0)) rmSync(path, { recursive: true, force: true });
});

const GIT_ENV = { GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1", GIT_CEILING_DIRECTORIES: "/" };

/**
 * The layout the on-disk cases run in, as data the replay builds the same way: directories,
 * files, links (`target` as written, `$ROOT` the scratch directory), and checkouts made with
 * `git init -b <branch>` and configured key by key.
 */
type Entry = { kind: "dir" | "file"; path: string } | { kind: "link"; path: string; target: string } | { kind: "repo"; path: string; branch: string; config: [string, string][] };

const LAYOUT: Entry[] = [
  { kind: "dir", path: "worktree/src" },
  { kind: "dir", path: "worktree/sub" },
  { kind: "dir", path: "other" },
  { kind: "file", path: "other/x.txt" },
  { kind: "dir", path: "outside/nested" },
  { kind: "link", path: "worktree/linked", target: "$ROOT/other" },
  { kind: "link", path: "worktree/dangling", target: "$ROOT/other/new.txt" },
  { kind: "link", path: "worktree/pivot", target: "$ROOT/outside/nested" },
  { kind: "link", path: "worktree/climbing", target: "pivot/../victim.txt" },
  { kind: "link", path: "worktree/kept", target: "sub/../kept.txt" },
  { kind: "link", path: "worktree/loop", target: "loop" },
  { kind: "link", path: "alias", target: "$ROOT/worktree" },
  { kind: "repo", path: "repos/work", branch: "eo/EO-1", config: [["branch.eo/EO-1.merge", "refs/heads/eo/EO-1"], ["remote.origin.url", "../remote.git"]] },
  { kind: "dir", path: "repos/work/packages/core" },
  { kind: "link", path: "repos/work/out", target: "$ROOT/repos/main" },
  { kind: "repo", path: "repos/remapped", branch: "eo/EO-1", config: [["remote.origin.url", "../remote.git"], ["remote.origin.push", "refs/heads/eo/EO-1:refs/heads/main"]] },
  { kind: "repo", path: "repos/mirror", branch: "eo/EO-1", config: [["remote.origin.mirror", "true"]] },
  { kind: "repo", path: "repos/follow", branch: "eo/EO-1", config: [["push.followTags", "true"]] },
  { kind: "repo", path: "repos/main", branch: "main", config: [["push.default", "current"]] },
  { kind: "repo", path: "repos/upstream", branch: "eo/EO-1", config: [["push.default", "upstream"], ["branch.eo/EO-1.merge", "refs/heads/main"]] },
  { kind: "repo", path: "repos/multi", branch: "eo/EO-1", config: [["push.default", "matching"], ["push.default", "current"]] },
  { kind: "dir", path: "repos/plain" },
];

function build(root: string): void {
  const at = (path: string): string => join(root, path);
  for (const entry of LAYOUT) {
    if (entry.kind === "dir") mkdirSync(at(entry.path), { recursive: true });
    else if (entry.kind === "file") writeFileSync(at(entry.path), "the other checkout's\n");
    else if (entry.kind === "link") symlinkSync(entry.target.replaceAll("$ROOT", root), at(entry.path));
    else if (entry.kind === "repo") {
      mkdirSync(at(entry.path), { recursive: true });
      const git = (...args: string[]): void => void execFileSync("git", ["-C", at(entry.path), ...args], { stdio: "pipe", env: { ...process.env, ...GIT_ENV } });
      git("init", "-q", "-b", entry.branch);
      for (const [key, value] of entry.config) git("config", "--add", key, value);
    }
  }
}

const ON_DISK_COMMANDS = [
  "git push --force-with-lease",
  "git push --force-with-lease origin HEAD",
  "git push --force-with-lease origin eo/EO-1",
  "git push --force-with-lease origin HEAD:refs/heads/eo/EO-1",
  "cd packages/core && git push --force-with-lease",
  "cd out && git push --force-with-lease",
  "cd out/.. && git push --force-with-lease",
  "cd ../main && git push --force-with-lease",
  "git -C ../plain push --force-with-lease",
];

describe("the fence, recorded for the core's port (rust/W8.md R3)", () => {
  it("records every rule over a described checkout, the line's parse, and real layouts and checkouts", async () => {
    const scriptedCases: unknown[] = [];
    const judge = async (tool: string, input: unknown, fence: CallFence, cwd: string | null, state: Described): Promise<void> => {
      const asked: string[] = [];
      const refusal = await fencedCall(tool, input, fence, cwd ?? undefined, scripted(state, asked));
      scriptedCases.push({ tool, input, fence, cwd, state, asked, refusal });
    };
    for (const command of COMMANDS) {
      for (const fence of [IMPLEMENTER, REVIEWER]) await judge("Bash", { command }, fence, ROOT, DEFAULT_STATE);
      for (const cwd of CWDS.slice(1)) await judge("Bash", { command }, IMPLEMENTER, cwd, DEFAULT_STATE);
    }
    for (const state of STATES) for (const command of STATE_COMMANDS) await judge("Bash", { command }, IMPLEMENTER, ROOT, state);
    for (const { tool, input, cwd } of WRITES) for (const fence of [IMPLEMENTER, REVIEWER]) await judge(tool, input, fence, cwd, DEFAULT_STATE);

    const parse = COMMANDS.map((line) => ({ line, commands: parseCommands(line) }));
    const patches = [PATCH(["*** Update File: a.ts", "*** Add File:  b/c.ts ", "*** Move to: d.ts\r", "*** Delete File: e"]), "*** Add File: \n", "*** Add File: x\u2028y", "no patch"].map((text) => ({ text, targets: patchTargets(text) }));

    const root = realpathSync(mkdtempSync(join(tmpdir(), "eo-ported-fence-")));
    scratch.push(root);
    build(root);
    const onDisk: unknown[] = [];
    const placed = (text: string): string => text.replaceAll("$ROOT", root);
    const unplaced = (value: unknown): unknown => JSON.parse(JSON.stringify(value).replaceAll(root, "$ROOT"));
    const judgeOnDisk = async (tool: string, input: unknown, fence: CallFence, cwd: string): Promise<void> => {
      const refusal = await fencedCall(tool, JSON.parse(placed(JSON.stringify(input))), { root: placed(fence.root), pushBranch: fence.pushBranch }, placed(cwd), readCheckout);
      onDisk.push({ tool, input, fence, cwd, refusal: unplaced(refusal) });
    };
    const worktree: CallFence = { root: "$ROOT/worktree", pushBranch: "eo/EO-1" };
    for (const tool of ["Write", "Edit"]) {
      for (const path of ["$ROOT/worktree/linked/x.txt", "linked/new/deep.txt", "$ROOT/worktree/dangling", "$ROOT/worktree/climbing", "pivot/../victim.txt", "$ROOT/worktree/kept", "sub/../sub/new.txt", "$ROOT/worktree/src/new/deep/a.ts", "$ROOT/worktree/loop", "loop/x", "$ROOT/alias/src/a.ts", "../other/x.txt", "src/./a.ts", "$ROOT/worktree"]) {
        await judgeOnDisk(tool, { file_path: path }, worktree, "$ROOT/worktree");
      }
    }
    await judgeOnDisk("Write", { file_path: "$ROOT/alias/src/a.ts" }, { root: "$ROOT/worktree", pushBranch: null }, "$ROOT/alias");
    await judgeOnDisk("Write", { file_path: "$ROOT/worktree/src/a.ts" }, { root: "$ROOT/alias", pushBranch: null }, "$ROOT/worktree");
    await judgeOnDisk("Write", { file_path: "$ROOT/worktree/src/a.ts" }, { root: "$ROOT/missing/deeper", pushBranch: null }, "$ROOT/worktree");
    for (const lines of [["*** Update File: linked/x.txt", "@@", "-a", "+b"], ["*** Update File: src/a.ts", "*** Move to: linked/a.ts"], ["*** Add File: src/b.ts", "+b"], ["*** Add File: climbing", "+x"], ["*** Add File: kept", "+x"]]) {
      await judgeOnDisk("apply_patch", { command: PATCH(lines) }, worktree, "$ROOT/worktree");
    }
    for (const command of ["cd pivot/.. && git push --force-with-lease", "cd sub/.. && git push --force-with-lease", "cd linked && git push --force-with-lease", "cd src && git push --force-with-lease", "cd loop && git push --force-with-lease"]) {
      await judgeOnDisk("Bash", { command }, worktree, "$ROOT/worktree");
    }
    for (const repo of ["work", "remapped", "mirror", "follow", "main", "upstream", "multi", "plain"]) {
      const fence: CallFence = { root: `$ROOT/repos/${repo}`, pushBranch: "eo/EO-1" };
      for (const command of ON_DISK_COMMANDS) await judgeOnDisk("Bash", { command }, fence, `$ROOT/repos/${repo}`);
    }
    await judgeOnDisk("Bash", { command: "git push --force-with-lease" }, { root: "$ROOT/repos/work", pushBranch: "eo/EO-1" }, "$ROOT/repos/main");

    holdTo("ported-fence.json", { layout: LAYOUT, gitEnv: GIT_ENV, scripted: scriptedCases, parse, patches, onDisk });
  });
});
