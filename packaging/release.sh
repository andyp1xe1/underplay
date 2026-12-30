#!/usr/bin/env bash
# Signs the Windows installer and uploads it as a draft of a release on GitHub. The application finds
# the release when the draft is published. Requires minisign, gh and strings.
#
# Usage: packaging/release.sh PATH/TO/Underplay-setup.exe
#
# UNDERPLAY_KEY is the path of the secret key, by default ~/.minisign/underplay.key.
set -euo pipefail

installer=$1
key=${UNDERPLAY_KEY:-$HOME/.minisign/underplay.key}
app=$(dirname "$0")/../apps/desktop
public=$app/src/control/updates/key.pub
file=Underplay-setup.exe

value() { sed -n "s/^$1 = \"\(.*\)\"$/\1/p" "$app/Cargo.toml" | head -1; }
fail() { echo "$1" >&2; exit 1; }

version=$(value version)
repository=$(value repository)
built=$(strings -el "$installer" | grep -A1 '^ProductVersion$' | tail -1 | tr -d ' ')

[ -n "$repository" ] || fail "Cargo.toml has no repository, so this version could not update itself"
[ -s "$public" ] || fail "key.pub is empty, so this version could not update itself"
[ "$(basename "$installer")" = "$file" ] || fail "The installer must be named $file"
[ "$built" = "$version" ] || fail "The installer has version $built, and Cargo.toml $version"
[ -z "$(git -C "$app" status --porcelain)" ] || fail "There are uncommitted changes"

minisign -S -s "$key" -m "$installer" -c "signature of $file" -t "$file $version"
minisign -V -p "$public" -m "$installer"
gh release create "v$version" "$installer" "$installer.minisig" --repo "$repository" \
    --target "$(git -C "$app" rev-parse HEAD)" --title "Underplay $version" --generate-notes --draft
