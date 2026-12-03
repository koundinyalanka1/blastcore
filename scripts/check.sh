#!/usr/bin/env bash
# Offline baseline. Run from the repository root on Linux or macOS after
# installing stable Rust (rustup) and a C compiler; see docs/SETUP.md.
set -euo pipefail
if [[ ! -f Cargo.toml || ! -f scripts/check-libretro.sh ]]; then
    echo "Run bash scripts/check.sh from the repository root." >&2
    exit 2
fi
. scripts/env.sh
# Use the rustup toolchain and system tools, not whatever else is on PATH.
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
for tool in cargo rustc cc; do
    command -v "$tool" >/dev/null || { echo "Missing prerequisite: $tool" >&2; exit 2; }
done
command -v timeout >/dev/null || { echo "Missing prerequisite: timeout" >&2; exit 2; }
rustc +stable --version
cargo +stable --version
cc --version | head -n 1
host=$(rustc +stable -vV | sed -n 's/^host: //p')
export CARGO_TARGET_DIR="$PWD/target/check"
cargo +stable fmt --all -- --check
cargo +stable clippy --locked --offline --all-targets --all-features --target "$host" -- -D warnings
cargo +stable test --locked --offline --target "$host"
cargo +stable test --locked --offline --all-features --target "$host"
cargo +stable build --locked --offline --release --target "$host"
demo=$(cargo +stable run --locked --offline --quiet --target "$host")
printf '%s\n' "$demo"
grep -Fxq 'Steps=2 PC=0000000C D0=FFFFFFFF SR=2708' <<< "$demo"
diagnostic=$(cargo +stable run --locked --offline --quiet --target "$host" -- --diagnostic)
printf '%s\n' "$diagnostic"
grep -Fxq 'Ticks=476 Steps=3 PC=00000020 D1=52555354 RAM=52555354' <<< "$diagnostic"
bash scripts/check-libretro.sh
bash scripts/check-rcheevos.sh
bash scripts/check-ra-client.sh
echo "Baseline passed."
