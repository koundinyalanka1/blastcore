#!/usr/bin/env bash
# Optional frontend check: run the core in RetroArch (headless under Xvfb) on
# each system's authored content, then use RetroArch network commands to save
# a state and load it back. Skips if RetroArch is absent.
set -euo pipefail
. scripts/env.sh
if ! command -v retroarch >/dev/null || ! command -v xvfb-run >/dev/null; then
    echo "SKIP: retroarch or xvfb-run not found"
    exit 0
fi
export CARGO_TARGET_DIR="$PWD/target/retroarch-build"
cargo +stable build --locked --offline --features libretro --release --lib
out="$PWD/target/retroarch-check"
rm -rf "$out"
mkdir -p "$out"/{content,saves,states}
core="$CARGO_TARGET_DIR/release/libblastcore.$DYLIB"
cp tests/roms/genesis_smoke.bin "$out/content/genesis.md"
cp tests/roms/pico_smoke.bin "$out/content/pico.md"
for sys in sms gg sg; do cp tests/roms/${sys}_smoke.bin "$out/content/$sys.$sys"; done
bash scripts/make-scd-disc.sh "$out/system"
port=$((55400 + RANDOM % 500))
cfg="$out/retroarch.cfg"
cat > "$cfg" <<EOF
system_directory = "$out/system"
savefile_directory = "$out/saves"
savestate_directory = "$out/states"
network_cmd_enable = "true"
network_cmd_port = "$port"
audio_driver = "null"
input_driver = "null"
video_driver = "gl"
video_vsync = "false"
config_save_on_exit = "false"
savestate_auto_save = "false"
savestate_auto_load = "false"
cheevos_enable = "false"
EOF
send() { printf '%s' "$1" > "/dev/udp/127.0.0.1/$port"; sleep 1; }
version=$(retroarch --version 2>&1 | head -1)
fail=0
for c in "$out"/content/* "$out/system/game.cue"; do
    stem=$(basename "${c%.*}")
    log="$out/$stem.log"
    timeout 40 xvfb-run -a retroarch -v --config="$cfg" -L "$core" "$c" > "$log" 2>&1 &
    pid=$!
    sleep 5
    send SAVE_STATE
    send LOAD_STATE
    send QUIT
    wait $pid || true
    state="$out/states/$stem.state"
    if grep -qi "failed to load content\|core does not support" "$log" || [[ ! -s $state ]] \
        || ! grep -q "Loading content file" "$log" || ! grep -q "Loading state: \"$state\"" "$log"; then
        echo "FAIL: $stem (log $log)"
        fail=1
    else
        echo "PASS: RetroArch ran $(basename "$c"), saved and loaded a $(wc -c < "$state" | tr -d " ")-byte state"
    fi
done
echo "$version"
exit $fail
