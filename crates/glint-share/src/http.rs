//! The addresses Glint talks to: HTTPS only, no user names or passwords in them.

/// An HTTPS address, split for WinHTTP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    /// Host name.
    pub host: String,
    /// Port (443 unless the address names one).
    pub port: u16,
    /// Path and query, from the first `/`.
    pub path: String,
}

/// `url` split, if it is `https://host[:port][/path]` with nothing odd in it.
pub fn parse_https(url: &str) -> Option<Url> {
    let url = url.trim();
    let scheme = url.get(..8)?;
    if !scheme.eq_ignore_ascii_case("https://") {
        return None;
    }
    let rest = &url[8..];
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let path = path.split('#').next().unwrap_or("/");
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    if authority.contains('@') || path.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok().filter(|p| *p > 0)?),
        None => (authority, 443),
    };
    let fine = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
    if host.is_empty() || !host.chars().all(fine) {
        return None;
    }
    Some(Url {
        host: host.to_ascii_lowercase(),
        port,
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_https_addresses_pass() {
        assert_eq!(
            parse_https("https://Discord.com/api/webhooks/1/abc?wait=true#x"),
            Some(Url {
                host: "discord.com".into(),
                port: 443,
                path: "/api/webhooks/1/abc?wait=true".into(),
            })
        );
        assert_eq!(
            parse_https("https://example.com:8443").map(|u| (u.port, u.path)),
            Some((8443, "/".into()))
        );
        for bad in [
            "http://discord.com/api/webhooks/1/a",
            "https://user:pw@discord.com/",
            "https://",
            "https://exa mple.com/",
            "https://example.com:0/",
            "https://example.com/a b",
            "ftp://example.com",
        ] {
            assert_eq!(parse_https(bad), None, "{bad}");
        }
    }
}
