//! Node's `path.join`, which is what put every path EO hands a CLI on its command line: joined
//! and normalised (`.` and `..` resolved, repeated separators collapsed, a trailing one kept).

#[cfg(windows)]
const SEP: char = '\\';
#[cfg(not(windows))]
const SEP: char = '/';

fn is_sep(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

/// `path.normalize`.
pub fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    // A Windows drive (`C:`) stays in front, as Node's win32 normalise keeps it.
    let (prefix, rest) = if cfg!(windows) && path.len() >= 2 && path.as_bytes()[1] == b':' {
        path.split_at(2)
    } else {
        ("", path)
    };
    let absolute = rest.starts_with(is_sep);
    let trailing = rest.ends_with(is_sep);
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split(is_sep) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let mut out = String::from(prefix);
    if absolute {
        out.push(SEP);
    }
    out.push_str(&parts.join(&SEP.to_string()));
    if out.is_empty() || out == prefix {
        out.push('.');
    }
    if trailing && !out.ends_with(is_sep) {
        out.push(SEP);
    }
    out
}

/// `path.join(...parts)`.
pub fn join(parts: &[&str]) -> String {
    let joined: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    if joined.is_empty() {
        return ".".to_string();
    }
    normalize(&joined.join(&SEP.to_string()))
}

/// `path.resolve(path)`, against `cwd` where it is relative: normalised, with no trailing
/// separator but the root's.
pub fn resolve(path: &str, cwd: &str) -> String {
    let absolute = path.starts_with(is_sep)
        || (cfg!(windows) && path.len() >= 2 && path.as_bytes()[1] == b':');
    let mut out = if absolute {
        normalize(path)
    } else {
        join(&[cwd, path])
    };
    while out.len() > 1 && out.ends_with(is_sep) && !out.ends_with(":\\") {
        out.pop();
    }
    out
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn joins_as_node_does() {
        assert_eq!(join(&["/a/b", ".mcp.json"]), "/a/b/.mcp.json");
        assert_eq!(join(&["/a/b/", ".mcp.json"]), "/a/b/.mcp.json");
        assert_eq!(join(&["/a/./b//c/..", "x"]), "/a/b/x");
        assert_eq!(join(&["a", "..", ".."]), "..");
        assert_eq!(join(&["/a", "b/"]), "/a/b/");
    }
}
