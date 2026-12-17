// SPDX-License-Identifier: Apache-2.0

use crate::exporters::otlp::errors::ExporterError;
use crate::telemetry::{Counter, RotelCounter};
use bytes::{BufMut, Bytes, BytesMut};
use flate2::Compression as GZCompression;
use flate2::write::{GzDecoder, GzEncoder};
use opentelemetry::KeyValue;
use std::io::Write;
use tonic::Status;

// one byte for the compression flag plus four bytes for the length
const GRPC_HEADER_SIZE: usize = 5;

// cap our response buffer allocation
const GRPC_MAX_RESPONSE_SIZE: u32 = 1024 * 1024;

/// Decode a gRPC response
pub fn grpc_decode_body<T: prost::Message + Default>(
    body: Bytes,
    failed: RotelCounter<u64>,
    count: u64,
) -> Result<T, ExporterError> {
    if body.len() < GRPC_HEADER_SIZE {
        failed.add(count, &[KeyValue::new("error", "grpc.header.size")]);
        return Err(ExporterError::Generic(format!(
            "invalid response size: {}",
            body.len()
        )));
    }

    let is_gz = body[0];
    let len = u32::from_be_bytes([body[1], body[2], body[3], body[4]]);
    if len == 0 {
        return Ok(T::default());
    }
    if len > GRPC_MAX_RESPONSE_SIZE {
        failed.add(count, &[KeyValue::new("error", "grpc.body.size")]);
        return Err(ExporterError::Grpc(Status::failed_precondition(
            "message too large",
        )));
    }

    let body = body.slice(5..);

    if is_gz == 0 {
        match T::decode(body) {
            Ok(r) => Ok(r),
            Err(e) => {
                failed.add(count, &[KeyValue::new("error", "grpc.decode")]);
                Err(ExporterError::Generic(format!(
                    "failed to decode response: {}",
                    e
                )))
            }
        }
    } else {
        let buf_out = Vec::new();
        let mut dec = GzDecoder::new(buf_out);
        if let Err(e) = dec.write_all(body.as_ref()) {
            failed.add(count, &[KeyValue::new("error", "grpc.decode.gzip")]);
            return Err(ExporterError::Generic(format!(
                "failed to gzip decode response: {}",
                e
            )));
        }

        match dec.finish() {
            Ok(buf) => match T::decode(Bytes::from(buf)) {
                Ok(r) => Ok(r),
                Err(e) => {
                    failed.add(count, &[KeyValue::new("error", "grpc.decode")]);
                    Err(ExporterError::Generic(format!(
                        "failed to decode response: {}",
                        e
                    )))
                }
            },

            Err(e) => {
                failed.add(count, &[KeyValue::new("error", "grpc.decode.gzip")]);
                Err(ExporterError::Generic(format!(
                    "failed to finish gzip decode of response: {}",
                    e
                )))
            }
        }
    }
}

