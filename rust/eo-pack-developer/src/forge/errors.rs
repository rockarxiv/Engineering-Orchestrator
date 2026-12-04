//! `forge/errors.ts`: whether a failure is worth trying again (F-06), and the sentence a person
//! reads about it. The default is retryable, deliberately: classification from a CLI's stderr is
//! a heuristic, and dropping a transient failure loses the pull request.

/// `Classification`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub final_: bool,
    /// A sentence someone can act on.
    pub message: String,
    /// A push git rejected because the remote branch holds commits the local one does not.
    pub diverged: bool,
}

/// `missingCli(cli)`.
pub fn missing_cli(cli: &str) -> Classification {
    Classification {
        final_: true,
        diverged: false,
        message: format!(
            "`{cli}` is not on PATH. EO opens pull requests through it — install it, or turn this off in Settings → Forge. {}",
            super::cli::describe_searched_directories()
        ),
    }
}

/// `/\b<word>\b/` on lower-cased ASCII text.
fn has_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let is_word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    text.match_indices(word).any(|(at, _)| {
        let before = at.checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(at + word.len()).copied();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

/// `/a.*b/` on one line: `a`, then `b` later on the same line.
fn then_on_a_line(text: &str, first: &str, second: &str) -> bool {
    text.split(['\n', '\r', '\u{2028}', '\u{2029}'])
        .any(|line| {
            line.match_indices(first)
                .any(|(at, _)| line[at + first.len()..].contains(second))
        })
}

/// `DIVERGED_PUSH`.
fn diverged_push(lower: &str) -> bool {
    lower.contains("non-fast-forward") || lower.contains("(fetch first)")
}

/// `FINAL_PATTERNS`, in order: which one matched, if any.
fn final_pattern(lower: &str) -> Option<usize> {
    let checks: [&dyn Fn() -> bool; 5] = [
        &|| {
            lower.contains("non-fast-forward")
                || lower.contains("failed to push some refs")
                || lower.contains("fetch first")
                || then_on_a_line(lower, "rejected", "(non-fast-forward)")
        },
        &|| {
            lower.contains("could not read username")
                || lower.contains("authentication failed")
                || lower.contains("permission denied (publickey)")
                || has_word(lower, "403")
                || has_word(lower, "forbidden")
                || lower.contains("not authorized")
                || lower.contains("requires authentication")
        },
        &|| {
            lower.contains("repository not found")
                || lower.contains("404 not found")
                || lower.contains("does not exist")
                || lower.contains("no such remote")
        },
        &|| {
            lower.contains("protected branch")
                || lower.contains("you do not have permission")
                || lower.contains("insufficient permission")
        },
        &|| {
            lower.contains("must be a valid")
                || then_on_a_line(lower, "invalid", "branch")
                || lower.contains("is not a valid")
        },
    ];
    checks.iter().position(|check| check())
}

/// `classifyForgeError(raw)`.
pub fn classify_forge_error(raw: &str) -> Classification {
    let text = eo_core::ported::js_trim(raw);
    let lower = text.to_lowercase();
    if (lower.contains("enoent")
        || lower.contains("not found: ")
        || lower.contains("command not found"))
        && !lower.contains("repository not found")
    {
        return Classification {
            final_: true,
            diverged: false,
            message: text.to_owned(),
        };
    }
    let message = match final_pattern(&lower) {
        None => {
            return Classification {
                final_: false,
                diverged: false,
                message: text.to_owned(),
            };
        }
        Some(0) => "The remote branch has moved on since EO pushed it. EO will not force-push over work it did not write — reconcile the branch by hand and this can be retried.".to_owned(),
        Some(1) => format!("The forge refused the credentials: {text}"),
        Some(2) => format!("The forge could not find the repository: {text}"),
        Some(3) => format!("The forge would not accept this: {text}"),
        Some(_) => format!("The forge rejected something in the request: {text}"),
    };
    Classification {
        final_: true,
        diverged: diverged_push(&lower),
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_read_as_the_typescript_reads_them() {
        let pushed = classify_forge_error(
            " ! [rejected] eo/X (non-fast-forward)\nerror: failed to push some refs ",
        );
        assert!(pushed.final_ && pushed.diverged);
        let hook = classify_forge_error("error: failed to push some refs to 'x'");
        assert!(hook.final_ && !hook.diverged);
        assert_eq!(
            classify_forge_error("HTTP 403: nope").message,
            "The forge refused the credentials: HTTP 403: nope"
        );
        assert!(!classify_forge_error("HTTP 4030").final_);
        assert!(!classify_forge_error("HTTP 502: Bad Gateway").final_);
        assert_eq!(
            classify_forge_error("spawn gh ENOENT").message,
            "spawn gh ENOENT"
        );
        assert!(classify_forge_error("the invalid head branch").final_);
        assert!(!classify_forge_error("the invalid\nbranch").final_);
    }
}
