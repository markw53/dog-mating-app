//! Fixed-window, in-memory, per-IP rate limiting with the same behaviour and
//! headers as express-rate-limit (`standardHeaders: true` → draft-6
//! `RateLimit-*` headers).

use axum::{
    Json,
    extract::{Request, State},
    http::{HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use super::client_ip::client_ip;

#[derive(Clone)]
pub struct RateLimiter {
    max: u32,
    window: Duration,
    hits: Arc<Mutex<HashMap<String, (u32, Instant)>>>,
}

impl RateLimiter {
    pub fn new(max: u32, window: Duration) -> Self {
        let limiter = Self {
            max,
            window,
            hits: Default::default(),
        };
        // Drop expired windows periodically so memory stays bounded
        let hits = Arc::downgrade(&limiter.hits);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            loop {
                tick.tick().await;
                let Some(hits) = hits.upgrade() else { break };
                let now = Instant::now();
                hits.lock().unwrap().retain(|_, (_, reset)| *reset > now);
            }
        });
        limiter
    }

    /// Records a hit; returns (hits in window, seconds until reset)
    fn hit(&self, key: String) -> (u32, u64) {
        let now = Instant::now();
        let mut hits = self.hits.lock().unwrap();
        let entry = hits.entry(key).or_insert((0, now + self.window));
        if entry.1 <= now {
            *entry = (0, now + self.window);
        }
        entry.0 += 1;
        let reset = entry.1.saturating_duration_since(now);
        (entry.0, reset.as_secs_f64().ceil() as u64)
    }
}

/// express-rate-limit v8 keys IPv6 clients by their /56 subnet
fn limiter_key(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let mut seg = v6.segments();
                seg[3] &= 0xff00;
                for s in &mut seg[4..] {
                    *s = 0;
                }
                format!("{}/56", std::net::Ipv6Addr::from(seg))
            }
        },
    }
}

pub async fn rate_limit(State(limiter): State<RateLimiter>, req: Request, next: Next) -> Response {
    let key = limiter_key(client_ip(&req));
    let (count, reset_secs) = limiter.hit(key);
    let remaining = limiter.max.saturating_sub(count);

    let mut res = if count > limiter.max {
        (
            StatusCode::TOO_MANY_REQUESTS,
            Json(
                json!({ "success": false, "message": "Too many requests, please try again later" }),
            ),
        )
            .into_response()
    } else {
        next.run(req).await
    };

    // When limiters are nested (the general /api limit around the stricter
    // auth limit), the innermost one's headers win — as in Express, where the
    // later middleware overwrote the earlier one's
    let headers = res.headers_mut();
    if !headers.contains_key("ratelimit-limit") {
        let window = limiter.window.as_secs();
        headers.insert(
            "ratelimit-policy",
            HeaderValue::from_str(&format!("{};w={window}", limiter.max)).unwrap(),
        );
        headers.insert("ratelimit-limit", HeaderValue::from(limiter.max));
        headers.insert("ratelimit-remaining", HeaderValue::from(remaining));
        headers.insert("ratelimit-reset", HeaderValue::from(reset_secs));
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv6_is_keyed_by_subnet() {
        let a: IpAddr = "2001:db8:abcd:12ff:1::1".parse().unwrap();
        let b: IpAddr = "2001:db8:abcd:1200:ffff::2".parse().unwrap();
        assert_eq!(limiter_key(a), limiter_key(b));
        assert_eq!(limiter_key("10.0.0.1".parse().unwrap()), "10.0.0.1");
        assert_eq!(limiter_key("::ffff:10.0.0.1".parse().unwrap()), "10.0.0.1");
    }
}
