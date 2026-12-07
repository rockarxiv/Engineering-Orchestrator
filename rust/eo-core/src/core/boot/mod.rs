//! The core boots (rust/W8.md, B1): what `startMain` does from opening the database to its
//! housekeeping, where no backend is spawned: the Tauri shell's launch with no kill switch set
//! (rust/W8.md, L1) and `eo-core-host --no-backend`, the harness's `rust`. Wherever a backend
//! runs, it migrates and starts everything as before, and nothing here runs.
//!
//! In `startMain`'s order, which is load-bearing:
//!
//! 1. **The migrations** ([`migrate`]): drizzle's journal applied as drizzle applies it, with the
//!    foreign-key check after, before anything reads a table. A failure is the refusal: "EO
//!    failed to start" in an error box, then `exit(1)` ([`refusal`]). A database being born
//!    (no `__drizzle_migrations` before them) is written down as born under today's daily
//!    ceiling (`settleDailyBudgetNotice`, EO-211).
//! 2. **The passes before the window** (`core.boot.beforeWindow`, [`install`]): the role prompts
//!    brought up to this build's (`syncRolePrompts`), the retired rooms' conversations deleted
//!    (`retireConversationRooms`, EO-526), the retired threads' files removed
//!    (`removeRetiredAttachmentFiles`, EO-730), and every installed pack's item types seeded
//!    (`syncItemTypes`, KAN-129) with a pack field that collides with one a project added said to
//!    the person (`announceAddedFieldCollisions`, EO-735). The installed packs' boot
//!    contributions (`Pack::boot`, P5) are made at their two points: the developer pack's
//!    `checkGitAvailable` first, and its `retireForgeQueue` last. The module staging sweep is the
//!    supervisor's own install where the core owns `core` (`CoreWriteBridge::serve`). Between
//!    them, the template passes ([`templates`], B2): `migrateCarriedSchemas`, the template
//!    history, `backfillPipelineOrigins`, `splitSharedPipelinesOrHold` and
//!    `applyTemplateUpdates`, and the answer to a template update's choice of agent
//!    (`core.boot.templateAgentChosen`, which the Inbox's answer sets going).
//! 3. **The door** ([`Window::served`]): what the shell does when the backend says `ready` — the
//!    loops of what the core owns started (`jobs`), the updater's first answer (`view`).
//! 4. **The window** ([`Window::open_user_interface`]), once the runtimes' reconcile and the
//!    sweeps have been asked for and the administrative MCP host is starting, as there.
//! 5. **What reads the keychain** (EO-793), once the window has loaded: the supervisor started
//!    (its reconcile first, `core.supervisor.start` with the paths a dispatch is prepared from),
//!    the outbox drain and the Jira pull (`core.outbound.start`), the MCP host's reconcile.
//! 6. **The housekeeping** (EO-566), after the supervisor's reconcile: the inbox baseline
//!    (`core.notifier.refresh`, read by the core).
//!
//! What `startMain` does that is not here, and whose it is: the legacy Jira tokens the developer
//! pack's, moved as its outbound loops start (`core.outbound.start`, P4); the organisation's push stream and policy C1's; the plan usage reads
//! C4b's; the shutdown coordinator [`super::quit`]'s (D1), installed beside this; the assistant's delta watcher C8a's; the provider host's
//! `node` context R2's; and the log-only checks
//! (`preflightPackPrompts`, `sweepUnusedCodexHomes` at start, which dispatch also sweeps).

pub mod migrate;
pub mod templates;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::core::actor::{Core, CoreHandle, Install, LocalAnswer, Subsystem};
use crate::core::channels::live::LiveSupervisor;
use crate::core::machine::Machine;
use crate::core::owns::RustOwns;
use crate::core::store::sql::{all, bound, js, json_text};
use crate::core::store::{Outcome, Store, Thrown};
use crate::ported::write::{Pusher, Writer};

