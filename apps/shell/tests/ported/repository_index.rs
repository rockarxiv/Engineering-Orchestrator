//! The repository index in Rust (`rust/eo-pack-developer/src/repository_intelligence`, rust/W8.md
//! P3a), against the TypeScript's (`ported-repository-index.json`, recorded by
//! apps/desktop/src/main/shell/ported.repositoryIndex.test.ts): one story told on a machine with
//! no CodeWiki binary in EO's cache — the switch fingerprinted, `repositoryIntelligence:getConfig/
//! setConfig`, what the git kind's `lend` and `syncIndex` decide about an index, the index step's
//! skips, and the indexer's half of a person's press — each step's answer and the rows it left
//! held to the TypeScript's, with the feature off, on where EO has fetched nothing, and on a
//! machine upstream publishes nothing for. With a binary in the cache: `index_for_agents.rs`.

use std::rc::Rc;
use std::sync::Arc;

use eo_pack_developer::answering::{require_agent, require_item};
use eo_pack_developer::repository_intelligence::{
    IndexStep, binary, channels, delivery, doors, fingerprint, index_step, install,
};
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// The scratch root: `/tmp/eo-ported-index-` and six characters, as the recording's `mkdtemp`
/// makes it.
fn scratch_root() -> String {
    format!("/tmp/eo-ported-index-r{:05}", std::process::id() % 100_000)
}

/// The core's store over a database holding `tables`, its foreign keys off as the recording's.
fn store_with(tables: &Value) -> (Store, Arc<Writer>) {
    let connection = common::migrated();
    connection
        .execute_batch("PRAGMA foreign_keys = OFF")
        .expect("foreign keys off");
    common::load(&connection, tables);
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1_750_000_000_000)) as _,
            Arc::new(common::Pushes::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    writer
        .read(|connection| connection.execute_batch("PRAGMA foreign_keys = OFF"))
        .expect("foreign keys off");
    let store = Store::new(
        Arc::clone(&writer),
        Rc::new(Recorder::default()) as Rc<dyn Announce>,
    );
    (store, writer)
}

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

/// Every row a query reads, as `db.all` answers it.
fn query(writer: &Writer, sql: &str) -> Value {
    let rows = writer
        .read(|connection| {
            let mut statement = connection.prepare(sql)?;
            let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
            let rows = statement.query_map([], |row| {
                let mut fields = serde_json::Map::new();
                for (index, name) in names.iter().enumerate() {
                    let value = match row.get::<_, rusqlite::types::Value>(index)? {
                        rusqlite::types::Value::Text(text) => json!(text),
                        rusqlite::types::Value::Integer(number) => json!(number),
                        rusqlite::types::Value::Real(number) => json!(number),
                        _ => Value::Null,
                    };
                    fields.insert(name.clone(), value);
                }
                Ok(Value::Object(fields))
            })?;
            rows.collect::<rusqlite::Result<Vec<Value>>>()
        })
        .expect("rows");
    Value::Array(rows)
}

/// The item and the agent's name a turn names.
fn turn_of(store: &Store, args: &Value) -> (Value, String) {
    store
        .read(|connection| {
            let item = require_item(connection, &args["itemId"]).expect("the item");
            let agent = require_agent(connection, &args["agentId"]).expect("the agent");
            Ok((item, text(&agent["name"]).to_owned()))
        })
        .expect("a read")
}

