# Builds the iPhone app without a Mac: Rust for the app, xtool (Swift) for the native parts.
FROM swift:6.4
RUN apt-get update && apt-get install -y --no-install-recommends zip unzip file curl ca-certificates build-essential && rm -rf /var/lib/apt/lists/*
RUN curl -fL https://github.com/xtool-org/xtool/releases/download/1.26.0/xtool-x86_64.AppImage -o /tmp/x && chmod +x /tmp/x && cd /opt && /tmp/x --appimage-extract >/dev/null && rm /tmp/x && chmod -R a+rX /opt/squashfs-root && ln -s /opt/squashfs-root/AppRun /usr/local/bin/xtool
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal -t aarch64-apple-ios
