FROM rust:1.100-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends \
    libasound2-dev libpulse-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
WORKDIR /mixora
COPY . .
# The image has this compiler; the toolchain file would download it again with extra tools.
RUN RUSTUP_TOOLCHAIN=$(rustup default | cut -d' ' -f1) \
    cargo build --release --locked -p mixora-control --features gstreamer --bin mixora-server

FROM debian:trixie-slim
# libxext6 and libegl1 are for NVIDIA's Vulkan driver, which comes from the host.
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates glib-networking libasound2t64 libpulse0 libegl1 libvulkan1 libxext6 mesa-vulkan-drivers \
    gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad \
    gstreamer1.0-plugins-ugly gstreamer1.0-libav \
  && rm -rf /var/lib/apt/lists/*
COPY --from=build /mixora/target/release/mixora-server /usr/local/bin/
COPY LICENSE-APACHE LICENSE-MIT THIRD_PARTY_NOTICES.md /usr/share/doc/mixora/
ENV XDG_CACHE_HOME=/tmp NVIDIA_DRIVER_CAPABILITIES=all
RUN install -d -o 1000 -g 1000 /show
USER 1000:1000
WORKDIR /show
EXPOSE 8088
ENTRYPOINT ["mixora-server"]
CMD ["--show", "show.json", "--listen", "0.0.0.0:8088"]
