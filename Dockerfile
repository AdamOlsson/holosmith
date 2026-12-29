# Holosmith's single-machine images. Every pinned builder image and build input arrives as a build argument from
# compose.yaml's x-build-args; this file declares the names and repeats no pinned value.
ARG HOLOSMITH_RUST_IMAGE
ARG HOLOSMITH_NODE_IMAGE
ARG HOLOSMITH_ALPINE_IMAGE
ARG HOLOSMITH_DEBIAN_IMAGE
ARG HOLOSMITH_CADDY_IMAGE
ARG HOLOSMITH_PI_VERSION
ARG HOLOSMITH_SUBAGENTS_VERSION
ARG HOLOSMITH_FD_FIND_VERSION
ARG HOLOSMITH_RIPGREP_VERSION
ARG HOLOSMITH_DOCKER_CE_VERSION
ARG HOLOSMITH_DOCKER_CLI_VERSION
ARG HOLOSMITH_CONTAINERD_VERSION
ARG HOLOSMITH_DOCKER_BUILDX_VERSION
ARG HOLOSMITH_DOCKER_COMPOSE_VERSION
ARG HOLOSMITH_MUSL_TOOLCHAIN_URL
ARG HOLOSMITH_MUSL_TOOLCHAIN_SHA256
ARG HOLOSMITH_WHISPER_CRATE_URL
ARG HOLOSMITH_WHISPER_CRATE_SHA256
ARG HOLOSMITH_ROCM_IMAGE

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
ARG HOLOSMITH_FD_FIND_VERSION
ARG HOLOSMITH_RIPGREP_VERSION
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

# The TLS proxy: Caddy's static binary plus holosmith-proxy on Alpine with iproute2. The Compose service runs
# unprivileged with cap_drop ALL and no-new-privileges and binds the unprivileged port `control_origin` names on
# the tailscale0 IPv4 address, so it holds no capabilities and needs no file capability.
FROM alpine:${HOLOSMITH_ALPINE_IMAGE} AS tls
ARG HOLOSMITH_ALPINE_IMAGE
ARG HOLOSMITH_CADDY_IMAGE
RUN apk add --no-cache ca-certificates iproute2
COPY --from=caddy /usr/bin/caddy /usr/bin/caddy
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

# The dictation service: one pinned whisper.cpp source tarball feeds three builders (CPU, Vulkan, ROCm), each
# compiling the small C++ worker with exactly one backend macro, and each runtime carries only the static
# holosmith-proxy supervisor, the worker binary and its runtime libraries.
FROM debian:${HOLOSMITH_DEBIAN_IMAGE} AS dictation-source
ARG HOLOSMITH_DEBIAN_IMAGE
ARG HOLOSMITH_WHISPER_CRATE_URL
ARG HOLOSMITH_WHISPER_CRATE_SHA256
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && curl -fsSL --retry 4 --retry-delay 2 --retry-all-errors -o /tmp/whisper.crate "${HOLOSMITH_WHISPER_CRATE_URL}" \
 && echo "${HOLOSMITH_WHISPER_CRATE_SHA256}  /tmp/whisper.crate" | sha256sum -c - \
 && mkdir -p /src/whisper \
 && tar -xzf /tmp/whisper.crate -C /src/whisper --strip-components=1 \
 && rm /tmp/whisper.crate \
 && test -f /src/whisper/whisper.cpp/CMakeLists.txt
COPY crates/holosmith-proxy/worker /src/worker

