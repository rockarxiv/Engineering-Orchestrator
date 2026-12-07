//! Which subsystems Rust owns this launch (rust/CORE.md, rule 1).
//!
//! Decided here, once, before the backend starts, and sent to it in `hello.rustOwns` (apps/shell/LINK.md).
//! Neither side can disagree with it, because neither side decides it: the backend reads the
//! list (`platform.rustOwns`) and skips what is in it, and the shell starts only what is in it.
//! Ownership never changes while the app runs, so a change of owner happens at a launch and no
//! state has to cross from one process to the other.
//!
//! A subsystem is on when [`DEFAULTS`] turns it on for this OS and no kill switch turns it off.
//! The kill switches are the ones the WebAssembly ports already answer to (`@eo/rust`'s
//! `rustUnitDisabled`), read the same way, plus a file for a person who cannot set a variable:
//!
//! - `EO_RUST=off`: every subsystem stays with Node.
//! - `EO_RUST_OFF=jobs,notifier`: the ones named stay with Node (comma-separated, trimmed).
//! - `<userData>/rust-off`: empty, every subsystem stays with Node; otherwise the names in it
//!   (separated by commas or line breaks) do. Support can ask for this file where an
//!   environment variable is out of reach.
//!
//! **Whether Node is spawned at all** (rust/W8.md, L1) is decided with it, once per launch
//! ([`Launch`]): a launch that owns every subsystem and that no kill switch touched spawns no
//! Node backend, and the core boots itself; any kill switch at all, even one naming only a
//! WebAssembly port (`EO_RUST_OFF=dag-rs`) or nothing the core has, is a launch with Node as
//! before L1, owning what the switches leave it.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;

/// A subsystem Rust owns by default, on the OSes named (as Node's `process.platform` names
/// them), so one OS can lag a wave (CORE.md §4, "Windows").
#[derive(Debug, Clone, Copy)]
pub struct OnByDefault {
    pub subsystem: &'static str,
    pub on: &'static [&'static str],
}

/// The three OSes, as Node's `process.platform` names them.
pub const EVERYWHERE: &[&str] = &["linux", "darwin", "win32"];

