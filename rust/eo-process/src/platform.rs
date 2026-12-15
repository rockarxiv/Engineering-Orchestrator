//! `process.platform`, as Node names it: what the TypeScript branches on, and what two of its
//! sentences say (`"${process.platform} has no cgroups"`, `"${platform} has no systemd"`).

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Darwin,
    Win32,
    /// Any other, by Node's name for it (`freebsd`, `openbsd`, …).
    Other(&'static str),
}

impl Platform {
    /// The platform this was built for.
    pub fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(target_os = "macos") {
            Self::Darwin
        } else if cfg!(windows) {
            Self::Win32
        } else if cfg!(target_os = "freebsd") {
            Self::Other("freebsd")
        } else if cfg!(target_os = "openbsd") {
            Self::Other("openbsd")
        } else if cfg!(target_os = "netbsd") {
            Self::Other("netbsd")
        } else if cfg!(target_os = "android") {
            Self::Other("android")
        } else {
            Self::Other("unknown")
        }
    }

    /// Node's name for it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Darwin => "darwin",
            Self::Win32 => "win32",
            Self::Other(name) => name,
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}