FROM dictation-source AS dictation-cpu-builder
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential cmake \
 && rm -rf /var/lib/apt/lists/*
RUN cmake -S /src/worker -B /src/build \
      -DCMAKE_BUILD_TYPE=Release \
      -DBUILD_SHARED_LIBS=OFF \
      -DWHISPER_BUILD_TESTS=OFF \
      -DWHISPER_BUILD_EXAMPLES=OFF \
      -DWHISPER_BUILD_SERVER=OFF \
      -DGGML_VULKAN=OFF -DGGML_HIP=OFF \
      -DHOLOSMITH_DICTATION_BACKEND=CPU \
 && cmake --build /src/build --parallel \
 && cmake --install /src/build --prefix /usr/local

FROM dictation-source AS dictation-vulkan-builder
ARG HOLOSMITH_VULKAN_HEADERS_URL
ARG HOLOSMITH_VULKAN_HEADERS_SHA256
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential cmake libvulkan-dev glslc glslang-tools \
 && rm -rf /var/lib/apt/lists/*
# Debian bookworm's libvulkan-dev headers predate VK_EXT_layer_settings, which whisper.cpp's ggml-vulkan uses;
# fetch the pinned Khronos headers and point FindVulkan at them rather than the distribution's copy.
RUN curl -fsSL --retry 4 --retry-delay 2 --retry-all-errors -o /tmp/vulkan-headers.tgz "${HOLOSMITH_VULKAN_HEADERS_URL}" \
 && echo "${HOLOSMITH_VULKAN_HEADERS_SHA256}  /tmp/vulkan-headers.tgz" | sha256sum -c - \
 && mkdir -p /opt/vulkan-headers \
 && tar -xzf /tmp/vulkan-headers.tgz -C /opt/vulkan-headers --strip-components=1 \
 && rm /tmp/vulkan-headers.tgz \
 && test -f /opt/vulkan-headers/include/vulkan/vulkan.hpp
RUN cmake -S /src/worker -B /src/build \
      -DCMAKE_BUILD_TYPE=Release \
      -DBUILD_SHARED_LIBS=OFF \
      -DWHISPER_BUILD_TESTS=OFF \
      -DWHISPER_BUILD_EXAMPLES=OFF \
      -DWHISPER_BUILD_SERVER=OFF \
      -DVulkan_INCLUDE_DIR=/opt/vulkan-headers/include \
      -DGGML_VULKAN=ON -DGGML_HIP=OFF \
      -DHOLOSMITH_DICTATION_BACKEND=VULKAN \
 && cmake --build /src/build --parallel \
 && cmake --install /src/build --prefix /usr/local

# whisper.cpp 1.8.3 requires HIP >= 6.1 plus hipBLAS/rocBLAS, so the ROCm builder and runtime take the pinned
# ROCm >= 6.1 image (Ubuntu jammy) instead of Debian bookworm's hipcc 5.2. Its apt sources are reachable on the host
# build network; cmake and the hipBLAS/rocBLAS dev packages are installed there, while the shared whisper source
# stage above still provides the digest-verified whisper.cpp tree and worker source.
FROM ${HOLOSMITH_ROCM_IMAGE} AS dictation-rocm-builder
ARG HOLOSMITH_ROCM_IMAGE
ENV ROCM_PATH=/opt/rocm \
    HIP_PATH=/opt/rocm \
    PATH=/opt/rocm/bin:${PATH}
RUN apt-get update \
 && apt-get install -y --no-install-recommends cmake libhipblas-dev librocblas-dev \
 && rm -rf /var/lib/apt/lists/*
COPY --from=dictation-source /src/whisper /src/whisper
COPY --from=dictation-source /src/worker /src/worker
RUN cmake -S /src/worker -B /src/build \
      -DCMAKE_BUILD_TYPE=Release \
      -DCMAKE_PREFIX_PATH=/opt/rocm \
      -DCMAKE_CXX_COMPILER=/opt/rocm/bin/hipcc \
      -DBUILD_SHARED_LIBS=OFF \
      -DWHISPER_BUILD_TESTS=OFF \
      -DWHISPER_BUILD_EXAMPLES=OFF \
      -DWHISPER_BUILD_SERVER=OFF \
      -DGGML_HIP=ON -DGGML_VULKAN=OFF \
      -DHOLOSMITH_DICTATION_BACKEND=ROCM \
 && cmake --build /src/build --parallel \
 && cmake --install /src/build --prefix /usr/local

FROM debian:${HOLOSMITH_DEBIAN_IMAGE} AS dictation
ARG HOLOSMITH_DEBIAN_IMAGE
RUN apt-get update \
 && apt-get install -y --no-install-recommends libstdc++6 libgomp1 libatomic1 \
 && rm -rf /var/lib/apt/lists/*
COPY --from=dictation-cpu-builder /usr/local/bin/holosmith-dictation-worker /usr/local/bin/holosmith-dictation-worker
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith-proxy /usr/local/bin/holosmith-proxy
USER 65534:65534
ENTRYPOINT ["/usr/local/bin/holosmith-proxy"]

FROM debian:${HOLOSMITH_DEBIAN_IMAGE} AS dictation-vulkan
ARG HOLOSMITH_DEBIAN_IMAGE
RUN apt-get update \
 && apt-get install -y --no-install-recommends libstdc++6 libgomp1 libatomic1 libvulkan1 mesa-vulkan-drivers \
 && rm -rf /var/lib/apt/lists/*
COPY --from=dictation-vulkan-builder /usr/local/bin/holosmith-dictation-worker /usr/local/bin/holosmith-dictation-worker
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith-proxy /usr/local/bin/holosmith-proxy
USER 65534:65534
ENTRYPOINT ["/usr/local/bin/holosmith-proxy"]

# The pinned ROCm image is the working runtime too: it already carries the matching HIP/HSA libraries, and the
# runtime libs for the API hipBLAS/rocBLAS add are installed here while curl and the GCC/HIP/ROCm compilers are
# purged so the service holds only the proxy, worker and runtime libraries.
FROM ${HOLOSMITH_ROCM_IMAGE} AS dictation-rocm
ARG HOLOSMITH_ROCM_IMAGE
RUN apt-get update \
 && apt-get install -y --no-install-recommends libhipblas0 librocblas0 \
 && apt-get purge -y \
      curl gcc gcc-11 g++ g++-11 cpp cpp-11 make build-essential rocm-dev hipcc rocm-llvm \
 && rm -rf /var/lib/apt/lists/*
COPY --from=dictation-rocm-builder /usr/local/bin/holosmith-dictation-worker /usr/local/bin/holosmith-dictation-worker
COPY --from=rust-builder /src/target/x86_64-unknown-linux-musl/release/holosmith-proxy /usr/local/bin/holosmith-proxy
USER 65534:65534
ENTRYPOINT ["/usr/local/bin/holosmith-proxy"]

# The workspace: the pinned Rust, Node and musl toolchain plus the operator tools, with no checkout baked in.
FROM node:${HOLOSMITH_NODE_IMAGE} AS workspace
ARG HOLOSMITH_RUST_IMAGE
ARG HOLOSMITH_NODE_IMAGE
ARG HOLOSMITH_ALPINE_IMAGE
ARG HOLOSMITH_DEBIAN_IMAGE
ARG HOLOSMITH_CADDY_IMAGE
ARG HOLOSMITH_PI_VERSION
ARG HOLOSMITH_SUBAGENTS_VERSION
ARG HOLOSMITH_FD_FIND_VERSION
ARG HOLOSMITH_RIPGREP_VERSION
ARG HOLOSMITH_DOCKER_CE_VERSION
ARG HOLOSMITH_DOCKER_CLI_VERSION
ARG HOLOSMITH_CONTAINERD_VERSION
ARG HOLOSMITH_DOCKER_BUILDX_VERSION
ARG HOLOSMITH_DOCKER_COMPOSE_VERSION
ARG HOLOSMITH_MUSL_TOOLCHAIN_URL
ARG HOLOSMITH_MUSL_TOOLCHAIN_SHA256
ARG HOLOSMITH_WHISPER_CRATE_URL
ARG HOLOSMITH_WHISPER_CRATE_SHA256
ARG HOLOSMITH_VULKAN_HEADERS_URL
ARG HOLOSMITH_VULKAN_HEADERS_SHA256
ARG HOLOSMITH_ROCM_IMAGE
ENV HOLOSMITH_RUST_IMAGE=${HOLOSMITH_RUST_IMAGE} \
    HOLOSMITH_NODE_IMAGE=${HOLOSMITH_NODE_IMAGE} \
    HOLOSMITH_ALPINE_IMAGE=${HOLOSMITH_ALPINE_IMAGE} \
    HOLOSMITH_DEBIAN_IMAGE=${HOLOSMITH_DEBIAN_IMAGE} \
    HOLOSMITH_CADDY_IMAGE=${HOLOSMITH_CADDY_IMAGE} \
    HOLOSMITH_PI_VERSION=${HOLOSMITH_PI_VERSION} \
    HOLOSMITH_SUBAGENTS_VERSION=${HOLOSMITH_SUBAGENTS_VERSION} \
    HOLOSMITH_FD_FIND_VERSION=${HOLOSMITH_FD_FIND_VERSION} \
    HOLOSMITH_RIPGREP_VERSION=${HOLOSMITH_RIPGREP_VERSION} \
    HOLOSMITH_DOCKER_CE_VERSION=${HOLOSMITH_DOCKER_CE_VERSION} \
    HOLOSMITH_DOCKER_CLI_VERSION=${HOLOSMITH_DOCKER_CLI_VERSION} \
    HOLOSMITH_CONTAINERD_VERSION=${HOLOSMITH_CONTAINERD_VERSION} \
    HOLOSMITH_DOCKER_BUILDX_VERSION=${HOLOSMITH_DOCKER_BUILDX_VERSION} \
    HOLOSMITH_DOCKER_COMPOSE_VERSION=${HOLOSMITH_DOCKER_COMPOSE_VERSION} \
    HOLOSMITH_MUSL_TOOLCHAIN_URL=${HOLOSMITH_MUSL_TOOLCHAIN_URL} \
    HOLOSMITH_MUSL_TOOLCHAIN_SHA256=${HOLOSMITH_MUSL_TOOLCHAIN_SHA256} \
    HOLOSMITH_WHISPER_CRATE_URL=${HOLOSMITH_WHISPER_CRATE_URL} \
    HOLOSMITH_WHISPER_CRATE_SHA256=${HOLOSMITH_WHISPER_CRATE_SHA256} \
    HOLOSMITH_VULKAN_HEADERS_URL=${HOLOSMITH_VULKAN_HEADERS_URL} \
    HOLOSMITH_VULKAN_HEADERS_SHA256=${HOLOSMITH_VULKAN_HEADERS_SHA256} \
    HOLOSMITH_ROCM_IMAGE=${HOLOSMITH_ROCM_IMAGE} \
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
