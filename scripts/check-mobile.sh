#!/usr/bin/env bash
# Builds the libretro core the way RetroPal's core builder does (make with
# Makefile.libretro and RetroPal's variables) and checks each binary the way
# RetroPal's verifiers do. Optional: a platform whose toolchain is missing is
# skipped. Usage, from the repository root:
#   bash scripts/check-mobile.sh [android] [ios] [host]     (default: all three)
set -euo pipefail
if [[ ! -f Cargo.toml || ! -f Makefile.libretro ]]; then
    echo "Run this script from the repository root." >&2
    exit 2
fi
. scripts/env.sh
export PATH="$HOME/.cargo/bin:$PATH"
out=$PWD/target/mobile
mkdir -p "$out"
make=${MAKE:-make}
failed=0
fail() { echo "FAIL: $*" >&2; failed=1; }

# Every libretro entry point, and nothing else, must be exported.
api="retro_api_version retro_cheat_reset retro_cheat_set retro_deinit
retro_get_memory_data retro_get_memory_size retro_get_region
retro_get_system_av_info retro_get_system_info retro_init retro_load_game
retro_load_game_special retro_reset retro_run retro_serialize
retro_serialize_size retro_set_audio_sample retro_set_audio_sample_batch
retro_set_controller_port_device retro_set_environment retro_set_input_poll
retro_set_input_state retro_set_video_refresh retro_unload_game retro_unserialize"
expected_exports=$(printf '%s\n' $api | sort)
extensions=$(sed -n 's/.*valid_extensions: c"\([^"]*\)".*/\1/p' src/libretro.rs)
revision=$(git rev-parse HEAD 2>/dev/null || echo 0000000000000000000000000000000000000000)
version=" ${revision:0:7}"

has_bytes() { LC_ALL=C grep -qaF -- "$2" "$1"; }

android() {
    local sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}} ndk=${ANDROID_NDK_HOME:-}
    if [[ -z $ndk ]]; then
        for root in "$sdk" "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
            [[ -n $root && -d $root/ndk ]] || continue
            ndk=$(ls -d "$root"/ndk/*/ 2>/dev/null | sort -V | tail -1)
            ndk=${ndk%/}
            [[ -n $ndk ]] && break
        done
    fi
    local bin
    bin=$(ls -d "$ndk"/toolchains/llvm/prebuilt/*/bin 2>/dev/null | head -1 || true)
    if [[ -z $bin ]]; then
        echo "SKIP android: no NDK (set ANDROID_NDK_HOME or ANDROID_HOME)"
        return
    fi
    echo "Android NDK: $ndk"
    local abi prefix class machine so dir
    for abi in arm64-v8a armeabi-v7a x86_64; do
        case $abi in
            arm64-v8a) prefix=aarch64-linux-android class=ELF64 machine=AArch64 ;;
            armeabi-v7a) prefix=armv7a-linux-androideabi class=ELF32 machine=ARM ;;
            x86_64) prefix=x86_64-linux-android class=ELF64 machine=X86-64 ;;
        esac
        dir=$out/android/$abi
        so=$dir/libblastcore_libretro_android.so
        # A local ADB benchmark only. Keep the executable outside the
        # RetroPal library directory and out of the app bundle.
        mkdir -p "$dir" "$out/bench/$abi"
        "$bin/${prefix}24-clang" -std=gnu11 -O2 -Wl,-z,max-page-size=16384 \
            tests/core_bench.c -ldl -lm -o "$out/bench/$abi/core_bench"
        # RetroPal's generic make invocation (scripts/build_libretro_cores.sh): API 24.
        local vars=(platform=android "CC=$bin/${prefix}24-clang" "CXX=$bin/${prefix}24-clang++"
            "AR=$bin/llvm-ar" "LDFLAGS+=-Wl,-z,max-page-size=16384 -Wl,-z,common-page-size=16384 -Wl,--build-id=sha1"
            "TARGET=$so" "GIT_VERSION=\"$version\"")
        "$make" -f Makefile.libretro "${vars[@]}" clean >/dev/null
        "$make" -f Makefile.libretro "${vars[@]}" | tail -1
        local header phdrs dynamic notes exports needed
        header=$("$bin/llvm-readelf" --wide -h "$so")
        phdrs=$("$bin/llvm-readelf" --wide -l "$so")
        dynamic=$("$bin/llvm-readelf" --wide -d "$so")
        notes=$("$bin/llvm-readelf" --notes "$so")
        grep -Eq "Class:[[:space:]]+$class\$" <<<"$header" || fail "$abi: ELF class is not $class"
        grep -q "Machine:.*$machine" <<<"$header" || fail "$abi: machine is not $machine"
        python3 -I scripts/check-android-segments.py <<<"$phdrs" ||
            fail "$abi: Android segment checks failed"
        grep -q 'Build ID:' <<<"$notes" || fail "$abi: no GNU build ID"
        grep -q 'TEXTREL' <<<"$dynamic" && fail "$abi: text relocations"
        needed=$(sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p' <<<"$dynamic" | sort | tr '\n' ' ')
        for lib in $needed; do
            case $lib in libc.so | libm.so | libdl.so | liblog.so) ;; *) fail "$abi: unexpected NEEDED $lib" ;; esac
        done
        exports=$("$bin/llvm-nm" -D --defined-only "$so" | awk '{print $NF}' | sort)
        [[ $exports == "$expected_exports" ]] ||
            fail "$abi: exports differ: $(comm -3 <(echo "$expected_exports") <(echo "$exports") | tr -d '\t' | tr '\n' ' ')"
        has_bytes "$so" "$extensions" || fail "$abi: valid_extensions string missing"
        has_bytes "$so" "${revision:0:7}" || fail "$abi: GIT_VERSION missing from library_version"
        local stm=""
        if [[ $abi == armeabi-v7a ]]; then
            # RetroPal's assert_no_unaligned_blit_stm heuristic: a store-multiple
            # followed within four instructions by `add rN, rN, #16` is a 16-byte
            # stride write loop, which faults on ARMv7 if its base is misaligned.
            # RetroPal fails only GPGX on it and reports other cores.
            local disasm insns hits
            disasm=$("$bin/llvm-objdump" -d "$so" 2>/dev/null || true)
            insns=$(grep -cE '^[[:space:]]*[0-9a-f]+:' <<<"$disasm" || true)
            [[ $insns -ge 1000 ]] || fail "$abi: only $insns instructions disassembled"
            hits=$(grep -A4 -E '\bstm(ib|ia)\b' <<<"$disasm" |
                grep -cE 'add[[:space:]]+r[0-9]+, r[0-9]+, #16' || true)
            stm=", $hits store-multiple 16-byte loops (RetroPal reports these for review)"
        fi
        echo "  $abi: $(wc -c <"$so" | tr -d ' ') bytes, NEEDED ${needed% }$stm"
    done
}

