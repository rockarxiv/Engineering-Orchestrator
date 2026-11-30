import { ipcContract } from "@eo/core";
import { describe, it, vi } from "vitest";
import { holdTo } from "../testing/portedRecorder.js";

/**
 * The writes of items:*, comments:*, attachments:*, mentions:*, messages:* and inbox:*, for
 * apps/shell/src/ported/items_writes.rs (apps/shell/src/ported/PORTING.md, "Writes").
 *
 * None of them is made in Rust: each reaches past the database and its pushes — the engine,
 * the record's outbox, the comment listeners, the network or the file system — and
 * items_writes.rs says which, channel by channel. So there is no answer to record. What is
 * held instead is the list of candidates as the contract has them today, so a write added to
 * one of these groups changes the recording, and apps/shell's `cargo test` then fails until
 * items_writes.rs has said what becomes of it.
 */
vi.mock("electron", () => {
  throw new Error("The shell's backend loaded Electron.");
});

const PREFIXES = ["items:", "comments:", "attachments:", "mentions:", "messages:", "inbox:"];

/**
 * The channels of these groups that only read the database, and so are no write's to port:
 * apps/shell/src/ported/items.rs is where they are weighed.
 */
const READS = new Set([
  "items:list",
  "items:listArchived",
  "items:get",
  "items:getSections",
  "items:earlierComments",
  "items:brief",
  "items:resolveKey",
  "items:waitSteps",
  "items:authority",
  "inbox:list",
  "mentions:open",
  "attachments:preview",
]);

describe("the item writes the shell makes in Rust", () => {
  it("are none: every candidate stays with the backend", () => {
    const channels = Object.keys(ipcContract).filter((channel) => PREFIXES.some((prefix) => channel.startsWith(prefix)));
    const left = channels.filter((channel) => !READS.has(channel)).sort();
    const reads = channels.filter((channel) => READS.has(channel)).sort();
    holdTo("ported-items-writes.json", { left, reads });
  });
});
