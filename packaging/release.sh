#!/usr/bin/env bash
# Signs the installer of a draft on GitHub, which was created after its tag was pushed. Installed
# copies find the release when the draft is published. Requires minisign, gh and strings.
#
# Usage: packaging/release.sh v0.1.0
#
# UNDERPLAY_KEY is the path of the secret key, by default ~/.minisign/underplay.key.
set -euo pipefail
cd "$(dirname "$0")/.."

tag=$1
version=${tag#v}
key=${UNDERPLAY_KEY:-$HOME/.minisign/underplay.key}
app=apps/desktop
public=$app/src/control/updates/key.pub
file=Underplay-setup.exe
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

at_tag() { git show "$tag:$1"; }
value() { at_tag "$app/Cargo.toml" | sed -n "s/^$1 = \"\(.*\)\"$/\1/p" | head -1; }
fail() { echo "$1" >&2; exit 1; }

[ "$(value version)" = "$version" ] || fail "$tag has version $(value version) in Cargo.toml"
repository=$(value repository)
[ -n "$repository" ] || fail "Cargo.toml has no repository, so this version could not update itself"
at_tag "$public" > "$work/key.pub"
[ -s "$work/key.pub" ] || fail "key.pub is empty, so this version could not update itself"
[ "$(gh release view "$tag" --repo "$repository" --json isDraft --jq .isDraft)" = true ] ||
    fail "$tag is already published"

gh release download "$tag" --repo "$repository" --pattern "$file" --dir "$work"
built=$(strings -el "$work/$file" | grep -A1 '^ProductVersion$' | tail -1 | tr -d ' ')
[ "$built" = "$version" ] || fail "The installer has version $built"

minisign -S -s "$key" -m "$work/$file" -c "signature of $file" -t "$file $version"
minisign -V -p "$work/key.pub" -m "$work/$file"
gh release upload "$tag" "$work/$file.minisig" --repo "$repository" --clobber
echo "Signed. Test the installer, then publish the draft: $repository/releases"