#[test]
fn the_repository_index_is_the_typescripts() {
    let root = scratch_root();
    let _ = std::fs::remove_dir_all(&root);
    let recorded = common::fixture("ported-repository-index.json");
    // Every `$ROOT` the recording names is this run's root.
    let recorded: Value =
        serde_json::from_str(&recorded.to_string().replace("$ROOT", &root)).expect("JSON");

    let (store, writer) = store_with(&recorded["tables"]);
    let worktree_root = text(&recorded["worktreeRoot"]).to_owned();
    let intelligence = std::path::PathBuf::from(text(&recorded["intelligenceRoot"]));
    // Every checkout but the second item's is on disk, as the recording made them.
    for key in ["SHOP-1", "SHOP-3", "SHOP-4", "SHOP-5"] {
        std::fs::create_dir_all(format!("{worktree_root}/{key}")).expect("a checkout");
    }
    binary::pretend_machine(Some(("linux", "x64")));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let now = || 1_750_000_000_000;
    let lender = delivery::Delivery {
        store: &store,
        root: &intelligence,
        supervise: None,
        signal: None,
        now: &now,
    };

    let steps = recorded["steps"].as_array().expect("steps");
    assert!(steps.len() > 40, "{} steps", steps.len());
    for step in steps {
        let what = text(&step["what"]);
        let call = &step["call"];
        let answer = if call.get("fingerprint").is_some() {
            fingerprint(&store).expect("the fingerprint")
        } else if let Some(channel) = call.get("channel") {
            channels::answer(
                &store,
                text(channel),
                call.get("payload"),
                Some(&worktree_root),
            )
            .unwrap_or_else(|| panic!("{what}: no {channel}"))
        } else if let Some(args) = call.get("lend") {
            let (item, agent_name) = turn_of(&store, args);
            runtime
                .block_on(lender.lend(&delivery::Turn {
                    item: &item,
                    agent_name: &agent_name,
                    worktree_path: text(&args["cwd"]),
                }))
                .expect("lend")
        } else if let Some(args) = call.get("syncIndex") {
            let (item, agent_name) = turn_of(&store, args);
            runtime
                .block_on(lender.sync_index(&delivery::Turn {
                    item: &item,
                    agent_name: &agent_name,
                    worktree_path: text(&args["cwd"]),
                }))
                .expect("syncIndex")
        } else if let Some(args) = call.get("indexStep") {
            let item = store
                .read(|connection| Ok(require_item(connection, &args["itemId"])))
                .expect("a read")
                .expect("the item");
            let step = IndexStep {
                root: &intelligence,
                worktree_root: Some(&worktree_root),
                signal: None,
                now: &now,
            };
            runtime
                .block_on(index_step(&store, &step, &json!({ "ensure": null }), &item))
                .expect("the index step")
                .unwrap_or_else(|| panic!("{what}: handed to Node"))
        } else if let Some(id) = call.get("prepare") {
            match doors::prepare(&store, &intelligence, Some(&worktree_root), text(id))
                .expect("prepare")
            {
                doors::Prepared::Answer(answer) => answer,
                doors::Prepared::Node => panic!("{what}: handed to Node"),
                doors::Prepared::Fetch(_) => panic!("{what}: fetched"),
            }
        } else if let Some(args) = call.get("finish") {
            match doors::finish(text(&args["id"]), args["refused"].as_str()) {
                doors::Finished::Answer(Ok(answer)) => answer,
                doors::Finished::Answer(Err(thrown)) => json!({ "thrown": thrown }),
                doors::Finished::Node => panic!("{what}: handed to Node"),
                doors::Finished::Held(_) => panic!("{what}: held with no binary"),
            }
        } else if let Some(machine) = call.get("machine") {
            binary::pretend_machine(Some((text(&machine["platform"]), text(&machine["arch"]))));
            Value::Null
        } else {
            writer
                .read(|connection| connection.execute_batch(text(&call["sql"])))
                .expect("the statement");
            Value::Null
        };
        assert_eq!(answer, step["answer"], "{what}: the answer");
        for (name, sql) in recorded["queries"].as_object().expect("queries") {
            assert_eq!(
                query(&writer, text(sql)),
                step["left"][name],
                "{what}: {name}"
            );
        }
    }
    binary::pretend_machine(None);
    let _ = std::fs::remove_dir_all(&root);
}