/// The subsystem's name: `core.boot.<method>`.
pub const NAME: &str = "boot";

/// `DAILY_BUDGET_NOTICE_KEY` (`guardDefaultNotice.ts`).
pub const DAILY_BUDGET_NOTICE_KEY: &str = "engine.guards.dailyBudgetDefaultAnnounced";

/// `ADDED_FIELD_COLLISION_SOURCE` (`ipc/itemTypeCommands.ts`).
pub const ADDED_FIELD_COLLISION_SOURCE: &str = "item_type_field_conflict";

/// The steps the two retired rooms kept their conversations on (`RETIRED_ROOM_STEPS`, migrations
/// 0032 and 0036).
const RETIRED_ROOM_STEPS: [&str; 2] = ["discussion", "architecture"];

/// What `startMain` shows when a migration fails, and the error it names.
pub fn refusal(error: &str) -> (String, String) {
    (
        "EO failed to start".to_owned(),
        format!(
            "A database migration failed. EO will not start with a partially migrated database.\n\n{error}"
        ),
    )
}

/// `new Date(ms).toISOString()`, for the schema line.
fn iso(ms: f64) -> String {
    let ms = ms as i64;
    let days = ms.div_euclid(86_400_000);
    let of_day = ms.rem_euclid(86_400_000);
    // Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1000 % 60,
        of_day % 1000
    )
}

/// Why the start stopped at step 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotMigrated {
    /// The file would not open as a database (`openDb` throwing, before the migrations).
    Unopened(String),
    /// A migration failed (`String(error)`), which is the refusal.
    Refused(String),
}

/// Step 1: the database at `path` migrated from `migrations`, as `startMain` migrates it before
/// anything reads a table, a database being born settled under the daily ceiling at `now`.
pub fn migrate_at_start(path: &Path, migrations: &Path, now: i64) -> Result<(), NotMigrated> {
    let connection = migrate::open(path).map_err(NotMigrated::Unopened)?;
    // Asked before the migrations and answered after them (EO-211).
    let new_installation = migrate::is_new_database(&connection)
        .map_err(|error| NotMigrated::Unopened(error.to_string()))?;
    migrate::run_migrations(&connection, migrations).map_err(NotMigrated::Refused)?;
    if new_installation {
        connection
            .execute(
                "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                (DAILY_BUDGET_NOTICE_KEY, "true", now),
            )
            .map_err(|error| NotMigrated::Unopened(error.to_string()))?;
    }
    if let Ok((applied, latest)) = migrate::schema_version(&connection) {
        let latest = latest.map_or_else(|| "n/a".to_owned(), iso);
        eprintln!("[eo] schema version: {applied} migration(s) applied, latest at {latest}");
    }
    Ok(())
}

/// Step 1 or the refusal: a failed migration is the error box and `exit(1)`, performed on
/// `machine` as `startMain` asks its platform for them; either way the error is handed back so
/// the caller stops.
pub fn migrate_or_refuse(
    path: &Path,
    migrations: &Path,
    now: i64,
    machine: &dyn Machine,
) -> Result<(), String> {
    migrate_at_start(path, migrations, now).map_err(|stopped| match stopped {
        NotMigrated::Unopened(error) => format!("the database could not be opened: {error}"),
        NotMigrated::Refused(error) => {
            eprintln!("[eo] migration failed, refusing to start: {error}");
            let (title, message) = refusal(&error);
            machine.perform(
                "showErrorBox",
                json!({ "title": title, "message": message }),
            );
            machine.perform("exit", json!({ "code": 1 }));
            format!("a database migration failed: {error}")
        }
    })
}

/// What the passes before the window are made with.
pub struct Config {
    pub user_data: PathBuf,
    pub writer: Arc<Writer>,
    /// The backend's pushes, for a pack's question with no supervisor to ask it.
    pub pusher: Arc<dyn Pusher>,
    /// The role prompts this build ships (`usePromptsDir`).
    pub prompts: PathBuf,
    /// The bundled gallery (`resources.gallery`), whose `history/` the template passes read.
    pub gallery: PathBuf,
}

