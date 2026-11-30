#!/usr/bin/env bash
# Records Electron 45's safeStorage output for the shell's keychain tests, against real Electron
# (apps/desktop/node_modules/electron) on a virtual display, with throwaway HOME and userData:
#
#   basic          --password-store=basic: Chromium's v10 "peanuts" key.
#                  Writes tests/fixtures/electron-safe-storage-basic.json, which
#                  tests/electron_safe_storage.rs decrypts with the shell's key.
#   gnome-libsecret --password-store=gnome-libsecret, inside a private session bus with a fresh
#                  gnome-keyring: Electron stores EO's password there, and then the shell's own
#                  libsecret lookup (the ignored test `libsecret_key_matches_electron`) must find
#                  the same password and decrypt Electron's v11 output. Needs gnome-keyring.
#
#   gnome-libsecret-shell-first
#                  the same, but the shell makes EO's password on the empty keyring before
#                  Electron starts, and Electron must adopt it.
#
#   tests/electron-safe-storage/generate.sh [basic] [gnome-libsecret] [gnome-libsecret-shell-first]
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
shell_dir="$(cd "$here/../.." && pwd)"
electron="$shell_dir/../desktop/node_modules/electron/dist/electron"
if [[ $# -eq 0 ]]; then stores=(basic gnome-libsecret gnome-libsecret-shell-first); else stores=("$@"); fi

run_electron() { # store out userData
  # As root Chromium refuses its sandbox, so this runs without it; stdout is unreliable when
  # piped, which is why the app writes its record to a file.
  EO_VECTORS_OUT="$2" EO_VECTORS_USER_DATA="$3" timeout 60 \
    "$electron" --no-sandbox --password-store="$1" "$here" >/dev/null 2>&1 || true
  [[ -s "$2" ]] || { echo "Electron wrote nothing for $1" >&2; return 1; }
}

for store in "${stores[@]}"; do
  scratch="$(mktemp -d)"
  trap 'rm -rf "$scratch"' EXIT
  export HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/home/.config" XDG_DATA_HOME="$scratch/home/.local/share"
  mkdir -p "$HOME"
  case "$store" in
    basic)
      out="$shell_dir/tests/fixtures/electron-safe-storage-basic.json"
      xvfb-run -a bash -c "$(declare -f run_electron); electron='$electron' here='$here' run_electron basic '$out' '$scratch/userData'"
      echo "wrote $out"
      ;;
    gnome-libsecret | gnome-libsecret-shell-first)
      out="$scratch/libsecret.json"
      first=":"
      if [[ "$store" == gnome-libsecret-shell-first ]]; then
        first="cargo test --test electron_safe_storage libsecret_password_is_made_where_electron_looks -- --ignored --exact"
      fi
      (cd "$shell_dir" && cargo test --no-run --test electron_safe_storage >/dev/null 2>&1)
      xvfb-run -a dbus-run-session -- bash -c "
        set -euo pipefail
        # A fresh login keyring, unlocked with a throwaway password so nothing prompts. Its
        # sockets live in a short directory: a socket path is limited to 108 bytes.
        export XDG_RUNTIME_DIR=\$(mktemp -d /tmp/eo-keyring.XXXX)
        trap 'rm -rf \"\$XDG_RUNTIME_DIR\"' EXIT
        printf 'eo-test' | gnome-keyring-daemon --daemonize --login >/dev/null
        gnome-keyring-daemon --start --components=secrets >/dev/null
        (cd '$shell_dir' && $first)
        $(declare -f run_electron)
        electron='$electron' here='$here' run_electron gnome-libsecret '$out' '$scratch/userData'
        echo '--- what the keyring holds (secret-tool search application EO):'
        secret-tool search --all application EO 2>&1 | grep -E '^(label|attribute|schema)' || true
        cd '$shell_dir'
        EO_LIBSECRET_VECTORS='$out' cargo test --test electron_safe_storage libsecret_key_matches_electron -- --ignored --exact --nocapture
      "
      ;;
    *) echo "unknown store $store" >&2; exit 2 ;;
  esac
  rm -rf "$scratch"
  trap - EXIT
done
