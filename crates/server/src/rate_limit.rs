//! Per-visitor rate limiting for the JSON API.
//!
//! Each visitor gets a token bucket: it may send `burst` requests at once, then refills at
//! `per_second` requests per second. Requests over the limit get `429 Too Many Requests` with a
//! `Retry-After` header. `/api/health` is never limited so Azure's health probes keep working.
//!
//! In production the app runs behind Azure Container Apps ingress (Envoy), so the TCP peer is the
//! proxy, not the visitor. Envoy appends the address it received the connection from to
//! `X-Forwarded-For`, so the **rightmost** entry is the visitor and cannot be forged by the
//! client (anything a client sends itself sits further left). If a second proxy such as
//! Cloudflare's orange-cloud proxy is ever put in front, the rightmost entry becomes that proxy's
//! address and this must be revisited.
//!
//! A visitor is one IPv4 address, or one IPv6 `/64` block: a single home or phone is usually given
//! a whole `/64`, so counting full IPv6 addresses would hand one person billions of allowances.

use axum::Json;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Token-bucket settings shared by every visitor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateLimitConfig {
    /// Sustained requests per second each visitor may make.
    pub per_second: f64,
    /// Requests a visitor may make at once before the sustained rate applies.
    pub burst: f64,
}

impl RateLimitConfig {
    /// 5 requests/second sustained with bursts of 60 per visitor.
    ///
    /// The heaviest call is a full player page (up to ~0.5 MB of JSON to serialize and gzip), and
    /// the container has only 0.25 vCPU, so the sustained rate is what bounds how much of the
    /// server one address can take. At 20/s a script fetching large player pages could use over
    /// half of it; 5/s cuts that to a quarter of the earlier figure. People are unaffected: a
    /// page view makes 2-4 API calls, opening a shared doubles matchup makes about 10, and search
    /// boxes wait 200-250 ms after typing, so the burst of 60 covers any one person. The sustained
    /// 5/s (300/minute) is shared by everyone behind one address, which still covers a busy club
    /// or venue Wi-Fi where each person loads a page every minute or so. Raise it with the
    /// settings below if a crowded venue starts seeing the "too many requests" message.
    pub const DEFAULT: Self = Self {
        per_second: 5.0,
        burst: 60.0,
    };

    /// Reads `RATE_LIMIT_PER_SECOND` and `RATE_LIMIT_BURST`, falling back to [`Self::DEFAULT`]
    /// for missing or invalid values. Setting `RATE_LIMIT_PER_SECOND=0` turns limiting off.
    pub fn from_env() -> Option<Self> {
        Self::from_values(
            std::env::var("RATE_LIMIT_PER_SECOND").ok().as_deref(),
            std::env::var("RATE_LIMIT_BURST").ok().as_deref(),
        )
    }

    pub fn from_values(per_second: Option<&str>, burst: Option<&str>) -> Option<Self> {
        let parse = |v: Option<&str>| v.and_then(|s| s.trim().parse::<f64>().ok());
        let per_second = match parse(per_second) {
            Some(0.0) => return None,
            Some(v) if v.is_finite() && v > 0.0 => v,
            _ => Self::DEFAULT.per_second,
        };
        let burst = match parse(burst) {
            Some(v) if v.is_finite() && v >= 1.0 => v,
            _ => Self::DEFAULT.burst,
        };
        Some(Self { per_second, burst })
    }
}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    updated: Instant,
}

#[derive(Debug)]
struct Buckets {
    by_ip: HashMap<IpAddr, Bucket>,
    last_prune: Instant,
}

/// Shared, cheaply clonable limiter state.
#[derive(Debug, Clone)]
pub struct RateLimiter {
    cfg: RateLimitConfig,
    inner: Arc<Mutex<Buckets>>,
}

const PRUNE_EVERY: Duration = Duration::from_secs(60);

