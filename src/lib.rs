// SPDX-License-Identifier: Apache-2.0

// Opt into the mimalloc global allocator when the `mimalloc` feature is
// enabled at build time (typically for static musl releases). The default
// build keeps the system allocator.
#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod aws_api;
pub mod bounded_channel;
pub mod crypto;
pub mod exporters;
pub mod init;
pub mod listener;
pub mod otlp;
pub(crate) mod pure;
pub mod receivers;
pub mod semconv;
pub mod telemetry;
pub mod topology;