/// What Rust owns when nothing turns it off, wave by wave (CORE.md §2): W1 `jobs`, then W2
/// `outbound`, `notifier` and `view`, then W3 `runtimes`, then W4 `mcp`, and so on.
///
/// Since W8's L1 every subsystem is on by default on Linux and macOS, so a launch there with no
/// kill switch owns all of them and spawns no Node backend ([`Launch`]). Windows still leaves
/// `jobs`, and the loop and the pack that drive it, to Node (see `jobs` below), so a Windows
/// launch spawns the Node backend for those. Each entry below still says
/// what proved it, and where: on Linux, through the scenario harness. Where an entry says it was
/// held back from macOS or Windows, that is now what the person's comparison of this branch with
/// the Electron build has to show, and a kill switch is the way back (rust/W8.md, "The lift").
pub const DEFAULTS: &[OnByDefault] = &[
    // W1: the job scheduler, the watch intake and their module launcher (`core::jobs`), on
    // Linux, where every scenario passes in the harness's `mixed:jobs` configuration and every
    // earlier one, the module host and every read a module makes of the board included
    // (`watch-module-reads`). Still held from Windows: `eo-process` opens a child's descriptors
    // past stderr there as libuv does since W8's W-1, but no module run the core started (a
    // module step, a watch check, a module's tests) has run on Windows yet. A Windows launch
    // therefore leaves `jobs` to Node and, owning less than every subsystem, spawns the Node
    // backend as before L1, until that has run (rust/CORE.md, "Where W8 stands (W-1)"). Not run
    // on macOS by the harness.
    OnByDefault {
        subsystem: "jobs",
        on: &["linux", "darwin"],
    },
    // W2: the inbox's badge and notifications (`core::notifier`), on Linux, where every scenario
    // passes in `mixed:jobs,notifier,view`, `notification-once` among them. Held from macOS and
    // Windows until L1, as the harness has not run there.
    OnByDefault {
        subsystem: "notifier",
        on: EVERYWHERE,
    },
    // W2: the current view, the canvas's tabs and the updater's answers (`core::view`), on Linux,
    // for the same reason (`view-and-canvas`, and `ported-view.json` replayed).
    OnByDefault {
        subsystem: "view",
        on: EVERYWHERE,
    },
    // W2: the archive and message sweeps, the outbox drain with its Jira sender, and the Jira
    // pull with its kick (`core::outbound`), on Linux, where every scenario passes in
    // `mixed:jobs,notifier,outbound,view` (`jira-outbox-drain`, `jira-outbox-retry`,
    // `jira-pull-mirrors` and `jira-pull-kick` among them). One difference is left, and it holds
    // nothing back: the sweeps' launch pass is asked for at the line of `startMain` where the
    // backend's ran and writes what it wrote, but its announcements (`items:changed`,
    // `messages:changed`, each note's `commentPosted`) reach the backend's listeners and any
    // window a moment after `startMain`'s synchronous start returns, where the backend's went
    // out inside it and reached nobody outside the backend. No window is open then, and a person
    // sees the same board either way. Held from macOS and Windows until L1, as the harness has
    // not run there.
    OnByDefault {
        subsystem: "outbound",
        on: EVERYWHERE,
    },
    // W3: the runtime manager (`core::runtimes`): the auth cache, sign-ins and their children,
    // Claude's stored key, installs, enable and remove, and the reconciliation at launch, on Linux,
    // where every scenario passes in `mixed:jobs,notifier,outbound,runtimes,view`
    // (`runtime-sign-in-lifts-block`, `runtime-signed-out-mid-run` and
    // `runtime-install-enable-remove` among them) and `ported-runtimes.json` is replayed. Two
    // differences are left, and neither is visible to a person. The launch reconciliation sends
    // none of what it would announce before its first request: the backend's said it inside
    // `startMain`'s synchronous start, before any window or the link's push relay could hear it.
    // And a sign-in's child does not inherit `CLAUDE_AGENT_SDK_VERSION`, which the TypeScript
    // Claude Agent SDK writes into the backend's own environment on its first query (the Rust
    // bridge does not), so it is the SDK's mark on that process rather than anything EO hands
    // the CLI. Nothing here needs `spawn_with_pipes`, so Windows waits only on the harness
    // having run there, as macOS does.
    OnByDefault {
        subsystem: "runtimes",
        on: EVERYWHERE,
    },
    // W4: EO's two MCP hosts (`core::mcp`): the outside clients' listener with its sessions, gate,
    // token and reconcile queue, and the administrative one with its per-turn leases, on Linux,
    // where every scenario passes in `mixed:jobs,mcp,notifier,outbound,runtimes,view`
    // (`mcp-outside-client` and `mcp-admin-lease` among them) and `ported-mcp.json` is replayed over
    // real sockets. A tool's run stays the backend's (`ask mcpTool`), so every answer a tool gives
    // is the TypeScript's. What is left is below a client's notice: Node's own HTTP framing (its
    // `Date` and `Keep-Alive` headers, its raw 400 for an unparseable request), the sentence for a
    // bind error other than a busy port, and zod's issues for malformed params beyond the
    // wrong-type ones. Held from macOS and Windows until L1, as the harness has not run
    // there.
    OnByDefault {
        subsystem: "mcp",
        on: EVERYWHERE,
    },
    // W6: Claude's adapter in the Rust provider host (`rust/eo-provider-host`), a child of the
    // backend, on Linux, where `providerParity.test.ts` proves every capability on it
    // (`claude-rust`) and every scenario passes in
    // `mixed:jobs,mcp,notifier,outbound,provider-claude,runtimes,view`. The one difference left is
    // the SDK's mark on the CLI (`CLAUDE_AGENT_SDK_VERSION`, the Rust SDK's own, as the
    // production bridge already sends). Held from macOS until L1, as the harness has not run
    // there, and from Windows, where the TypeScript's Rust SDK bridge is not on either. Codex's
    // adapter (`provider-codex`) is still the backend's.
    OnByDefault {
        subsystem: "provider-claude",
        on: EVERYWHERE,
    },
    // W6: Codex's app-server client in the provider host (the JSON-RPC, the app-server's process
    // tree, the process-wide warm thread, sampling and the turn's translation), which the
    // TypeScript Codex adapter drives, on Linux, where `providerParity.test.ts` proves every
    // capability on it (`codex-rust`) and every scenario passes in
    // `mixed:jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view`. Held from
    // macOS and Windows until L1, as `provider-claude` was.
    OnByDefault {
        subsystem: "provider-codex",
        on: EVERYWHERE,
    },
    // W7d: the loop itself (`core`, rust/W7D.md's flip), on Linux, where every scenario passes
    // in `mixed:jobs,mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view,core`
    // (`coreNotYet.json`'s `mixed` is empty), `cross-launch-kill-switch` holds a crash under it
    // carried on by Node and back, and no `Unwired` seam is left that an installation on its own
    // reaches (F2). It implies everything it drives ([`CORE_DRIVES`], all on by default here
    // already), and `EO_RUST_OFF=core` returns it to Node. An installation in organisation mode
    // is owned as any other since the core writes a note to the record's memory (W8 LB-3). The
    // two-week soak the plan asks for is still to come. Held from Windows with `jobs`, which it
    // drives: owning the loop there would bring the module launcher with it.
    OnByDefault {
        subsystem: CORE,
        on: &["linux", "darwin"],
    },
    // W8's switch for the developer pack in Rust (`pack-developer`), on since L1, where every
    // scenario passes in the harness's `m10` and `rust` with the Rust pack answering what a pack
    // contributes. It implies `core` ([`with_core_drives`]), so it is held from Windows with it.
    OnByDefault {
        subsystem: PACK_DEVELOPER,
        on: &["linux", "darwin"],
    },
];

