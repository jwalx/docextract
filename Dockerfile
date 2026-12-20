# syntax=docker/dockerfile:1.7
# DocExtract API image: one static-ish Rust binary plus PDFium and ONNX Runtime.
# Models are not baked in; mount them at /models (see scripts/pull_models.sh).

ARG RUST_VERSION=1.97
ARG ORT_VERSION=1.31.1
ARG PYPDFIUM2_VERSION=5.15.2

FROM rust:${RUST_VERSION}-bookworm AS build
WORKDIR /src
# Cache dependencies: build with only manifests first.
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY bin bin
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p docextract && cp target/release/docextract /docextract

# Native libraries come from their official PyPI wheels (Apache-2.0 / BSD).
FROM python:3.12-slim AS libs
ARG ORT_VERSION
ARG PYPDFIUM2_VERSION
RUN pip download --no-deps --dest /w "onnxruntime==${ORT_VERSION}" "pypdfium2==${PYPDFIUM2_VERSION}" \
 && mkdir -p /out && cd /w && for f in *.whl; do python -m zipfile -e "$f" x; done \
 && cp x/onnxruntime/capi/libonnxruntime.so* /out/ \
 && cp x/pypdfium2_raw/libpdfium.so /out/

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home /app docextract
WORKDIR /app
COPY --from=build /docextract /usr/local/bin/docextract
COPY --from=libs /out/ /usr/local/lib/docextract/
COPY catalog catalog
COPY schemas schemas
COPY workflows workflows
ENV ORT_DYLIB_PATH=/usr/local/lib/docextract/libonnxruntime.so \
    DX_PDFIUM_PATH=/usr/local/lib/docextract/libpdfium.so \
    DX_OCR_MODEL_DIR=/models/ocr \
    DX_LAYOUT_MODEL=/models/layout/pp-doclayoutv4.onnx \
    DX_CATALOG=/app/catalog/types.yaml \
    DX_WORKFLOWS_DIR=/app/workflows \
    DX_DATABASE_URL=sqlite:///data/docextract.db?mode=rwc \
    DX_LOG=info
RUN mkdir -p /data && chown docextract /data
USER docextract
EXPOSE 8000
HEALTHCHECK --interval=30s --timeout=5s CMD ["docextract", "--help"]
ENTRYPOINT ["tini", "--", "docextract", "--json-logs"]
CMD ["serve"]
