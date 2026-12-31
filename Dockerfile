# The egress image: built from this repository, distroless, non-root.
#
# The build stage compiles a static binary for the platform being built; the image
# holds that binary and nothing else, with no shell and no package manager. Its
# health check is the binary asking itself, since the image has no HTTP client to
# ask with. Run as `line` or `far`, the container is given that one's own health check.
# Run as `join`, it keeps its key in `/key`, which a volume is mounted over.

FROM rust:1.100.1-alpine3.22@sha256:419cec9d3164c20ff947f01dc63ac3f0c826d8dadb04946099353b05526ebfb5 AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked && cp target/release/egress /egress && mkdir /key

FROM gcr.io/distroless/static-debian12:nonroot@sha256:afa5c872c891853ca7fcf1f12c3edb23f7eeef36189728842dd51042ff57f7ab
COPY --from=build /egress /egress
COPY --from=build --chown=nonroot:nonroot /key /key
USER nonroot:nonroot
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 CMD ["/egress", "health"]
ENTRYPOINT ["/egress"]
