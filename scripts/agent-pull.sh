#!/usr/bin/env bash
# Fast-forward-only git auto-pull for local repositories.
# Safe by default: skips repos with uncommitted changes and never creates merge commits.
set -uo pipefail

REPOS_FILE="${AGENT_PULL_REPOS_FILE:-$HOME/.config/auto-update/repos.list}"
NTFY_TOPIC="${AGENT_PULL_NTFY:-}"

log() { printf '%s %s\n' "$(date '+%H:%M:%S')" "$*"; }

REPOS=()
if [ -f "$REPOS_FILE" ]; then
  while IFS= read -r line || [ -n "$line" ]; do
    line="${line%%#*}"
    line="${line#"${line%%[![:space:]]*}"}"
    line="${line%"${line##*[![:space:]]}"}"
    [ -z "$line" ] && continue
    if [ "$line" = "~" ]; then
      line="$HOME"
    fi
    line="${line/#\~\//$HOME/}"
    line="${line//\$HOME/$HOME}"
    REPOS+=("$line")
  done < "$REPOS_FILE"
fi

changed_repos=()
failed_repos=()

for repo in "${REPOS[@]}"; do
  [ -e "$repo/.git" ] || continue
  name=$(basename "$repo")
  git -C "$repo" rev-parse --git-dir >/dev/null 2>&1 || continue

  if [ -n "$(git -C "$repo" status --porcelain 2>/dev/null)" ]; then
    log "$name: skip (uncommitted changes)"
    continue
  fi

  before=$(git -C "$repo" rev-parse HEAD 2>/dev/null)

  if ! git -C "$repo" fetch --quiet --all --prune 2>/dev/null; then
    log "$name: fetch failed"
    failed_repos+=("$name")
    continue
  fi

  branch=$(git -C "$repo" symbolic-ref --short HEAD 2>/dev/null)
  if [ -n "$branch" ] && git -C "$repo" rev-parse --verify "origin/$branch" >/dev/null 2>&1; then
    counts=$(git -C "$repo" rev-list --left-right --count "HEAD...origin/$branch" 2>/dev/null)
    ahead=$(echo "$counts" | cut -f1)
    behind=$(echo "$counts" | cut -f2)
    if [ "${behind:-0}" -gt 0 ] && [ "${ahead:-0}" -eq 0 ]; then
      if git -C "$repo" merge --ff-only --quiet "origin/$branch" 2>/dev/null; then
        after=$(git -C "$repo" rev-parse HEAD 2>/dev/null)
        if [ "$before" != "$after" ]; then
          count=$(git -C "$repo" rev-list --count "$before..$after" 2>/dev/null)
          log "$name: pulled $count commit(s) on $branch"
          changed_repos+=("$name:$count")
        fi
      else
        log "$name: ff-only failed"
        failed_repos+=("$name")
      fi
    elif [ "${ahead:-0}" -gt 0 ]; then
      log "$name: skip (local ahead by $ahead)"
    fi
  fi

  current=$(git -C "$repo" symbolic-ref --short HEAD 2>/dev/null)
  while IFS= read -r rb; do
    [ -n "$rb" ] || continue
    local_name=${rb#origin/}
    [ "$local_name" = "origin" ] && continue
    [ "$local_name" = "$current" ] && continue
    git -C "$repo" rev-parse --verify "refs/heads/$local_name" >/dev/null 2>&1 && continue
    log "$name: new remote branch '$local_name'"
  done < <(git -C "$repo" branch -r --format='%(refname:short)' 2>/dev/null | grep -v -E 'HEAD|^origin$' || true)
done

if [ "${#changed_repos[@]}" -gt 0 ] && [ -n "$NTFY_TOPIC" ]; then
  body=$(printf '%s\n' "${changed_repos[@]}")
  curl -s --max-time 10 -d "$body" "https://ntfy.sh/$NTFY_TOPIC" >/dev/null 2>&1 || true
fi

if [ "${#changed_repos[@]}" -eq 0 ] && [ "${#failed_repos[@]}" -eq 0 ]; then
  log "no changes"
fi

[ "${#failed_repos[@]}" -eq 0 ]
