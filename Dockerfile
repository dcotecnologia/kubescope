# Builds and checks the Rust workspace in a clean Ubuntu 22.04, the same base as
# the Release workflow: the oldest glibc keeps more distros working.
# Use it through docker-compose.yml: `docker compose run --rm build`.
FROM ubuntu:22.04 AS linux

ENV DEBIAN_FRONTEND=noninteractive

# a C toolchain to link, git and curl for rustup and for the dependencies, and Qt 6
# (headers and uic) for the interface
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates curl git build-essential pkg-config \
        qt6-base-dev qt6-base-dev-tools libgl1-mesa-dev \
    && apt-get clean

# the Rust toolchain lives in /opt, outside the folders the compose file mounts, and
# is readable by the user that runs the build, not root
ENV RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo \
    PATH=/opt/cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain stable -c rustfmt -c clippy \
    && chmod -R a+rX /opt/rustup /opt/cargo

# the test runner, from its prebuilt binary: building it would take minutes
RUN curl -LsSf https://get.nexte.st/latest/linux | tar zxf - -C /opt/cargo/bin \
    && chmod a+rx /opt/cargo/bin/cargo-nextest

# the named volumes of the compose file copy these folders (and their rights) the first
# time, so the user that runs the build, not root, can write in them
RUN mkdir -p /tmp/home /tmp/cargo-cache /tmp/target \
    && chmod 777 /tmp/home /tmp/cargo-cache /tmp/target

WORKDIR /work
COPY docker/build.sh /usr/local/bin/kubescope-build
RUN chmod +x /usr/local/bin/kubescope-build

CMD ["kubescope-build"]
