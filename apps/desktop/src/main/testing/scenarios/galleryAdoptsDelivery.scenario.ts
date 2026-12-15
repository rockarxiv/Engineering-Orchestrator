import type { Scenario } from "./format.js";
import { START } from "./seed.js";

const SLUG = "software-feature-to-merge";

/**
 * First run's "Use this" (rust/W8.md C6, the adopt path): on a fresh installation, which the
 * start has brought up to the bundled Software feature to merge (B2's template passes, the Pull
 * request comments board among them), Use this makes the project and adopts the seeded Delivery
 * and the board beside it rather than importing a twin; the needs check is read on the project it
 * made, and Use this again is refused, the project now having its Delivery.
 */
export const scenario: Scenario = {
  name: "gallery-adopts-delivery",
  description:
    "A fresh installation uses Software feature to merge: the project is made and given the seeded Delivery and its Pull request comments board, the needs check asks for a repository, and the template used again is refused by name.",
  liftedFrom: ["gallery/use.test.ts", "gallery/templateBoards.test.ts"],
  start: START,
  seed: [],
  sql: [],
  settings: {},
  managedRuntimes: ["claude"],
  cli: {},
  steps: [
    { do: "start" },
    { do: "invoke", channel: "gallery:use", payload: { slug: SLUG, answers: { keyPrefix: "ACME" }, roleSlots: {}, projectName: "Acme" } },
    { do: "invoke", channel: "gallery:needs", payload: { projectId: "$answer:projectId", slug: SLUG } },
    { do: "invoke", channel: "gallery:use", payload: { slug: SLUG, answers: { keyPrefix: "ACME" }, roleSlots: {} } },
    { do: "advance", ms: 1000 },
  ],
};
