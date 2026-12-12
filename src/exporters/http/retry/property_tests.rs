// SPDX-License-Identifier: Apache-2.0

//! Property tests for the exporter retry policy: HTTP status
//! classification, backoff doubling and cap, the max-elapsed cutoff, and the
//! bounds of the jitter arithmetic (`pure::backoff::jittered_delay_ms`) that
//! production itself calls.
//!
//! This module is a child of `retry` so it can drive the private policy
//! state the way the in-tree unit tests do.

use super::*;
use crate::exporters::http::client::ConnectError;
use proptest::prelude::*;

fn http_result(status: u16) -> Result<Response<()>, BoxError> {
    let response = http::Response::builder().status(status).body(()).unwrap();
    Ok(Response::from_http(response.into_parts().0, Some(())))
}

fn test_request() -> http::Request<()> {
    http::Request::builder()
        .uri("http://example.com")
        .body(())
        .unwrap()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// The HTTP status table: 2xx succeeds, 408/429/5xx retry, everything
    /// else stops, for every status code there is.
    #[test]
    fn http_status_classification_matches_the_table(status in 100u16..=599) {
        let config = RetryConfig::default();
        let mut policy = RetryPolicy::<()>::new(config, None);
        policy.request_start = Some(Instant::now());

        let result = http_result(status);
        let (success, retry) = policy.should_retry(Instant::now(), &result);
        let expected_success = (200..=202).contains(&status);
        let expected_retry = matches!(status, 408 | 429 | 500..=504);
        prop_assert_eq!((success, retry), (expected_success, expected_retry),
            "status {} misclassified", status);
    }

    /// With a sane budget the backoff doubles deterministically, never
    /// regresses below the initial backoff, and never exceeds max_backoff.
    #[test]
    fn backoff_doubles_and_caps(
        initial_ms in 1u64..=512,
        max_ms in 1u64..=8192,
        steps in 1usize..=24,
    ) {
        prop_assume!(initial_ms <= max_ms);
        let config = RetryConfig {
            initial_backoff: Duration::from_millis(initial_ms),
            max_backoff: Duration::from_millis(max_ms),
            max_elapsed_time: Duration::from_secs(3600),
            indefinite_retry: false,
        };
        let mut policy = RetryPolicy::<()>::new(config.clone(), None);
        policy.request_start = Some(Instant::now());

        let mut request = test_request();
        let mut result = http_result(500);
        let mut expected = initial_ms;
        for _ in 0..steps {
            // The 1h budget dwarfs every backoff here, so the deadline never
            // cuts this sequence short.
            let fut = policy.retry(&mut request, &mut result);
            prop_assert!(fut.is_some(), "retry stopped inside the 1h budget");
            expected = expected.saturating_mul(2).min(max_ms);
            prop_assert_eq!(policy.current_backoff.as_millis() as u64, expected);
            prop_assert!(policy.current_backoff >= config.initial_backoff,
                "backoff regressed below the initial backoff");
            prop_assert!(policy.current_backoff <= config.max_backoff,
                "backoff exceeded max_backoff");
        }
    }

    /// Once the elapsed budget is spent, a finite policy stops (no retry
    /// future); an indefinite policy keeps retrying.
    #[test]
    fn expired_budget_stops_retries(
        elapsed_ms in 0u64..=60_000,
        indefinite in any::<bool>(),
        retryable_error in any::<bool>(),
    ) {
        let config = RetryConfig {
            initial_backoff: Duration::from_millis(10),
            max_backoff: Duration::from_millis(100),
            max_elapsed_time: Duration::from_millis(elapsed_ms),
            indefinite_retry: indefinite,
        };
        let mut policy = RetryPolicy::<()>::new(config, None);
        // Move the start well before the budget ran out so the clock inside
        // retry() is deterministically past max_elapsed_time.
        policy.request_start =
            Some(Instant::now() - Duration::from_millis(elapsed_ms) - Duration::from_secs(3600));

        let mut request = test_request();
        let mut result: Result<Response<()>, BoxError> = if retryable_error {
            Err(Box::new(ConnectError))
        } else {
            http_result(500)
        };

        let (was_success, should_retry) = policy.should_retry(Instant::now(), &result);
        prop_assert!(!was_success);
        prop_assert!(!should_retry, "an expired budget must short-circuit even retryable errors");

        let fut = policy.retry(&mut request, &mut result);
        if indefinite {
            prop_assert!(fut.is_some(), "indefinite retry keeps retrying past the budget");
        } else {
            prop_assert!(fut.is_none(), "finite retry must stop once the budget is spent");
        }
    }

    /// Bounds of the jitter arithmetic production calls: every delay is at
    /// least 1 ms and never reaches backoff + width; a non-negative draw
    /// stays at or below backoff + width/2.
    #[test]
    fn jittered_delay_stays_bounded(backoff_ms in 0i64..=4096, raw in any::<i64>()) {
        let delay = crate::pure::backoff::jittered_delay_ms(backoff_ms, raw);
        let width = std::cmp::max(backoff_ms / 2, 1);
        prop_assert!(delay >= 1,
            "delay {} below the 1 ms floor (backoff {}, raw {})", delay, backoff_ms, raw);
        prop_assert!(delay <= backoff_ms + width,
            "delay {} above backoff {} + width {}", delay, backoff_ms, width);
        if raw >= 0 {
            prop_assert!(delay <= backoff_ms + width / 2,
                "delay {} above backoff {} + width/2 {} for a non-negative draw {}",
                delay, backoff_ms, width, raw);
        }
    }
}
