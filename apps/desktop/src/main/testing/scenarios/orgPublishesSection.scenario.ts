import { claude } from "./cli.js";
import type { Row, Scenario } from "./format.js";
import { desktop, recordStart, SIGN_IN } from "./org.js";
import { IMPLEMENTED, IMPLEMENTER, PROJECT, REVIEWER, START } from "./seed.js";

/**
 * What an organisation publishes reaches a signed-in desktop (EO-329, EO-476): the packs section
 * brings the organisation's skills, the agents section its agents with their tool surfaces, and a
 * project the record holds brings its own agents on the sync's list. An agent's surface on the
 * desktop is the one the record gave it — what arrived attached, what has not arrived held rather
 * than dropped, nothing added (invariant 11) — and it is what the next dispatch is built with.
 */

const SKILL = "01900000-0000-7000-8000-0000000000b1";
const SERVER = "01900000-0000-7000-8000-0000000000b5";
const PROJECT_REVIEWER = "01900000-0000-7000-8000-0000000000e7";

/**
 * The seeded agents a migration archived carry the moment it ran, on each side's own clock, and
 * the agents section carries the record's to the desktop: both put at the start, so neither
 * clock is in the recording.
 */
const ARCHIVED_AT_START = `UPDATE agents SET archived_at = ${START} WHERE archived_at IS NOT NULL`;

/**
 * The record's own: a skill, an MCP server, its Implementer attached to both, and the project's
 * own Reviewer attached to the skill.
 */
const RECORD_SEED: { table: string; rows: Row[] }[] = [
  {
    table: "skills",
    rows: [{ id: SKILL, slug: "rate-limits", name: "Rate limits", description: "How this organisation limits a gateway.", body: "Count per key; answer 429 with Retry-After.", files: "[]", created_at: START, updated_at: START }],
  },
  { table: "mcp_servers", rows: [{ id: SERVER, name: "gateway-docs", transport: "stdio", command: "gateway-docs", created_at: START, updated_at: START }] },
  {
    table: "agents",
    rows: [{ id: PROJECT_REVIEWER, name: "Scenarios reviewer", role: "reviewer", provider: "claude", instructions: "Review the scenario work.", config: "{}", project_id: PROJECT, updated_at: START, revision: 1 }],
  },
  {
    table: "agent_skills",
    rows: [
      { agent_id: IMPLEMENTER, skill_id: SKILL, created_at: START },
      { agent_id: PROJECT_REVIEWER, skill_id: SKILL, created_at: START },
    ],
  },
  { table: "agent_mcp_servers", rows: [{ agent_id: IMPLEMENTER, server_id: SERVER, created_at: START }] },
];

/**
 * The record's agents on the fake CLI too: the agents section carries their configuration to the
 * desktop, which runs what it was given.
 */
const RECORD_SQL = [`UPDATE agents SET config = json_set(config, '$.executablePath', '$FAKE_CLAUDE') WHERE id IN ('${IMPLEMENTER}', '${REVIEWER}')`, ARCHIVED_AT_START];

export const scenario: Scenario = {
  name: "org-publishes-section",
  description:
    "The organisation's record holds a skill, an MCP server, its Implementer attached to both, and the project's own Reviewer attached to the skill. The operator publishes the packs section, then a second later the agents section. The desktop signs in, and its first pull brings both publications and the project's Reviewer: the skill lands under the record's id, the Implementer's surface becomes the record's — the skill attached, the server, which only a published policy would bring, held as not arrived — and the project's Reviewer is written with its project and its skill. The Implementer then runs SC-1 on that surface, the skill in the tool directory its CLI is given, and the run ends on Done.",
  liftedFrom: ["managed/configuration.test.ts", "record/sync.test.ts", "db/repos/agentAttachmentsRepo.test.ts", "db/repos/projectMoveRepo.test.ts"],
  start: START,
  seed: desktop.seed,
  sql: [...(desktop.sql ?? []), ARCHIVED_AT_START],
  settings: {},
  keyring: true,
  observe: ["skills", "published_sections", "agent_skills", "agent_mcp_servers", "record_pending", "dispatch_leases"],
  cli: { claude: { turns: [{ lines: [claude.init(), claude.text("Using the rate limit skill."), claude.result(IMPLEMENTED)] }] } },
  steps: [
    { do: "start" },
    recordStart({ seed: RECORD_SEED, sql: RECORD_SQL }),
    { do: "recordServer", action: "invoke", channel: "sections:publish", payload: { section: "packs" } },
    { do: "advance", ms: 1_000 },
    { do: "recordServer", action: "invoke", channel: "sections:publish", payload: { section: "agents" } },
    SIGN_IN,
    // The first tick after the sign-in: both publications, the project and its Reviewer pulled,
    // SC-1 offered and leased, and the Implementer started on the record's surface.
    { do: "advance", ms: 1_000 },
    { do: "advance", ms: 4_000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 10_000 },
    { do: "advance", ms: 10_000 },
  ],
};
