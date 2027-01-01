#!/usr/bin/env bash
# Build a standalone two-crate workspace from the tracked production inputs.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
scratch=$(mktemp -d "$PWD/.aristotle-ci.XXXXXX")
trap 'rm -rf "$scratch"' EXIT

git ls-files -z -- \
  Cargo.toml Cargo.lock rust-toolchain.toml \
  programs/manifest/Cargo.toml programs/manifest/build.rs lib/Cargo.toml \
  ':(glob)programs/manifest/src/**/*.rs' ':(glob)lib/src/**/*.rs' \
  ':(exclude)programs/manifest/src/certora/**' \
  ':(exclude)programs/manifest/src/quantities_certora.rs' \
  ':(exclude)programs/manifest/src/state/cvt_*.rs' > "$scratch/files"

project="$scratch/manifest"
mkdir "$project"
tar -cf - --null -T "$scratch/files" | tar -xf - -C "$project"
group=${ARISTOTLE_GROUP:-all}
python3 scripts/aristotle-workspace.py "$project" "$group"
revision=$(git rev-parse --short HEAD)
cd "$project"
# Resolve against the repository lock first, then check the exact upload.
cargo tree --workspace > /dev/null
cargo check --locked --workspace --lib
git init -q
git add -- Cargo.toml Cargo.lock rust-toolchain.toml lib programs aristotle.toml
git -c user.name=CI -c user.email=ci@localhost commit -qm "Manifest source $revision"
cd - > /dev/null
aristotle ci --directory "$project" --name "Manifest $group at $revision" --fail-on no-verdict "$@"
