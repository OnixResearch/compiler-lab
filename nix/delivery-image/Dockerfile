FROM docker.io/library/node:22.23.5-bookworm-slim@sha256:d20a7b8b4184bf74fe77499b5460a3d69e582bc733d50287e40c3fe791764851 AS node
FROM docker.io/library/gcc:14.3.0-bookworm@sha256:a689e29bc3adf4663ef9a141d23081252764d1319c63f591a027bd6fd676f4c1

ARG REVISION
ARG VERSION
LABEL org.opencontainers.image.revision=$REVISION \
      org.opencontainers.image.version=$VERSION \
      org.opencontainers.image.licenses="MIT OR Apache-2.0"

COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/LICENSE /usr/local/share/licenses/node/LICENSE
COPY LICENSE-MIT LICENSE-APACHE /usr/local/share/licenses/compiler-lab/

COPY compiler-lab /usr/local/bin/compiler-lab
COPY --chmod=0555 check-tools.sh /opt/compiler-lab/check-tools.sh
COPY pins.json native-delivery.json /opt/compiler-lab/

ENV HOME=/tmp LC_ALL=C
WORKDIR /tmp
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/compiler-lab"]
