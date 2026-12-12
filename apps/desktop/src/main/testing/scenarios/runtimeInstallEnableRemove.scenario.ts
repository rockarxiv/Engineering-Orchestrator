import type { Scenario } from "./format.js";
import { START } from "./seed.js";

/** What the fake registry publishes as Codex for linux-x64: a launcher for the fake Codex CLI. */
const CODEX = {
  name: "@openai/codex",
  version: "0.171.0-linux-x64",
  unpackedSize: 123_456,
  files: [
    { path: "package.json", mode: 0o644, text: '{ "name": "@openai/codex", "version": "0.171.0-linux-x64" }\n' },
    { path: "vendor/x86_64-unknown-linux-musl/codex/codex", mode: 0o755, text: '#!/bin/sh\nexec node "$FAKE_CODEX" "$@"\n' },
    { path: "README.md", mode: 0o644, text: "Codex, as the scenario's registry publishes it.\n" },
  ],
};

/**
 * EO's managed copy of a runtime through its life (rust/CORE.md W3; A-08): consent given before
 * this launch, so the launch's reconciliation fetches the pinned Codex from the registry,
 * verifies it and unpacks it; the card probes it and describes the download; a sign-in through it
 * opens the person's browser and finishes when the CLI does; disabled, enabled, removed (which
 * revokes the consent), installed again by hand; and a relaunch that finds it current and only
 * tidies. The refusals each channel gives are asked along the way.
 */
export const scenario: Scenario = {
  name: "runtime-install-enable-remove",
  description: "Codex is installed at launch from the registry, probed, described, signed in through, disabled, enabled, removed and installed again, and a relaunch finds it current.",
  liftedFrom: ["ipc/runtimeCommands.test.ts", "runtimes/install.test.ts", "runtimes/resolve.test.ts", "runtimes/signIn.test.ts", "runtimes/wiring.test.ts"],
  start: START,
  seed: [],
  sql: [],
  settings: { "runtimes.autoUpdate.codex": true },
  cli: { codex: { turns: [] } },
  registry: { packages: [CODEX] },
  steps: [
    { do: "start" },
    { do: "invoke", channel: "runtime:status", payload: { provider: "codex" } },
    { do: "invoke", channel: "runtime:describe", payload: { provider: "codex" } },
    { do: "invoke", channel: "runtime:startSignIn", payload: { provider: "codex" } },
    { do: "release", cli: "codex#1", n: 1 },
    { do: "invoke", channel: "runtime:submitSignInCode", payload: { sessionId: "$answer:sessionId", code: "ignored" } },
    { do: "invoke", channel: "runtime:setEnabled", payload: { provider: "codex", enabled: false } },
    { do: "invoke", channel: "runtime:status", payload: { provider: "codex" } },
    { do: "invoke", channel: "runtime:setEnabled", payload: { provider: "codex", enabled: true } },
    { do: "invoke", channel: "runtime:remove", payload: { provider: "codex" } },
    { do: "invoke", channel: "runtime:status", payload: { provider: "codex" } },
    { do: "invoke", channel: "runtime:install", payload: { provider: "codex" } },
    { do: "restart" },
    { do: "invoke", channel: "runtime:setAutomaticUpdates", payload: { provider: "codex", enabled: false } },
    { do: "invoke", channel: "runtime:status", payload: { provider: "fake" } },
    { do: "invoke", channel: "runtime:startSignIn", payload: { provider: "codex", mode: "console" } },
    { do: "invoke", channel: "runtime:removeApiKey", payload: { provider: "codex" } },
    { do: "invoke", channel: "runtime:removeApiKey", payload: { provider: "claude" } },
    { do: "invoke", channel: "runtime:signInWithApiKey", payload: { provider: "claude", apiKey: "sk-scenario" } },
    { do: "invoke", channel: "runtime:setEnabled", payload: { provider: "gemini", enabled: true } },
  ],
};
