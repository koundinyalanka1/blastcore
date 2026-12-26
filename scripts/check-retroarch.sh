#!/usr/bin/env bash
# Optional frontend check: run the core in RetroArch (headless under Xvfb) on
# each system's authored content, then use RetroArch network commands to save
# a state and load it back. Optionally pass local cartridge paths. Set
# BLASTCORE_LIBRETRO to test a packaged core and its adjacent .info file.
set -euo pipefail
. scripts/env.sh
if ! command -v retroarch >/dev/null || ! command -v xvfb-run >/dev/null; then
    if [[ -n ${BLASTCORE_LIBRETRO:-} || $# -gt 0 ]]; then
        echo "Missing retroarch or xvfb-run" >&2
        exit 1
    fi
    echo "SKIP: retroarch or xvfb-run not found"
    exit 0
fi
if [[ -n ${BLASTCORE_LIBRETRO:-} ]]; then
    library=$BLASTCORE_LIBRETRO
    metadata=$(dirname "$library")/blastcore_libretro.info
else
    export CARGO_TARGET_DIR="$PWD/target/retroarch-build"
    cargo +stable build --locked --offline --features libretro --release --lib
    library="$CARGO_TARGET_DIR/release/libblastcore.$DYLIB"
    metadata=packaging/blastcore_libretro.info
fi
out="$PWD/target/retroarch-check"
rm -rf "$out"
mkdir -p "$out"/{content,saves,states,cores,info}
# Install the core with its info file, as a frontend would: RetroArch 1.18
# treats a core that has no matching info file as having no save states.
core="$out/cores/blastcore_libretro.$DYLIB"
cp "$library" "$core"
cp "$metadata" "$out/info/"
# Use private copies and unique names. Never let the frontend write saves
# beside a user's originals or conflate two games with the same basename.
index=0
for cart in "$@"; do
    ext=${cart##*.}
    case "${ext,,}" in
        bin|gen|md|smd|sms|gg|sg|sc) ;;
        *) echo "Expected a cartridge path" >&2; exit 2 ;;
    esac
    index=$((index + 1))
    cp -- "$cart" "$out/content/cart$index.${ext,,}"
done
cp tests/roms/genesis_smoke.bin "$out/content/genesis.md"
cp tests/roms/pico_smoke.bin "$out/content/pico.md"
for sys in sms gg sg; do cp tests/roms/${sys}_smoke.bin "$out/content/$sys.$sys"; done
bash scripts/make-scd-disc.sh "$out/system"
cp "$out/system/game.iso" "$out/content/disc.iso"
# Two different fingerprints, with one entry reached through a CUE sheet.
cp "$out/system/game.iso" "$out/system/second.iso"
printf 'DISC TWO' | dd of="$out/system/second.iso" bs=1 seek=2048 conv=notrunc status=none
printf 'game.cue\nsecond.iso\n' > "$out/system/pair.m3u"
port=$((55400 + RANDOM % 500))
cfg="$out/retroarch.cfg"
cat > "$cfg" <<EOF
system_directory = "$out/system"
libretro_directory = "$out/cores"
libretro_info_path = "$out/info"
savefile_directory = "$out/saves"
savestate_directory = "$out/states"
sort_savefiles_enable = "false"
sort_savestates_enable = "false"
sort_savefiles_by_content_enable = "false"
sort_savestates_by_content_enable = "false"
savestate_file_compression = "false"
network_cmd_enable = "true"
network_cmd_port = "$port"
audio_driver = "null"
input_driver = "null"
video_driver = "gl"
video_vsync = "false"
config_save_on_exit = "false"
quit_press_twice = "false"
savestate_auto_save = "false"
savestate_auto_load = "false"
cheevos_enable = "false"
EOF
send() { printf '%s' "$1" > "/dev/udp/127.0.0.1/$port"; sleep 1; }
# On a cold Xvfb/GL start the first eject command can precede the UDP
# listener. Retry a read-only query, never a tray toggle or slot change.
wait_ready() {
    python3 - "$port" <<'PY'
import socket, sys, time

deadline = time.monotonic() + 20
with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
    sock.settimeout(0.2)
    while time.monotonic() < deadline:
        sock.sendto(b"GET_STATUS", ("127.0.0.1", int(sys.argv[1])))
        try:
            if sock.recv(1024).startswith(b"GET_STATUS PLAYING"):
                break
        except socket.timeout:
            pass
    else:
        sys.exit("FAIL: RetroArch did not report active content")
PY
}
save_slot() {
    send SAVE_STATE
    # State writes run on a frontend worker. Wait for the requested slot
    # before selecting another disc or trying to read it back.
    for ((attempt=0; attempt<50; attempt++)); do
        [[ -s $1 ]] && return 0
        sleep 0.1
    done
    echo "FAIL: missing $1" >&2
    return 1
}
version=$(retroarch --version 2>&1 | head -1)
fail=0
for c in "$out/system/pair.m3u" "$out"/content/* "$out/system/game.cue"; do
    stem=$(basename "${c%.*}")
    log="$out/$stem.log"
    state="$out/states/$stem.state"
    trap 'tail -60 "$log" >&2' ERR
    timeout 60 xvfb-run -a retroarch -v --config="$cfg" -L "$core" "$c" > "$log" 2>&1 &
    pid=$!
    wait_ready
    if [[ $c == *.m3u ]]; then
        send DISK_EJECT_TOGGLE
        send DISK_NEXT
        send DISK_EJECT_TOGGLE
    fi
    save_slot "$state"
    if [[ $c == *.m3u ]]; then
        send DISK_EJECT_TOGGLE
        send DISK_PREV
        send DISK_EJECT_TOGGLE
        send STATE_SLOT_PLUS
        save_slot "${state}1"
        send STATE_SLOT_MINUS
    fi
    send LOAD_STATE
    if [[ $c == *.m3u ]]; then
        # Verify the restored selection from a third independent snapshot.
        send STATE_SLOT_PLUS
        send STATE_SLOT_PLUS
        save_slot "${state}2"
    fi
    send QUIT
    if ! wait "$pid"; then
        echo "FAIL: RetroArch exited abnormally for $stem (log $log)"
        fail=1
        continue
    fi
    # RetroArch reads a cartridge for the core, which asks to open discs itself.
    loaded="Loading content file"
    [[ $c == *.cue || $c == *.iso || $c == *.m3u ]] && loaded="Content loading skipped"
    if grep -qi "failed to load content\|core does not support" "$log" || [[ ! -s $state ]] \
        || ! grep -q "$loaded" "$log" \
        || ! grep -Fq -e "Loading state: \"$state\"" -e "Loading state \"$state\"" "$log"; then
        echo "FAIL: $stem (log $log)"
        fail=1
    elif [[ $c == *.m3u ]]; then
        python3 - "$state" <<'PY'
from pathlib import Path
import sys

def selection(suffix):
    data = Path(sys.argv[1] + suffix).read_bytes()
    # Uncompressed RetroArch states wrap the core bytes in a MEM block.
    pos = data.index(b'BCDISC\0\x01') + 8
    return int.from_bytes(data[pos:pos+4], 'little'), data[pos+4:pos+12]

second, first, restored = map(selection, ('', '1', '2'))
if second[0] != 1 or first[0] != 0 or second[1] == first[1] or restored != second:
    sys.exit(f'FAIL: expected discs 2, 1, 2 with matching fingerprints, saw {second}, {first}, {restored}')
print('PASS: RetroArch loaded pair.m3u and selected discs 2, 1, then 2 by state load')
PY
    else
        echo "PASS: RetroArch ran $(basename "$c"), saved and loaded a $(wc -c < "$state" | tr -d " ")-byte state"
    fi
    trap - ERR
done
echo "$version"
exit $fail