/// The subsystems that are W6's adapters in the provider host (`rust/eo-provider-host`), one per
/// backend, which `EO_RUST_PROVIDERS=off` turns off together.
pub const PROVIDERS: &[&str] = &["provider-claude", "provider-codex"];

/// The loop itself (rust/W7D.md): the supervisor, the device record, side calls, the write
/// bridge and the assistant. The core installs its supervisor (S5) and the channels that reach
/// it when it owns `core`, which [`DEFAULTS`] turns on on Linux since F2 and everywhere since
/// L1. Where it is owned it implies [`CORE_DRIVES`] ([`decide`]).
pub const CORE: &str = "core";

/// What `core` will imply (rust/W7D.md): the subsystems the loop drives locally, so `core` is
/// one ownership unit and their slots are never split across processes.
pub const CORE_DRIVES: &[&str] = &[
    "provider-claude",
    "provider-codex",
    "mcp",
    "runtimes",
    "jobs",
    "outbound",
    "notifier",
];

/// The developer pack in Rust (rust/W8.md, "The pack moves dark behind its own name"): where it is
/// owned, the core asks the Rust pack (`eo_core::pack`) what a pack contributes, and the pack
/// answers what it has ported and asks Node's for the rest; where it is not, every contribution
/// is asked of Node's pack. On by default since W8's L1. It implies [`CORE`], whose supervisor
/// is what asks; a kill switch that returns the loop to Node returns the pack with it.
pub const PACK_DEVELOPER: &str = "pack-developer";

/// The file a kill switch can be written to, in the data directory.
pub const RUST_OFF_FILE: &str = "rust-off";

/// The subsystems Rust owns this launch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RustOwns(BTreeSet<String>);

impl RustOwns {
    /// Nothing: every subsystem with Node.
    pub fn none() -> Self {
        Self::default()
    }

    /// Exactly these, as a test or the harness's `mixed:<owns>` configuration names them.
    pub fn of<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self(names.into_iter().map(str::to_owned).collect())
    }

    pub fn has(&self, subsystem: &str) -> bool {
        self.0.contains(subsystem)
    }

    /// The names, sorted, as `hello.rustOwns` carries them.
    pub fn names(&self) -> Vec<String> {
        self.0.iter().cloned().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// What turns subsystems off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Off {
    everything: bool,
    named: BTreeSet<String>,
}

impl Off {
    /// Whether any kill switch was set at all, whatever it names.
    fn any(&self) -> bool {
        self.everything || !self.named.is_empty()
    }