/// What answering a template update's choice of agent sets going where no backend is spawned
/// (`onMessageAnswered(TEMPLATE_AGENT_CHOICE_SOURCE)` in `startMain`): the answered message
/// handed to the core's `core.boot.templateAgentChosen`, and waited for, so the answer is
/// returned once the update it settled is written, as `handleMessageHere` returns after
/// `actOnAnswer`. A fault is logged, not the answer refused (`actOnAnswer`).
pub fn answer_hook(core: CoreHandle) -> crate::ported::write::AnswerHandler {
    Arc::new(move |message: Value| {
        let id = message["id"].as_str().unwrap_or_default().to_owned();
        let call = core.call(
            &format!("core.{NAME}.templateAgentChosen"),
            json!({ "message": message }),
        );
        Box::pin(async move {
            if let Err(error) = call.await {
                eprintln!(
                    "[eo] answering the message {id} did not set off what it offered: {error}"
                );
            }
        })
    })
}

/// `boot`, as [`crate::core::Config::subsystems`] takes it: installed only where no backend is
/// spawned.
pub fn install(config: Config) -> (String, Install) {
    (
        NAME.to_owned(),
        Box::new(move |core: &Rc<Core>| {
            Rc::new(Boot {
                config: Rc::new(config),
                core: Rc::downgrade(core),
            }) as Rc<dyn Subsystem>
        }),
    )
}

struct Boot {
    config: Rc<Config>,
    core: std::rc::Weak<Core>,
}

impl Subsystem for Boot {
    fn call(&self, _core: &Rc<Core>, method: &str, args: Value) -> Option<LocalAnswer> {
        match method {
            "beforeWindow" => {
                let config = Rc::clone(&self.config);
                let core = self.core.clone();
                Some(Box::pin(async move {
                    let core = core.upgrade().ok_or("EO's core has stopped")?;
                    before_window(&core, &config).await.map_err(|error| error.0)
                }))
            }
            // `onMessageAnswered(TEMPLATE_AGENT_CHOICE_SOURCE)`: the answered message, as the
            // Inbox's answer hands it on ([`answer_hook`]).
            "templateAgentChosen" => {
                let config = Rc::clone(&self.config);
                let core = self.core.clone();
                Some(Box::pin(async move {
                    let core = core.upgrade().ok_or("EO's core has stopped")?;
                    let store = store_of(&core, &config.writer);
                    let chosen = templates::answered(&store, &config.gallery, &args["message"])
                        .map_err(|error| error.0)?;
                    Ok(Value::Bool(chosen))
                }))
            }
            _ => None,
        }
    }
}

/// The core's store, as the channels have it: the device record's replica marker where there is
/// one.
fn store_of(core: &Rc<Core>, writer: &Arc<Writer>) -> Rc<Store> {
    let store = crate::core::supervisor::install::store_on(core, writer);
    Rc::new(match crate::core::record::device_record::installed() {
        Some(record) => store.with_replicas(record.replicas()),
        None => store,
    })
}

