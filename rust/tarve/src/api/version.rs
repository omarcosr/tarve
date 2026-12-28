//! Version strings as updates compare them (@tarve/core version.ts).
use super::functions;
use std::cmp::Ordering;

/// `^\d+(\.\d+){0,3}`: one to four numbers.
fn valid_core(core: &str) -> bool {
    let parts: Vec<&str> = core.split('.').collect();
    (1..=4).contains(&parts.len())
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// `[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*`.
fn valid_identifiers(text: &str) -> bool {
    text.split('.').all(|part| {
        !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

functions! { FUNCTIONS;
    /// `1.2.3`, `v1.2`, `1.0.0-beta.1+build.5`.
    pub fn is_valid_version(version: &str) -> bool {
        if version.len() > 128 {
            return false;
        }
        let version = version.strip_prefix('v').unwrap_or(version);
        let (rest, build) = match version.split_once('+') {
            Some((rest, build)) => (rest, Some(build)),
            None => (version, None),
        };
        let (core, pre) = match rest.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (rest, None),
        };
        valid_core(core) && pre.is_none_or(valid_identifiers) && build.is_none_or(valid_identifiers)
    }

    /// Semver-ish comparison: the numeric core, then a pre-release sorts before its release.
    pub fn compare_versions(a: &str, b: &str) -> Ordering {
        fn parse(version: &str) -> (Vec<i64>, Option<&str>) {
            let version = version.trim();
            let version = version.strip_prefix('v').unwrap_or(version);
            let version = version.split('+').next().unwrap_or_default();
            let (core, pre) = match version.split_once('-') {
                Some((core, pre)) => (core, Some(pre)),
                None => (version, None),
            };
            (core.split('.').map(parse_int).collect(), pre)
        }
        let (x, xp) = parse(a);
        let (y, yp) = parse(b);
        for i in 0..x.len().max(y.len()) {
            let order = x.get(i).copied().unwrap_or(0).cmp(&y.get(i).copied().unwrap_or(0));
            if order != Ordering::Equal {
                return order;
            }
        }
        let (xp, yp) = match (xp, yp) {
            _ if xp == yp => return Ordering::Equal,
            (None, _) => return Ordering::Greater,
            (_, None) => return Ordering::Less,
            (Some(xp), Some(yp)) => (xp, yp),
        };
        let (l, r): (Vec<&str>, Vec<&str>) = (xp.split('.').collect(), yp.split('.').collect());
        for i in 0..l.len().max(r.len()) {
            let (Some(l), Some(r)) = (l.get(i), r.get(i)) else {
                return if l.get(i).is_none() { Ordering::Less } else { Ordering::Greater };
            };
            let numeric = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            let order = match (numeric(l), numeric(r)) {
                (true, true) => l.parse::<f64>().unwrap_or(0.0).total_cmp(&r.parse::<f64>().unwrap_or(0.0)),
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (false, false) => l.encode_utf16().cmp(r.encode_utf16()),
            };
            if order != Ordering::Equal {
                return order;
            }
        }
        Ordering::Equal
    }
}

/// `Number.parseInt(n, 10) || 0`: the leading digits (with a sign), else 0.
fn parse_int(text: &str) -> i64 {
    let text = text.trim_start();
    let (sign, digits) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };
    let end = digits
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse::<i64>().map_or(0, |value| sign * value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_typescript_does() {
        assert!(is_valid_version("1.2.3"));
        assert!(is_valid_version("v1.2"));
        assert!(is_valid_version("1.0.0-beta.1+build.5"));
        assert!(!is_valid_version("1.2.3.4.5"));
        assert!(!is_valid_version("1..2"));
        assert!(!is_valid_version("1.0-"));
        assert_eq!(compare_versions("1.2.10", "1.2.9"), Ordering::Greater);
        assert_eq!(compare_versions("1.0.0-beta", "1.0.0"), Ordering::Less);
        assert_eq!(
            compare_versions("1.0.0-alpha.2", "1.0.0-alpha.10"),
            Ordering::Less
        );
        assert_eq!(
            compare_versions("1.0.0-alpha", "1.0.0-alpha.1"),
            Ordering::Less
        );
        assert_eq!(compare_versions("v1.0", "1.0.0+x"), Ordering::Equal);
    }
}
