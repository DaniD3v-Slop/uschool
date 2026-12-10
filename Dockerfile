# syntax=docker/dockerfile:1
FROM docker.io/library/node:24-trixie-slim AS web
WORKDIR /web
COPY frontend/web/package.json frontend/web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --ignore-scripts --no-audit --no-fund
COPY frontend/web/ ./
RUN npm run build

FROM docker.io/lukemathwalker/cargo-chef:latest-rust-1-trixie AS chef
WORKDIR /src

# The dependencies alone, so their layer outlives every change to the code.
FROM chef AS plan
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY src src
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS server
COPY --from=plan /src/recipe.json .
RUN --mount=type=cache,target=/usr/local/cargo/registry cargo chef cook --release --locked -p uschool --recipe-path recipe.json
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migrations migrations
COPY src src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo build --release --locked -p uschool && cp target/release/uschool / && mkdir /data

# Only glibc and libgcc at run time: rustls needs nothing else (AI-written).
FROM gcr.io/distroless/cc-debian13
COPY --from=server /uschool /
COPY --from=web /web/dist /app/web
# The Python image's uid, so an existing data volume stays writable.
COPY --from=server --chown=1000:1000 /data /data
# Two malloc arenas instead of eight per core: far less memory held by idle Tokio threads.
ENV MALLOC_ARENA_MAX=2
USER 1000:1000
EXPOSE 8000
ENTRYPOINT ["/uschool"]