// taken from <https://github.com/hyperium/tonic/blob/5aa8ae1fec27377cd4c2a41d309945d7e38087d0/examples/src/grpc-web/client.rs#L45-L75>
pub fn grpc_encode_body<T>(msg: T, compress: bool) -> Result<Bytes, Box<dyn std::error::Error>>
where
    T: prost::Message,
{
    let mut buf = BytesMut::with_capacity(1024);

    // first skip past the header
    // cannot write it yet since we don't know the size of the
    // encoded message
    buf.reserve(GRPC_HEADER_SIZE);
    unsafe {
        buf.advance_mut(GRPC_HEADER_SIZE);
    }

    if compress {
        let mut uncompressed = BytesMut::with_capacity(1024);

        msg.encode(&mut uncompressed)
            .map_err(|e| format!("failed to encode message: {}", e))?;

        // gzip straight into the output buffer, avoiding an intermediate copy
        let mut gz = GzEncoder::new((&mut buf).writer(), GZCompression::default());
        gz.write_all(&uncompressed[..])
            .map_err(|e| format!("unable to gzip encode buffer: {}", e))?;
        gz.finish()
            .map_err(|e| format!("unable to finish gzip encode buffer: {}", e))?;
    } else {
        // write the message
        msg.encode(&mut buf)
            .map_err(|e| format!("failed to encode message: {}", e))?;
    }

    // now we know the size of encoded message and can write the
    // header
    let len = buf.len() - GRPC_HEADER_SIZE;
    {
        let mut buf = &mut buf[..GRPC_HEADER_SIZE];

        // compression flag, 0 means "no compression"
        buf.put_u8(compress as u8);

        buf.put_u32(len as u32);
    }

    Ok(buf.split_to(len + GRPC_HEADER_SIZE).freeze())
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentelemetry_proto::tonic::collector::trace::v1::ExportTraceServiceRequest;
    use prost::Message;
    use utilities::otlp::FakeOTLP;

    fn fake_request() -> ExportTraceServiceRequest {
        FakeOTLP::trace_service_request_with_spans(1, 2)
    }

    fn header_of(body: &Bytes) -> (u8, u32) {
        (
            body[0],
            u32::from_be_bytes([body[1], body[2], body[3], body[4]]),
        )
    }

    #[test]
    fn test_encode_uncompressed_round_trip() {
        let msg = fake_request();
        let body = grpc_encode_body(msg.clone(), false).expect("encode uncompressed");

        // header: no compression flag, length covers the payload only
        let (flag, len) = header_of(&body);
        assert_eq!(flag, 0);
        assert_eq!(len as usize, body.len() - GRPC_HEADER_SIZE);

        let decoded =
            grpc_decode_body::<ExportTraceServiceRequest>(body, RotelCounter::NoOpCounter, 1)
                .expect("decode uncompressed");
        assert_eq!(decoded, msg);
    }

    #[test]
    fn test_encode_compressed_round_trip() {
        let msg = fake_request();
        let body = grpc_encode_body(msg.clone(), true).expect("encode compressed");

        let (flag, len) = header_of(&body);
        assert_eq!(flag, 1);
        assert_eq!(len as usize, body.len() - GRPC_HEADER_SIZE);

        let decoded =
            grpc_decode_body::<ExportTraceServiceRequest>(body, RotelCounter::NoOpCounter, 1)
                .expect("decode compressed");
        assert_eq!(decoded, msg);
    }

    #[test]
    fn test_compressed_payload_is_gzip() {
        let msg = fake_request();
        let body = grpc_encode_body(msg.clone(), true).expect("encode compressed");

        // the payload after the header must be a real gzip stream
        let payload = body.slice(GRPC_HEADER_SIZE..);
        let mut gz = GzDecoder::new(Vec::new());
        gz.write_all(payload.as_ref()).expect("gzip decode");
        let uncompressed = gz.finish().expect("gzip finish");

        let decoded =
            ExportTraceServiceRequest::decode(Bytes::from(uncompressed)).expect("prost decode");
        assert_eq!(decoded, msg);
    }

    #[test]
    fn test_encode_default_message_zero_length_header() {
        let msg = ExportTraceServiceRequest::default();
        let body = grpc_encode_body(msg.clone(), false).expect("encode default");

        let (flag, len) = header_of(&body);
        assert_eq!(flag, 0);
        assert_eq!(len, 0);

        let decoded =
            grpc_decode_body::<ExportTraceServiceRequest>(body, RotelCounter::NoOpCounter, 1)
                .expect("decode default");
        assert_eq!(decoded, msg);
    }

    #[test]
    fn test_decode_short_body_is_error() {
        // three bytes cannot carry the five-byte gRPC header
        let body = Bytes::from_static(&[0, 1, 2]);
        let result =
            grpc_decode_body::<ExportTraceServiceRequest>(body, RotelCounter::NoOpCounter, 1);
        assert!(result.is_err(), "short body must be rejected");
    }

    #[test]
    fn test_decode_oversized_body_is_error() {
        // header claims a message larger than the response size cap
        let mut payload = vec![0u8];
        payload.extend_from_slice(&(GRPC_MAX_RESPONSE_SIZE + 1).to_be_bytes());
        let result = grpc_decode_body::<ExportTraceServiceRequest>(
            Bytes::from(payload),
            RotelCounter::NoOpCounter,
            1,
        );
        assert!(result.is_err(), "oversized body must be rejected");
    }
}
