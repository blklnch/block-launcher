#!/usr/bin/env bash
# Builds Block Launcher inside Docker (tools/Dockerfile), so the host needs only Docker.
#   tools/build.sh image     build the Docker image (once)
#   tools/build.sh test      unit tests
#   tools/build.sh linux     AppImage   -> src-tauri/target/release/bundle/appimage/
#   tools/build.sh windows   installer  -> src-tauri/target/x86_64-pc-windows-gnu/release/bundle/nsis/
#   tools/build.sh run CMD   any command in the build environment
# The local Windows build uses MinGW (open source). Official releases are built on GitHub (MSVC).
set -euo pipefail
cd "$(dirname "$0")/.."
IMAGE=blocklauncher-build
run() {
  docker run --rm -t --user "$(id -u):$(id -g)" \
    -v "$PWD:/src" -w /src/src-tauri \
    -v blocklauncher-cargo:/cargo -v blocklauncher-home:/home/builder \
    -e CARGO_HOME=/cargo -e HOME=/home/builder -e PATH=/cargo/bin:/usr/local/cargo/bin:/usr/bin:/bin \
    -e BL_UPDATE_URL -e BL_UPDATE_PUBKEY -e TAURI_SIGNING_PRIVATE_KEY -e TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
    "${EXTRA_DOCKER_ARGS[@]}" "$IMAGE" "$@"
}
EXTRA_DOCKER_ARGS=()
case "${1:-}" in
  image)   docker build ${DEBIAN_MIRROR:+--build-arg DEBIAN_MIRROR=$DEBIAN_MIRROR} -t "$IMAGE" tools ;;
  test)    run cargo test --lib ;;
  linux)   run cargo tauri build --bundles appimage ;;
  windows) run cargo tauri build --target x86_64-pc-windows-gnu --bundles nsis ;;
  run)     shift; run "$@" ;;
  *)       sed -n '2,9p' "$0"; exit 1 ;;
esac
