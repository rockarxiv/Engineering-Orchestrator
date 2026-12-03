//! Which agent runtimes EO knows how to fetch (`runtimes/catalog.ts`, A-08), the library set the
//! Claude adapter imports (`runtimes/packages.ts`'s `CLAUDE_SDK`), and where each lands
//! (`installDirectory`, `packageSetDirectory`, `runtimeRoot`).
//!
//! Pinned, as the TypeScript pins them: a version bump arrives with an EO release, the same
//! numbers on both sides.

use std::path::{Path, PathBuf};

/// One of `RuntimeIdSchema`'s runtimes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Runtime {
    Claude,
    Codex,
}

/// `Object.keys(RUNTIMES)`, in that order.
pub const RUNTIMES: [Runtime; 2] = [Runtime::Claude, Runtime::Codex];

impl Runtime {
    /// `"claude"` or `"codex"`, or `None` for anything else (`provider in RUNTIMES`).
    pub fn of(id: &str) -> Option<Self> {
        match id {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            _ => None,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    /// What to call it in front of a person.
    pub fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
        }
    }

    pub fn publisher(self) -> &'static str {
        match self {
            Self::Claude => "Anthropic PBC",
            Self::Codex => "OpenAI",
        }
    }

    pub fn terms_url(self) -> &'static str {
        match self {
            Self::Claude => "https://code.claude.com/docs/en/legal-and-compliance",
            Self::Codex => "https://github.com/openai/codex/blob/main/LICENSE",
        }
    }

    /// The pinned version, never `latest`.
    pub fn version(self) -> &'static str {
        match self {
            Self::Claude => "0.3.329",
            Self::Codex => "0.171.0",
        }
    }

    /// The npm package for a platform, or `None` where that platform is unsupported.
    pub fn package_for(self, platform: &str, arch: &str) -> Option<String> {
        let suffix = suffix(platform, arch)?;
        Some(match self {
            Self::Claude => format!("@anthropic-ai/claude-agent-sdk-{suffix}"),
            // Codex publishes its platform builds as versions of one package.
            Self::Codex => "@openai/codex".to_owned(),
        })
    }

    /// The executable's name, searched for in the extracted tree.
    pub fn binary_name(self, platform: &str) -> &'static str {
        match (self, platform == "win32") {
            (Self::Claude, true) => "claude.exe",
            (Self::Claude, false) => "claude",
            (Self::Codex, true) => "codex.exe",
            (Self::Codex, false) => "codex",
        }
    }

    /// `versionFor`: the exact version to request, which for Codex encodes the platform.
    pub fn version_for(self, platform: &str, arch: &str) -> Option<String> {
        let suffix = suffix(platform, arch)?;
        Some(match self {
            Self::Claude => self.version().to_owned(),
            Self::Codex => format!("{}-{suffix}", self.version()),
        })
    }
}

/// npm's platform suffix convention, shared by both SDKs.
fn suffix(platform: &str, arch: &str) -> Option<String> {
    let os = match platform {
        "win32" | "darwin" | "linux" => platform,
        _ => return None,
    };
    let cpu = match arch {
        "x64" | "arm64" => arch,
        _ => return None,
    };
    Some(format!("{os}-{cpu}"))
}

/// `process.arch`, as Node names this build's processor.
pub fn node_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        "arm" => "arm",
        "riscv64" => "riscv64",
        "powerpc64" => "ppc64",
        "s390x" => "s390x",
        "loongarch64" => "loong64",
        other => other,
    }
}

/// `process.platform`.
pub fn node_platform() -> &'static str {
    eo_process::Platform::current().name()
}

/// One pinned package of a set.
#[derive(Debug, Clone, Copy)]
pub struct PackagePin {
    pub name: &'static str,
    pub version: &'static str,
}

/// `PackageSetSpec`.
#[derive(Debug)]
pub struct PackageSet {
    pub id: &'static str,
    pub label: &'static str,
    pub version: &'static str,
    /// Relative to the install directory, by segment: what to `import()`.
    pub entry: &'static [&'static str],
    pub packages: &'static [PackagePin],
}

/// The Claude Agent SDK and everything `sdk.mjs` reaches for.
pub const CLAUDE_SDK: PackageSet = PackageSet {
    id: "claude-sdk",
    label: "Claude Agent SDK",
    version: "0.3.329",
    entry: &[
        "node_modules",
        "@anthropic-ai",
        "claude-agent-sdk",
        "sdk.mjs",
    ],
    packages: &[
        PackagePin {
            name: "@anthropic-ai/claude-agent-sdk",
            version: "0.3.329",
        },
        PackagePin {
            name: "ajv",
            version: "8.20.0",
        },
        PackagePin {
            name: "ajv-formats",
            version: "3.0.1",
        },
        PackagePin {
            name: "fast-deep-equal",
            version: "3.1.3",
        },
        PackagePin {
            name: "fast-uri",
            version: "3.1.4",
        },
        PackagePin {
            name: "json-schema-traverse",
            version: "1.0.0",
        },
        PackagePin {
            name: "require-from-string",
            version: "2.0.2",
        },
    ],
};

impl PackageSet {
    /// `packageSetDirectory(root, spec)`.
    pub fn directory(&self, root: &Path) -> PathBuf {
        root.join(format!("{}@{}", self.id, self.version))
    }

    /// The entry, under `directory`.
    pub fn entry_in(&self, directory: &Path) -> PathBuf {
        self.entry
            .iter()
            .fold(directory.to_path_buf(), |path, segment| path.join(segment))
    }

    /// `resolvePackageSet(root, spec)`: the entry module, if this machine already has the set.
    pub fn resolve(&self, root: &Path) -> Option<PathBuf> {
        let entry = self.entry_in(&self.directory(root));
        entry.exists().then_some(entry)
    }
}

/// `runtimeRoot(userDataPath)`.
pub fn runtime_root(user_data: &Path) -> PathBuf {
    user_data.join("runtimes")
}

/// `installDirectory(root, spec, version)`.
pub fn install_directory(root: &Path, runtime: Runtime, version: &str) -> PathBuf {
    root.join(format!("{}@{version}", runtime.id()))
}
