# What scripts/release.sh and those of the apps share, for them to source: how files get into a release on
# https://github.com/shozed/quire, where Quire finds the update.
#
# They go there on a branch of their own, on top of the last commit. .github/workflows/publish.yml makes the
# release of it, or adds them to the one that this version has already, and removes the branch.
shared=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
key=$shared/update-key.pub
home=https://github.com/shozed/quire
api=https://api.github.com/repos/shozed/quire
workflow=.github/workflows/publish.yml

# The version of the app in a folder.
version_in() {
  sed -n 's/^version = "\(.*\)"/\1/p' "$1/Cargo.toml" | head -1
}

# What a release of a version is called. Cargo wants three numbers, people do not: 27.1.0 is 27.1.
tag_of() {
  echo "${1%.0}"
}

# Whether a version for the Mac is out. Only those have an appcast.
is_out() {
  curl -fsIL -o /dev/null "$home/releases/download/$(tag_of "$1")/appcast.xml" 2>/dev/null
}

# Stops unless a file is of a version. One of another would be offered again and again.
check_version() {
  if ! LC_ALL=C grep -aqF "$2" "$1"; then
    echo "$1 is not of $2, which is the version in Cargo.toml." >&2
    exit 1
  fi
}

# Stops unless everything is there that a release of some apps needs: check_releasing mac windows
# Leaves the folder of Sparkle in $sparkle.
check_releasing() {
  # A release has the sources of the last commit beside the apps, for anyone to see.
  local app
  for app in "$@"; do
    if ! git -C "$shared" show "HEAD:apps/$app/Cargo.toml" |
      grep -qxF "version = \"$(version_in "$shared/../apps/$app")\""; then
      echo "The version in apps/$app/Cargo.toml is not committed yet. Do that first." >&2
      exit 1
    fi
  done
  if ! curl -fsSL -H "Accept: application/vnd.github.raw" \
    "$api/contents/$workflow?ref=main" 2>/dev/null |
    cmp -s - <(git -C "$shared" show "HEAD:$workflow"); then
    echo "$workflow, which makes the release, is not the same on GitHub as in your last commit." >&2
    echo "Push main first. If you have, GitHub may not be reached." >&2
    exit 1
  fi
  if [ ! -f "$key" ]; then
    echo "There is no key to sign updates with yet. Make one with apps/mac/scripts/release.sh --key" >&2
    exit 1
  fi
  sparkle=$("$shared/sparkle.sh")
  if [ "$("$sparkle/bin/generate_keys" -p)" != "$(cat "$key")" ]; then
    echo "The key in your Keychain is not the one in $key, so no Quire would take the update." >&2
    exit 1
  fi
}

# Copies a file into a folder under a name, with its signature beside it: sign <file> <folder> <name>
sign() {
  cp "$1" "$2/$3"
  "$sparkle/bin/sign_update" -p "$2/$3" > "$2/$3.sig"
}

# Releases all files in a folder: publish <folder> <version> <what this is> <notes>
publish() {
  local folder=$1 version=$2 what=$3 notes=$4
  version=$(tag_of "$version")
  # In a copy that goes away again, so that what is open here is left alone, and the files do not stay in .git.
  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  git clone -q --shared "$shared/.." "$work/quire"
  mkdir -p "$work/quire/release/files"
  cp "$folder"/* "$work/quire/release/files/"
  printf '%s' "$notes" > "$work/quire/release/notes.md"
  git -C "$work/quire" add --force release
  git -C "$work/quire" commit -qm "$what"
  local refs=("+HEAD:refs/heads/release/$version")
  # The first files of a version bring its tag. Both may be left from a try that failed.
  if ! curl -fsSL -o /dev/null "$api/releases/tags/$version" 2>/dev/null; then
    refs+=("+HEAD^:refs/tags/$version")
  fi
  git -C "$work/quire" push -q "$(git -C "$shared" remote get-url origin)" "${refs[@]}"
  wait_for "$version"
}

# Waits until GitHub has made a release: wait_for <version>
wait_for() {
  local version=$1
  echo
  echo "Quire $version is on its way. GitHub makes the release now, which takes a minute or so."
  # The last that the workflow does is to remove the branch.
  local left
  for _ in {1..60}; do
    sleep 5
    if left=$(git ls-remote "$home.git" "refs/heads/release/$version" 2>/dev/null) && [ -z "$left" ]; then
      echo "Quire $version is out:"
      echo "  $home/releases/tag/$version"
      return
    fi
  done
  echo "It is not out yet. See what became of it, or start it by hand with Run workflow, for the branch" >&2
  echo "release/$version:" >&2
  echo "  $home/actions/workflows/${workflow##*/}" >&2
  exit 1
}
