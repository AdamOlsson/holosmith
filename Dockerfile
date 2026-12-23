# Holosmith's single-machine images. Every pinned builder image and build input arrives as a build argument from
# compose.yaml's x-build-args; this file declares the names and repeats no pinned value.
ARG HOLOSMITH_RUST_IMAGE
ARG HOLOSMITH_NODE_IMAGE
ARG HOLOSMITH_ALPINE_IMAGE
ARG HOLOSMITH_DEBIAN_IMAGE
ARG HOLOSMITH_CADDY_IMAGE
ARG HOLOSMITH_PI_VERSION
ARG HOLOSMITH_SUBAGENTS_VERSION
ARG HOLOSMITH_DOCKER_CE_VERSION
ARG HOLOSMITH_DOCKER_CLI_VERSION
ARG HOLOSMITH_CONTAINERD_VERSION
ARG HOLOSMITH_DOCKER_BUILDX_VERSION
ARG HOLOSMITH_DOCKER_COMPOSE_VERSION
ARG HOLOSMITH_MUSL_TOOLCHAIN_URL
ARG HOLOSMITH_MUSL_TOOLCHAIN_SHA256

# The web app, built directly with npm by the image build itself.
FROM node:${HOLOSMITH_NODE_IMAGE} AS web-builder
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

