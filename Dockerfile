# The `rag` program: server, worker and migrations.
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked -p server && cp target/release/rag /rag && mkdir /data

# No shell or package manager; runs as user 65532.
FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /rag /rag
COPY --from=build --chown=nonroot:nonroot /data /data
ENV RAG_DATA_DIR=/data RAG_LISTEN=0.0.0.0:8080
# rag shuts down cleanly on SIGINT. As process 1 it would ignore Docker's default SIGTERM.
STOPSIGNAL SIGINT
ENTRYPOINT ["/rag"]
