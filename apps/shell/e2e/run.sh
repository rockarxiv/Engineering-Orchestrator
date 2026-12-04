#!/usr/bin/env bash
# The shell's end-to-end smoke test, in one command:
#
#   apps/shell/e2e/run.sh          against the fake backend, then EO's real backend
#   apps/shell/e2e/run.sh fake     the fake backend only
#   apps/shell/e2e/run.sh real     the real backend only
#
# Builds the renderer (and, for `real`, the backend) when they are missing, builds the shell,
# and runs smoke.mjs under a virtual display and a private session bus. Needs: cargo, node,
# pnpm, xvfb-run, dbus-run-session, WebKitWebDriver (webkit2gtk-driver) and tauri-driver
# (`cargo install tauri-driver --locked`). Set EO_E2E_REBUILD=1 to rebuild the TypeScript too.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
shell_dir="$(cd "$here/.." && pwd)"
desktop_dir="$(cd "$shell_dir/../desktop" && pwd)"
if [[ $# -eq 0 ]]; then modes=(fake real); else modes=("$@"); fi

for tool in cargo node pnpm xvfb-run dbus-run-session tauri-driver WebKitWebDriver; do
  command -v "$tool" >/dev/null || { echo "e2e: $tool is not installed" >&2; exit 2; }
done

if [[ "${EO_E2E_REBUILD:-}" == 1 || ! -f "$desktop_dir/out/renderer/index.html" ]]; then
  (cd "$desktop_dir" && pnpm build)
fi
# Always, for `real`: it takes seconds, and a backend older than the shell it runs beside tests
# a link that no longer exists.
if [[ " ${modes[*]} " == *" real "* ]]; then
  (cd "$desktop_dir" && pnpm build:shell)
fi

# The renderer is embedded at compile time; touching the config makes cargo notice a new build.
touch "$shell_dir/tauri.conf.json"
(cd "$shell_dir" && cargo build)

status=0
for mode in "${modes[@]}"; do
  xvfb-run -a -s "-screen 0 1600x1000x24" dbus-run-session -- node "$here/smoke.mjs" "$mode" || status=1
done
exit "$status"
