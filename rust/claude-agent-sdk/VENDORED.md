# Vendored: claude-agent-sdk-rs

- **Upstream:** https://github.com/tyrchen/claude-agent-sdk-rs
- **Commit:** 2af170209806aaa4f3d90651463ced80626fc870 (v0.6.4, 2026-02-09)
- **Licence:** MIT, © 2025 Tyr Chen (`LICENSE.md`, kept as it came)

EO vendors this crate rather than depending on it, because EO's Claude backend needs much that
it does not have: rate-limit events, `effort`, `persistSession`, MCP `alwaysLoad`, plugin
`skipMcpDiscovery`, steering with `priority`/`shouldQuery`, a spawn hook that owns the
process tree, and more. Where it lacked something, the behaviour follows Anthropic's official
Python SDK (https://github.com/anthropics/claude-agent-sdk-python, MIT, © 2025 Anthropic, PBC),
which drives the same Claude Code CLI protocol, and the CLI's own `--help`. EO's changes are
listed in `EO-CHANGES.md`.
