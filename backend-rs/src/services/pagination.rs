use crate::js::parse_int_str;

pub struct Page {
    pub page: i64,
    pub limit: i64,
    pub skip: i64,
}

/// User-supplied page/limit: NaN and out-of-range values fall back to defaults
pub fn parse(page: Option<&str>, limit: Option<&str>, default_limit: i64, max_limit: i64) -> Page {
    // parseInt(...) || fallback: NaN and 0 both fall back
    let or = |raw: Option<&str>, fallback: i64| {
        raw.and_then(parse_int_str)
            .filter(|n| *n != 0)
            .unwrap_or(fallback)
    };
    let page = or(page, 1).max(1);
    let limit = or(limit, default_limit).max(1).min(max_limit);
    Page {
        page,
        limit,
        skip: (page - 1).saturating_mul(limit),
    }
}

pub fn int_or(raw: Option<&str>, fallback: i64) -> i64 {
    raw.and_then(parse_int_str).unwrap_or(fallback)
}

pub fn total_pages(total: i64, limit: i64) -> i64 {
    (total + limit - 1) / limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_like_the_node_backend() {
        let p = parse(Some("abc"), Some("xyz"), 12, 100);
        assert_eq!((p.page, p.limit, p.skip), (1, 12, 0));
        assert_eq!(parse(None, Some("0"), 12, 100).limit, 12);
        assert_eq!(parse(None, Some("-3"), 12, 100).limit, 1);
        assert_eq!(parse(None, Some("5000"), 12, 100).limit, 100);
        assert_eq!(parse(Some("-5"), None, 12, 100).page, 1);
        assert_eq!(parse(Some("3"), Some("10"), 12, 100).skip, 20);
    }
}
