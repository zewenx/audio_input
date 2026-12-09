# Build flags shared by build-rust.sh, scripts/create-dmg.sh and
# scripts/build-windows.sh. Cargo recompiles everything when they change, so
# every cargo invocation in the repository has to see the same values.
#
# create-dmg.sh loads this file and then calls build-rust.sh, which loads it
# again: keep the flags unchanged on the second load.
if [ -z "${REMAP_FLAGS:-}" ]; then
    REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
    REGISTRY_SRC="${CARGO_HOME:-$HOME/.cargo}/registry/src"
    PATH_PREFIX_MAP="${REGISTRY_SRC}=/cargo/registry/src"

    # Panic locations and llama.cpp's assertions embed source paths. These
    # prefix maps replace them, which keeps the builder's home directory out of
    # the binaries published in releases.
    export REMAP_FLAGS="--remap-path-prefix=${PATH_PREFIX_MAP} --remap-path-prefix=${REPO_ROOT}=/audio_input"
    export RUSTFLAGS="${RUSTFLAGS:-} ${REMAP_FLAGS}"
    export CFLAGS="${CFLAGS:-} -ffile-prefix-map=${PATH_PREFIX_MAP}"

    # The C++ headers of the active SDK, whether Xcode or the Command Line
    # Tools is the selected developer directory.
    export CXXFLAGS="${CXXFLAGS:-} -ffile-prefix-map=${PATH_PREFIX_MAP} -I$(xcrun --show-sdk-path)/usr/include/c++/v1"
fi
