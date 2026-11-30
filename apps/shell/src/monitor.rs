//! What Electron's `net.isOnline()` and `powerMonitor`'s `resume` answer, without Electron.
//!
//! - **Online** is whether the machine has a route off it: a UDP socket is *connected* to a
//!   documentation address (RFC 5737 / RFC 3849), which asks the routing table and sends
//!   nothing. That is close to what Chromium's own check is on every platform — "an interface is
//!   up with an address" — and, like it, says nothing about whether a server answers.
//! - **Waking** is logind's `PrepareForSleep(false)` on Linux, the signal a resume is. Where
//!   there is no logind, and on macOS and Windows, it is the wall clock jumping ahead of the
//!   monotonic one, which does not advance while the machine sleeps.

use std::net::UdpSocket;
use std::time::{Duration, Instant, SystemTime};

/// How often the online check and the clock comparison run.
pub const INTERVAL: Duration = Duration::from_secs(5);
/// How far the wall clock must outrun the monotonic one to count as a sleep.
pub const SLEEP_THRESHOLD: Duration = Duration::from_secs(30);

/// Whether there is a route to the internet, by IPv4 or IPv6.
pub fn online() -> bool {
    let routes = |bind: &str, to: &str| {
        UdpSocket::bind(bind)
            .and_then(|socket| socket.connect(to))
            .is_ok()
    };
    routes("0.0.0.0:0", "192.0.2.1:9") || routes("[::]:0", "[2001:db8::1]:9")
}

/// Whether the wall clock advanced by more than the monotonic one by enough to have slept.
pub fn slept(wall: Duration, monotonic: Duration) -> bool {
    wall.checked_sub(monotonic)
        .is_some_and(|gap| gap >= SLEEP_THRESHOLD)
}

/// Runs `online_changed` whenever the answer changes and `woke` after every sleep, forever, on
/// threads of their own.
pub fn watch(
    online_changed: impl Fn(bool) + Send + 'static,
    woke: impl Fn() + Send + Sync + 'static,
) {
    let woke: std::sync::Arc<dyn Fn() + Send + Sync> = std::sync::Arc::new(woke);
    let clock_wake = std::sync::Arc::clone(&woke);
    let logind = linux_logind(std::sync::Arc::clone(&woke));
    let _ = std::thread::Builder::new()
        .name("eo-shell-monitor".into())
        .spawn(move || {
            let mut last = online();
            let mut wall = SystemTime::now();
            let mut monotonic = Instant::now();
            loop {
                std::thread::sleep(INTERVAL);
                let now = online();
                if now != last {
                    last = now;
                    online_changed(now);
                }
                let wall_elapsed = SystemTime::now().duration_since(wall).unwrap_or_default();
                if !logind && slept(wall_elapsed, monotonic.elapsed()) {
                    clock_wake();
                }
                wall = SystemTime::now();
                monotonic = Instant::now();
            }
        });
}

/// Listens for logind's resume, and answers whether it could.
#[cfg(target_os = "linux")]
fn linux_logind(woke: std::sync::Arc<dyn Fn() + Send + Sync>) -> bool {
    use futures_util::StreamExt as _;

    let (ready, listening) = std::sync::mpsc::channel();
    tauri::async_runtime::spawn(async move {
        let stream = async {
            let connection = zbus::Connection::system().await?;
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface("org.freedesktop.login1.Manager")?
                .member("PrepareForSleep")?
                .build();
            zbus::MessageStream::for_match_rule(rule, &connection, None).await
        }
        .await;
        let Ok(mut stream) = stream else {
            let _ = ready.send(false);
            return;
        };
        let _ = ready.send(true);
        while let Some(Ok(message)) = stream.next().await {
            if message.body().deserialize::<bool>().ok() == Some(false) {
                woke();
            }
        }
    });
    listening
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn linux_logind(_woke: std::sync::Arc<dyn Fn() + Send + Sync>) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wall_clock_far_ahead_of_the_monotonic_one_is_a_sleep() {
        assert!(slept(Duration::from_secs(3605), Duration::from_secs(5)));
        assert!(!slept(Duration::from_secs(6), Duration::from_secs(5)));
        // The wall clock set back is not a sleep.
        assert!(!slept(Duration::from_secs(0), Duration::from_secs(5)));
    }

    #[test]
    fn the_online_check_answers_without_sending_anything() {
        // Whatever this machine's answer is, it comes back at once.
        let started = Instant::now();
        let _ = online();
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
