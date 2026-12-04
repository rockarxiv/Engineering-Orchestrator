# Porting a channel to Rust

A window's contract call reaches `src/router.rs` first. A channel registered in
`src/ported/` is answered in Rust. Every other channel is forwarded over the link to the
TypeScript backend (`apps/desktop/src/main`), which still runs everything else.
`rust/MIGRATION.md`, phase 3, has the plan; this file is the recipe.

## What may be ported today

**Writes**, where the handler only writes the database and emits pushes (`src/ported/write.rs`
explains why that is safe beside the backend). Use `Writer::write` for one transaction,
`Writer::now()` for `Date.now()`, `write::new_id()` for `uuidv7()`, and `Writer::push` for
`emitPush`. A write that calls the engine, the supervisor, the outbox, the file system or the
network stays with the backend. `transitionItem` stays with it too: only the engine moves an
item (invariant 1).

Two things widen what a write may do:

- **Effects.** A write whose TypeScript announces something after committing may call
  `Writer::effect(json!({ "kind": … }))` after `Writer::write` returns. Announcements include
  `notifyCommentPosted`, `notifyCommentPinned`, `notifyCommentsRemoved`, `notifyMentionSettled`
  and `engine.notifyStateChange`. The backend then runs the same announcer, so its in-memory
  listeners react as they would to its own write. The kinds are `ShellEffectSchema` in
  `apps/desktop/src/main/ipc/shellEffects.ts`. The recorder captures the TypeScript's effects,
  and the replay requires the same ones, in order. An effect the schema lacks is a change to
  that file, made by the lead, not by a group.
- **Asking.** What lives in the device record's memory, Rust asks:
  - `Writer::section_lock(channel, payload)` is `handleIpcRequest`'s first check for a lockable
    channel. It returns the refusal, or `None`. A handler does not ask it: the router's door
    asks it of every lockable channel before the handler runs (`router.rs`, "The door"; W8 M1a).
  - `Writer::ask("isReplica", json!({ "itemId": … }))` and `ask("isProjectReplica", …)` are
    `isReplica(db, itemId)` and `isProjectReplica(db, projectId)`, answered by the core's door
    under `core` (`core/door.rs`) and by the backend otherwise (`ipc/shellAnswers.ts`).

  Recordings are made on a solo desktop, so the replay answers "not a replica" and "no lock".
  A branch that runs only on a replica (asking the organisation's record over the network)
  still disqualifies a channel unless a `with_partial` handler hands those requests back to the
  backend (`router.rs`).

**Reads**:

Only **pure reads**. That means a handler that:

- reads the database, and nothing else: no `setSetting`, no insert, update or delete, no
  `emitPush`, and no write hidden in a helper. `settings:get` looks like a read, but it saves
  a derived branch prefix on its first call, so it is not a ported read (W8 C3 answers it on
  the core's actor, `core/channels/settings.rs`, the prefix asked of the pack).
- does not read state the backend holds in memory: the engine (`engine?.…`), the supervisor,
  caches, registries built at start, or the canvas's carried tabs.
- does not reach the network, the file system or another process: Jira, git, MCP servers,
  `fs`, `child_process`.

A candidate that fails any of these stays with the backend. Record why in the group module's
doc comment.

Pure reads are safe beside the backend because the shell's connection cannot write, and
SQLite's WAL shows it every write the backend has committed. The backend commits every write
as it makes it, so Rust reads exactly what the backend's next read would.

## The answer must be the TypeScript's, byte for byte

`ipc/handleRequest.ts` is what a TypeScript handler's answer goes through:

1. The payload is parsed against the contract's request schema
   (`packages/core/src/ipc.ts`). A failure is `refused(channel, issues)`, with zod's own
   messages in zod's order. `z.object` drops unknown keys, and `.default(...)` fills in
   missing ones.
2. The handler runs.
3. Its result is parsed against the response schema, which drops unknown keys. A result that
   fails is an error, never a partial answer.

The key order of objects does not matter (answers are compared as JSON values), but every
key, every `null` and every number does. A missing key and a key set to `null` are different
answers.

## The recipe, for one group

1. **Read the TypeScript.** Start from the channel's `registerHandler` in `ipc/handlers.ts`
   and follow every function it calls down to SQL. Note every table it reads, and every
   setting key.
2. **Write the handler** in `src/ported/<group>.rs`:
   - Add the channel to `CHANNELS` and register it in `register`.
   - Use `super::answer(request, check, read)`, or `super::answer_void` for a `z.void()`
     payload.
   - Read through `store.read(|connection| …)` with SQL equivalent to what drizzle runs.
     Use `store.setting(key)` for a setting, or `store::setting_in(connection, key)` inside a
     read.
   - JavaScript's own semantics are in `src/ported/js.rs`, each held to what Node answers:
     `Number(…)`, drizzle's booleans, `Math.round`, `<` on strings (UTF-16), truthiness,
     `.length`, and how a number is written. `js_trim`, `object` and `expected` (zod's
     messages) are in `mod.rs`. Use these rather than writing your own.
   - Shared pure logic belongs beside the handlers. Several of these functions already have
     Rust ports in `rust/` (see `rust/units.json`), and those can be depended on rather than
     rewritten.
3. **Record the TypeScript** in `apps/desktop/src/main/shell/ported.<group>.test.ts`, copying
   `ported.settings.test.ts`:
   - `startPortedBackend()` gives a real backend and a second connection, with foreign keys
     off.
   - For each case, `clearTables(db, TABLES)`, then insert fixed rows with raw SQL: fixed
     ids, fixed timestamps, no `uuidv7()`, no `Date.now()`. Then `call(...)` each channel.
   - Record `{ what, tables: snapshot(db, TABLES), calls }`.
   - `TABLES` must list **every** table the channels read. A table left out keeps whatever
     startup put in it, which changes from run to run and is not in the recording.
   - Cover the edges the TypeScript has: empty, one, many, ordering ties, nulls, wrong stored
     types, every branch, and every payload the contract refuses (include `null` and `{}`).
   - Finish with `holdTo("ported-<group>.json", { cases })`.
   - Record with `EO_UPDATE_PORTED=1 npx vitest run src/main/shell/ported.<group>.test.ts`.
   - The test must pass without the variable too.
4. **Replay it in Rust**: in `apps/shell/tests/ported/<group>.rs` (a module of the one
   `apps/shell/tests/ported.rs` binary, declared there with `#[path]`), write `use super::common;` and
   `common::replay("ported-<group>.json", &ported::<group>::CHANNELS, ported::<group>::register).await`.
   For writes, use `common::replay_writes`, recorded with `write(...)` from the harness.
   It loads each case's rows into a database built from the backend's own migrations and
   must give every recorded answer.
5. **Check:**
   - In `apps/shell` (the workspace root, which covers `rust/eo-core` too): `cargo fmt`,
     `cargo clippy --all-targets -- -D warnings` and `cargo test`.
   - In `apps/desktop`: `npx eslint` and `npx tsc -p tsconfig.node.json --noEmit` on the new
     test.

A channel whose answer depends on the clock, the caller's identity or organisation mode
needs cases for each. Where the TypeScript reads something the shell does not have, the
channel stays with the backend.
