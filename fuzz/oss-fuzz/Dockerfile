FROM gcr.io/oss-fuzz-base/base-builder-rust

RUN git clone https://github.com/brittonr/compiler-lab.git "$SRC/compiler-lab"
RUN rustup toolchain install nightly-2026-11-14 --profile minimal --component rust-src

WORKDIR $SRC/compiler-lab
COPY build.sh $SRC/build.sh
RUN chmod +x "$SRC/build.sh"
