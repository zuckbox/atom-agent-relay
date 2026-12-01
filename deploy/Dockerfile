# syntax=docker/dockerfile:1.7
# Relay 서버 이미지(서버 모드) — 저장소 뿌리에서: docker build -f deploy/Dockerfile -t relay-kit:local .
# 담는 것: atom-relay 실행 파일(릴리스) + relay-backup 스크립트 + git·ssh(백업이 별도 비공개 저장소에 push). 비밀은 넣지 않는다.
FROM rust:1-bookworm AS rust
WORKDIR /src
ENV CARGO_INCREMENTAL=0 CARGO_TERM_COLOR=never
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release --locked -p atom-relay \
 && install -D -m 0755 target/release/atom-relay /out/atom-relay

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ca-certificates git openssh-client \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 relay \
 && useradd --system --uid 10001 --gid relay --home-dir /var/lib/relay --no-create-home --shell /usr/sbin/nologin relay \
 && install -d -o 10001 -g 10001 -m 0700 /data/relay \
 && install -d -o 10001 -g 10001 -m 0755 /data/relay-view \
 && install -d -m 0755 /opt/relay/bin
COPY --from=rust /out/atom-relay /opt/relay/bin/atom-relay
COPY --chmod=0755 tools/relay/relay-backup /opt/relay/bin/relay-backup
COPY --chmod=0755 tools/relay/relay-bridge /opt/relay/bin/relay-bridge
USER 10001:10001
ENTRYPOINT ["/opt/relay/bin/atom-relay"]
