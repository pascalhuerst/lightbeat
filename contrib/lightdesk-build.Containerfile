# The system the releases are built on (see .github/workflows/beta.yml), so a
# build made in it runs on any Linux with glibc 2.35 or newer.
# Used by contrib/install_on_lightdesk.sh.
FROM docker.io/library/ubuntu:22.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates curl build-essential pkg-config cmake clang libclang-dev \
        libasound2-dev libjack-jackd2-dev libudev-dev \
        libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev \
        libxrandr-dev libxi-dev libgl1-mesa-dev \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable \
    && mkdir -p /opt/cargo/registry \
    # The build may run as the caller's user (docker), who must be able to
    # fill the registry.
    && chmod -R a+rwX /opt/cargo /opt/rustup
