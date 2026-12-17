# Build environment for Block Launcher (Linux build + Windows cross-build), so nothing
# has to be installed on the host. Used by tools/build.sh.
FROM rust:1-trixie
# Optional faster Debian mirror: docker build --build-arg DEBIAN_MIRROR=http://ftp.xx.debian.org/debian
ARG DEBIAN_MIRROR=
RUN if [ -n "$DEBIAN_MIRROR" ]; then sed -i "s#http://deb.debian.org/debian#$DEBIAN_MIRROR#g" /etc/apt/sources.list.d/debian.sources; fi
RUN apt-get update && apt-get install -y --no-install-recommends \
      libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev \
      libxdo-dev file patchelf xdg-utils \
      nsis mingw-w64 \
      xvfb xauth mesa-utils libgl1-mesa-dri dbus-x11 \
    && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-pc-windows-gnu
RUN cargo install --locked tauri-cli@^2
