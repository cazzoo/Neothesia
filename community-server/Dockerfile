# Build from the repository root (the server uses the course-model, community-proto and
# midi-file crates of this workspace):
#   docker build -f community-server/Dockerfile -t community-server .
FROM rust:slim AS build
WORKDIR /src
# The whole workspace is copied: cargo needs every member's manifest to resolve it.
COPY . .
RUN cargo build --release -p community-server

FROM debian:stable-slim
RUN useradd --system --create-home --home-dir /data community \
    && mkdir -p /data && chown community /data
COPY --from=build /src/target/release/community-server /usr/local/bin/community-server
USER community
ENV COMMUNITY_BIND=0.0.0.0:8080 COMMUNITY_DATA_DIR=/data
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["community-server"]
CMD ["serve"]
