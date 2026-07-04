# Runtime image: a minimal Debian with just the teleswap binary.
#
#   docker build -t teleswap-cli .
#   docker run --rm teleswap-cli --version
#   docker run --rm teleswap-cli quote wrap --amount 0.001 --to polygon -o json

FROM rust:1.96-slim-bookworm AS builder
WORKDIR /build

# Layer-cache dependencies: compile with stub sources first.
COPY Cargo.toml Cargo.lock build.rs ./
COPY assets ./assets
COPY agents ./agents
RUN mkdir -p src tests/integration \
    && echo 'fn main() {}' > src/main.rs \
    && echo '' > src/lib.rs \
    && echo '' > tests/cli.rs \
    && cargo build --release 2>/dev/null || true

COPY src ./src
COPY tests ./tests
RUN touch src/main.rs src/lib.rs && cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 10001 teleswap
COPY --from=builder /build/target/release/teleswap /usr/local/bin/teleswap
USER teleswap
ENTRYPOINT ["teleswap"]
CMD ["--help"]
