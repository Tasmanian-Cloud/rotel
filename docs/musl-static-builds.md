# Static musl builds

rotel can be built as a fully static `x86_64-unknown-linux-musl` binary that
runs on any x86_64 Linux regardless of its glibc version (or the absence of
a libc at all). This document records the exact verified recipe and the
feature compatibility matrix.

## Why not default features on musl

The default feature set (`rdkafka`, `aws_iam`, `file_receiver`,
`rust_processor`) does not transfer to a fully static musl build:

| Feature | Static musl | Reason |
|---|---|---|
| `aws_iam` | yes | pure Rust (aws-sdk + rustls), no C beyond aws-lc |
| `file_receiver` | yes | pure Rust (notify/glob) |
| `mimalloc` | yes | mimalloc builds as a static library against musl |
| `rust_processor` | no | loads processors as dynamic `.so` files at runtime via `abi_stable`; incompatible with a fully static binary (`crt-static`) |
| `pyo3` | no | requires a dynamically linkable CPython and cannot run in a static binary |
| `rdkafka` | no | librdkafka (cmake-build) + openssl-vendored + zstd C stack is not part of the verified static build; the default `cmake-build`/`ssl-vendored` features would need a full C toolchain audit on musl |
| `kafka`/`clickhouse`/`awsxray`/`awsemf` exporters | follow `rdkafka`/aws features | see above |
| `fluent_receiver` | untested | not part of the verified set (msgpack is pure Rust, likely works) |

## Exact build recipe

Debian/Ubuntu build host (or GitHub runner `ubuntu-22.04`):

```sh
sudo apt-get install -y musl-tools protobuf-compiler
rustup target add x86_64-unknown-linux-musl
cargo build --locked --release --target x86_64-unknown-linux-musl \
  --no-default-features --features aws_iam,file_receiver,mimalloc
```

No linker tricks are needed: Debian's `musl-tools` provides `musl-gcc`, the
`x86_64-unknown-linux-musl` target defaults to `crt-static`, and all C
dependencies in this feature set (aws-lc, mimalloc, zlib-ng) build as
static libraries. In particular, the historically suggested
`ln -s .../gnu-g++ .../musl-g++` workaround is not used and not needed.

Verify the result:

```sh
file target/x86_64-unknown-linux-musl/release/rotel
ldd target/x86_64-unknown-linux-musl/release/rotel
# expect: "not a dynamic executable"
```

## CI/release wiring

- `.github/workflows/ci.yml` runs a `build-musl` job: builds with the exact
  flags above and fails if `ldd` reports any dynamic dependency.
- `.github/workflows/release.yml` adds an `x86_64-unknown-linux-musl`
  matrix entry with the same feature set, installs `musl-tools`, and
  verifies static linking before uploading `rotel_<tag>_x86_64-unknown-linux-musl.tar.gz`.

## aarch64-unknown-linux-musl

Not wired into CI/release: Debian does not ship an aarch64 musl
cross-toolchain package, and this repository does not download unofficial
third-party toolchains (musl.cc etc.) in CI. Adding it requires bringing a
trusted `aarch64-linux-musl-cross` toolchain into the build image first.

## Allocator

The `mimalloc` feature (`--features mimalloc`) swaps the global allocator
for `mimalloc` via `#[global_allocator]` in `src/lib.rs`. It is an opt-in
build-time flag; default builds keep the system allocator. It is included
in the static musl build because a bundled allocator is the only way to
guarantee no allocator symbols leak in from the host.
