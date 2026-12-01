# eo-engine

The engine as native code (rust/CORE.md, W7b): `packages/engine`'s functions whose inputs carry
callbacks, which is why they never went to WebAssembly (rust/README.md, "What did not move").
Natively a callback is a closure. Dark: nothing in production calls this crate; W7d's
supervisor will.

| Module | TypeScript | What |
| --- | --- | --- |
| `scheduler` | `scheduler.ts` | `tick`, `dispatchBlocker`, `dispatchBlockers`, `hasDispatchableItem`, `touchesHold`, `touchesHolds`, `touchesHoldsOver`. Callbacks: `capacityKeyOf`, `dispatchGate`; `touchesHolds`' `stepFor`, `placeOf`, `waitsOnDependencies`; `touchesHold`'s `related` |
| `context` | `context.ts` | `assembleContext`, `assembleFollowUpContext`, `assembleSeedContext`. Callback: each `SectionRenderer`'s `render` |
| `pipeline_validation` | `pipelineValidation.ts` | `validatePipeline`, `webhookReach` (callback `moduleOf`), `outsideReachByStep`, and `hasBlockingProblem` over native problems |
| `entry_rules` | `entryRules.ts` | `entryRuleProblems`, which `validatePipeline` calls |
| `step_brief` | `stepBrief.ts` | `briefProblems`, which `validatePipeline` calls |
| `js` | — | `Map`/`Set` as JSON carries them (`JsMap`, `JsSet`), `SameValueZero` keys, `localeCompare` |

What was already ported is reused as a path dependency, not written again: `dag-rs`
(`touchesOf`, `touchesOverlap`), `core-domain-rs` (`stepAgentOf`, `stepAgentKind`,
`stepAgentRefusal`), `context-rs` (`estimateTokens`, `fitCommentThread`), `modulepins-rs`,
`entryrules-rs`, `core-entryrules-rs` (`entryRuleWords`), `core-limits-rs`,
`core-schemas-modules-rs`, `core-stepholds-rs`, `core-stepbrief-rs`, and `eo-js` for every read.

## How it is held to the TypeScript

`recordings/{scheduler,context,pipeline}.jsonl.br` are every call `packages/engine`'s own suites
and the edge-case corpus (`packages/engine/src/record/corpus.test.ts`) make to these functions,
recorded on the way through by `packages/engine/src/record/setup.record.ts`: the arguments
(markers for `undefined`, `NaN`, `Map`, `Set` and a callback, `{"$fn": name}`), every question
each callback was asked with the answer it gave, in order, and what came back — or, for
`touchesHolds` and `touchesHoldsOver`, each method called on what came back.

- `tests/replay.rs` replays each call through this crate, answering every callback from its
  table. It holds the output equal and the callbacks' questions equal, in order; a question the
  recording never answered fails the call.
- `packages/engine/src/record/replay.test.ts` replays the same files through the TypeScript, the
  same way, in the ordinary `pnpm test`. A change to the TypeScript that moves an answer fails it
  until the recordings are made again.

```sh
pnpm --filter @eo/engine record:native   # runs the suites with the recorder; rewrites what changed
cargo test --locked                      # here
```

## Departures from the TypeScript

- **The inputs are typed at the top and JSON below it.** `TickInput`, `AssembleContextInput`,
  `ValidatePipelineInput` and the rest are structs, deserializable from a recording; the items,
  steps, agents, runs, comments and registry inside them are the TypeScript's objects as
  `serde_json::Value`, read with `eo_js`, so a field left out answers as it did there.
- **A callback can fail.** Each returns `Result`, and an `Err` comes back out of the function, as
  a throw from a TypeScript callback would.
- **What the TypeScript hands back by reference is a copy.** A `Dispatch` carries the item and
  the agent as values; the TypeScript's are the input's own objects. Nothing in EO compares them
  by identity.
- **`touchesHoldsOver` borrows the input it was built from**, rather than closing over it.
- **Two private helpers of `context-rs` are copied rather than reached into**: `localeCompare`'s
  collation (`js.rs`) and the top-level comment renderer the seed and the parent's pinned notes
  use (`context.rs`). The thread's own renderer, with its nesting and markers, is
  `fitCommentThread`'s, reused.

## Known differences

- **A seed comment cut through a surrogate pair.** `MAX_SEED_COMMENT_CHARS` counts UTF-16 units,
  and a cut that falls inside an astral character leaves the TypeScript holding a lone surrogate.
  A Rust `String` cannot, so the native seed writes U+FFFD there. (With the WebAssembly ports on,
  the TypeScript's own `estimateTokens` throws on that string, so no running EO sends it today.)
- **`localeCompare` is the approximation `context-rs` ships**, not ICU. It orders the ids EO
  writes (UUIDv7) as V8 does; the recordings include accented and mixed-case ids.
- **Keys compare by content.** A `Map` or `Set` keyed by an object finds it by its JSON, not its
  identity; every key EO uses is a string.
- **A malformed input fails with an `Err`**, worded as `eo_js` words JavaScript's errors where it
  reads the value; the replays compare only that both sides threw. No recorded call throws.
