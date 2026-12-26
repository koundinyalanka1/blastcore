"""Build the shipping libretro adapter and package only explicitly named files."""
import argparse
import os
import platform
import plistlib
import shutil
import subprocess
import tempfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
NAME = "blastcore_libretro"
INFO = ROOT / "packaging" / (NAME + ".info")
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
OUT = ROOT / "target" / "packages"
MOBILE = ROOT / "target" / "mobile"
ABIS = ("arm64-v8a", "armeabi-v7a", "x86_64")


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def desktop(stage, revision):
    """Build just libretro. Never enable trace, player or gpgx-parity."""
    system = platform.system()
    ext = {"Linux": "so", "Darwin": "dylib", "Windows": "dll"}[system]
    arch = {"amd64": "x86_64", "aarch64": "arm64"}.get(
        platform.machine().lower(), platform.machine().lower())
    prefix = "" if system == "Windows" else "lib"
    lib = stage / f"{NAME}.{ext}"
    target = ROOT / "target" / "distribution"
    build = ["cargo", "rustc", "--offline", "--locked", "--release", "--lib",
             "--target-dir", target, "--features", "libretro", "--crate-type", "cdylib"]
    env = dict(os.environ, BLASTCORE_GIT_VERSION=revision[:7])
    if system == "Darwin":
        slices = []
        for triple in ("aarch64-apple-darwin", "x86_64-apple-darwin"):
            run(*build, "--target", triple, env=env)
            slices.append(target / triple / "release/libblastcore.dylib")
        run("lipo", "-create", *slices, "-output", lib)
        run("lipo", lib, "-verify_arch", "arm64", "x86_64")
        run("codesign", "--force", "--sign", "-", "--timestamp=none", lib)
        run("codesign", "--verify", lib)
        label = "macos-universal"
    else:
        run(*build, env=env)
        shutil.copy2(target / "release" / f"{prefix}blastcore.{ext}", lib)
        label = f"{system.lower()}-{arch}"

    # Check the same bytes that go into the archive with an independent host.
    windows = system == "Windows"
    smoke = stage.parent / ("smoke.exe" if windows else "smoke")
    run("gcc" if windows else "cc", "-std=c11", "-O2", "tests/libretro_smoke.c",
        "-o", smoke, *([] if windows else ["-ldl"]))
    extensions = next(line.split('"')[1] for line in INFO.read_text().splitlines()
                      if line.startswith("supported_extensions = "))
    run(smoke, lib, "tests/roms/genesis_smoke.bin", env=dict(
        os.environ, EXPECTED_CORE_EXTENSIONS=extensions,
        EXPECTED_CORE_VERSION=f"{VERSION} {revision[:7]}"))
    return label


def ios(stage, revision):
    """Wrap the exact device and simulator libraries verified by check-mobile.sh."""
    args = ["xcodebuild", "-create-xcframework"]
    for sdk, name in (("iphoneos", "iPhoneOS"), ("iphonesimulator", "iPhoneSimulator")):
        framework = stage.parent / sdk / (NAME + ".framework")
        framework.mkdir(parents=True)
        shutil.copy2(MOBILE / "ios" / sdk / (NAME + ".dylib"), framework / NAME)
        info = dict(CFBundleExecutable=NAME, CFBundleName=NAME, CFBundlePackageType="FMWK",
                    CFBundleIdentifier="com.yourmateapps.retropal.blastcore",
                    CFBundleShortVersionString=VERSION.split("-")[0], CFBundleVersion="1",
                    CFBundleInfoDictionaryVersion="6.0", CFBundleSupportedPlatforms=[name],
                    MinimumOSVersion="15.0", YAGECoreRevision=revision)
        (framework / "Info.plist").write_bytes(plistlib.dumps(info))
        args.extend(["-framework", framework])
    package = stage / (NAME + ".xcframework")
    run(*args, "-output", package)
    libs = plistlib.loads((package / "Info.plist").read_bytes())["AvailableLibraries"]
    if sorted(item["LibraryIdentifier"] for item in libs) != ["ios-arm64", "ios-arm64-simulator"]:
        raise SystemExit("Unexpected iOS slices")
    for item in libs:
        image = package / item["LibraryIdentifier"] / item["LibraryPath"] / NAME
        sdk = "iphonesimulator" if item.get("SupportedPlatformVariant") else "iphoneos"
        if image.read_bytes() != (MOBILE / "ios" / sdk / (NAME + ".dylib")).read_bytes():
            raise SystemExit("XCFramework image differs from verified build")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=("desktop", "android", "ios"))
    kind = parser.parse_args().platform
    os.chdir(ROOT)
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=OUT.parent) as scratch:
        stage = Path(scratch) / "core"
        stage.mkdir()
        if kind == "desktop":
            kind = desktop(stage, revision)
        elif kind == "android":
            for abi in ABIS:
                (stage / abi).mkdir()
                shutil.copy2(MOBILE / "android" / abi / f"lib{NAME}_android.so", stage / abi)
        else:
            ios(stage, revision)
        for source in (INFO, ROOT / "LICENSE", ROOT / "packaging/INSTALL.md"):
            shutil.copy2(source, stage)
        # A tag job on Linux checks every platform, including Windows.
        (stage / "REVISION").write_bytes(f"{revision}\n".encode("ascii"))
        dest = OUT / f"blastcore-{VERSION}-{kind}.zip"
        with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as archive:
            for path in sorted(stage.rglob("*")):
                if path.is_file():
                    archive.write(path, path.relative_to(stage))
        with zipfile.ZipFile(dest) as archive:
            for path in archive.namelist():
                if archive.read(path) != (stage / path).read_bytes():
                    raise SystemExit(f"Archive mismatch for {path}")
        print(dest)


if __name__ == "__main__":
    main()
