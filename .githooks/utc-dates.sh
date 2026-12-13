#!/usr/bin/env bash
# Refuses a commit date outside UTC (+0000). `ident`: the commit being made. `push <remote>`: the commits a push sends
# that no remote branch has yet. Commit with TZ=UTC (Claude Code sets it in .claude/settings.json).
set -uo pipefail
refuse() { echo "refused: $1 is not in UTC; redo it with TZ=UTC" >&2; exit 1; }
case "${1:-}" in
  ident)
    for who in AUTHOR COMMITTER; do
      case "$(git var "GIT_${who}_IDENT")" in *" +0000") ;; *) refuse "this commit's ${who,,} date" ;; esac
    done ;;
  push)
    while read -r _ sha _ _; do
      [ "$sha" = 0000000000000000000000000000000000000000 ] && continue
      bad=$(git log --format='%h %ad %cd' --date=format:%z "$sha" --not --remotes | grep -v ' +0000 +0000$' | head -1)
      [ -z "$bad" ] || refuse "the date of commit ${bad%% *}"
    done ;;
  *) echo "usage: utc-dates.sh ident | push <remote>" >&2; exit 2 ;;
esac
