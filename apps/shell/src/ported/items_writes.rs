//! The writes of one route group made in Rust (`src/ported/PORTING.md`, "Writes"): the
//! channels whose handlers only write the database and emit pushes. The candidates are every
//! write channel of items:*, comments:*, attachments:*, mentions:*, messages:*, inbox:*.
//!
//! Ported channels are listed in [`CHANNELS`] and registered in [`register`]. A candidate that
//! reaches the engine, the supervisor, the outbox, the file system, the keychain or the network
//! stays with the backend; the reasons are recorded here.
//!
//! **None is ported.** Every write of these groups reaches past the database and its pushes.
//! Three paths account for most of them:
//!
//! - *A comment.* `postComment` (`db/repos/commentsRepo.ts`) tells the comment listeners once
//!   its transaction commits (`notifyCommentPosted`, `announceSettled`): `queueOutbound`
//!   (`record/outbound.ts`) queues the comment, and any mention it settled, for the
//!   organisation's record, and wakes the drain (`onQueued`); the engine announces the item and
//!   the run supervisor drops a suggested reply it holds in memory (`engine.ts`); the trials
//!   loop hears it (`trials/loop.ts`). A person's comment on a synced item also queues a Jira
//!   push (`enqueueOutbox`). The listeners, and whether events are held (`eventsHeld`), live in
//!   the backend's memory. So any channel that posts a comment stays.
//! - *The engine.* `engine?.cancelRun`, `notifyStateChange`, `dispatchBlockerFor` or a
//!   transition.
//! - *Files.* `AttachmentStorage` keeps an attachment's bytes on disk, staged and managed.
//!
//! Left with the backend, channel by channel:
//!
//! - `items:move` — `moveItemChecked` (`ipc/domainCommands.ts`): a transition, which only the
//!   engine makes (invariant 1), after a pipeline's module entry rules (`withModuleEntryChecks`).
//! - `items:moveToVersion` — `moveItemToVersion`: the engine's active-run check
//!   (`busy(engine, …)`), `notifyVersionMoveAsked` (queued for the record) on a replica, a
//!   comment, and `engine?.notifyStateChange()`.
//! - `items:decide` — `decideItemChecked`: a decision routes the item onto a step, a transition
//!   the engine makes, after the module entry rules.
//! - `items:hold` — `holdItem`: `engine?.cancelRun`, two comments and
//!   `engine?.notifyStateChange()`.
//! - `items:resume` — `resumeHeldItem`: `engine?.cancelRun`, `engine.dispatchBlockerFor`, a
//!   comment and `engine?.notifyStateChange()`.
//! - `items:claim` — `claimItem`: on a replica `askTheRecord` (`notifyAssignmentAsked`, queued for
//!   the record); otherwise `writeAssignment` (`record/assignment.ts`), which posts a comment, or a
//!   refusal posted as an escalation (`sayNotPermitted`).
//! - `items:takeOver` — `takeOverItem`: the same, with `writeTakeover`'s comment.
//! - `items:assign` — `knowAssignee` (`ipc/identityCommands.ts`) asks the organisation's list over
//!   the network for a colleague this replica has no row for; then `assignItem`, a comment or the
//!   record asked, as a claim.
//! - `items:setOutput` — `setItemOutput` (`ipc/outputCommands.ts`): the output is a comment
//!   (`postOutputComment`).
//! - `items:setArchived` — `setArchived` writes one column and its handler pushes
//!   `items:changed`, but then wakes the scheduler: `engine?.notifyStateChange()`.
//! - `items:update` — `updateItemCommand` (`ipc/itemAttachmentCommands.ts`): a dependency change
//!   on a replica is the record's (`record.changeDependencies`, over the network), files named by
//!   path are checked and stored on disk (`checkItemUploads`, `storeItemUploads`), and a refused
//!   edit on a replica posts an escalation (`refusedEditOnReplica`).
//! - `items:delete` — `deleteItemCommand`: the engine (its runs, `notifyStateChange`), Jira, the
//!   item's files on disk and its worktrees.
//! - `items:addAttachments`, `items:removeAttachment` and `attachments:delete` — the bytes are
//!   moved out of staging or removed from disk (`storage.prepare`, `finish`, `removeManaged`).
//! - `items:exportOutput` — a save dialog and a file written (`exportItemOutput`).
//! - `attachments:stage`, `attachments:discard` and `attachments:pick` — the staging area on
//!   disk, and for `pick` a file dialog.
//! - `attachments:open` and `attachments:save` — the operating system opens the file, or a save
//!   dialog and a copy on disk.
//! - `comments:post` — `postCommentCommand`: a comment, its files, and the engine (a reply resumes
//!   the item, `engine.resumeItem`).
//! - `comments:setPinned` — `setPinned` writes the pin and pushes `items:changed`, but
//!   `setCommentPinned` tells the pin listeners (`notifyCommentPinned`), and `queueOutbound`
//!   queues a pin on a record-held item for the organisation's record and wakes its drain.
//! - `comments:delete` — `deleteCommentCommand`: Jira, the comment's files on disk, and the
//!   removal listeners (`notifyCommentsRemoved`).
//! - `messages:answer` and `messages:dismiss` — answered by whichever record holds the message
//!   (`resources.record`, `deviceRecord.ts`): a copy of the organisation's record's
//!   (`isRecordCopy`) is answered there, over the network. A shell handler cannot hand that one
//!   back to the backend, and the channel is ported whole or not at all. An answer also sets off
//!   what it offered (`actOnAnswer`: a skipped occurrence fired, or a handler set at start).
//!
//! The other channels of these groups are reads, weighed with the reads in `items.rs`:
//! `items:list`, `items:listArchived`, `items:get`, `items:getSections`, `items:earlierComments`,
//! `items:brief`, `items:resolveKey`, `items:waitSteps`, `items:authority`, `inbox:list`,
//! `mentions:open` and `attachments:preview`.

use std::sync::Arc;

use super::store::Store;
use super::write::Writer;
use crate::router::Router;

pub const CHANNELS: [&str; 0] = [];

pub fn register(router: Router, store: Arc<Store>, writer: Arc<Writer>) -> Router {
    let _ = (store, writer);
    router
}
