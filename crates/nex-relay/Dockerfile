# The relay of File > Collaborate, for a server or a hosting service
# (docs/COLLABORATION.md, "Running a relay"). From the root of the repository:
#
#   docker build -t nex-relay crates/nex-relay
#
# It is built on its own, outside the workspace, so it needs nothing else
# of the repository.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /relay
COPY Cargo.toml ./
COPY src ./src
RUN sed -i -E 's/^(version|edition|license)\.workspace = true$//' Cargo.toml \
  && sed -i '/^\[package\]$/a version = "0.0.0"\nedition = "2021"' Cargo.toml \
  && cargo build --release

FROM scratch
COPY --from=build /relay/target/release/nex-relay /nex-relay
USER 65534:65534
EXPOSE 47832
ENTRYPOINT ["/nex-relay"]