ios() {
    if ! xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1; then
        echo "SKIP ios: Xcode with the iOS SDK is not installed"
        return
    fi
    local fw=blastcore_libretro sdk dir triple sysroot cc platform_id
    for sdk in iphoneos iphonesimulator; do
        dir=$out/ios/$sdk
        mkdir -p "$dir"
        case $sdk in
            iphoneos) triple=arm64-apple-ios15.0 platform_id=2 ;;
            iphonesimulator) triple=arm64-apple-ios15.0-simulator platform_id=7 ;;
        esac
        sysroot=$(xcrun --sdk "$sdk" --show-sdk-path)
        # The compiler wrapper RetroPal's scripts/build_ios_native.py generates.
        for tool in clang clang++; do
            cc=$dir/$tool
            cat >"$cc" <<EOF
#!/bin/sh
skip=
for arg do
  shift
  if [ -n "\$skip" ]; then skip=; continue; fi
  case \$arg in
    -arch|-isysroot|-target) skip=1; continue ;;
    -miphoneos-version-min=*|-mios-version-min=*|-mios-simulator-version-min=*|--target=*|-mtargetos=*) continue ;;
  esac
  set -- "\$@" "\$arg"
done
exec $(xcrun --sdk "$sdk" --find "$tool") -target $triple -isysroot $sysroot "\$@"
EOF
            chmod +x "$cc"
        done
        printf '%s\0' "$revision" >"$dir/revision"
        local dylib=$dir/$fw.dylib
        local shared="-dynamiclib -Wl,-install_name,@rpath/$fw.framework/$fw -Wl,-exported_symbol,_retro_* -Wl,-dead_strip -Wl,-sectcreate,__TEXT,__retropal_rev,$dir/revision"
        local vars=(platform=ios-arm64 "CC=$dir/clang" "CXX=$dir/clang++" "SHARED=$shared" "TARGET=$dylib"
            "GIT_VERSION=\"$version\"")
        "$make" -f Makefile.libretro "${vars[@]}" clean >/dev/null
        "$make" -f Makefile.libretro "${vars[@]}" | tail -1
        [[ $(lipo -archs "$dylib") == arm64 ]] || fail "$sdk: not a thin arm64 image"
        python3 -I - "$dylib" "$platform_id" "$dir/revision" <<'PY' || fail "$sdk: Mach-O checks failed"