    fn read(env: &dyn Fn(&str) -> Option<OsString>, rust_off_file: Option<&str>) -> Self {
        let var = |name: &str| env(name).map(|value| value.to_string_lossy().into_owned());
        let mut off = Self {
            everything: var("EO_RUST").as_deref() == Some("off"),
            named: BTreeSet::new(),
        };
        off.named
            .extend(names(&var("EO_RUST_OFF").unwrap_or_default(), &[',']));
        // W6's own switch: the agents' backends back on their TypeScript adapters, both at once.
        if var("EO_RUST_PROVIDERS").as_deref() == Some("off") {
            off.named
                .extend(PROVIDERS.iter().map(|name| (*name).to_owned()));
        }
        if let Some(text) = rust_off_file {
            let listed = names(text, &[',', '\n', '\r']);
            if listed.is_empty() {
                off.everything = true;
            }
            off.named.extend(listed);
        }
        off
    }

    fn turns_off(&self, subsystem: &str) -> bool {
        self.everything || self.named.contains(subsystem)
    }
}

fn names(text: &str, separators: &[char]) -> Vec<String> {
    text.split(separators)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// What Rust owns, from `defaults` for `platform` and whatever the kill switches turn off.
/// `rust_off_file` is the text of `<userData>/rust-off`, or `None` when there is no such file.
pub fn decide(
    defaults: &[OnByDefault],
    platform: &str,
    env: &dyn Fn(&str) -> Option<OsString>,
    rust_off_file: Option<&str>,
) -> RustOwns {
    let off = Off::read(env, rust_off_file);
    let decided = RustOwns(
        defaults
            .iter()
            .filter(|default| default.on.contains(&platform))
            .map(|default| default.subsystem)
            .filter(|subsystem| !off.turns_off(subsystem))
            .map(str::to_owned)
            .collect(),
    );
    with_core_drives(decided, &off)
}

/// `core` is one ownership unit (rust/W7D.md): where it is owned, so is every subsystem it drives
/// locally ([`CORE_DRIVES`]), so their slots are never split across processes; and a kill switch
/// that returns one of them to Node returns the loop with it.
fn with_core_drives(owns: RustOwns, off: &Off) -> RustOwns {
    let RustOwns(mut names) = owns;
    if names.contains(PACK_DEVELOPER) {
        if off.turns_off(CORE) {
            names.remove(PACK_DEVELOPER);
        } else {
            names.insert(CORE.to_owned());
        }
    }
    if !names.contains(CORE) {
        return RustOwns(names);
    }
    if CORE_DRIVES.iter().any(|drive| off.turns_off(drive)) {
        names.remove(CORE);
        names.remove(PACK_DEVELOPER);
        return RustOwns(names);
    }
    names.extend(CORE_DRIVES.iter().map(|drive| (*drive).to_owned()));
    RustOwns(names)
}

/// `owns` as a launch that would own it owns it once `EO_RUST_OFF` is `rust_off`, read as
/// [`decide`] reads it: the core host's `--rust-off`, with which the scenario harness relaunches
/// under the kill switch (rust/W7D.md, the flip's cross-launch scenario), through the code a real
/// launch decides with.
pub fn with_rust_off(owns: &RustOwns, rust_off: &str) -> RustOwns {
    let off = Off::read(
        &|name| (name == "EO_RUST_OFF").then(|| OsString::from(rust_off)),
        None,
    );
    let kept = RustOwns(
        owns.0
            .iter()
            .filter(|subsystem| !off.turns_off(subsystem))
            .cloned()
            .collect(),
    );
    with_core_drives(kept, &off)
}

/// Every subsystem the core can own ([`DEFAULTS`]' subsystems, on any OS): what a launch that
/// spawns no Node owns, all of it.
pub fn every_subsystem() -> RustOwns {
    RustOwns(
        DEFAULTS
            .iter()
            .map(|default| default.subsystem.to_owned())
            .collect(),
    )
}

/// What a launch owns, and whether it spawns the Node backend beside the core (rust/W8.md, L1):
/// decided once, before anything starts, and never changed while the app runs (rule 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub owns: RustOwns,
    /// Whether a kill switch was set: `EO_RUST=off`, `EO_RUST_OFF` naming anything,
    /// `EO_RUST_PROVIDERS=off`, or the `rust-off` file.
    pub switched_off: bool,
}