impl RateLimiter {
    pub fn new(cfg: RateLimitConfig) -> Self {
        Self {
            cfg,
            inner: Arc::new(Mutex::new(Buckets {
                by_ip: HashMap::new(),
                last_prune: Instant::now(),
            })),
        }
    }

    /// Takes one token for the visitor at `ip` (see [`visitor_key`]), or returns how long until
    /// one is available.
    pub fn check(&self, ip: IpAddr, now: Instant) -> Result<(), Duration> {
        let ip = visitor_key(ip);
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let refill_secs = self.cfg.burst / self.cfg.per_second;

        // Forget visitors whose bucket has refilled completely, so memory tracks only recent ones.
        if now.saturating_duration_since(guard.last_prune) >= PRUNE_EVERY {
            guard.by_ip.retain(|_, b| {
                now.saturating_duration_since(b.updated).as_secs_f64() < refill_secs
            });
            guard.last_prune = now;
        }

        let bucket = guard.by_ip.entry(ip).or_insert(Bucket {
            tokens: self.cfg.burst,
            updated: now,
        });
        let elapsed = now.saturating_duration_since(bucket.updated).as_secs_f64();
        bucket.tokens = (bucket.tokens + elapsed * self.cfg.per_second).min(self.cfg.burst);
        bucket.updated = now;

        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            Ok(())
        } else {
            let wait = (1.0 - bucket.tokens) / self.cfg.per_second;
            Err(Duration::from_secs_f64(wait))
        }
    }

    #[cfg(test)]
    fn tracked(&self) -> usize {
        self.inner.lock().unwrap().by_ip.len()
    }
}

/// The address a visitor is counted under: IPv4 addresses as they are, IPv6 addresses reduced to
/// their `/64` network (and IPv4-mapped IPv6 addresses back to IPv4).
pub fn visitor_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let s = v6.segments();
                IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
            }
        },
    }
}

/// The visitor's address: the rightmost `X-Forwarded-For` entry (added by the ingress proxy),
/// otherwise the TCP peer address.
pub fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> Option<IpAddr> {
    let forwarded = headers
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .rfind(|s| !s.is_empty())
        .and_then(parse_ip);
    forwarded.or_else(|| peer.map(|p| p.ip()))
}

fn parse_ip(s: &str) -> Option<IpAddr> {
    s.parse::<IpAddr>()
        .ok()
        .or_else(|| s.parse::<SocketAddr>().ok().map(|a| a.ip()))
}