import struct, sys
path, platform, marker = sys.argv[1], int(sys.argv[2]), open(sys.argv[3], "rb").read()
data = open(path, "rb").read()
magic, cpu, _, filetype, ncmds, _, flags, _ = struct.unpack_from("<8I", data)
assert magic == 0xFEEDFACF and cpu == 0x0100000C, "not a 64-bit arm64 Mach-O"
assert filetype == 6, "not MH_DYLIB"
assert not flags & 0x20000, "MH_ALLOW_STACK_EXECUTION"
offset, builds, uuid, section = 32, [], None, None
for _ in range(ncmds):
    cmd, size = struct.unpack_from("<2I", data, offset)
    if cmd == 0x32:
        builds.append(struct.unpack_from("<2I", data, offset + 8))
    elif cmd == 0x1B:
        uuid = data[offset + 8:offset + 24].hex()
    elif cmd == 0x19:
        initprot, nsects = struct.unpack_from("<II", data, offset + 60)
        assert initprot & 6 != 6, "writable and executable Mach-O segment"
        for k in range(nsects):
            s = offset + 72 + 80 * k
            name, seg = data[s:s + 16].rstrip(b"\0"), data[s + 16:s + 32].rstrip(b"\0")
            if (seg, name) == (b"__TEXT", b"__retropal_rev"):
                size_, off = struct.unpack_from("<Q", data, s + 40)[0], struct.unpack_from("<I", data, s + 48)[0]
                section = data[off:off + size_]
    offset += size
assert builds == [(platform, 15 << 16)], f"LC_BUILD_VERSION {builds}, expected platform {platform}, iOS 15.0"
assert uuid, "no LC_UUID"
assert section == marker, f"provenance section {section!r} != {marker!r}"
PY
        local install deps exports
        install=$(otool -D "$dylib" | sed -n 2p)
        [[ $install == "@rpath/$fw.framework/$fw" ]] || fail "$sdk: install name $install"
        deps=$(otool -L "$dylib" | tail -n +3 | awk '{print $1}')
        for lib in $deps; do
            case $lib in /usr/lib/* | /System/Library/Frameworks/*) ;; *) fail "$sdk: non-system dependency $lib" ;; esac
        done
        exports=$(xcrun dyld_info -exports "$dylib" | grep -Eo '(^|[[:space:]])_[A-Za-z0-9_]+' | sed 's/^[[:space:]]*_//' | sort)
        [[ $exports == "$expected_exports" ]] ||
            fail "$sdk: exports differ: $(comm -3 <(echo "$expected_exports") <(echo "$exports") | tr -d '\t' | tr '\n' ' ')"
        has_bytes "$dylib" "$extensions" || fail "$sdk: valid_extensions string missing"
        echo "  $sdk: $(wc -c <"$dylib" | tr -d ' ') bytes, $(echo $deps | wc -w | tr -d ' ') system libraries"
    done
}

host() {
    local dir=$out/host core
    mkdir -p "$dir"
    core=$dir/blastcore_libretro.$DYLIB
    "$make" -f Makefile.libretro "TARGET=$core" | tail -1
    cc -std=c11 -O2 -Wall -Wextra -Werror -pedantic tests/libretro_smoke.c -ldl -o "$dir/libretro_smoke"
    timeout 60 "$dir/libretro_smoke" "$core" tests/roms/genesis_smoke.bin | tail -1
}

targets=("$@")
[[ ${#targets[@]} -gt 0 ]] || targets=(android ios host)
for t in "${targets[@]}"; do
    case $t in
        android | ios | host) "$t" ;;
        *) echo "Unknown target $t (android, ios, host)" >&2; exit 2 ;;
    esac
done
if [[ $failed -ne 0 ]]; then
    echo "Mobile artifact checks failed." >&2
    exit 1
fi
echo "PASS: libretro artifacts in target/mobile/ match RetroPal's packaging checks"
