# Shared host settings for the check scripts; source it, do not run it.
# Supported hosts: Linux (including WSL) and macOS.
case $(uname -s) in
    Linux) DYLIB=so ;;
    Darwin) DYLIB=dylib ;;
    *)
        echo "Unsupported host $(uname -s): use Linux or macOS." >&2
        exit 2
        ;;
esac
# Older macOS releases ship no timeout(1); Homebrew coreutils provides gtimeout.
# Resolve it now: some scripts reset PATH after sourcing this file.
if ! command -v timeout >/dev/null && GTIMEOUT=$(command -v gtimeout); then
    timeout() { "$GTIMEOUT" "$@"; }
fi
# Reference Genesis Plus GX core for the optional differential tools.
GPGX_CORE=${GPGX_CORE:-local-media/gpgx/genesis_plus_gx_libretro.$DYLIB}