/// Step 2, in `startMain`'s order. Answers what it did, as `startMain` logs it.
async fn before_window(core: &Rc<Core>, config: &Config) -> Outcome<Value> {
    let store = store_of(core, &config.writer);
    // The installed packs' first boot contributions (P5): the developer pack's
    // `checkGitAvailable`, asked and not waited for.
    for pack in crate::pack::installed() {
        pack.boot(&store, crate::pack::BootStep::BeforePrompts);
    }
    // R-01: every prompt EO wrote brought up to the version this build ships.
    let prompts = crate::core::roles::prompts::sync_role_prompts(&store, &config.prompts)?;
    let named = |key: &str| -> Vec<String> {
        prompts[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let (updated, customised) = (named("updated"), named("customised"));
    if !updated.is_empty() {
        eprintln!("[eo] updated default prompts for: {}", updated.join(", "));
    }
    if !customised.is_empty() {
        eprintln!(
            "[eo] kept your edited prompt for: {} (a newer default ships with this build)",
            customised.join(", ")
        );
    }
    // EO-526: the retired rooms' conversations, every row gone before anything dispatches.
    let retired = retire_conversation_rooms(&store, config).await;
    match &retired {
        Ok(count) if *count > 0 => eprintln!(
            "[eo] deleted {count} conversation(s) from Discussions and the Architecture panel, which no longer exist"
        ),
        Ok(_) => {}
        Err(error) => eprintln!(
            "[eo] could not finish deleting the conversations Discussions and the Architecture panel left behind: {}",
            error.0
        ),
    }
    // EO-730: the files on the project and job threads migration 0168 retired.
    let removed = remove_retired_attachment_files(&store)?;
    if removed > 0 {
        eprintln!("[eo] removed {removed} file(s) from retired project and job threads");
    }
    // KAN-129: every installed pack's item types, then EO-735's collisions said.
    let seeded = sync_item_types(&store, &crate::ported::registry::item_types())?;
    if !seeded.created.is_empty() {
        let mut once: Vec<&str> = Vec::new();
        for created in &seeded.created {
            if !once.contains(&created.as_str()) {
                once.push(created);
            }
        }
        eprintln!("[eo] seeded item types: {}", once.join(", "));
    }
    let announced = announce_added_field_collisions(&store, &seeded.collisions, false)?;
    // B2: the template passes, after the fold and before anything dispatches.
    let templates = templates::at_start(&store, &config.gallery)?;
    // The installed packs' contributions before anything sweeps or drains (P5): the developer
    // pack's `retireForgeQueue`.
    for pack in crate::pack::installed() {
        pack.boot(&store, crate::pack::BootStep::BeforeSweeps);
    }
    Ok(json!({
        "updatedPrompts": updated,
        "customisedPrompts": customised,
        "retiredConversations": retired.unwrap_or(0),
        "removedFiles": removed,
        "seededItemTypes": seeded.created,
        "collisionsAnnounced": announced,
        "templates": templates,
    }))
}

// ── retireConversationRooms (EO-526) ────────────────────────────────

/// No engine: `retireConversationRooms` runs before anything has been dispatched in this
/// process, so there is no live run to cancel and no scheduler to tell (`engine` undefined).
struct NoEngine;

impl LiveSupervisor for NoEngine {
    fn cancel_run(&self, _: &str, _: Option<&str>) {}
    fn pause(&self, _: bool) {}
    fn resume(&self) {}
    fn is_paused(&self) -> bool {
        false
    }
    fn active_run_count(&self) -> f64 {
        0.0
    }
    fn finishing_run_count(&self) -> f64 {
        0.0
    }
    fn item_lock_held(&self, _: &str) -> bool {
        false
    }
    fn dispatch_blocker_for(&self, _: &str) -> Value {
        Value::Null
    }
    fn notify_state_change(&self, _: Option<bool>) {}
    fn consolidate_memory_now(&self, _: &Value) -> Value {
        Value::Null
    }
    fn memory_consolidation_pending(&self, _: &Value) -> Value {
        Value::Null
    }
}

/// `retireConversationRooms(db, attachmentStorage)`: every conversation on either retired step,
/// archived ones included, deleted as an assistant chat is (`deleteConversationItem`). Answers
/// how many.
async fn retire_conversation_rooms(store: &Rc<Store>, config: &Config) -> Outcome<usize> {
    let retired: Vec<String> = store.read(|connection| {
        Ok(all(
            connection,
            "SELECT id FROM items WHERE items.step_id IN (?1, ?2) ORDER BY rowid",
            &[bound(RETIRED_ROOM_STEPS[0]), bound(RETIRED_ROOM_STEPS[1])],
        )?
        .iter()
        .filter_map(|row| js(&row[0]).as_str().map(str::to_owned))
        .collect())
    })?;
    if retired.is_empty() {
        return Ok(0);
    }
    let pack: Rc<dyn crate::core::supervisor::seams::Pack> =
        match crate::core::supervisor::install::installed() {
            Some(supervisor) => Rc::clone(&supervisor.seams.pack),
            None => Rc::new(crate::core::supervisor::seams::NodePack::of(Arc::clone(
                &config.pusher,
            ))),
        };
    let removal = crate::core::channels::removals::Removal {
        store: Rc::clone(store),
        supervisor: Rc::new(NoEngine),
        pack,
    };
    for conversation in &retired {
        crate::core::channels::removals::delete_conversation_item(&removal, conversation).await?;
    }
    Ok(retired.len())
}

// ── removeRetiredAttachmentFiles (EO-730) ───────────────────────────

/// `removeRetiredAttachmentFiles(db, storage)`: each file 0168 left the path of removed, then
/// its path forgotten; one that will not go is kept for the next launch. Answers how many.
fn remove_retired_attachment_files(store: &Store) -> Outcome<usize> {
    let paths: Vec<String> = store.read(|connection| {
        Ok(
            all(connection, "SELECT path FROM retired_attachment_files", &[])?
                .iter()
                .filter_map(|row| js(&row[0]).as_str().map(str::to_owned))
                .collect(),
        )
    })?;
    let mut removed = 0;
    for path in paths {
        // `storage.removeManaged({ managed: true, path })`: `rm(path, { force: true })`.
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!(
                    "[eo] could not remove {path}, a file on a retired project or job thread: {error}"
                );
                continue;
            }
        }
        store.write(|connection| {
            connection.execute(
                "DELETE FROM retired_attachment_files WHERE retired_attachment_files.path = ?1",
                [&path],
            )?;
            Ok(())
        })?;
        removed += 1;
    }
    Ok(removed)
}

