FROM rust:1.100-bookworm AS build
WORKDIR /app
COPY api/Cargo.toml api/Cargo.lock ./
RUN mkdir src && printf 'fn main() {}\n' > src/main.rs && cargo fetch --locked
COPY api/src ./src
RUN CARGO_BUILD_JOBS=2 cargo build --release --locked

FROM gcr.io/distroless/cc-debian12:nonroot AS runtime
WORKDIR /app
COPY --from=build /app/target/release/commerce-api /app/commerce-api
COPY data/products.json /seed/products.json
LABEL com.azure.containerizationassist.createdby="containerization-assist"
ENV SEED_PATH=/seed/products.json
# DOMAIN, DATABASE_PATH, CATALOG_URL and ORDERS_URL are supplied by the deployment.
# SECRET: ADMIN_TOKEN is injected from a Kubernetes Secret at runtime.
# HEALTHCHECK: skipped - distroless has no shell; Kubernetes probes check /healthz.
USER nonroot
EXPOSE 8080
ENTRYPOINT ["/app/commerce-api"]