impl Launch {
    /// Whether the Node backend is spawned: wherever a kill switch was set, and wherever the core
    /// does not own every subsystem, since only Node can answer for the rest. A launch that owns
    /// everything with no switch set is Node-free: the core boots itself, and a channel it does
    /// not answer is refused (`router::Refusal`), never forwarded.
    pub fn spawns_node(&self) -> bool {
        if self.switched_off {
            return true;
        }
        let every = every_subsystem();
        !every.0.iter().all(|subsystem| self.owns.has(subsystem))
    }
}

/// [`decide`], and whether that launch spawns Node ([`Launch::spawns_node`]).
pub fn decide_launch(
    defaults: &[OnByDefault],
    platform: &str,
    env: &dyn Fn(&str) -> Option<OsString>,
    rust_off_file: Option<&str>,
) -> Launch {
    Launch {
        owns: decide(defaults, platform, env, rust_off_file),
        switched_off: Off::read(env, rust_off_file).any(),
    }
}

/// [`this_launch`], and whether it spawns Node: what the shell decides with, once, before it
/// starts anything (rust/W8.md, L1).
pub fn launch(user_data: &Path, platform: &str) -> Launch {
    let file = rust_off_file(user_data);
    decide_launch(
        DEFAULTS,
        platform,
        &|name| std::env::var_os(name),
        file.as_deref(),
    )
}

/// The database a launch reads, in the data directory.
pub const DATABASE_FILE: &str = "eo.db";

/// [`decide`] for this launch: [`DEFAULTS`], this process's environment, and the data
/// directory's `rust-off` file. A file that is there but cannot be read turns everything off,
/// since whoever wrote it meant to turn something off. An installation in organisation mode is
/// owned as any other since W8 LB-3, when a note written to a moved project's memory became the
/// core's (the device record's `writeMemory`); before it, such a launch kept the loop with Node.
pub fn this_launch(user_data: &Path, platform: &str) -> RustOwns {
    by_defaults(user_data, platform)
}

/// [`this_launch`]: the defaults, the environment and the kill-switch file.
fn by_defaults(user_data: &Path, platform: &str) -> RustOwns {
    launch(user_data, platform).owns
}

