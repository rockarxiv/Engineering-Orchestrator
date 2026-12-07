//! The decision's brief (rust/eo-core/src/core/channels/item_brief.rs and the developer pack's
//! `briefs.rs`, rust/W8.md LD-1), `items:brief`, against what the TypeScript does, recorded by
//! `apps/desktop/src/main/shell/ported.itemBrief.test.ts` (`ported-item-brief.json`).
//!
//! The recording's rows loaded into a migrated database (where the composition installs the
//! developer pack, whose renderers the core asks), with its stub `gh` and `glab` first on the
//! PATH: each answer, in the envelope, and every call the stubs took (the CLI, its argv, its
//! directory and the non-interactive variables it was given) must be the TypeScript's. And where
//! the core does not own the developer pack (rust/W8.md LE-2), the brief it makes of what Node's
//! packs render (`call pack.briefs.render`, recorded beside each case) must be the same answer,
//! and what the Rust packs render the same as what Node's did.

use std::rc::Rc;
use std::sync::Arc;

use eo_pack_developer::forge;
use eo_shell::core::channels::item_brief;
use eo_shell::core::store::{Announce, Recorder, Store};
use eo_shell::core::supervisor::seams::{LocalFuture, Pack};
use eo_shell::core::supervisor::side_call_slots::AbortSignal;
use eo_shell::ported::write::{Pusher, Writer};
use serde_json::{Value, json};

use super::common;

/// The scratch root, apart from the recording's and from the other replays'.
fn scratch_root() -> String {
    format!(
        "/tmp/eo-ported-item-brief-r{:05}",
        std::process::id() % 100_000
    )
}

fn text(value: &Value) -> &str {
    value.as_str().expect("text")
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// Every call the stub forges took during a case, as they kept it.
fn calls(state: &str) -> Value {
    let count: usize = std::fs::read_to_string(format!("{state}/count"))
        .map(|count| count.parse().expect("a count"))
        .unwrap_or(0);
    (1..=count)
        .map(|number| {
            let call = format!("{state}/calls/{number}");
            let argc: usize = read(&format!("{call}/argc")).parse().expect("argc");
            let argv: Vec<String> = (1..=argc)
                .map(|arg| read(&format!("{call}/arg.{arg}")))
                .collect();
            json!({
                "cli": read(&format!("{call}/cli")),
                "argv": argv,
                "cwd": read(&format!("{call}/cwd")),
                "env": read(&format!("{call}/env")),
            })
        })
        .collect()
}

#[test]
fn the_decisions_brief_is_the_typescripts() {
    use std::os::unix::fs::PermissionsExt;

    let root = scratch_root();
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("the scratch root");
    let recorded = common::fixture("ported-item-brief.json");
    let normalised = |value: &Value| -> Value {
        serde_json::from_str(&value.to_string().replace(&root, "$ROOT")).expect("JSON")
    };
    let recorded: Value =
        serde_json::from_str(&recorded.to_string().replace("$ROOT", &root)).expect("JSON");

    // The renderers the core asks are the ones the TypeScript installed, in its order.
    let installed: Vec<&str> = eo_core::pack::installed()
        .iter()
        .flat_map(|pack| pack.brief_renderers().iter().copied())
        .collect();
    let renderers: Vec<&str> = recorded["renderers"]
        .as_array()
        .expect("renderers")
        .iter()
        .map(text)
        .collect();

    for setup in recorded["setup"].as_array().expect("setup") {
        if let Some(directory) = setup.get("mkdir") {
            std::fs::create_dir_all(text(directory)).expect("a directory");
        } else {
            let path = text(&setup["write"]);
            std::fs::write(path, text(&setup["text"])).expect("a file");
            if let Some(mode) = setup.get("mode") {
                let mode = u32::from_str_radix(text(mode), 8).expect("a mode");
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
                    .expect("the mode");
            }
        }
    }
    let state = text(&recorded["forgeEnv"]["EO_STUB_FORGE"]).to_owned();
    let inherited = std::env::var("PATH").unwrap_or_default();
    forge::cli::set_environment(vec![
        (
            "PATH".to_owned(),
            format!("{}:{inherited}", text(&recorded["forgeEnv"]["PATH"])),
        ),
        ("EO_STUB_FORGE".to_owned(), state.clone()),
    ]);

    let connection = common::migrated();
    connection
        .execute_batch("PRAGMA foreign_keys = OFF")
        .expect("foreign keys off");
    common::load(&connection, &recorded["tables"]);
    assert_eq!(installed, renderers, "the installed renderers");
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1_750_000_000_000)) as _,
            Arc::new(common::Pushes::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    let store = Rc::new(Store::new(
        Arc::clone(&writer),
        Rc::new(Recorder::default()) as Rc<dyn Announce>,
    ));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");

    let cases = recorded["cases"].as_array().expect("cases");
    assert!(cases.len() > 20, "{} cases", cases.len());
    let scripted = |case: &Value| {
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(format!("{state}/calls")).expect("the stub's calls");
        for (index, scripted) in case["forge"].as_array().expect("forge").iter().enumerate() {
            let directory = format!("{state}/answers/{}", index + 1);
            std::fs::create_dir_all(&directory).expect("an answer");
            for stream in ["stdout", "stderr"] {
                if let Some(said) = scripted.get(stream) {
                    std::fs::write(format!("{directory}/{stream}"), text(said)).expect("a stream");
                }
            }
            let code = scripted["code"].as_i64().unwrap_or(0);
            std::fs::write(format!("{directory}/code"), code.to_string()).expect("a code");
        }
    };
    let mut rendered_cases = 0;
    for case in cases {
        let what = text(&case["what"]);
        // rust/W8.md LE-2: where the core does not own the developer pack, the renderers are
        // asked of Node's (`call pack.briefs.render`), here answering as the recording's did; the
        // brief the core makes of that is the same answer. The forge is never asked on this side.
        if let Some(rendered) = case.get("rendered") {
            scripted(&json!({ "forge": [] }));
            let node = Rc::new(Rendered(
                rendered.clone(),
                case["payload"]["itemId"].clone(),
            ));
            let answer = runtime.block_on(item_brief::answer_with(
                Rc::clone(&store),
                case.get("payload"),
                Some(node as Rc<dyn Pack>),
            ));
            assert_eq!(
                normalised(&answer),
                normalised(&case["answer"]),
                "{what}: the answer with Node's renderers"
            );
            assert_eq!(calls(&state), json!([]), "{what}: the forge was asked");
            // And what the core's composition answers the same question with, under
            // `pack-developer`: the Rust packs' renderers, the forge scripted afresh.
            scripted(case);
            let ours = runtime
                .block_on(item_brief::rendered_for(
                    &store,
                    text(&case["payload"]["itemId"]),
                ))
                .expect("rendered");
            assert_eq!(
                normalised(&ours),
                normalised(rendered),
                "{what}: what the Rust packs render"
            );
            rendered_cases += 1;
        }
        scripted(case);
        let answer = runtime.block_on(item_brief::answer(Rc::clone(&store), case.get("payload")));
        assert_eq!(
            normalised(&answer),
            normalised(&case["answer"]),
            "{what}: the answer"
        );
        assert_eq!(
            normalised(&calls(&state)),
            normalised(&case["calls"]),
            "{what}: the forge's calls"
        );
    }
    assert!(
        rendered_cases > 20,
        "{rendered_cases} cases rendered by Node"
    );
    forge::cli::set_environment(Vec::new());
    let _ = std::fs::remove_dir_all(&root);
}

