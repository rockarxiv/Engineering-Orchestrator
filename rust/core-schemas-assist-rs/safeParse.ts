// What rust/core-schemas-assist-rs ports: `safeParse` of `AssistOutputSchema` and of the schemas
// the roles parse on their own, as functions rust-anything can record and replay.
//
// A zod schema is a value, not a function, so the unit it is ported from is this file: each
// function answers what the schema's `safeParse` answers, as data — `{ success: true, data }`,
// or `{ success: false, issues }` with the `ZodError`'s issues exactly as zod finalized them.
// Nothing in EO imports it; it is the reference the crate is recorded against and gated on.

import { AssistDraftSchema, AssistOutputSchema, AssistWaitingModuleSchema } from "../../packages/core/src/schemas/assist.js";
import {
  AssistCardSchema,
  AssistCardViewSchema,
  CliToolsAssignCardSchema,
  JobCardTemplateSchema,
  JobCardTriggerEditSchema,
  JobCardTriggerSchema,
  JobWebhookCardActionSchema,
} from "../../packages/core/src/schemas/assistCard.js";
import { AssistModuleChangeSchema } from "../../packages/core/src/schemas/moduleChange.js";

/** What `safeParse` answered, as data. */
export type SafeParsed = { success: true; data: unknown } | { success: false; issues: unknown[] };

interface Parsed {
  success: boolean;
  data?: unknown;
  error?: { issues: unknown[] };
}

function answer(parsed: Parsed): SafeParsed {
  return parsed.success ? { success: true, data: parsed.data } : { success: false, issues: parsed.error?.issues ?? [] };
}

/** `AssistOutputSchema.safeParse(value)`: an `assist` answer, or a run stored before EO-862. */
export function assistOutputSafeParse(value: unknown): SafeParsed {
  return answer(AssistOutputSchema.safeParse(value));
}

/** `AssistDraftSchema.safeParse(value)`. */
export function assistDraftSafeParse(value: unknown): SafeParsed {
  return answer(AssistDraftSchema.safeParse(value));
}

/** `AssistWaitingModuleSchema.safeParse(value)`. */
export function assistWaitingModuleSafeParse(value: unknown): SafeParsed {
  return answer(AssistWaitingModuleSchema.safeParse(value));
}

/** `AssistModuleChangeSchema.safeParse(value)`. */
export function assistModuleChangeSafeParse(value: unknown): SafeParsed {
  return answer(AssistModuleChangeSchema.safeParse(value));
}

/** `AssistCardSchema.safeParse(value)`: one card, of any kind. */
export function assistCardSafeParse(value: unknown): SafeParsed {
  return answer(AssistCardSchema.safeParse(value));
}

/** `CliToolsAssignCardSchema.safeParse(value)`. */
export function cliToolsAssignCardSafeParse(value: unknown): SafeParsed {
  return answer(CliToolsAssignCardSchema.safeParse(value));
}

/** `JobCardTriggerSchema.safeParse(value)`. */
export function jobCardTriggerSafeParse(value: unknown): SafeParsed {
  return answer(JobCardTriggerSchema.safeParse(value));
}

/** `JobCardTriggerEditSchema.safeParse(value)`. */
export function jobCardTriggerEditSafeParse(value: unknown): SafeParsed {
  return answer(JobCardTriggerEditSchema.safeParse(value));
}

/** `JobCardTemplateSchema.safeParse(value)`. */
export function jobCardTemplateSafeParse(value: unknown): SafeParsed {
  return answer(JobCardTemplateSchema.safeParse(value));
}

/** `JobWebhookCardActionSchema.safeParse(value)`. */
export function jobWebhookCardActionSafeParse(value: unknown): SafeParsed {
  return answer(JobWebhookCardActionSchema.safeParse(value));
}

/** `AssistCardViewSchema.safeParse(value)`. */
export function assistCardViewSafeParse(value: unknown): SafeParsed {
  return answer(AssistCardViewSchema.safeParse(value));
}
