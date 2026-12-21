#!/usr/bin/env bash
# Build one native runner's inputs or check a matching cache hit.
set -euo pipefail
mode=$1
target=$2
case "$(uname -s):$(uname -m)" in
    Linux:x86_64) host=linux-x86_64 ;;
    Linux:aarch64) host=linux-aarch64 ;;
    Darwin:x86_64) host=macos-x86_64 ;;
    Darwin:arm64) host=macos-aarch64 ;;
    MINGW*:x86_64|MSYS*:x86_64) host=windows-x86_64 ;;
    *) echo "Unsupported build host" >&2; exit 1 ;;
esac
test "$target" = "$host"
app=herdr-app
if [[ $target == windows-* ]]; then
    app=herdr-app.exe
    export LIBCLANG_PATH='C:\Program Files\LLVM\bin'
fi
version() { sed -n 's/^version = "\([0-9.]*\)".*/\1/p' "$1" | head -1; }

if [[ $mode == build ]]; then
    test "$(rustc -V | cut -d' ' -f2)" = "$RUST_TOOLCHAIN"
    test "$(zig version)" = "$ZIG_VERSION"
    mkdir native
    if [[ $target != windows-* ]]; then
        test "$(git -C input-core rev-parse HEAD)" = "$CORE_SHA"
        if [[ $target == linux-* ]]; then
            # Native musl Rust inside Alpine, on a host of the same architecture.
            # The index pins both official rust:1.95.0-alpine images.
            zig_dir=$(dirname "$(realpath "$(command -v zig)")")
            docker run --rm \
                -v "$PWD/input-core:/source:ro" -v "$PWD/native:/out" \
                -v "$zig_dir:/opt/zig:ro" -e CARGO_NET_RETRY \
                -e RUST_TOOLCHAIN -e ZIG_VERSION \
                rust@sha256:606fd313a0f49743ee2a7bd49a0914bab7deedb12791f3a846a34a4711db7ed2 \
                sh -eu -c '
                    apk add --no-cache build-base cmake perl git linux-headers
                    export PATH="/opt/zig:$PATH"
                    test "$(zig version)" = "$ZIG_VERSION"
                    test "$(rustc -V | cut -d" " -f2)" = "$RUST_TOOLCHAIN"
                    rustc -vV | grep -Fx "host: $(uname -m)-unknown-linux-musl"
                    mkdir /build && cd /build
                    cp -R /source/. .
                    cargo build --locked --release -p herdr-core --bin herdr-core
                    cp target/release/herdr-core /out/
                '
        else
            (cd input-core && cargo build --locked --release -p herdr-core --bin herdr-core)
            cp input-core/target/release/herdr-core native/
        fi
        version input-core/crates/herdr-core/Cargo.toml > native/core-version
        printf '%s\n' "$CORE_SHA" > native/core-revision
    fi
    if [[ $target != linux-* ]]; then
        cargo build --locked --release -p herdr-app --bin herdr-app
        cp "target/release/$app" native/
    fi
    exit 0
fi

test "$mode" = verify
export HERDPORT_HOME="$RUNNER_TEMP/herdport-check"
if [[ $target != windows-* ]]; then
    test "$(cat native/core-revision)" = "$CORE_SHA"
    test "$(native/herdr-core --version)" = "hc $(cat native/core-version)-herdport"
fi
if [[ $target != linux-* ]]; then
    test "$("native/$app" --version)" = "herdport $(version Cargo.toml)"
fi
if [[ $target == linux-* ]]; then
    readelf -W -h -l -d native/herdr-core > "$RUNNER_TEMP/headers"
    grep -q ELF64 "$RUNNER_TEMP/headers"
    if grep -E 'INTERP|\(NEEDED\)' "$RUNNER_TEMP/headers"; then
        echo "Guest binary must be static" >&2
        exit 1
    fi
    file native/herdr-core
elif [[ $target == macos-* ]]; then
    for bin in "native/$app" native/herdr-core; do
        lipo "$bin" -verify_arch "$(uname -m)"
        lipo "$bin" -archs
    done
fi
