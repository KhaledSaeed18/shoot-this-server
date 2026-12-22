# The live range in a container. See docs/HOSTING.md.
FROM rust:1-slim-trixie AS build
WORKDIR /build
COPY . .
RUN cargo build --release --locked -p sts-live

FROM debian:trixie-slim
COPY --from=build /build/target/release/sts-live /usr/local/bin/sts-live
USER nobody
EXPOSE 7070
ENTRYPOINT ["sts-live", "--listen", "0.0.0.0:7070"]
