# What the server binaries need around them: the last stage of
# apps/core/Dockerfile without the binaries, which are mounted. Nothing is
# compiled here.
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
