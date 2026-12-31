#!/bin/sh
# SkillSync : installation sous Linux et macOS.
#   curl -fsSL https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install.sh | sh
# Options, via variables d'environnement : SKILLSYNC_REPO, SKILLSYNC_MODE (both|push|pull), SKILLSYNC_GH_USER
set -eu

command -v git >/dev/null || { echo "Git est requis." >&2; exit 1; }
command -v crontab >/dev/null || { echo "crontab est requis." >&2; exit 1; }
python3 -c 'import sys; sys.exit(sys.version_info < (3, 9))' 2>/dev/null \
    || { echo "Python 3.9+ est requis." >&2; exit 1; }

mkdir -p "$HOME/.skillsync"
curl -fsSL https://raw.githubusercontent.com/QuentinMarical/skillsync/main/skillsync.py \
    -o "$HOME/.skillsync/skillsync.py"

set -- init
[ -n "${SKILLSYNC_REPO:-}" ] && set -- "$@" --repo "$SKILLSYNC_REPO"
[ -n "${SKILLSYNC_MODE:-}" ] && set -- "$@" --mode "$SKILLSYNC_MODE"
[ -n "${SKILLSYNC_GH_USER:-}" ] && set -- "$@" --gh-user "$SKILLSYNC_GH_USER"
python3 "$HOME/.skillsync/skillsync.py" "$@"
