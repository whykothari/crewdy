# The Debian packages that Tauri, the tray icon, and audio need to build on Linux.
FROM rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
    libasound2-dev libxdo-dev libssl-dev pkg-config build-essential \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
