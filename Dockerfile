# 정적으로 묶은 실행 파일 하나와 빈 /data만 든 이미지. 셸도 라이브러리도 없다.
FROM rust:1.100-alpine AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY web/ web/
RUN cargo build --release --locked -p homework-server && install -d -m 700 /out/data

FROM scratch
COPY --from=build /src/target/release/homework-server /homework-server
# 이름 붙인 볼륨은 처음 만들 때 이 폴더의 주인과 권한을 물려받는다.
COPY --from=build --chown=1654:1654 /out/ /
ENV HW_DATA_DIR=/data HW_CLIENT_DIR=/client HW_LISTEN=0.0.0.0:8080
USER 1654:1654
EXPOSE 8080
ENTRYPOINT ["/homework-server"]