// ── syncItemTypes (KAN-129) and its collisions (EO-735) ─────────────

/// `ItemTypeSeedReport`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ItemTypeSeedReport {
    /// `"developer:story"` per row written.
    pub created: Vec<String>,
    /// `{ type, field }`: a pack field named like one the row's project added.
    pub collisions: Vec<(Value, String)>,
}

/// `qualifiedItemType(entry)`.
fn qualified(entry: &Value) -> String {
    format!(
        "{}:{}",
        entry["packSlug"].as_str().unwrap_or_default(),
        entry["slug"].as_str().unwrap_or_default()
    )
}

/// `insertItemType(db, projectId, entry)`: one type written exactly as the pack declares it,
/// overrides included.
pub(crate) fn insert_item_type(
    store: &Store,
    project_id: Option<&str>,
    entry: &Value,
) -> Outcome<()> {
    let id = store.new_id();
    let now = store.now();
    let overrides = match &entry["actionOverrides"] {
        Value::Object(overrides) => Value::Object(overrides.clone()),
        _ => json!({}),
    };
    store.write(|connection| {
        connection.execute(
            "INSERT INTO item_types (id, project_id, pack_slug, slug, label, plural, container, spec_shape, action_overrides, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                id,
                project_id,
                entry["packSlug"].as_str(),
                entry["slug"].as_str(),
                entry["label"].as_str(),
                entry["plural"].as_str(),
                i64::from(entry["container"].as_bool().unwrap_or(false)),
                json_text(&entry["specShape"]),
                json_text(&overrides),
                now,
            ],
        )?;
        Ok(())
    })
}