/// The text of `<userData>/rust-off`, `None` where there is no such file, and empty (everything
/// off) where it is there and cannot be read.
fn rust_off_file(user_data: &Path) -> Option<String> {
    match std::fs::read(user_data.join(RUST_OFF_FILE)) {
        Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            eprintln!(
                "[eo-shell] {RUST_OFF_FILE} could not be read ({error}); Rust owns nothing this launch"
            );
            Some(String::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[OnByDefault] = &[
        OnByDefault {
            subsystem: "jobs",
            on: &["linux", "darwin", "win32"],
        },
        OnByDefault {
            subsystem: "notifier",
            on: &["linux", "darwin"],
        },
        OnByDefault {
            subsystem: "view",
            on: &["linux", "darwin", "win32"],
        },
    ];

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(value))
        }
    }

    #[test]
    fn the_providers_switch_turns_both_backends_off() {
        let table = &[
            OnByDefault {
                subsystem: "provider-claude",
                on: &["linux"],
            },
            OnByDefault {
                subsystem: "jobs",
                on: &["linux"],
            },
        ];
        assert_eq!(
            decide(table, "linux", &env(&[]), None).names(),
            ["jobs", "provider-claude"]
        );
        assert_eq!(
            decide(table, "linux", &env(&[("EO_RUST_PROVIDERS", "off")]), None).names(),
            ["jobs"]
        );
        let both = &[
            OnByDefault {
                subsystem: "provider-claude",
                on: &["linux"],
            },
            OnByDefault {
                subsystem: "provider-codex",
                on: &["linux"],
            },
        ];
        assert!(decide(both, "linux", &env(&[("EO_RUST_PROVIDERS", "off")]), None).is_empty());
        assert_eq!(
            decide(
                both,
                "linux",
                &env(&[("EO_RUST_OFF", "provider-codex")]),
                None
            )
            .names(),
            ["provider-claude"]
        );
        assert_eq!(
            decide(
                table,
                "linux",
                &env(&[("EO_RUST_OFF", "provider-claude")]),
                None
            )
            .names(),
            ["jobs"]
        );
    }

    #[test]
    fn every_subsystem_is_rust_s_on_every_os_since_the_lift() {
        let every = [
            "core",
            "jobs",
            "mcp",
            "notifier",
            "outbound",
            "pack-developer",
            "provider-claude",
            "provider-codex",
            "runtimes",
            "view",
        ];
        assert_eq!(every_subsystem().names(), every);
        for platform in ["linux", "darwin"] {
            assert_eq!(decide(DEFAULTS, platform, &env(&[]), None).names(), every);
        }
        // Windows leaves the module launcher to Node until a module run has passed there (W-1),
        // and the loop and the pack with it.
        let windows: Vec<&str> = every
            .iter()
            .copied()
            .filter(|name| !["core", "jobs", "pack-developer"].contains(name))
            .collect();
        assert_eq!(decide(DEFAULTS, "win32", &env(&[]), None).names(), windows);
        // The loop's kill switch returns the loop and the pack with it; what it drives stays Rust's.
        assert_eq!(
            decide(DEFAULTS, "linux", &env(&[("EO_RUST_OFF", "core")]), None).names(),
            [
                "jobs",
                "mcp",
                "notifier",
                "outbound",
                "provider-claude",
                "provider-codex",
                "runtimes",
                "view"
            ]
        );
        assert_eq!(
            decide(
                DEFAULTS,
                "linux",
                &env(&[(
                    "EO_RUST_OFF",
                    "mcp,notifier,outbound,provider-claude,provider-codex,runtimes,view"
                )]),
                None
            )
            .names(),
            ["jobs"]
        );
        assert!(
            decide(
                DEFAULTS,
                "darwin",
                &env(&[(
                    "EO_RUST_OFF",
                    "jobs,mcp,outbound,notifier,provider-claude,provider-codex,runtimes,view"
                )]),
                None
            )
            .is_empty()
        );
        assert!(decide(DEFAULTS, "win32", &env(&[("EO_RUST", "off")]), None).is_empty());
    }

    #[test]
    fn a_launch_spawns_node_only_where_a_kill_switch_is_set_or_something_is_left_to_it() {
        // Nothing set: every subsystem is the core's, and no Node is spawned, on Linux and macOS.
        for platform in ["linux", "darwin"] {
            let launch = decide_launch(DEFAULTS, platform, &env(&[]), None);
            assert_eq!(launch.owns, every_subsystem(), "{platform}");
            assert!(!launch.spawns_node(), "{platform}");
        }
        // On Windows `jobs` is still Node's, so the launch spawns it for that.
        let windows = decide_launch(DEFAULTS, "win32", &env(&[]), None);
        assert!(!windows.owns.has("jobs") && !windows.owns.has(CORE));
        assert!(windows.spawns_node());
        // Every kill switch is a launch with Node, owning what the switch leaves.
        let switched = [
            decide_launch(DEFAULTS, "linux", &env(&[("EO_RUST", "off")]), None),
            decide_launch(DEFAULTS, "linux", &env(&[("EO_RUST_OFF", "core")]), None),
            decide_launch(
                DEFAULTS,
                "linux",
                &env(&[("EO_RUST_PROVIDERS", "off")]),
                None,
            ),
            decide_launch(DEFAULTS, "linux", &env(&[]), Some("")),
            decide_launch(DEFAULTS, "linux", &env(&[]), Some("view")),
        ];
        for launch in &switched {
            assert!(launch.spawns_node(), "{launch:?}");
        }
        assert!(switched[0].owns.is_empty());
        assert!(!switched[1].owns.has(CORE) && switched[1].owns.has("jobs"));
        assert!(switched[3].owns.is_empty());
        // Even one naming nothing the core has, a WebAssembly port's: Node, owning everything.
        let port = decide_launch(DEFAULTS, "linux", &env(&[("EO_RUST_OFF", "dag-rs")]), None);
        assert_eq!(port.owns, every_subsystem());
        assert!(port.spawns_node());
        // An empty `EO_RUST_OFF` names nothing, and `EO_RUST=on` is no switch.
        for set in [
            ("EO_RUST_OFF", ""),
            ("EO_RUST_OFF", " , "),
            ("EO_RUST", "on"),
        ] {
            assert!(!decide_launch(DEFAULTS, "linux", &env(&[set]), None).spawns_node());
        }
        // A launch that owns less than everything leaves the rest to Node, switch or none.
        assert!(decide_launch(TABLE, "linux", &env(&[]), None).spawns_node());
    }

    #[test]
    fn the_launch_reads_the_file_in_the_data_directory() {
        let scratch =
            std::env::temp_dir().join(format!("eo-rust-off-launch-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).expect("a scratch directory");
        let _ = std::fs::remove_file(scratch.join(RUST_OFF_FILE));
        // The process's own environment may hold a switch (the scenario harness sets
        // `EO_RUST=off`), so only the file's effect is asserted.
        let before = launch(&scratch, "linux");
        std::fs::write(scratch.join(RUST_OFF_FILE), "").expect("the file is written");
        let after = launch(&scratch, "linux");
        assert!(after.spawns_node() && after.owns.is_empty());
        assert!(before.switched_off || !before.spawns_node());
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn the_defaults_are_per_os() {
        assert_eq!(
            decide(TABLE, "linux", &env(&[]), None).names(),
            ["jobs", "notifier", "view"]
        );
        assert_eq!(
            decide(TABLE, "win32", &env(&[]), None).names(),
            ["jobs", "view"]
        );
        assert!(decide(TABLE, "freebsd", &env(&[]), None).is_empty());
    }

    #[test]
    fn every_kill_switch_returns_a_subsystem_to_node() {
        assert!(decide(TABLE, "linux", &env(&[("EO_RUST", "off")]), None).is_empty());
        // Only the exact word, as `rustUnitDisabled` reads it.
        assert_eq!(
            decide(TABLE, "linux", &env(&[("EO_RUST", "on")]), None).names(),
            ["jobs", "notifier", "view"]
        );
        let owns = decide(
            TABLE,
            "linux",
            &env(&[("EO_RUST_OFF", " notifier , dag-rs,")]),
            None,
        );
        assert_eq!(owns.names(), ["jobs", "view"]);
        assert!(owns.has("jobs") && !owns.has("notifier"));

        assert_eq!(
            decide(TABLE, "linux", &env(&[]), Some("view\r\njobs\n")).names(),
            ["notifier"]
        );
        assert!(decide(TABLE, "linux", &env(&[]), Some("")).is_empty());
        assert!(decide(TABLE, "linux", &env(&[]), Some(" \n")).is_empty());
        assert_eq!(
            decide(
                TABLE,
                "linux",
                &env(&[("EO_RUST_OFF", "jobs")]),
                Some("view")
            )
            .names(),
            ["notifier"]
        );
    }

    #[test]
    fn the_file_is_read_from_the_data_directory() {
        let scratch = std::env::temp_dir().join(format!("eo-rust-off-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).expect("a scratch directory");
        std::fs::write(scratch.join(RUST_OFF_FILE), "").expect("the file is written");
        // An empty file turns everything off.
        assert!(this_launch(&scratch, "linux").is_empty());
        std::fs::write(scratch.join(RUST_OFF_FILE), "notifier").expect("the file is written");
        assert!(!this_launch(&scratch, "linux").has("notifier"));
        // And one naming `jobs` returns Linux's jobs to Node.
        std::fs::write(scratch.join(RUST_OFF_FILE), "jobs\n").expect("the file is written");
        assert!(!this_launch(&scratch, "linux").has("jobs"));
        let _ = std::fs::remove_dir_all(&scratch);
    }

    #[test]
    fn the_core_brings_what_it_drives_and_goes_with_any_of_it() {
        let table = &[
            OnByDefault {
                subsystem: CORE,
                on: &["linux"],
            },
            OnByDefault {
                subsystem: "view",
                on: &["linux"],
            },
        ];
        let owns = decide(table, "linux", &env(&[]), None);
        assert!(owns.has(CORE) && owns.has("view"));
        for drive in CORE_DRIVES {
            assert!(owns.has(drive), "{drive}");
        }
        // One of the subsystems it drives returned to Node takes the loop with it.
        let owns = decide(table, "linux", &env(&[("EO_RUST_OFF", "jobs")]), None);
        assert!(!owns.has(CORE) && !owns.has("jobs") && owns.has("view"));
        assert_eq!(
            decide(table, "linux", &env(&[("EO_RUST_OFF", "core")]), None).names(),
            ["view"]
        );
        // And `core` is a default on Linux and macOS since L1; Windows waits on `jobs`.
        let core = DEFAULTS
            .iter()
            .find(|default| default.subsystem == CORE)
            .expect("the loop is a default");
        assert_eq!(core.on, ["linux", "darwin"]);
    }

    /// A database at `name` in the temporary directory, made by `statements`, removed when
    /// dropped.
    struct Database(std::path::PathBuf);

    impl Database {
        fn new(name: &str, statements: &str) -> Self {
            let directory =
                std::env::temp_dir().join(format!("eo-owns-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(&directory).expect("a scratch directory");
            rusqlite::Connection::open(directory.join(DATABASE_FILE))
                .and_then(|connection| connection.execute_batch(statements))
                .expect("the database");
            Self(directory)
        }
    }

    impl Drop for Database {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_installation_in_organisation_mode_owns_the_loop_as_any_other() {
        // Signed in to a record and holding a project moved to one: since the core writes a note
        // to the record's memory (W8 LB-3), the launch is owned as a desktop on its own is.
        let database = Database::new(
            "organisation",
            "CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE projects (id TEXT PRIMARY KEY, managed_at INTEGER);
             INSERT INTO projects VALUES ('p', 1);
             INSERT INTO app_settings VALUES ('managed.serverAddress', '\"https://record.example\"', 0);",
        );
        let owns = this_launch(&database.0, "linux");
        assert!(owns.has(CORE) && owns.has("jobs") && owns.has("provider-claude"));
    }

    #[test]
    fn a_kill_switch_over_what_a_launch_would_own_is_read_as_a_launch_reads_it() {
        let all = RustOwns::of(
            [CORE, "view"]
                .into_iter()
                .chain(CORE_DRIVES.iter().copied()),
        );
        let without_core = with_rust_off(&all, "core");
        assert!(!without_core.has(CORE));
        assert_eq!(without_core.names().len(), all.names().len() - 1);
        // One of what the loop drives takes the loop with it, as at a launch.
        let without_jobs = with_rust_off(&all, " jobs ,");
        assert!(!without_jobs.has(CORE) && !without_jobs.has("jobs") && without_jobs.has("mcp"));
        assert_eq!(with_rust_off(&all, ""), all);
        // Nothing to turn off: what owns no `core` is left as it is.
        let mixed = RustOwns::of(["jobs", "view"]);
        assert_eq!(with_rust_off(&mixed, "core"), mixed);
    }

    #[test]
    fn the_developer_pack_in_rust_implies_the_loop_and_goes_with_it() {
        let pack = with_rust_off(&RustOwns::of([PACK_DEVELOPER]), "");
        assert!(pack.has(CORE) && pack.has("jobs") && pack.has(PACK_DEVELOPER));
        let all = RustOwns::of(
            [CORE, PACK_DEVELOPER]
                .into_iter()
                .chain(CORE_DRIVES.iter().copied()),
        );
        assert!(!with_rust_off(&all, "core").has(PACK_DEVELOPER));
        assert!(!with_rust_off(&all, "jobs").has(PACK_DEVELOPER));
        assert!(!with_rust_off(&all, PACK_DEVELOPER).has(PACK_DEVELOPER));
        assert!(with_rust_off(&all, PACK_DEVELOPER).has(CORE));
    }

    #[test]
    fn of_names_exactly_what_it_is_given() {
        let owns = RustOwns::of(["view", "jobs"]);
        assert_eq!(owns.names(), ["jobs", "view"]);
        assert!(RustOwns::none().is_empty());
    }
}
