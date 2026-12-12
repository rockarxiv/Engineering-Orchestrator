import { claude } from "./cli.js";
import type { Scenario } from "./format.js";
import { deliveryProject, IMPLEMENTED_AT_LENGTH, ITEM, START, story } from "./seed.js";

const project = deliveryProject("claude", { learningReview: true });
const BODY = "Before the integration tests, seed the fixtures database.\n\nRun `pnpm db:seed` once per checkout.\n";

/**
 * The learning review's skill tools (EO-718): the review's fork creates a skill for the project
 * with `skill_create` — given to the run's agent, `created_by = 'agent'`, its first version naming
 * the run — and then patches the body it wrote with `skill_patch`, a second version, so a person
 * can see and restore each write. Skills are not the tool surface (invariant 11): the review is
 * served the skill tools and `memory_note` alone, and every write is a version, held to a lock.
 */
export const scenario: Scenario = {
  name: "learning-review-skills",
  description:
    "The Implementer's run succeeds and moves its item to Review; EO then forks its thread for the learning review, which creates a skill for the project through the eo server's skill_create and patches its body with skill_patch. The skill is written as the agent's, given to the Implementer, with a create and an edit version each naming the run; only once the review has ended is the Reviewer dispatched.",
  liftedFrom: ["memory/reviewSkills.test.ts", "supervisor/learningReview.test.ts", "db/repos/skillsRepo.test.ts"],
  start: START,
  seed: project.seed,
  sql: [...project.sql, story(ITEM, "SC-1", "Integration tests")],
  settings: {},
  observe: ["skills", "skill_versions", "agent_skills"],
  cli: {
    claude: {
      turns: [
        { lines: [claude.init(), claude.text("Seeding the fixtures first."), claude.result(IMPLEMENTED_AT_LENGTH)] },
        // The review, on a fork of that thread: a skill made, then its body patched.
        {
          lines: [
            claude.init(),
            claude.eo("skill_create", { slug: "seed-fixtures", description: "How this project's integration tests get their data.", body: BODY }),
            claude.eo("skill_patch", { slug: "seed-fixtures", old_text: "once per checkout", new_text: "once per checkout, and again after a migration" }),
            claude.text("Wrote one skill."),
            claude.result(IMPLEMENTED_AT_LENGTH, 0.002),
          ],
        },
        // The Reviewer's.
        { lines: [claude.init()] },
      ],
    },
  },
  steps: [
    { do: "start" },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#1", n: 3 },
    { do: "advance", ms: 1000 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "release", cli: "claude#2", n: 1 },
    { do: "release", cli: "claude#2", n: 2 },
    { do: "advance", ms: 1000 },
    { do: "advance", ms: 10_000 },
  ],
};