/// `syncItemTypes(db, contributed)`: every installed pack's types seeded in both scopes, the
/// installation's and each project's, inserting only what is missing; a pack field named like a
/// field the row's project added reported rather than merged.
pub fn sync_item_types(store: &Store, contributed: &[Value]) -> Outcome<ItemTypeSeedReport> {
    let mut report = ItemTypeSeedReport::default();
    let projects: Vec<Value> = store.read(|connection| {
        Ok(all(connection, "SELECT id FROM projects", &[])?
            .iter()
            .map(|row| js(&row[0]))
            .collect())
    })?;
    let scopes: Vec<Value> = std::iter::once(Value::Null).chain(projects).collect();
    for entry in contributed {
        for scope in &scopes {
            let here = crate::core::roles::item_type_commands::list_item_types(store, scope)?
                .into_iter()
                .find(|row| row["packSlug"] == entry["packSlug"] && row["slug"] == entry["slug"]);
            if let Some(here) = here {
                let fields = core_itemtypeauthoring_rs::port::added_field_collisions(
                    here["specShape"].clone(),
                    entry["specShape"].clone(),
                )
                .map_err(Thrown)?;
                for field in fields {
                    report.collisions.push((here.clone(), field));
                }
                continue;
            }
            insert_item_type(store, scope.as_str(), entry)?;
            report.created.push(qualified(entry));
        }
    }
    Ok(report)
}

/// `announceAddedFieldCollisions(db, collisions, isTheRecord)`: one message to the person per
/// type and field not already said. Answers how many were sent.
pub fn announce_added_field_collisions(
    store: &Store,
    collisions: &[(Value, String)],
    is_the_record: bool,
) -> Outcome<usize> {
    let mut sent = 0;
    for (item_type, field) in collisions {
        let subject = format!("{}:{field}", item_type["id"].as_str().unwrap_or_default());
        if crate::core::store::messages::has_message_about(
            store,
            ADDED_FIELD_COLLISION_SOURCE,
            &subject,
        )? {
            continue;
        }
        let project_id = item_type["projectId"].clone();
        let place = match project_id.as_str() {
            None => Value::Null,
            Some(project) => store
                .read(|connection| {
                    crate::core::store::sql::first(
                        connection,
                        "SELECT name FROM projects WHERE projects.id = ?1",
                        &[bound(project)],
                    )
                })?
                .map_or(Value::Null, |row| js(&row[0])),
        };
        let body = core_itemtypeauthoring_rs::port::added_field_collision_message(
            item_type.clone(),
            field.clone(),
            place,
        )
        .map_err(Thrown)?;
        crate::core::store::messages::send_message_here(
            store,
            &json!({
                "projectId": project_id,
                "source": ADDED_FIELD_COLLISION_SOURCE,
                "subject": subject,
                "body": body,
            }),
            is_the_record,
            None,
        )?;
        sent += 1;
    }
    Ok(sent)
}

// ── After the passes: the door, the window, the loops ───────────────

/// A future the host's runtime drives, from any thread.
pub type Boxed<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// What the boot asks of whatever plays the shell: the host's windows, or (at L1) the shell's.
pub trait Window: Send + Sync {
    /// The door is open: what the shell does when the backend says `ready` (the loops of what
    /// the core owns started, the updater's first answer).
    fn served(&self);
    /// `platform.openUserInterface()`: answered once the window has loaded.
    fn open_user_interface(&self) -> Boxed<Result<Value, String>>;
    /// Work started and not waited for (`void promise`), which the host still counts as its own
    /// until it ends.
    fn background(&self, work: Boxed<()>);
}

/// What a side call runs on unless a person picks another (`sideCallDefaults.json`, the one place
/// either language names it), compiled in from where `side-calls.ts` imports it (W8 C3,
/// `memory-extraction-fallback`).
const SIDE_CALL_DEFAULTS: &str =
    include_str!("../../../../../packages/core/src/sideCallDefaults.json");

