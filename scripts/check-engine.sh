#!/usr/bin/env bash
# Is the JavaScript engine that Cargo.toml and Cargo.lock name still there for
# whoever builds CoGgg for the first time, and does it work in a page?
#
#   scripts/check-engine.sh
#
# Fetches it with an empty Cargo folder of its own, so that nothing comes from
# this computer's caches, builds with --locked and runs
# crates/coggg-shell/tests/engine.rs. Needs git and the network.
set -euo pipefail
cd "$(dirname "$0")/.."

# The pin: an exact tag here, and its commit in Cargo.lock.
url=$(sed -n 's/^coggg-js = { git = "\([^"]*\)", tag = "[^"]*" }$/\1/p' Cargo.toml)
tag=$(sed -n 's/^coggg-js = { git = "[^"]*", tag = "\([^"]*\)" }$/\1/p' Cargo.toml)
[ -n "$url" ] && [ -n "$tag" ] || { echo "Cargo.toml doesn't name the engine by a tag" >&2; exit 1; }
commit=$(sed -n "s|^source = \"git+$url?tag=$tag#\([0-9a-f]\{40\}\)\"\$|\1|p" Cargo.lock)
[ -n "$commit" ] || { echo "Cargo.lock has no commit for $url at $tag" >&2; exit 1; }
echo "engine: $url, $tag, $commit"

# A tag can be moved. An annotated one has its commit on the `^{}` line.
there=$(git ls-remote "$url" "refs/tags/$tag" "refs/tags/$tag^{}" | tail -1 | cut -f1)
[ "$there" = "$commit" ] || { echo "$tag is ${there:-gone} there, not $commit" >&2; exit 1; }

CARGO_HOME=$(mktemp -d)
export CARGO_HOME
trap 'rm -rf "$CARGO_HOME"' EXIT
cargo fetch --locked
got=$(git -C "$(echo "$CARGO_HOME"/git/checkouts/coggg-js-*/*/)" rev-parse HEAD)
[ "$got" = "$commit" ] || { echo "Cargo fetched $got, not $commit" >&2; exit 1; }
echo "fetched afresh: $got"

cargo test --locked -p coggg-shell --test engine
git diff --exit-code -- Cargo.toml Cargo.lock
