FROM rust:1.99-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends cmake ninja-build pkg-config libasound2-dev libssl-dev zlib1g-dev libjson-c-dev liburiparser-dev nasm
WORKDIR /work
ENV LAB_ROOT=/opt/zrc
COPY lab/freerdp.lock lab/freerdp.lock
COPY lab/rdp/adapter.c lab/rdp/adapter.c
COPY scripts/native.sh scripts/native.sh
RUN bash scripts/native.sh
COPY Cargo.toml Cargo.lock ./
COPY app/ app/
COPY lab/ lab/
RUN cargo build --locked --profile lab -p zrc-lab -j 6 && cargo test --locked --profile lab -p zrc-lab
CMD ["bash","lab/check.sh"]
