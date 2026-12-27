# What scripts/release.sh and those of the apps share, for them to source: how files get into a release on
# https://github.com/shozed/quire-releases, where Quire finds the update.
#
# They go there by way of the copy of that repository beside this one, on a branch of its own. The workflow
# there, which is scripts/publish.yml, makes the release of it, or adds them to the one that this version has
# already.
shared=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
key=$shared/update-key.pub
there=$(cd "$shared/../.." && pwd)/quire-releases
home=https://github.com/shozed/quire-releases

# The version of the app in a folder.
version_in() {
  sed -n 's/^version = "\(.*\)"/\1/p' "$1/Cargo.toml" | head -1
}

# Whether a version for the Mac is out. Only those have an appcast.
is_out() {
  curl -fsIL -o /dev/null "$home/releases/download/$1/appcast.xml" 2>/dev/null
}

# Stops unless a file is of a version. One of another would be offered again and again.
check_version() {
  if ! LC_ALL=C grep -aqF "$2" "$1"; then
    echo "$1 is not of $2, which is the version in Cargo.toml." >&2
    exit 1
  fi
}

# Stops unless everything is there that a release needs. Leaves the folder of Sparkle in $sparkle.
check_releasing() {
  if [ ! -d "$there/.git" ]; then
    echo "There is no copy of quire-releases beside Quire's own. Get one with" >&2
    echo "  git clone git@github.com:shozed/quire-releases.git $there" >&2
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
  # In a folder of its own, so that whatever is open in the copy is left alone. Anyone can read it, so
  # fetching goes without the key for GitHub.
  git -C "$there" fetch -q "$home.git" main
  work=$(mktemp -d)
  trap 'git -C "$there" worktree remove --force "$work"' EXIT
  git -C "$there" worktree add -q --detach "$work" FETCH_HEAD

  mkdir -p "$work/.github/workflows"
  cp "$shared/publish.yml" "$work/.github/workflows/"
  git -C "$work" add .github
  if ! git -C "$work" diff --cached --quiet; then
    git -C "$work" commit -qm "update the workflow"
    # Before the release, and not with it: GitHub runs nothing for a branch that comes along with the
    # workflow it is for.
    git -C "$work" push -q origin HEAD:refs/heads/main
    sleep 10
  fi

  mkdir -p "$work/release/files"
  cp "$folder"/* "$work/release/files/"
  printf '%s' "$notes" > "$work/release/notes.md"
  git -C "$work" add --force release
  git -C "$work" commit -qm "$what"
  # The branch may be left from a try that failed.
  git -C "$work" push -q origin "+HEAD:refs/heads/release/$version"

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
  echo "  $home/actions/workflows/publish.yml" >&2
  exit 1
}
