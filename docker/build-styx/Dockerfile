# The build container for the Styx vision backend: the normal Gaia build environment (docker/build, folded in
# here so the only external FROM is a public base pinned by digest) plus a Rust toolchain (1.99, aarch64 target)
# and zig, which build photon-styx (libphotonstyx.so) for the Raze's glibc 2.41 (photon-styx/tools/zig-cc-aarch64.sh).
# Only the styx photonvision-jar artifact uses it.
#
# The base is node:24-trixie-slim, pinned by its index digest (pulled from docker.io/library/node:24-trixie-slim;
# the digest is the one Docker reports as RepoDigests). Debian trixie for OpenJDK 25 and Node 24 (photon-client's
# engines field).
#
# Gaia runs commands as the workspace owner, not root, so the toolchain lives in /opt and is world-readable.
# CARGO_HOME is writable for the registry cache.
#
#   docker build -t photonvision-gaia-build-styx:trixie docker/build-styx

FROM node:24-trixie-slim@sha256:4d00acb4bcc42c454c4eb801526f7ad7f772ea3bd4fd168c5cc2e384abcbb9d4 AS base

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bash bc binutils bison build-essential bzip2 ca-certificates ccache cmake cpio curl diffutils file \
        findutils flex gawk git gzip make mtools ninja-build openjdk-25-jdk-headless patch perl pkg-config \
        binutils-aarch64-linux-gnu \
        python3 python3-venv rsync sed tar unzip wget xz-utils \
    && rm -rf /var/lib/apt/lists/*

# PhotonVision builds its web UI with pnpm through Gradle (which pins its own pnpm version); the global one is for
# running the client build by hand.
RUN npm install -g pnpm@11 \
    && npm cache clean --force

WORKDIR /workspace

FROM base

ARG ZIG_VERSION=0.15.2
ENV RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo \
    PATH=/opt/cargo/bin:${PATH}
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.1 --no-modify-path \
    && rustup target add aarch64-unknown-linux-gnu \
    && chmod -R a+rwX /opt/rustup /opt/cargo
RUN curl -sSfL "https://ziglang.org/download/${ZIG_VERSION}/zig-x86_64-linux-${ZIG_VERSION}.tar.xz" -o /tmp/zig.tar.xz \
    && mkdir -p /opt/zig \
    && tar -xJf /tmp/zig.tar.xz -C /opt/zig --strip-components=1 \
    && rm /tmp/zig.tar.xz \
    && ln -s /opt/zig/zig /usr/local/bin/zig
