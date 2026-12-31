#!/bin/sh
# Simule un Linux neuf : PATH réduit à de faux « id » et « apt-get ». N'installe et ne configure rien.
set -eu
installer="$(dirname "$0")/../install.sh"
tmp=$(mktemp -d); mkdir "$tmp/bin"
chmod_bin=$(command -v chmod); sh_bin=$(command -v sh)
printf '#!%s\necho 0\n' "$sh_bin" > "$tmp/bin/id"
cat > "$tmp/bin/apt-get" <<STUB
#!$sh_bin
[ "\$1" = update ] && exit 0
for package; do :; done
case \$package in cron) name=crontab ;; *) name=\$package ;; esac
printf '#!$sh_bin\nexit 0\n' > "$tmp/bin/\$name"
"$chmod_bin" +x "$tmp/bin/\$name"
STUB
"$chmod_bin" +x "$tmp/bin/id" "$tmp/bin/apt-get"
output=$(PATH="$tmp/bin" HOME="$tmp" SKILLSYNC_CHECK_ONLY=1 "$sh_bin" "$installer" 2>&1) \
    || { echo "$output"; echo "ECHEC : l'installateur s'est arrêté"; exit 1; }
echo "$output"
for name in git python3 curl crontab gh; do
    [ -x "$tmp/bin/$name" ] || { echo "ECHEC : $name non installé"; exit 1; }
done
rm -rf "$tmp"
echo "OK : Linux neuf simulé"