/// Axum middleware applying [`RateLimiter`] to every request except the health check.
pub async fn rate_limit_middleware(
    State(limiter): State<RateLimiter>,
    req: Request,
    next: Next,
) -> Response {
    if req.uri().path().ends_with("/health") {
        return next.run(req).await;
    }
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0);
    let Some(ip) = client_ip(req.headers(), peer) else {
        return next.run(req).await;
    };
    match limiter.check(ip, Instant::now()) {
        Ok(()) => next.run(req).await,
        Err(wait) => {
            let secs = wait.as_secs_f64().ceil().max(1.0) as u64;
            let mut resp = (
                StatusCode::TOO_MANY_REQUESTS,
                Json(serde_json::json!({
                    "error": "Too many requests. Please wait a moment and try again."
                })),
            )
                .into_response();
            if let Ok(v) = HeaderValue::from_str(&secs.to_string()) {
                resp.headers_mut().insert(header::RETRY_AFTER, v);
            }
            resp
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn allows_a_burst_then_refills_at_the_sustained_rate() {
        let limiter = RateLimiter::new(RateLimitConfig {
            per_second: 2.0,
            burst: 3.0,
        });
        let t0 = Instant::now();
        for _ in 0..3 {
            assert!(limiter.check(ip("1.2.3.4"), t0).is_ok());
        }
        let wait = limiter.check(ip("1.2.3.4"), t0).unwrap_err();
        assert!((wait.as_secs_f64() - 0.5).abs() < 1e-6);
        // Another visitor has their own bucket.
        assert!(limiter.check(ip("5.6.7.8"), t0).is_ok());
        // Half a second later one token is back, but only one.
        let t1 = t0 + Duration::from_millis(500);
        assert!(limiter.check(ip("1.2.3.4"), t1).is_ok());
        assert!(limiter.check(ip("1.2.3.4"), t1).is_err());
    }

    #[test]
    fn forgets_idle_visitors() {
        let limiter = RateLimiter::new(RateLimitConfig {
            per_second: 10.0,
            burst: 10.0,
        });
        let t0 = Instant::now();
        limiter.check(ip("1.2.3.4"), t0).unwrap();
        assert_eq!(limiter.tracked(), 1);
        let later = t0 + PRUNE_EVERY + Duration::from_secs(1);
        limiter.check(ip("5.6.7.8"), later).unwrap();
        assert_eq!(limiter.tracked(), 1);
    }

    #[test]
    fn uses_the_rightmost_forwarded_address() {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "6.6.6.6, 203.0.113.9".parse().unwrap());
        let peer: SocketAddr = "10.0.0.1:5000".parse().unwrap();
        assert_eq!(client_ip(&h, Some(peer)), Some(ip("203.0.113.9")));

        // A forged header from the client ends up on the left of the proxy's entry.
        let mut h = HeaderMap::new();
        h.append("x-forwarded-for", "1.1.1.1".parse().unwrap());
        h.append("x-forwarded-for", "198.51.100.7".parse().unwrap());
        assert_eq!(client_ip(&h, None), Some(ip("198.51.100.7")));

        // IPv6 and address:port forms, and falling back to the TCP peer.
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "2001:db8::1".parse().unwrap());
        assert_eq!(client_ip(&h, None), Some(ip("2001:db8::1")));
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "203.0.113.9:443".parse().unwrap());
        assert_eq!(client_ip(&h, None), Some(ip("203.0.113.9")));
        assert_eq!(
            client_ip(&HeaderMap::new(), Some(peer)),
            Some(ip("10.0.0.1"))
        );
        assert_eq!(client_ip(&HeaderMap::new(), None), None);
    }

    #[test]
    fn ipv6_visitors_share_a_64_block() {
        assert_eq!(
            visitor_key(ip("2001:db8:1:2:aaaa:bbbb:cccc:dddd")),
            ip("2001:db8:1:2::")
        );
        assert_eq!(visitor_key(ip("::ffff:203.0.113.9")), ip("203.0.113.9"));
        assert_eq!(visitor_key(ip("203.0.113.9")), ip("203.0.113.9"));

        let limiter = RateLimiter::new(RateLimitConfig {
            per_second: 1.0,
            burst: 2.0,
        });
        let t0 = Instant::now();
        // Rotating the last 64 bits doesn't earn new allowances...
        assert!(limiter.check(ip("2001:db8:1:2::1"), t0).is_ok());
        assert!(limiter.check(ip("2001:db8:1:2::2"), t0).is_ok());
        assert!(limiter.check(ip("2001:db8:1:2:ffff::3"), t0).is_err());
        // ...but a different /64 is a different visitor.
        assert!(limiter.check(ip("2001:db8:1:3::1"), t0).is_ok());
    }

    #[test]
    fn config_from_env_values() {
        assert_eq!(
            RateLimitConfig::from_values(None, None),
            Some(RateLimitConfig::DEFAULT)
        );
        assert_eq!(RateLimitConfig::from_values(Some("0"), None), None);
        assert_eq!(
            RateLimitConfig::from_values(Some("5"), Some("30")),
            Some(RateLimitConfig {
                per_second: 5.0,
                burst: 30.0
            })
        );
        assert_eq!(
            RateLimitConfig::from_values(Some("abc"), Some("-1")),
            Some(RateLimitConfig::DEFAULT)
        );
    }
}