/// `DEFAULT_CLAUDE_SMALL_MODEL`, read from [`SIDE_CALL_DEFAULTS`].
pub fn default_claude_small_model() -> Option<String> {
    let defaults: Value = serde_json::from_str(SIDE_CALL_DEFAULTS).ok()?;
    defaults
        .get("claudeSmallModel")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// `supervisorStartOptions(engineOptions)` for a core that boots itself: where a dispatch is
/// prepared from, under `user_data` and the bundle's resources or the development tree
/// (`resources`, rust/W8.md N1), and Claude's small model's default
/// ([`default_claude_small_model`]), as `coreLoop.ts` hands it. `node` (the provider host's Node
/// context) is not said here (rust/W8.md, R2); the provider host is the core's own to find.
pub fn supervisor_start_options(
    user_data: &Path,
    home: Option<&Path>,
    demo_provider_delay_ms: Option<f64>,
) -> Value {
    let path = |path: PathBuf| Value::String(path.to_string_lossy().into_owned());
    let mut roots = vec![path(user_data.join("codex-homes"))];
    if let Some(home) = home {
        roots.push(path(home.join(".eo").join("codex-homes")));
    }
    let mut options = json!({
        "eoMcpServerPath": path(crate::resources::eo_mcp_server_script()),
        "dbPath": path(user_data.join("eo.db")),
        "runtimeRoot": path(user_data.join("runtimes")),
        "codexHomeRoots": roots,
        "codexSearchHookCommandPath": path(crate::resources::codex_search_hook_command()),
        "apiKeysDirectory": path(user_data.join("credentials")),
        "mcpServerSecretsDirectory": path(user_data.join("mcp-server-secrets")),
        "organisationSecretsDirectory": path(user_data.join("organisation-secrets")),
        "runsWhere": "device",
    });
    if let Some(delay) = demo_provider_delay_ms.filter(|delay| delay.is_finite() && *delay > 0.0) {
        options["demoProviderDelayMs"] = json!(delay);
    }
    if let Some(model) = default_claude_small_model() {
        options["claudeSmallModel"] = Value::String(model);
    }
    options
}

/// `EO_E2E_AGENT_DELAY_MS`, as `startMain` reads it.
pub fn demo_provider_delay_ms() -> Option<f64> {
    std::env::var("EO_E2E_AGENT_DELAY_MS")
        .ok()
        .and_then(|text| text.trim().parse::<i64>().ok())
        .map(|ms| ms as f64)
}

/// A core call whose answer is only logged, as `startMain`'s `.catch` logs it.
fn logged(core: &CoreHandle, method: &'static str, args: Value) -> Boxed<()> {
    let answer = core.call(method, args);
    Box::pin(async move {
        if let Err(error) = answer.await {
            eprintln!("[eo] the Rust core could not answer {method}: {error}");
        }
    })
}

/// Steps 2 to 6, once the migrations have run and the core is up with `owns` installed.
/// Resolves once the housekeeping has; what `startMain` leaves running in the background is
/// handed to [`Window::background`].
pub async fn start(core: CoreHandle, window: Arc<dyn Window>, owns: RustOwns, supervisor: Value) {
    let has = |name: &str| owns.has(name);
    match core.call("core.boot.beforeWindow", json!({})).await {
        Ok(_) => {}
        Err(error) => eprintln!("[eo] the passes before the window did not finish: {error}"),
    }
    // The automatic update at launch (EO-903), asked for where `startMain` asks for it.
    if has(crate::core::runtimes::NAME) {
        window.background(logged(&core, "core.runtimes.reconcile", json!({})));
    }
    // KAN-33, EO-725: the archive and message sweeps' launch pass.
    if has(crate::core::outbound::NAME) {
        window.background(logged(&core, "core.outbound.sweep", json!({})));
    }
    // The door: `serveIpc`, and the shell's answer to `ready`.
    window.served();
    // EO-182: EO's own administrative MCP host, starting.
    if has(crate::core::mcp::NAME) {
        let answer = core.call("core.mcp.adminEndpoint", json!({}));
        window.background(Box::pin(async move {
            match answer.await {
                Ok(endpoint) => {
                    if let Some(problem) = endpoint.get("problem").and_then(Value::as_str) {
                        eprintln!(
                            "[eo] EO's administrative MCP server is not listening: {problem}"
                        );
                    }
                }
                Err(error) => {
                    eprintln!("[eo] EO's administrative MCP server is not listening: {error}");
                }
            }
        }));
    }
    // Last of what the first read needs.
    if let Err(error) = window.open_user_interface().await {
        eprintln!("[eo] could not start the work that waits for the window: {error}");
        return;
    }
    // EO-793: everything that reads the keychain, once the window has loaded.
    let started =
        has(crate::core::owns::CORE).then(|| core.call("core.supervisor.start", supervisor));
    eprintln!("[eo] engine started");
    if has(crate::core::outbound::NAME) {
        window.background(logged(&core, "core.outbound.start", json!({})));
    }
    if has(crate::core::mcp::NAME) {
        let answer = core.call("core.mcp.reconcile", json!({}));
        window.background(Box::pin(async move {
            match answer.await {
                Ok(status) => {
                    if let Some(port) = status.get("listeningPort").and_then(Value::as_u64) {
                        eprintln!("[eo] MCP server listening on 127.0.0.1:{port}");
                    } else if let Some(problem) = status.get("problem").and_then(Value::as_str) {
                        eprintln!("[eo] MCP server not listening: {problem}");
                    }
                }
                Err(error) => eprintln!("[eo] MCP server not listening: {error}"),
            }
        }));
    }
    // EO-566: the housekeeping, after the supervisor's reconcile (S7).
    if let Some(started) = started
        && let Err(error) = started.await
    {
        eprintln!("[eo] the Rust core's supervisor could not start: {error}");
    }
    // The inbox baseline, so a relaunch does not re-announce old questions.
    if has(crate::core::notifier::NAME) {
        logged(&core, "core.notifier.refresh", json!({})).await;
    }
}

/// `messages:changed`, heard as `startMain`'s `onPush` hears it: the inbox read again in the
/// supervisor's window while the core owns the loop.
pub fn heard_push(core: &CoreHandle, owns: &RustOwns, channel: &str) {
    if channel == "messages:changed" && owns.has(crate::core::owns::CORE) {
        drop(core.call("core.supervisor.scheduleRefresh", json!({})));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schema_line_reads_its_time_as_to_iso_string_does() {
        assert_eq!(iso(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_785_511_445_146.0), "2026-07-31T15:24:05.146Z");
        assert_eq!(iso(951_782_400_000.0), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn the_refusal_says_what_start_main_says() {
        assert_eq!(
            refusal("Error: boom"),
            (
                "EO failed to start".to_owned(),
                "A database migration failed. EO will not start with a partially migrated database.\n\nError: boom".to_owned()
            )
        );
    }

    #[test]
    fn a_start_names_where_a_dispatch_is_prepared_from() {
        let options =
            supervisor_start_options(Path::new("/data/EO"), Some(Path::new("/home/me")), None);
        assert_eq!(options["dbPath"], "/data/EO/eo.db");
        assert_eq!(options["runtimeRoot"], "/data/EO/runtimes");
        assert_eq!(
            options["codexHomeRoots"],
            json!(["/data/EO/codex-homes", "/home/me/.eo/codex-homes"])
        );
        assert_eq!(options["apiKeysDirectory"], "/data/EO/credentials");
        assert_eq!(options["runsWhere"], "device");
        assert!(
            options["eoMcpServerPath"]
                .as_str()
                .is_some_and(|path| path.ends_with("mcp/eoServer.mjs"))
        );
        assert!(options.get("demoProviderDelayMs").is_none());
        // The small model's default, from the file `side-calls.ts` imports.
        assert!(
            options["claudeSmallModel"]
                .as_str()
                .is_some_and(|model| !model.is_empty())
        );
    }
}
