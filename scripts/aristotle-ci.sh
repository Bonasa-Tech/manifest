#!/usr/bin/env bash
# Run the CLI against a temporary Git index containing only production inputs.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

git ls-files --stage -z -- \
  Cargo.toml Cargo.lock rust-toolchain.toml \
  programs/manifest/Cargo.toml programs/manifest/build.rs lib/Cargo.toml \
  ':(glob)programs/manifest/src/**/*.rs' ':(glob)lib/src/**/*.rs' \
  ':(exclude)programs/manifest/src/certora/**' \
  ':(exclude)programs/manifest/src/quantities_certora.rs' \
  ':(exclude)programs/manifest/src/state/cvt_*.rs' > "$scratch/files"

export GIT_INDEX_FILE="$scratch/index"
git update-index -z --index-info < "$scratch/files"
aristotle ci --fail-on no-verdict "$@"
