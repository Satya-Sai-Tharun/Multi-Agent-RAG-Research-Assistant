# The `rag` program (server, worker and migrations) and the web app it serves.
FROM rust:1-bookworm AS build
WORKDIR /src
ARG TRUNK=0.22.3
RUN rustup target add wasm32-unknown-unknown \
    && curl -fsSL "https://github.com/trunk-rs/trunk/releases/download/v$TRUNK/trunk-$(uname -m)-unknown-linux-gnu.tar.gz" \
    | tar -xz -C /usr/local/bin
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked -p server && cp target/release/rag /rag \
    && cd crates/web && trunk build --release --locked --dist /web && mkdir /data

# No shell or package manager; runs as user 65532.
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /rag /rag
COPY --from=build /web /web
COPY --from=build --chown=nonroot:nonroot /data /data
ENV RAG_DATA_DIR=/data RAG_WEB_DIR=/web RAG_LISTEN=0.0.0.0:8080
# rag shuts down cleanly on SIGINT. As process 1 it would ignore Docker's default SIGTERM.
STOPSIGNAL SIGINT
ENTRYPOINT ["/rag"]
