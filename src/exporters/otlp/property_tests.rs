// SPDX-License-Identifier: Apache-2.0

//! Property tests for the OTLP codec framing: gRPC length-prefix round-trips
//! and framing accuracy, HTTP gzip round-trips, and no-panic decoding of
//! arbitrary (malformed) bytes.

use super::grpc_codec::{grpc_decode_body, grpc_encode_body};
use super::http_codec::{http_decode_body, http_encode_body};
use crate::telemetry::RotelCounter;
use bytes::{BufMut, Bytes, BytesMut};
use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
use proptest::prelude::*;
use utilities::otlp::FakeOTLP;

fn noop_counter() -> RotelCounter<u64> {
    RotelCounter::NoOpCounter
}

fn trace_request(spans: u32) -> ExportTraceServiceRequest {
    FakeOTLP::trace_service_request_with_spans(1, spans as usize)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// gRPC framing round-trip: the flag byte carries the compression bit,
    /// the length prefix is exactly the body length, and decode(encode(m))
    /// is m — compressed or not.
    #[test]
    fn grpc_round_trip_preserves_the_message(spans in 0u32..40, compress in any::<bool>()) {
        let msg = trace_request(spans);
        let wire = grpc_encode_body(msg.clone(), compress).unwrap();

        prop_assert_eq!(wire[0] as usize, compress as usize, "flag byte must carry the compression bit");
        let body_len = u32::from_be_bytes([wire[1], wire[2], wire[3], wire[4]]) as usize;
        prop_assert_eq!(body_len, wire.len() - 5, // header: flag byte + u32 length
            "length prefix must equal the exact body length");

        let decoded = grpc_decode_body::<ExportTraceServiceRequest>(wire, noop_counter(), 0).unwrap();
        prop_assert_eq!(decoded, msg);
    }

    /// A declared length of zero decodes to the default message, whatever
    /// trailing bytes follow.
    #[test]
    fn grpc_zero_length_body_decodes_to_default(trailing in proptest::collection::vec(any::<u8>(), 0..16)) {
        let mut body = BytesMut::new();
        body.put_u8(0);
        body.put_u32(0);
        body.put_slice(&trailing);
        let decoded =
            grpc_decode_body::<ExportTraceServiceRequest>(body.freeze(), noop_counter(), 0).unwrap();
        prop_assert_eq!(decoded, ExportTraceServiceRequest::default());
    }

    /// No input, however malformed, may panic (or hang) the gRPC decoder:
    /// every arbitrary byte string returns Ok or Err.
    #[test]
    fn grpc_decode_never_panics_on_arbitrary_bytes(
        header_flag in any::<u8>(),
        declared_len in any::<u32>(),
        payload in proptest::collection::vec(any::<u8>(), 0..64),
    ) {
        let mut body = BytesMut::new();
        body.put_u8(header_flag);
        body.put_slice(&declared_len.to_be_bytes());
        body.put_slice(&payload);
        let result =
            grpc_decode_body::<ExportTraceServiceRequest>(body.freeze(), noop_counter(), 0);
        if declared_len == 0 {
            prop_assert!(result.is_ok(), "a zero declared length must decode to the default message");
        }
    }

    /// Truncating a well-formed uncompressed body must error, not panic or
    /// return a partial message.
    #[test]
    fn grpc_truncated_wire_errors(spans in 1u32..8) {
        let wire = grpc_encode_body(trace_request(spans), false).unwrap();
        prop_assert!(wire.len() > 5); // header: flag byte + u32 length
        let truncated = wire.slice(..wire.len() - 1);
        prop_assert!(
            grpc_decode_body::<ExportTraceServiceRequest>(truncated, noop_counter(), 0).is_err(),
            "a truncated body must not decode"
        );
    }

    /// HTTP framing round-trip, gzipped or plain.
    #[test]
    fn http_round_trip_preserves_the_message(spans in 0u32..40, compress in any::<bool>()) {
        let msg = trace_request(spans);
        let wire = http_encode_body(msg.clone(), compress).unwrap();
        let decoded =
            http_decode_body::<ExportTraceServiceRequest>(wire, compress, noop_counter(), 0).unwrap();
        prop_assert_eq!(decoded, msg);
    }

    /// No input, however malformed, may panic (or hang) the HTTP decoder.
    #[test]
    fn http_decode_never_panics_on_arbitrary_bytes(
        compress in any::<bool>(),
        payload in proptest::collection::vec(any::<u8>(), 0..64),
    ) {
        let result =
            http_decode_body::<ExportTraceServiceRequest>(Bytes::from(payload), compress, noop_counter(), 0);
        let _ = result;
    }
}

