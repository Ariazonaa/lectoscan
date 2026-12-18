# Onyxscan as a service in a container: waits for the Scan button on the ScanSnap iX1600 and saves
# every scan with the profile chosen on its panel. See "Headless" in the guide (site/guide.html).
#
# Build from the repository's root folder (BuildKit, the default of current Docker):
#   docker build -f packaging/docker/Dockerfile -t onyxscan-service .
# For a Raspberry Pi on another machine: add --platform linux/arm64 (needs QEMU, takes a while).
#
# Run with the host's network: the scanner is found by a UDP broadcast, and it is told this
# machine's address, which inside a bridge network would be the container's own:
#   docker run -d --name onyxscan --network host --restart unless-stopped --stop-timeout 120 \
#     -v /srv/onyxscan:/config -v /srv/scans:/scans onyxscan-service
# The host's network also lets phones, Macs and Linux find the scanner as AirScan (eSCL): TCP 8080
# (or a free port, see the log) and multicast DNS. -e ONYXSCAN_ESCL=off switches that off.
# Home Assistant: -e ONYXSCAN_MQTT=mqtt://192.0.2.10:1883 (see "Scripts and Home Assistant" in the
# guide); scripts on the host: -e ONYXSCAN_API=on, then
#   docker exec onyxscan onyxscan-service scan --profile Documents

# ---- build ---------------------------------------------------------------------------------
FROM debian:bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential ca-certificates curl pkg-config \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
WORKDIR /src
# the toolchain named in rust-toolchain.toml, in a layer of its own
COPY rust-toolchain.toml ./
RUN rustup toolchain install
COPY . .
# "fake" builds the test scanner in (ONYXSCAN_FAKE=1), for the smoke test only
ARG FEATURES=""
RUN --mount=type=cache,target=/opt/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p onyxscan-service ${FEATURES:+--features "$FEATURES"} \
    && install -D target/release/onyxscan-service /out/onyxscan-service

# ---- run -----------------------------------------------------------------------------------
FROM debian:bookworm-slim
# Tesseract turns pages upright and gives PDFs their text layer (German and English); the
# certificates are for Paperless-ngx over HTTPS
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates tesseract-ocr tesseract-ocr-deu tesseract-ocr-eng \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --user-group --home-dir /config --shell /usr/sbin/nologin onyxscan \
    && install -d -o onyxscan -g onyxscan -m 700 /config \
    && install -d -o onyxscan -g onyxscan -m 755 /scans
COPY --from=build /out/onyxscan-service /usr/local/bin/onyxscan-service
# settings.json, identity.json, secrets.json (mode 600) and the log; the scans
VOLUME ["/config", "/scans"]
ENV ONYXSCAN_CONFIG=/config
USER onyxscan
ENTRYPOINT ["onyxscan-service"]
CMD ["run"]
