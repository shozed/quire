#!/usr/bin/env bash
# Signs Quire for Windows and releases it on https://github.com/shozed/quire-releases, where Quire finds
# the update. For the Mac that has the key in its Keychain, once scripts/bundle.sh has made the programs, or
# scripts\bundle.ps1 on Windows. Pass one or both, and what is new, in Markdown, if anything is to be said:
#   scripts/release.sh dist/quire-windows-arm64.exe dist/quire-windows-x64.exe "- Tabs can be pinned"
#
# They go there by way of the copy of that repository beside this one, on a branch of its own. The workflow
# there makes the release of it, or adds them to the one that this version has already.
set -euo pipefail
from=$PWD
cd "$(dirname "$0")/.."

key=../../scripts/update-key.pub
there=$(cd ../../.. && pwd)/quire-releases
home=https://github.com/shozed/quire-releases

files=()
notes=
for given in "$@"; do
  case "$given" in
    *quire-windows-arm64.exe | *quire-windows-x64.exe)
      case "$given" in /*) file=$given ;; *) file=$from/$given ;; esac
      if [ ! -f "$file" ]; then
        echo "There is no $file" >&2
        exit 1
      fi
      files+=("$file")
      ;;
    *) notes=$given ;;
  esac
done
if [ ${#files[@]} = 0 ]; then
  echo "Pass quire-windows-arm64.exe, quire-windows-x64.exe or both. scripts/bundle.sh makes them." >&2
  exit 1
fi
if [ ! -d "$there/.git" ]; then
  echo "There is no copy of quire-releases beside Quire's own. Get one with" >&2
  echo "  git clone git@github.com:shozed/quire-releases.git $there" >&2
  exit 1
fi

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
for file in "${files[@]}"; do
  # One of another version would be offered again and again.
  if ! LC_ALL=C grep -aqF "$version" "$file"; then
    echo "$file is not of $version, which is the version in Cargo.toml." >&2
    exit 1
  fi
done

sparkle=$(../../scripts/sparkle.sh)
if [ "$("$sparkle/bin/generate_keys" -p)" != "$(cat "$key")" ]; then
  echo "The key in your Keychain is not the one in $key, so no Quire would take the update." >&2
  exit 1
fi

# In a folder of its own, so that whatever is open in the copy is left alone.
git -C "$there" fetch -q "$home.git" main
work=$(mktemp -d)
trap 'git -C "$there" worktree remove --force "$work"' EXIT
git -C "$there" worktree add -q --detach "$work" FETCH_HEAD
if [ ! -f "$work/.github/workflows/publish.yml" ]; then
  echo "quire-releases has no workflow yet. The first release for the Mac puts it there." >&2
  exit 1
fi

mkdir -p "$work/release/files"
for file in "${files[@]}"; do
  name=$(basename "$file")
  cp "$file" "$work/release/files/$name"
  "$sparkle/bin/sign_update" -p "$work/release/files/$name" > "$work/release/files/$name.sig"
done
printf '%s' "$notes" > "$work/release/notes.md"
git -C "$work" add --force release
git -C "$work" commit -qm "release $version for Windows"
# The branch may be left from a try that failed.
git -C "$work" push -q origin "+HEAD:refs/heads/release/$version"

echo "Quire $version is on its way. GitHub makes the release now, which takes a minute or so:"
echo "  $home/releases/tag/$version"
echo "Should it not come, see what became of it, or start it by hand with Run workflow, for the branch"
echo "release/$version:"
echo "  $home/actions/workflows/publish.yml"
