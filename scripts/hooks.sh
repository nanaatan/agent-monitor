#!/usr/bin/env bash
# Puts agent-monitor's Claude Code hooks into the user's settings, or takes them out again.
#   bash scripts/hooks.sh install [--dry-run]    add the hooks (backs the settings up first); --dry-run prints the hooks part and writes nothing
#   bash scripts/hooks.sh remove  [--dry-run]    remove only the hooks this script added
# (with devenv: `devenv shell hooks-install` and `devenv shell hooks-remove`). Needs jq.
# Other hooks in the settings are never touched. Running install twice changes nothing the second time.
# Env: AGENT_MONITOR_STORE (default: the store folder of this project), CLAUDE_SETTINGS (default: ~/.claude/settings.json),
# AGENT_MONITOR_BIN (default: the debug build under $CARGO_TARGET_DIR, .devenv/state/target or target).
set -euo pipefail

cmd="${1:-}"
dry=""
[ "${2:-}" = "--dry-run" ] && dry=1
root="${DEVENV_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"
store="${AGENT_MONITOR_STORE:-$root/store}"
settings="${CLAUDE_SETTINGS:-$HOME/.claude/settings.json}"

# the first debug build that exists; checked after the build step of install
find_exe() {
  [ -n "${AGENT_MONITOR_BIN:-}" ] && { echo "$AGENT_MONITOR_BIN"; return; }
  for dir in "${CARGO_TARGET_DIR:-}" "$root/.devenv/state/target" "$root/target"; do
    [ -n "$dir" ] && [ -x "$dir/debug/agent-monitor" ] && { echo "$dir/debug/agent-monitor"; return; }
  done
  echo "no agent-monitor build found; run cargo build first" >&2
  return 1
}

command -v jq >/dev/null || { echo "jq is required: install it with your package manager" >&2; exit 1; }
[ -f "$settings" ] || { echo "no settings file at $settings" >&2; exit 1; }
jq empty "$settings" || { echo "$settings is not valid JSON, nothing changed" >&2; exit 1; }

# a hook entry of ours is any command that contains this text
mine='emit --claude-hook'
clean='map(select(((.hooks // []) | map(.command // "" | contains($mine)) | any) | not))'

case "$cmd" in
install)
  [ -n "${AGENT_MONITOR_BIN:-}" ] || (cd "$root" && cargo build -q)
  exe="$(find_exe)"
  new="$(AGENT_MONITOR_STORE="$store" "$exe" hook-config)"
  filter=".hooks = (reduce (\$new.hooks | keys[]) as \$e ((.hooks // {}); .[\$e] = ((.[\$e] // [] | $clean) + \$new.hooks[\$e])))"
  out="$(jq --arg mine "$mine" --argjson new "$new" "$filter" "$settings")"
  ;;
remove)
  filter=".hooks |= (with_entries(.value |= $clean) | with_entries(select(.value | length > 0)))"
  out="$(jq --arg mine "$mine" "$filter" "$settings")"
  ;;
*)
  echo "usage: hooks.sh install|remove [--dry-run]" >&2
  exit 2
  ;;
esac

if [ -n "$dry" ]; then
  echo "$out" | jq '.hooks | map_values(length)'
  echo "dry run: nothing written"
  exit 0
fi
[ "$(echo "$out" | jq -S .)" = "$(jq -S . "$settings")" ] && { echo "already up to date, nothing written"; exit 0; }
cp -p "$settings" "$settings.bak-agentmon"
tmp="$(mktemp "$settings.XXXXXX")"
echo "$out" | jq . > "$tmp"
mv "$tmp" "$settings"
echo "written. A copy of the old settings is $settings.bak-agentmon. Hooks per event now:"
jq '.hooks | map_values(length)' "$settings"
