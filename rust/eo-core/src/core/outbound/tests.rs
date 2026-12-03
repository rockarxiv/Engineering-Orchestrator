//! The outbox drain's own parts, held to what the TypeScript does (`drain.ts`, `drainLoop.ts`).
//! The Jira sender and pull it drives are the developer pack's (rust/W8.md P4), and are tested
//! there.

use std::time::Duration;

use super::drain;

#[test]
fn the_drain_backs_off_as_the_typescript_does() {
    let waits: Vec<i64> = (0..7).map(drain::backoff_ms).collect();
    assert_eq!(
        waits,
        [30_000, 60_000, 120_000, 240_000, 480_000, 960_000, 960_000]
    );
    assert_eq!(super::drain_interval(None), Duration::from_secs(20));
    assert_eq!(
        super::drain_interval(Some(" 1500ms")),
        Duration::from_millis(1500)
    );
    assert_eq!(super::drain_interval(Some("0")), Duration::from_secs(20));
    assert_eq!(super::drain_interval(Some("-5")), Duration::from_secs(20));
    assert_eq!(super::drain_interval(Some("x")), Duration::from_secs(20));
}
