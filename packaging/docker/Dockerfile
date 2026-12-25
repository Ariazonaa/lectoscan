# Lectoscan as a service in a container: waits for the Scan button on the ScanSnap and saves
# every scan with the profile chosen on its panel. See "Headless" in the guide (site/guide.html).
#
# Ready-made image (amd64 and arm64): ghcr.io/ariazonaa/lectoscan-service, see the guide.
#
# Build from the repository's root folder (BuildKit, the default of current Docker):
#   docker build -f packaging/docker/Dockerfile -t lectoscan-service .
# For a Raspberry Pi on another machine: add --platform linux/arm64 (needs QEMU, takes a while).
#
# Run with the host's network: the scanner is found by a UDP broadcast, and it is told this
# machine's address, which inside a bridge network would be the container's own:
#   docker run -d --name lectoscan --network host --restart unless-stopped --stop-timeout 120 \
#     -e TZ=Europe/Berlin -v /srv/lectoscan:/config -v /srv/scans:/scans lectoscan-service
# (TZ: your time zone, for the dates in file names; UTC without it)
# A scanner on USB instead of Wi-Fi (no pairing; see docs/usb.md for the udev rule on the host):
#   add -v /dev/bus/usb:/dev/bus/usb --device-cgroup-rule 'c 189:* rmw'
# Then open http://<this machine>:8766 in a browser: it pairs the scanner, scans and changes the
# profiles. The code it asks for first is in `docker logs lectoscan`.
# The host's network also lets phones, Macs and Linux find the scanner as AirScan (eSCL): TCP 8080
# (or a free port, see the log) and multicast DNS. -e LECTOSCAN_ESCL=off switches that off.
# Home Assistant: -e LECTOSCAN_MQTT=mqtt://192.0.2.10:1883 (see "Scripts and Home Assistant" in the
# guide); scripts on the host: -e LECTOSCAN_API=on, then
#   docker exec lectoscan lectoscan-service scan --profile Documents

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
# "fake" builds the test scanner in (LECTOSCAN_FAKE=1), for the smoke test only
ARG FEATURES=""
RUN --mount=type=cache,target=/opt/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p lectoscan-service ${FEATURES:+--features "$FEATURES"} \
    && install -D target/release/lectoscan-service /out/lectoscan-service

# ---- run -----------------------------------------------------------------------------------
FROM debian:bookworm-slim
# Tesseract turns pages upright and gives PDFs their text layer (German and English); the
# certificates are for Paperless-ngx over HTTPS
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates tesseract-ocr tesseract-ocr-deu tesseract-ocr-eng \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --user-group --home-dir /config --shell /usr/sbin/nologin lectoscan \
    && install -d -o lectoscan -g lectoscan -m 700 /config \
    && install -d -o lectoscan -g lectoscan -m 755 /scans \
    && install -d -m 755 /usr/share/lectoscan /usr/share/lectoscan/paddle
# The PaddleOCR models (PP-OCRv5, Apache-2.0, as ONNX files from RapidOCR): they read
# the text if there are 2 GB of memory; -e LECTOSCAN_OCR=tesseract or paddle decides it by hand
ADD --chmod=644 --checksum=sha256:4d97c44a20d30a81aad087d6a396b08f786c4635742afc391f6621f5c6ae78ae \
    https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/det/ch_PP-OCRv5_det_mobile.onnx /usr/share/lectoscan/paddle/det.onnx
ADD --chmod=644 --checksum=sha256:b20bd37c168a570f583afbc8cd7925603890efbcdc000a59e22c269d160b5f5a \
    https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/latin_PP-OCRv5_rec_mobile.onnx /usr/share/lectoscan/paddle/rec.onnx
COPY --from=build /out/lectoscan-service /usr/local/bin/lectoscan-service
# settings.json, identity.json, secrets.json (mode 600) and the log; the scans
VOLUME ["/config", "/scans"]
# the web interface on port 8766 (its password is chosen with a code from the log); profiles made
# there save below /scans. -e LECTOSCAN_WEB=off switches it off
ENV LECTOSCAN_CONFIG=/config LECTOSCAN_WEB=on LECTOSCAN_SCANS=/scans
USER lectoscan
ENTRYPOINT ["lectoscan-service"]
CMD ["run"]
