# syntax=docker/dockerfile:1.7
# Label photos read with ChatGPT: the SafeEat binary (`photo-reader`) plus the official Codex CLI.
ARG SERVER_IMAGE=safeeat-server:local
FROM debian:trixie-slim AS codex
ARG CODEX_VERSION=0.180.0
ARG CODEX_SHA256=5e71d014a798f154f0bf569f7b3b580b6506ddc3981fadbe8c7947c9bb8ea008
# Codex runs its web search in this other program; without it every search comes back empty.
ARG HOST_SHA256=2de8c46ca180946201e04e0ccbdadc595c859b95a4530310ae07b9e6a9636c98
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && curl -fsSL -o /codex.tar.gz "https://github.com/openai/codex/releases/download/rust-v${CODEX_VERSION}/codex-x86_64-unknown-linux-musl.tar.gz" \
 && echo "${CODEX_SHA256}  /codex.tar.gz" | sha256sum -c - \
 && tar -xzf /codex.tar.gz -C / \
 && install -m 0755 /codex-x86_64-unknown-linux-musl /usr/local/bin/codex \
 && curl -fsSL -o /host.tar.gz "https://github.com/openai/codex/releases/download/rust-v${CODEX_VERSION}/codex-code-mode-host-x86_64-unknown-linux-musl.tar.gz" \
 && echo "${HOST_SHA256}  /host.tar.gz" | sha256sum -c - \
 && tar -xzf /host.tar.gz -C / \
 && install -m 0755 /codex-code-mode-host-x86_64-unknown-linux-musl /usr/local/bin/codex-code-mode-host

FROM ${SERVER_IMAGE}
COPY --from=codex /usr/local/bin/codex /usr/local/bin/codex-code-mode-host /usr/local/bin/
USER root
# The volume with the ChatGPT login takes these permissions when it is created.
RUN install -d -o safeeat -g safeeat -m 0700 /codex-home
USER safeeat
ENV PORT=8090 CODEX_HOME=/codex-home HOME=/tmp
EXPOSE 8090
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s CMD ["safeeat-server", "healthcheck", "http://127.0.0.1:8090/health"]
CMD ["photo-reader"]
