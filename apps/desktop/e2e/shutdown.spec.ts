import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "@playwright/test";
import { attachRepository, closeApp, homeEnv, launchApp } from "./support/app.js";
import { expect } from "./support/expect.js";
import { appExited, cannotAnswerQuit, closeAnswering } from "./support/quit.js";
import { seedItem } from "./support/seed.js";

/**
 * Closing EO while an agent works (rust/eo-core/src/core/quit.rs): the
 * question is asked, "Keep EO open" keeps it open, and "Close when finished"
 * lets the agent finish and then exits. The question is the shell's native
 * dialog, found by its title and answered through the keyboard
 * (`support/quit.ts`), so a close that asks nothing fails there by name.
 */
test("an active agent warns on close, stays open on Keep, and drains before closing", async () => {
  const cannot = cannotAnswerQuit();
  test.skip(cannot !== null, cannot ?? "");
  const scratch = mkdtempSync(path.join(tmpdir(), "eo e2e shutdown "));
  const home = path.join(scratch, "home");
  const repoPath = path.join(scratch, "the repo");
  mkdirSync(home, { recursive: true });
  mkdirSync(repoPath, { recursive: true });

  const git = (...args: string[]) => execFileSync("git", args, { cwd: repoPath, encoding: "utf8" });
  git("init", "-b", "main");
  git("config", "user.email", "eo@example.com");
  git("config", "user.name", "EO E2E");
  git("config", "commit.gpgsign", "false");
  writeFileSync(path.join(repoPath, "README.md"), "# fixture\n");
  git("add", "-A");
  git("commit", "-m", "initial");

  const { app, window } = await launchApp(homeEnv(home, { EO_E2E_AGENT_DELAY_MS: "3000" }));

  try {
    await attachRepository(window, repoPath);
    await expect(window.getByRole("button", { name: "Switch project" })).toContainText("the repo", { timeout: 10_000 });

    // Seeded rather than typed in: the form that used to create an item
    // is gone, and the two doors that remain (the assistant, Jira) each need a
    // fixture heavier than what this spec is about.
    // Straight onto the step that dispatches an agent: the built-in that
    // prepares the worktree would otherwise have to run first, and this
    // spec is about what happens while an agent is working.
    seedItem(home, { title: "Close safely", stepId: "todo", branch: "eo/seeded" });
    await window.reload();
    await window.waitForLoadState("domcontentloaded");

    // Longer than the default poll: new work now passes through the
    // built-in step that prepares the worktree before any agent runs, so
    // the first *agent* run is one tick further away than it used to be.
    await expect
      .poll(
        async () => {
          const result = await window.evaluate(() => window.eo.ipc.invoke("engine:status", undefined));
          return result.ok ? result.data.activeRunCount : 0;
        },
        { timeout: 20_000 },
      )
      .toBe(1);

    // "Keep EO open": the question is asked, and the window stays. Asserted on
    // the chrome rather than on an item, since the window staying up is the claim.
    await closeAnswering(window, "Keep EO open");
    await expect(window.getByRole("button", { name: "Switch project" })).toBeVisible();
    expect(appExited(app)).toBe(false);

    // "Close when finished": the agent drains, and then EO exits.
    await closeAnswering(window, "Close when finished");
    await expect.poll(() => appExited(app), { timeout: 20_000 }).toBe(true);
  } finally {
    await closeApp(app);
    rmSync(scratch, { recursive: true, force: true });
  }
});