# The static Rust binaries, built for x86_64-unknown-linux-musl from the pinned toolchain.
FROM rust:${HOLOSMITH_RUST_IMAGE} AS rust-builder
ARG HOLOSMITH_RUST_IMAGE
ARG HOLOSMITH_NODE_IMAGE
ARG HOLOSMITH_PI_VERSION
ARG HOLOSMITH_SUBAGENTS_VERSION
ARG HOLOSMITH_DOCKER_CE_VERSION
ARG HOLOSMITH_DOCKER_CLI_VERSION
ARG HOLOSMITH_CONTAINERD_VERSION
ARG HOLOSMITH_DOCKER_BUILDX_VERSION
ARG HOLOSMITH_DOCKER_COMPOSE_VERSION
ARG HOLOSMITH_MUSL_TOOLCHAIN_URL
ARG HOLOSMITH_MUSL_TOOLCHAIN_SHA256
ARG HOLOSMITH_GIT_TAG
ARG HOLOSMITH_GIT_COMMIT
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:/opt/x86_64-linux-musl-cross/bin:${PATH} \
    HOLOSMITH_REQUIRE_WEB=1
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential ca-certificates curl git \
 && rm -rf /var/lib/apt/lists/* \
 && rustup target add x86_64-unknown-linux-musl \
 && rustup component add rustfmt clippy
RUN if curl -fsSL --retry 4 --retry-delay 2 --retry-all-errors -o /tmp/musl.tgz "${HOLOSMITH_MUSL_TOOLCHAIN_URL}"; then :; else \
      status=$?; \
      case $status in 51|60|77|83) \
        echo "warning: musl.cc's certificate did not verify (curl exit $status): retrying that URL without certificate verification, and the pinned digest decides" >&2 ;; \
      *) exit $status ;; esac; \
      curl -fsSL --retry 4 --retry-delay 2 --retry-all-errors --insecure -o /tmp/musl.tgz \
        "${HOLOSMITH_MUSL_TOOLCHAIN_URL}"; \
    fi \
 && echo "${HOLOSMITH_MUSL_TOOLCHAIN_SHA256}  /tmp/musl.tgz" | sha256sum -c - \
 && tar -C /opt -xzf /tmp/musl.tgz \
 && rm /tmp/musl.tgz
WORKDIR /src
COPY . .
COPY --from=web-builder /src/web/dist web/dist
RUN cargo build --locked --release --target x86_64-unknown-linux-musl --workspace --bins

# Minimal runtime for the controller: git for host operations, openssl and certificates, no Docker socket or CLI.
FROM debian:${HOLOSMITH_DEBIAN_IMAGE} AS controller
ARG HOLOSMITH_DEBIAN_IMAGE
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates coreutils git openssl \
 && rm -rf /var/lib/apt/lists/*
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith-controller /usr/local/bin/holosmith-controller
ENTRYPOINT ["/usr/local/bin/holosmith-controller"]

# The broker: Docker CLI and buildx from Docker's Debian repository, plus the main helper binary and the broker binary.
FROM debian:${HOLOSMITH_DEBIAN_IMAGE} AS broker
ARG HOLOSMITH_DEBIAN_IMAGE
ARG HOLOSMITH_DOCKER_CLI_VERSION
ARG HOLOSMITH_DOCKER_BUILDX_VERSION
ENV DOCKER_CONFIG=/tmp/docker-config
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates coreutils curl \
 && install -m 0755 -d /etc/apt/keyrings \
 && curl -fsSL https://download.docker.com/linux/debian/gpg -o /etc/apt/keyrings/docker.asc \
 && chmod a+r /etc/apt/keyrings/docker.asc \
 && printf '%s\n' \
      'Types: deb' \
      'URIs: https://download.docker.com/linux/debian' \
      'Suites: bookworm' \
      'Components: stable' \
      'Signed-By: /etc/apt/keyrings/docker.asc' \
      > /etc/apt/sources.list.d/docker.sources \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      "docker-ce-cli=${HOLOSMITH_DOCKER_CLI_VERSION}" \
      "docker-buildx-plugin=${HOLOSMITH_DOCKER_BUILDX_VERSION}" \
 && rm -rf /var/lib/apt/lists/*
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith /usr/local/bin/holosmith
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith-broker /usr/local/bin/holosmith-broker
ENTRYPOINT ["/usr/local/bin/holosmith-broker"]

# The four session proxies: Alpine with openssl and certificates only.
FROM alpine:${HOLOSMITH_ALPINE_IMAGE} AS proxy
ARG HOLOSMITH_ALPINE_IMAGE
RUN apk add --no-cache ca-certificates openssl
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith-proxy /usr/local/bin/holosmith-proxy
USER 65534:65534
ENTRYPOINT ["/usr/local/bin/holosmith-proxy"]

# The pinned Caddy binary for the TLS proxy, copied into the Alpine runtime below.
FROM caddy:${HOLOSMITH_CADDY_IMAGE} AS caddy
ARG HOLOSMITH_CADDY_IMAGE

# The TLS proxy: Caddy's static binary plus holosmith-proxy on Alpine with iproute2 and libcap. The Compose
# service runs unprivileged with cap_drop ALL, no-new-privileges and cap_add NET_BIND_SERVICE; measured on the
# pinned kernel/daemon, a non-root bind of :443 with no-new-privileges needs BOTH the file capability set here and
# the ambient NET_BIND_SERVICE, because cap_drop ALL clears the permitted set that would otherwise raise it.
FROM alpine:${HOLOSMITH_ALPINE_IMAGE} AS tls
ARG HOLOSMITH_ALPINE_IMAGE
ARG HOLOSMITH_CADDY_IMAGE
RUN apk add --no-cache ca-certificates iproute2 libcap
COPY --from=caddy /usr/bin/caddy /usr/bin/caddy
RUN setcap cap_net_bind_service=+ep /usr/bin/caddy
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith-proxy /usr/local/bin/holosmith-proxy
USER 65534:65534
ENTRYPOINT ["/usr/local/bin/holosmith-proxy"]

# The operator CLI: git, openssl, certificates, Docker CLI/buildx and Compose; invoked through the cli Compose profile.
FROM debian:${HOLOSMITH_DEBIAN_IMAGE} AS cli
ARG HOLOSMITH_DEBIAN_IMAGE
ARG HOLOSMITH_DOCKER_CLI_VERSION
ARG HOLOSMITH_DOCKER_BUILDX_VERSION
ARG HOLOSMITH_DOCKER_COMPOSE_VERSION
ENV DOCKER_CONFIG=/tmp/docker-config
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates coreutils curl git openssl \
 && install -m 0755 -d /etc/apt/keyrings \
 && curl -fsSL https://download.docker.com/linux/debian/gpg -o /etc/apt/keyrings/docker.asc \
 && chmod a+r /etc/apt/keyrings/docker.asc \
 && printf '%s\n' \
      'Types: deb' \
      'URIs: https://download.docker.com/linux/debian' \
      'Suites: bookworm' \
      'Components: stable' \
      'Signed-By: /etc/apt/keyrings/docker.asc' \
      > /etc/apt/sources.list.d/docker.sources \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      "docker-ce-cli=${HOLOSMITH_DOCKER_CLI_VERSION}" \
      "docker-buildx-plugin=${HOLOSMITH_DOCKER_BUILDX_VERSION}" \
      "docker-compose-plugin=${HOLOSMITH_DOCKER_COMPOSE_VERSION}" \
 && rm -rf /var/lib/apt/lists/*
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith /usr/local/bin/holosmith

# The updater: git, Docker CLI/buildx/Compose and certificates; launched ephemerally by the broker.
# `curl` only fetches the Docker key at build time and is purged so the runtime image has no source-fetching client.
FROM debian:${HOLOSMITH_DEBIAN_IMAGE} AS updater
ARG HOLOSMITH_DEBIAN_IMAGE
ARG HOLOSMITH_DOCKER_CLI_VERSION
ARG HOLOSMITH_DOCKER_BUILDX_VERSION
ARG HOLOSMITH_DOCKER_COMPOSE_VERSION
ENV DOCKER_CONFIG=/tmp/docker-config
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates coreutils curl git tar \
 && install -m 0755 -d /etc/apt/keyrings \
 && curl -fsSL https://download.docker.com/linux/debian/gpg -o /etc/apt/keyrings/docker.asc \
 && chmod a+r /etc/apt/keyrings/docker.asc \
 && printf '%s\n' \
      'Types: deb' \
      'URIs: https://download.docker.com/linux/debian' \
      'Suites: bookworm' \
      'Components: stable' \
      'Signed-By: /etc/apt/keyrings/docker.asc' \
      > /etc/apt/sources.list.d/docker.sources \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      "docker-ce-cli=${HOLOSMITH_DOCKER_CLI_VERSION}" \
      "docker-buildx-plugin=${HOLOSMITH_DOCKER_BUILDX_VERSION}" \
      "docker-compose-plugin=${HOLOSMITH_DOCKER_COMPOSE_VERSION}" \
 && apt-get purge -y --auto-remove curl \
 && rm -rf /var/lib/apt/lists/*
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith-updater /usr/local/bin/holosmith-updater
ENTRYPOINT ["/usr/local/bin/holosmith-updater"]

# The workspace: the pinned Rust, Node and musl toolchain plus the operator tools, with no checkout baked in.
FROM node:${HOLOSMITH_NODE_IMAGE} AS workspace
ARG HOLOSMITH_RUST_IMAGE
ARG HOLOSMITH_NODE_IMAGE
ARG HOLOSMITH_ALPINE_IMAGE
ARG HOLOSMITH_DEBIAN_IMAGE
ARG HOLOSMITH_CADDY_IMAGE
ARG HOLOSMITH_PI_VERSION
ARG HOLOSMITH_SUBAGENTS_VERSION
ARG HOLOSMITH_DOCKER_CE_VERSION
ARG HOLOSMITH_DOCKER_CLI_VERSION
ARG HOLOSMITH_CONTAINERD_VERSION
ARG HOLOSMITH_DOCKER_BUILDX_VERSION
ARG HOLOSMITH_DOCKER_COMPOSE_VERSION
ARG HOLOSMITH_MUSL_TOOLCHAIN_URL
ARG HOLOSMITH_MUSL_TOOLCHAIN_SHA256
ENV HOLOSMITH_RUST_IMAGE=${HOLOSMITH_RUST_IMAGE} \
    HOLOSMITH_NODE_IMAGE=${HOLOSMITH_NODE_IMAGE} \
    HOLOSMITH_ALPINE_IMAGE=${HOLOSMITH_ALPINE_IMAGE} \
    HOLOSMITH_DEBIAN_IMAGE=${HOLOSMITH_DEBIAN_IMAGE} \
    HOLOSMITH_CADDY_IMAGE=${HOLOSMITH_CADDY_IMAGE} \
    HOLOSMITH_PI_VERSION=${HOLOSMITH_PI_VERSION} \
    HOLOSMITH_SUBAGENTS_VERSION=${HOLOSMITH_SUBAGENTS_VERSION} \
    HOLOSMITH_DOCKER_CE_VERSION=${HOLOSMITH_DOCKER_CE_VERSION} \
    HOLOSMITH_DOCKER_CLI_VERSION=${HOLOSMITH_DOCKER_CLI_VERSION} \
    HOLOSMITH_CONTAINERD_VERSION=${HOLOSMITH_CONTAINERD_VERSION} \
    HOLOSMITH_DOCKER_BUILDX_VERSION=${HOLOSMITH_DOCKER_BUILDX_VERSION} \
    HOLOSMITH_DOCKER_COMPOSE_VERSION=${HOLOSMITH_DOCKER_COMPOSE_VERSION} \
    HOLOSMITH_MUSL_TOOLCHAIN_URL=${HOLOSMITH_MUSL_TOOLCHAIN_URL} \
    HOLOSMITH_MUSL_TOOLCHAIN_SHA256=${HOLOSMITH_MUSL_TOOLCHAIN_SHA256} \
    RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/tmp/cargo \
    DOCKER_CONFIG=/tmp/docker-config \
    PATH=/usr/local/cargo/bin:/opt/x86_64-linux-musl-cross/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
COPY --from=rust-builder /usr/local/rustup /usr/local/rustup
COPY --from=rust-builder /usr/local/cargo /usr/local/cargo
COPY --from=rust-builder /opt/x86_64-linux-musl-cross /opt/x86_64-linux-musl-cross
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      bash binutils build-essential ca-certificates curl file git openssl procps python3 ripgrep util-linux \
 && install -m 0755 -d /etc/apt/keyrings \
 && curl -fsSL https://download.docker.com/linux/debian/gpg -o /etc/apt/keyrings/docker.asc \
 && chmod a+r /etc/apt/keyrings/docker.asc \
 && printf '%s\n' \
      'Types: deb' \
      'URIs: https://download.docker.com/linux/debian' \
      'Suites: bookworm' \
      'Components: stable' \
      'Signed-By: /etc/apt/keyrings/docker.asc' \
      > /etc/apt/sources.list.d/docker.sources \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      "docker-ce-cli=${HOLOSMITH_DOCKER_CLI_VERSION}" \
      "docker-buildx-plugin=${HOLOSMITH_DOCKER_BUILDX_VERSION}" \
      "docker-compose-plugin=${HOLOSMITH_DOCKER_COMPOSE_VERSION}" \
 && rm -rf /var/lib/apt/lists/*
ENTRYPOINT ["/bin/bash"]
