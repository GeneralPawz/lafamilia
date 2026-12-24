# syntax=docker/dockerfile:1

# The La Familia server as a container image. Build it from the root of the
# repository:
#
#   docker build --file deploy/Dockerfile --tag lafamilia-server .

FROM rust:1.99.1-slim-trixie AS build
WORKDIR /src
COPY . .
# The cache holds what an earlier build made, perhaps of a newer version.
# Cargo goes by the files' dates, so our own sources count as new each time;
# the dependencies stay built.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    find crates i18n -type f -exec touch {} + \
    && cargo build --release --locked -p lafamilia-server \
    && cp target/release/lafamilia-server /usr/local/bin/lafamilia-server

FROM debian:trixie-slim
RUN useradd --system --uid 10001 --user-group --home-dir /data --shell /usr/sbin/nologin lafamilia \
    && install --directory --owner lafamilia --group lafamilia --mode 0700 /data /data/blobs
COPY --from=build /usr/local/bin/lafamilia-server /usr/local/bin/lafamilia-server
USER lafamilia
# Everything the server keeps (database, keys, photos) is in /data.
ENV LAFAMILIA_DATA_DIR=/data \
    LAFAMILIA_LISTEN=0.0.0.0:8787
VOLUME /data
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --start-interval=1s \
    CMD ["lafamilia-server", "healthcheck"]
ENTRYPOINT ["lafamilia-server"]
CMD ["serve"]
