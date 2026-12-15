import { codex } from "./cli.js";
import type { CodexEntry, Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED, IMPLEMENTER, ITEM, START, story } from "./seed.js";

const project = deliveryProject("codex");

/** A global skill with one supporting file, attached to the Implementer. */
const SKILL = "01900000-0000-7000-8000-0000000000f1";
const skill = [
  `INSERT INTO skills (id, slug, name, description, body, files, created_at, updated_at) VALUES ('${SKILL}', 'release-notes', 'Release notes', ` +
    `'How this project writes its release notes.', 'Write the notes in the past tense.', '[{"path":"template.md","content":"# Notes"}]', ${START}, ${START})`,
  `INSERT INTO agent_skills (agent_id, skill_id, created_at) VALUES ('${IMPLEMENTER}', '${SKILL}', ${START})`,
];

/** A call on the `eo` server the app-server was configured with, made for real by the fake, and its answer. */
function eo(id: string, tool: string, args: Record<string, unknown>): CodexEntry {
  return { callEo: { id, tool, arguments: args } };
}

/**
 * The skills a dispatch hands a Codex turn (EO-715, written into the working directory, since
 * Codex has no plugin loader to point at the tool directory) are loaded over the agent write
 * bridge (EO-721): `skill_read` answers with the instructions and where the supporting files are
 * for a skill the run was given, and refuses one it was not, naming those it was.
 */
export const scenario: Scenario = {
  name: "tool-directory-skill-read",
  description:
    "A story is dispatched to the Implementer on the Codex app-server with a skill attached; the turn reads it with skill_read over the agent write bridge, asks for one it was not given and is refused, and answers with a valid result.",
  liftedFrom: ["supervisor/skillRead.test.ts", "mcp/writeBridge.test.ts", "agentAttachments/worktreeSkills.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Release notes"), ...skill],
  settings: {},
  cli: {
    codex: {
      turns: [
        [
          codex.turnStarted(),
          eo("call-1", "skill_read", { slug: "release-notes" }),
          eo("call-2", "skill_read", { slug: "deploy" }),
          codex.agentMessage(JSON.stringify(IMPLEMENTED)),
          codex.tokenUsage(100, 20),
          codex.turnCompleted(),
        ],
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "codex#1", n: 2 },
    { do: "release", cli: "codex#1", n: 1 },
    { do: "release", cli: "codex#1", n: 3 },
    { do: "advance", ms: 1000 },
  ],
};
