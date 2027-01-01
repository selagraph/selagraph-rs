# The official Selagraph image: the command line and the WebAssembly builds
# (selagraph/selagraph-rs#154).
#
#   docker build -t selagraph .
#   docker run --rm selagraph --version
#   docker run --rm -v "$PWD:/work" -w /work selagraph check document.sel
#
# The image carries:
#   /usr/local/bin/selagraph                 the native command line (static
#                                            Botan 3 and librnp through enprot)
#   /usr/share/selagraph/selagraph.wasm      the browser/edge C ABI wasm
#   /usr/share/selagraph/selagraph-cli.wasm  the WASI build of the command line
#
# Built by .github/workflows/docker.yml and published as
# ghcr.io/selagraph/selagraph.

# syntax=docker/dockerfile:1

FROM rust:1.89-bookworm AS native

RUN apt-get update \
  && apt-get install -y --no-install-recommends \
    build-essential cmake pkg-config python3 git ca-certificates \
  && rm -rf /var/lib/apt/lists/*

WORKDIR /src
COPY . .
RUN bash scripts/ci/prepare-botan-src.sh \
  && bash scripts/ci/install-botan.sh \
  && . target/ci-env.sh \
  && cargo build --release -p selagraph-cli --bin selagraph

FROM rust:1.89-bookworm AS wasm

RUN rustup target add wasm32-unknown-unknown wasm32-wasip1

WORKDIR /src
COPY . .
RUN cargo build -p selagraph-ffi --target wasm32-unknown-unknown --release \
  && cargo build -p selagraph-cli --target wasm32-wasip1 --release

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates libstdc++6 \
  && rm -rf /var/lib/apt/lists/*

COPY --from=native /src/target/release/selagraph /usr/local/bin/selagraph
COPY --from=wasm /src/target/wasm32-unknown-unknown/release/selagraph.wasm /usr/share/selagraph/selagraph.wasm
COPY --from=wasm /src/target/wasm32-wasip1/release/selagraph.wasm /usr/share/selagraph/selagraph-cli.wasm

LABEL org.opencontainers.image.title="selagraph" \
  org.opencontainers.image.description="The Selagraph reference implementation: command line and wasm builds" \
  org.opencontainers.image.source="https://github.com/selagraph/selagraph-rs" \
  org.opencontainers.image.licenses="MIT"

RUN selagraph --version
ENTRYPOINT ["selagraph"]
CMD ["--help"]