/// Node's packs as the core's composition asks them for a brief (`call pack.briefs.render`): the
/// recording's answer, for the item the case asks about and nothing else.
struct Rendered(Value, Value);

impl Pack for Rendered {
    fn call(
        &self,
        kind: &str,
        method: &str,
        args: Value,
        _: Option<AbortSignal>,
    ) -> LocalFuture<Result<Value, String>> {
        assert_eq!((kind, method), ("briefs", "render"), "the pack was asked");
        assert_eq!(args, json!({ "itemId": self.1 }), "the brief's arguments");
        Box::pin(std::future::ready(Ok(self.0.clone())))
    }
}

/// A pack that names a renderer and does not render it says so on the brief, naming the method.
#[test]
fn an_unrendered_renderer_is_said_by_name() {
    struct Silent;
    impl eo_core::pack::Pack for Silent {
        fn id(&self) -> &str {
            "silent"
        }
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let connection = common::migrated();
    let writer = Arc::new(
        Writer::from_connection(
            connection,
            Arc::new(common::Frozen(1_750_000_000_000)) as _,
            Arc::new(common::Pushes::default()) as Arc<dyn Pusher>,
        )
        .expect("a writer"),
    );
    let store = Rc::new(Store::new(
        writer,
        Rc::new(Recorder::default()) as Rc<dyn Announce>,
    ));
    let said = runtime.block_on(eo_core::pack::Pack::render_brief(
        &Silent,
        "silent:brief",
        store,
        Value::Null,
    ));
    assert_eq!(
        said,
        Err("Pack::render_brief: the silent pack names the brief renderer silent:brief and does not render it".to_owned())
    );
}