/// `crc32` as gzip's trailer carries it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// A gzip of `data` in stored deflate blocks: what `gunzipSync` reads, with no compressor.
fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    let mut chunks = data.chunks(0xffff).peekable();
    if chunks.peek().is_none() {
        out.extend([1, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        let last = u8::from(chunks.peek().is_none());
        let length = u16::try_from(chunk.len()).expect("a stored block");
        out.push(last);
        out.extend(length.to_le_bytes());
        out.extend((!length).to_le_bytes());
        out.extend(chunk);
    }
    out.extend(crc32(data).to_le_bytes());
    out.extend(u32::try_from(data.len()).expect("a size").to_le_bytes());
    out
}

/// A ustar archive of regular files: each a path, its contents and its mode.
fn tar(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (path, contents, mode) in entries {
        let mut header = [0_u8; 512];
        header[..path.len()].copy_from_slice(path.as_bytes());
        let octal = |field: &mut [u8], value: usize| {
            let text = format!("{value:0width$o}\0", width = field.len() - 1);
            field.copy_from_slice(text.as_bytes());
        };
        octal(&mut header[100..108], *mode as usize);
        octal(&mut header[108..116], 0);
        octal(&mut header[116..124], 0);
        octal(&mut header[124..136], contents.len());
        octal(&mut header[136..148], 0);
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend(header);
        out.extend(*contents);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

/// `sha256sum`'s digest of `bytes`, from the system's own tool (no hashing crate here).
#[cfg(unix)]
fn sha256_hex(bytes: &[u8]) -> String {
    use std::io::Write;
    let tools: [(&str, &[&str]); 2] = [("sha256sum", &[]), ("shasum", &["-a", "256"])];
    for (tool, args) in tools {
        let Ok(mut child) = std::process::Command::new(tool)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
        else {
            continue;
        };
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(bytes)
            .expect("the bytes");
        let output = child.wait_with_output().expect("the digest");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        return text
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned();
    }
    panic!("no sha256sum or shasum on this machine")
}

/// The release a fake upstream publishes: a path's status and body, everything else 404.
#[derive(Clone, Default)]
struct Release {
    answers: Vec<(String, u16, Vec<u8>)>,
    asked: Arc<std::sync::Mutex<Vec<String>>>,
}

const ASSET: &str = "codewiki-x86_64-unknown-linux-gnu.tar.gz";

impl Release {
    fn publishing(checksum: (u16, Vec<u8>), archive: (u16, Vec<u8>)) -> Self {
        let at = format!("/0xsyncroot/codewiki/releases/download/v0.2.1/{ASSET}");
        Self {
            answers: vec![
                (format!("{at}.sha256"), checksum.0, checksum.1),
                (at, archive.0, archive.1),
            ],
            asked: Arc::default(),
        }
    }

    /// Served on loopback, on the runtime the test drives: its base URL.
    fn serve(&self, runtime: &tokio::runtime::Runtime) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))
            .expect("a port");
        let base = format!(
            "http://127.0.0.1:{}",
            listener.local_addr().expect("an address").port()
        );
        let release = self.clone();
        runtime.spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let release = release.clone();
                tokio::spawn(async move {
                    let mut received = Vec::new();
                    let mut chunk = [0_u8; 4096];
                    while !received.windows(4).any(|window| window == b"\r\n\r\n") {
                        match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => received.extend_from_slice(&chunk[..read]),
                        }
                    }
                    let head = String::from_utf8_lossy(&received).into_owned();
                    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
                    release.asked.lock().expect("asked").push(path.clone());
                    let (status, body) = release
                        .answers
                        .iter()
                        .find(|(at, _, _)| *at == path)
                        .map_or((404, b"Not Found".to_vec()), |(_, status, body)| {
                            (*status, body.clone())
                        });
                    let head = format!(
                        "HTTP/1.1 {status} Answered\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        base
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("asked").clone()
    }
}

/// The recording's database and checkouts with the switch on, on a supported machine whose cache
/// holds nothing: the store, its writer, the cache root and the checkouts' root.
fn switched_on(root: &str) -> (Store, Arc<Writer>, std::path::PathBuf, String) {
    let _ = std::fs::remove_dir_all(root);
    let recorded = common::fixture("ported-repository-index.json");
    let recorded: Value =
        serde_json::from_str(&recorded.to_string().replace("$ROOT", root)).expect("JSON");
    let (store, writer) = store_with(&recorded["tables"]);
    let worktree_root = text(&recorded["worktreeRoot"]).to_owned();
    for key in ["SHOP-1", "SHOP-3", "SHOP-4", "SHOP-5"] {
        std::fs::create_dir_all(format!("{worktree_root}/{key}")).expect("a checkout");
    }
    let intelligence = std::path::PathBuf::from(text(&recorded["intelligenceRoot"]));
    store
        .write(|connection| {
            connection.execute_batch(
                "INSERT INTO app_settings (key, value, updated_at) \
                 VALUES ('repositoryIntelligence.enabled', 'true', 1750000000000)",
            )
        })
        .expect("the switch on");
    binary::pretend_machine(Some(("linux", "x64")));
    (store, writer, intelligence, worktree_root)
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
}

/// The index EO had never built (SHOP-5's), which a failed fetch writes `failed`.
const NEVER_BUILT: &str = "0198b000-0000-7000-8000-000000000025";

fn row(writer: &Writer, id: &str) -> (String, Option<String>) {
    writer
        .read(|connection| {
            connection.query_row(
                "SELECT status, error_message FROM repository_indexes WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })
        .expect("the row")
}

/// A press whose binary EO has not fetched yet fetches it natively (rust/W8.md LF-1): the
/// published checksum first, then the archive, verified and unpacked into place; the press is then
/// held, in flight until its `finish`, with the item answered for the core to claim.
#[cfg(unix)]
#[test]
fn a_press_fetches_the_binary_it_needs() {
    use std::os::unix::fs::PermissionsExt;
    let root = format!("{}-fetch", scratch_root());
    let (store, _writer, intelligence, worktree_root) = switched_on(&root);
    let archive = gzip(&tar(&[("codewiki", b"#!/bin/sh\nexit 0\n", 0o644)]));
    let release = Release::publishing(
        (
            200,
            format!("{}  {ASSET}\n", sha256_hex(&archive).to_uppercase()).into_bytes(),
        ),
        (200, archive),
    );
    let runtime = runtime();
    install::pretend_releases(Some(&release.serve(&runtime)));

    let Ok(doors::Prepared::Fetch(fetching)) =
        doors::prepare(&store, &intelligence, Some(&worktree_root), NEVER_BUILT)
    else {
        panic!("a press with nothing cached fetches first");
    };
    // In flight while it fetches.
    assert_eq!(
        doors::prepare(&store, &intelligence, Some(&worktree_root), NEVER_BUILT).expect("prepare"),
        doors::Prepared::Answer(json!({
            "ok": false,
            "problem": "EO is already working on that index. It will say what happened when it has finished.",
        }))
    );
    let answer = runtime
        .block_on(doors::fetch_and_hold(
            &store,
            &intelligence,
            NEVER_BUILT,
            fetching,
        ))
        .expect("the fetch");
    assert_eq!(
        answer,
        json!({ "ok": true, "itemId": "0198b000-0000-7000-8000-000000000019" })
    );
    assert_eq!(
        release.asked(),
        [
            format!("/0xsyncroot/codewiki/releases/download/v0.2.1/{ASSET}.sha256"),
            format!("/0xsyncroot/codewiki/releases/download/v0.2.1/{ASSET}"),
        ]
    );
    let installed = binary::install_directory(&intelligence).join("codewiki");
    let mode = std::fs::metadata(&installed)
        .expect("the binary installed")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o755, "made executable");
    assert!(
        !std::path::Path::new(&format!(
            "{}.partial",
            binary::install_directory(&intelligence).to_string_lossy()
        ))
        .exists(),
        "nothing left half-installed"
    );
    assert!(matches!(
        binary::resolve(&intelligence),
        binary::Resolved::Cached(_)
    ));
    // Held now: still in flight, and a claim refused ends it with nothing done.
    assert!(matches!(
        doors::prepare(&store, &intelligence, Some(&worktree_root), NEVER_BUILT),
        Ok(doors::Prepared::Answer(ref refused)) if refused["ok"] == false
    ));
    assert_eq!(
        doors::finish(NEVER_BUILT, Some("Something else holds that ticket.")),
        doors::Finished::Answer(Ok(json!({
            "ok": false,
            "index": null,
            "problem": "Something else holds that ticket.",
        })))
    );
    // With the binary cached, the next press is held at once, as `index_for_agents.rs` replays.
    let Ok(doors::Prepared::Answer(held)) =
        doors::prepare(&store, &intelligence, Some(&worktree_root), NEVER_BUILT)
    else {
        panic!("the cached binary is used");
    };
    assert_eq!(held["ok"], true);
    let _ = doors::finish(NEVER_BUILT, Some("done"));
    install::pretend_releases(None);
    binary::pretend_machine(None);
    let _ = std::fs::remove_dir_all(&root);
}

/// Every way a fetch can fail ends the press with the reason on the row and EO's sentence
/// answered, installs nothing, and leaves the next press free to try again; the index step says
/// the same in the comment's words.
#[cfg(unix)]
#[test]
fn a_fetch_that_fails_is_written_down_and_refused() {
    let root = format!("{}-unfetched", scratch_root());
    let good = gzip(&tar(&[("codewiki", b"#!/bin/sh\n", 0o755)]));
    let digest = |bytes: &[u8]| {
        (
            200,
            format!("{}  {ASSET}\n", sha256_hex(bytes)).into_bytes(),
        )
    };
    let unsafe_archive = gzip(&tar(&[("../codewiki", b"#!/bin/sh\n", 0o755)]));
    let elsewhere = gzip(&tar(&[("bin/codewiki", b"#!/bin/sh\n", 0o755)]));
    let failures = [
        (
            "no checksum published",
            Release::publishing((404, b"Not Found".to_vec()), (200, good.clone())),
            format!(
                "Installing CodeWiki failed — `the published checksum for {ASSET} answered HTTP 404`"
            ),
        ),
        (
            "a checksum that is not a digest",
            Release::publishing((200, b"<html>moved</html>".to_vec()), (200, good.clone())),
            format!(
                "Installing CodeWiki failed — `the published checksum for {ASSET} was not a SHA-256 digest, so the download cannot be verified`"
            ),
        ),
        (
            "the archive refused",
            Release::publishing(digest(&good), (503, Vec::new())),
            "Downloading CodeWiki failed: HTTP 503.".to_owned(),
        ),
        (
            "an archive that does not match",
            Release::publishing(digest(b"something else"), (200, good.clone())),
            "The CodeWiki download did not match the SHA-256 checksum published beside it, so EO discarded it. Nothing was installed. This is worth reporting.".to_owned(),
        ),
        (
            "an archive reaching outside",
            Release::publishing(digest(&unsafe_archive), (200, unsafe_archive.clone())),
            "The CodeWiki archive contained an unsafe path (`../codewiki`); nothing was installed."
                .to_owned(),
        ),
        (
            "an archive without the binary at its root",
            Release::publishing(digest(&elsewhere), (200, elsewhere.clone())),
            "The CodeWiki archive did not contain codewiki. EO will not guess at which file to run."
                .to_owned(),
        ),
    ];
    for (what, release, reason) in failures {
        let (store, writer, intelligence, worktree_root) = switched_on(&root);
        let runtime = runtime();
        install::pretend_releases(Some(&release.serve(&runtime)));

        let Ok(doors::Prepared::Fetch(fetching)) =
            doors::prepare(&store, &intelligence, Some(&worktree_root), NEVER_BUILT)
        else {
            panic!("{what}: a press with nothing cached fetches first");
        };
        let answer = runtime
            .block_on(doors::fetch_and_hold(
                &store,
                &intelligence,
                NEVER_BUILT,
                fetching,
            ))
            .expect("the fetch");
        assert_eq!(
            answer,
            json!({
                "ok": false,
                "problem": "EO could not run the indexer on this machine, so it could not touch this index. What the indexer said about it is on this index under Advanced.",
            }),
            "{what}: the answer"
        );
        assert_eq!(
            row(&writer, NEVER_BUILT),
            ("failed".to_owned(), Some(reason.clone())),
            "{what}: the row"
        );
        assert!(
            !binary::install_directory(&intelligence).exists(),
            "{what}: nothing installed"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&intelligence)
            .map(|entries| entries.flatten().map(|entry| entry.file_name()).collect())
            .unwrap_or_default();
        assert!(leftovers.is_empty(), "{what}: left {leftovers:?}");
        // The press is over: the next one tries again rather than being turned away.
        assert!(
            matches!(
                doors::prepare(&store, &intelligence, Some(&worktree_root), NEVER_BUILT),
                Ok(doors::Prepared::Fetch(_))
            ),
            "{what}: free to try again"
        );
        let _ = doors::finish(NEVER_BUILT, Some("done"));

        // The index step: the same reason recorded, and said in a comment's words. Its checkout
        // is cut from a repository, so there is one, and the press's stand-in is gone.
        let shop = format!("{root}/shop");
        std::fs::create_dir_all(&shop).expect("the repository");
        for args in [
            &["init", "-q", "-b", "main"][..],
            &[
                "-c",
                "user.name=EO",
                "-c",
                "user.email=eo@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "start",
            ][..],
        ] {
            let status = std::process::Command::new("git")
                .args(args)
                .current_dir(&shop)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .expect("git");
            assert!(status.success(), "git {args:?}");
        }
        std::fs::remove_dir_all(format!("{worktree_root}/SHOP-5")).expect("the stand-in");
        let item = store
            .read(|connection| {
                Ok(require_item(
                    connection,
                    &json!("0198b000-0000-7000-8000-000000000019"),
                ))
            })
            .expect("a read")
            .expect("the item");
        let now = || 1_750_000_000_000;
        let step = IndexStep {
            root: &intelligence,
            worktree_root: Some(&worktree_root),
            signal: None,
            now: &now,
        };
        // `ensure` set: the step's run row is still the step's to make, so none is updated.
        let answered = runtime
            .block_on(index_step(&store, &step, &json!({ "ensure": true }), &item))
            .expect("the index step")
            .unwrap_or_else(|| panic!("{what}: handed to Node"));
        assert_eq!(answered["outcome"]["ok"], false, "{what}: {answered}");
        assert!(
            answered["lines"]
                .as_array()
                .expect("lines")
                .contains(&json!(
                    "Downloading CodeWiki 0.2.1, which EO has not fetched on this machine yet."
                )),
            "{what}: {answered}"
        );
        assert!(
            !text(&answered["outcome"]["reason"]).is_empty(),
            "{what}: {answered}"
        );
        assert_eq!(
            row(&writer, NEVER_BUILT),
            ("failed".to_owned(), Some(reason.clone())),
            "{what}: the row after the step"
        );
        install::pretend_releases(None);
        binary::pretend_machine(None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
