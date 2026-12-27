# What scripts/package-linux.sh builds in. The window needs the C library of this system or a newer
# one, so this is the oldest Ubuntu that is still looked after: glibc 2.35.
FROM ubuntu:22.04
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl git pkg-config xz-utils \
      libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/opt/zig:$PATH
RUN set -eu; arch=$(uname -m); \
    case "$arch" in \
      x86_64) zig=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a \
              nfpm=a80d5f724ed70b192ffa8a2bde469c013cef559c8afa3441eb51dd9a918beb6b nfpm_arch=x86_64 ;; \
      aarch64) zig=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795 \
               nfpm=cfafa3bee852c45a52f2ebbfb063d715235f934d082dc64301a1b9957f3a4032 nfpm_arch=arm64 ;; \
      *) echo "no packages for $arch" >&2; exit 1 ;; \
    esac; \
    cd /tmp; \
    curl -fsSLo zig.tar.xz "https://ziglang.org/download/0.17.1/zig-$arch-linux-0.17.1.tar.xz"; \
    curl -fsSLo nfpm.tar.gz "https://github.com/goreleaser/nfpm/releases/download/v2.43.0/nfpm_2.43.0_Linux_$nfpm_arch.tar.gz"; \
    printf '%s  zig.tar.xz\n%s  nfpm.tar.gz\n' "$zig" "$nfpm" | sha256sum --check; \
    mkdir /opt/zig; tar -xJf zig.tar.xz -C /opt/zig --strip-components=1; \
    tar -xzf nfpm.tar.gz -C /usr/local/bin nfpm; \
    rm zig.tar.xz nfpm.tar.gz

COPY rust-toolchain.toml /opt/
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal --default-toolchain none \
    && cd /opt && rustup toolchain install \
    && rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl \
    && chmod -R a+rwX /opt/cargo /opt/rustup
