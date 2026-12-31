#!/bin/sh
# SkillSync : installation sous Linux et macOS. Installe aussi les prérequis manquants.
#   curl -fsSL https://raw.githubusercontent.com/QuentinMarical/skillsync/main/install.sh | sh
# Options, via variables d'environnement : SKILLSYNC_REPO, SKILLSYNC_MODE (both|push|pull), SKILLSYNC_GH_USER,
# SKILLSYNC_CHECK_ONLY=1 (vérifie et installe les prérequis, sans configurer SkillSync)
set -eu

fail() { echo "SkillSync : $1" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }
python_ok() { python3 -c 'import sys; sys.exit(sys.version_info < (3, 9))' >/dev/null 2>&1; }

# install <paquet apt/dnf/brew> [paquet pacman]
install() {
    echo "Installation de $1..."
    sudo_cmd=""
    if [ "$(id -u)" -ne 0 ] && has sudo; then sudo_cmd="sudo"; fi
    if has brew; then brew install "$1"
    elif has apt-get; then $sudo_cmd apt-get update -qq && $sudo_cmd apt-get install -y "$1"
    elif has dnf; then $sudo_cmd dnf install -y "$1"
    elif has pacman; then $sudo_cmd pacman -S --needed --noconfirm "${2:-$1}"
    else fail "$1 est absent et aucun gestionnaire de paquets connu (apt, dnf, pacman, brew). Installez-le puis relancez."
    fi || fail "l'installation de $1 a échoué. Installez-le à la main puis relancez."
}

has git || install git
python_ok || install python3 python
python_ok || fail "Python 3.9+ est requis et la version installable ici est plus ancienne."
has curl || install curl
has crontab || install cron cronie

repo="${SKILLSYNC_REPO:-}"
case "$repo" in
    *github.com*) needs_github=1 ;;
    *://*|git@*) needs_github=0 ;;
    *) needs_github=1 ;;
esac
if [ "$needs_github" = 1 ]; then
    has gh || install gh github-cli
    if ! gh auth status --hostname github.com >/dev/null 2>&1; then
        echo "Connexion à GitHub : suivez les instructions, c'est la seule étape manuelle."
        # Avec « curl | sh », l'entrée standard est le script : on lit le clavier sur /dev/tty.
        gh auth login --hostname github.com --git-protocol https --web </dev/tty \
            || fail "connexion GitHub non terminée. Lancez « gh auth login » puis relancez."
    fi
fi
if [ -n "${SKILLSYNC_CHECK_ONLY:-}" ]; then echo "Prérequis en place."; exit 0; fi

mkdir -p "$HOME/.skillsync"
curl -fsSL https://raw.githubusercontent.com/QuentinMarical/skillsync/main/skillsync.py \
    -o "$HOME/.skillsync/skillsync.py"

set -- init
[ -n "$repo" ] && set -- "$@" --repo "$repo"
[ -n "${SKILLSYNC_MODE:-}" ] && set -- "$@" --mode "$SKILLSYNC_MODE"
[ -n "${SKILLSYNC_GH_USER:-}" ] && set -- "$@" --gh-user "$SKILLSYNC_GH_USER"
python3 "$HOME/.skillsync/skillsync.py" "$@"
