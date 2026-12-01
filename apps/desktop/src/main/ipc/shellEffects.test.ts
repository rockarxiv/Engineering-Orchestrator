import { uuidv7, type Uuid } from "@eo/core";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { DbHandle } from "../db/client.js";
import { onItemAttachmentsChanged } from "../db/itemAttachmentEvents.js";
import { addItemAttachments, removeItemAttachment, type AttachmentRecord } from "../db/repos/attachmentsRepo.js";
import { createTestItem, openMigratedTestDb } from "../db/testHelpers.js";
import { applyShellEffect, observeShellEffects, type ShellEffect } from "./shellEffects.js";

/**
 * `itemAttachmentsChanged` (rust/CORE.md W2): an item's own files put on it and taken off it,
 * announced by a write in Rust (the Jira pull's) as this backend's own writes announce them, so
 * the organisation record's queue hears both alike.
 */
describe("the itemAttachmentsChanged effect", () => {
  let handle: DbHandle;
  beforeEach(() => {
    handle = openMigratedTestDb();
  });
  afterEach(() => handle.close());

  const file = (id: string) => ({ id: id as Uuid, storagePath: `/tmp/eo/attachments/${id}.txt`, name: "notes.txt", mimeType: "text/plain", size: 5 });

  it("is what this backend's own writes are observed as, and applying it tells the same listeners the same things", () => {
    const db = handle.db;
    const item = createTestItem(db, { type: "story", title: "Files", stepId: "todo" });
    const observed: ShellEffect[] = [];
    const stop = observeShellEffects(db, new Set(), (effect) => observed.push(effect));
    const id = uuidv7();
    addItemAttachments(db, item.id, [file(id)]);
    const removed = removeItemAttachment(db, id as Uuid);
    stop();
    expect(removed).toBeDefined();
    expect(observed).toEqual([
      { kind: "itemAttachmentsChanged", itemId: item.id, added: [id], removed: [] },
      {
        kind: "itemAttachmentsChanged",
        itemId: item.id,
        added: [],
        removed: [{ id, itemId: item.id, commentId: null, path: `/tmp/eo/attachments/${id}.txt`, name: "notes.txt", mimeType: "text/plain", size: 5, managed: true, jiraAttachmentId: null, jiraSyncError: null, createdAt: removed!.createdAt }],
      },
    ]);

    // As a Rust write announces it: the added file read back, the removed one rebuilt whole.
    const second = uuidv7();
    addItemAttachments(db, item.id, [file(second)]);
    const heard: { added?: [string, string[]]; removed?: AttachmentRecord } = {};
    const stopListening = onItemAttachmentsChanged(db, {
      added: (itemId, files) => (heard.added = [itemId, files.map((entry) => entry.id)]),
      removed: (record) => (heard.removed = record),
    });
    expect(applyShellEffect({ db }, { kind: "itemAttachmentsChanged", itemId: item.id, added: [second], removed: [] })).toBeNull();
    expect(applyShellEffect({ db }, observed[1])).toBeNull();
    stopListening();
    expect(heard.added).toEqual([item.id, [second]]);
    expect(heard.removed).toEqual(removed);
    expect(applyShellEffect({ db }, { kind: "itemAttachmentsChanged", itemId: item.id, added: [uuidv7()], removed: [] })).toBe(`an attachment of ${item.id} is not in the database`);
  });
});
