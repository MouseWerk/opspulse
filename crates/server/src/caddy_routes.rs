//! Erzeugt den von OpsPulse verwalteten Abschnitt der Caddyfile.
//!
//! Der Abschnitt steht zwischen [`BEGIN`] und [`END`]. Alles außerhalb bleibt
//! unverändert. Alle Werte, die in die Datei gelangen, werden vorher streng
//! geprüft: Ohne diese Prüfung könnte eine Route über `}` oder Zeilenumbrüche
//! beliebige Caddy-Direktiven einschleusen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const BEGIN: &str = "# BEGIN OPSPULSE ROUTES";
pub const END: &str = "# END OPSPULSE ROUTES";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsMode {
    Auto,
    Internal,
    Off,
}

impl TlsMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "internal" => Some(Self::Internal),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Internal => "internal",
            Self::Off => "off",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Route {
    pub domain: String,
    pub path_matcher: String,
    pub upstream: String,
    pub tls_mode: TlsMode,
    pub enable_compression: bool,
    pub websocket_friendly: bool,
}

pub fn validate_domain(d: &str) -> Result<(), String> {
    let (host, port) = match d.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h, Some(p)),
        _ => (d, None),
    };
    if let Some(p) = port {
        if p.parse::<u16>().map(|n| n == 0).unwrap_or(true) {
            return Err(format!("Ungültiger Port in '{d}'."));
        }
    }
    if host.is_empty() || host.len() > 253 {
        return Err("Die Domain braucht 1 bis 253 Zeichen.".into());
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return Ok(());
    }
    let host = host.strip_prefix("*.").unwrap_or(host);
    for label in host.split('.') {
        let ok = !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !ok {
            return Err(format!(
                "'{d}' ist keine gültige Domain (nur Kleinbuchstaben, Ziffern, Bindestrich; optional *. und :port)."
            ));
        }
    }
    Ok(())
}

fn valid_host_port(s: &str) -> bool {
    let (host, port) = if let Some(rest) = s.strip_prefix('[') {
        match rest.split_once("]:") {
            Some((h, p)) => (h, p),
            None => return false,
        }
    } else {
        match s.rsplit_once(':') {
            Some(x) => x,
            None => return false,
        }
    };
    let port_ok = port.parse::<u16>().is_ok_and(|p| p > 0);
    let host_ok = !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'));
    port_ok && host_ok
}

pub fn validate_upstream(u: &str) -> Result<(), String> {
    let tokens: Vec<&str> = u.split_whitespace().collect();
    if tokens.is_empty() || tokens.len() > 16 || u.len() > 1024 {
        return Err("Mindestens ein und höchstens 16 Upstreams angeben.".into());
    }
    for t in tokens {
        let ok = if let Some(path) = t.strip_prefix("unix/") {
            path.starts_with('/')
                && !path.contains("..")
                && path
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
        } else {
            let rest = t
                .strip_prefix("http://")
                .or_else(|| t.strip_prefix("https://"))
                .unwrap_or(t);
            valid_host_port(rest)
        };
        if !ok {
            return Err(format!(
                "Upstream '{t}' ist ungültig. Erwartet: host:port, http(s)://host:port oder unix//pfad/zum.sock."
            ));
        }
    }
    Ok(())
}

pub fn validate_path_matcher(p: &str) -> Result<(), String> {
    if p.is_empty() {
        return Ok(());
    }
    if !p.starts_with('/') || p.len() > 256 {
        return Err("Der Pfad beginnt mit / und hat höchstens 256 Zeichen.".into());
    }
    if !p
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '~' | '*'))
    {
        return Err("Im Pfad sind nur Buchstaben, Ziffern und / . _ - ~ * erlaubt.".into());
    }
    Ok(())
}

pub fn validate(r: &Route) -> Result<(), String> {
    validate_domain(&r.domain)?;
    validate_path_matcher(&r.path_matcher)?;
    validate_upstream(&r.upstream)
}

/// Erzeugt den Abschnitt inklusive Marker.
pub fn render(routes: &[Route]) -> String {
    let mut by_site: BTreeMap<String, Vec<&Route>> = BTreeMap::new();
    for r in routes {
        let addr = if r.tls_mode == TlsMode::Off {
            format!("http://{}", r.domain)
        } else {
            r.domain.clone()
        };
        by_site.entry(addr).or_default().push(r);
    }

    let mut out = String::new();
    out.push_str(BEGIN);
    out.push('\n');
    out.push_str("# Von OpsPulse verwaltet. Änderungen in diesem Abschnitt überschreibt das nächste Anwenden der Routen.\n");
    for (addr, rs) in &by_site {
        out.push('\n');
        out.push_str(&format!("{addr} {{\n"));
        if rs.iter().any(|r| r.tls_mode == TlsMode::Internal) {
            out.push_str("\ttls internal\n");
        }
        if rs.iter().any(|r| r.enable_compression) {
            out.push_str("\tencode zstd gzip\n");
        }
        // Spezifische Pfade vor dem Rest (Caddy sortiert ohnehin, so ist es lesbar).
        let mut sorted = rs.clone();
        sorted.sort_by_key(|r| std::cmp::Reverse(r.path_matcher.len()));
        for r in sorted {
            let matcher = if r.path_matcher.is_empty() {
                String::new()
            } else {
                format!("{} ", r.path_matcher)
            };
            if r.websocket_friendly {
                out.push_str(&format!(
                    "\treverse_proxy {matcher}{} {{\n\t\tflush_interval -1\n\t}}\n",
                    r.upstream
                ));
            } else {
                out.push_str(&format!("\treverse_proxy {matcher}{}\n", r.upstream));
            }
        }
        out.push_str("}\n");
    }
    out.push_str(END);
    out.push('\n');
    out
}

/// Ersetzt den verwalteten Abschnitt in `existing` oder hängt ihn an.
pub fn splice(existing: &str, block: &str) -> Result<String, String> {
    match (existing.find(BEGIN), existing.find(END)) {
        (Some(b), Some(e)) if b < e => {
            let end = e + END.len();
            let end = if existing[end..].starts_with('\n') {
                end + 1
            } else {
                end
            };
            Ok(format!("{}{}{}", &existing[..b], block, &existing[end..]))
        }
        (None, None) => {
            let mut s = existing.trim_end().to_string();
            if !s.is_empty() {
                s.push_str("\n\n");
            }
            s.push_str(block);
            Ok(s)
        }
        _ => Err("Die Marker des OpsPulse-Abschnitts in der Caddyfile sind beschädigt.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(domain: &str, path: &str, up: &str, tls: TlsMode) -> Route {
        Route {
            domain: domain.into(),
            path_matcher: path.into(),
            upstream: up.into(),
            tls_mode: tls,
            enable_compression: true,
            websocket_friendly: false,
        }
    }

    #[test]
    fn rejects_injection() {
        assert!(validate_domain("cloud.example.internal").is_ok());
        assert!(validate_domain("*.example.org").is_ok());
        assert!(validate_domain("example.org:8443").is_ok());
        assert!(validate_domain("example.org {\n respond 1").is_err());
        assert!(validate_domain("Example.org").is_err());
        assert!(validate_upstream("127.0.0.1:8080").is_ok());
        assert!(validate_upstream("app:3000 app2:3000").is_ok());
        assert!(validate_upstream("unix//run/app.sock").is_ok());
        assert!(validate_upstream("[::1]:8080").is_ok());
        assert!(validate_upstream("127.0.0.1:8080 }").is_err());
        assert!(validate_upstream("127.0.0.1").is_err());
        assert!(validate_upstream("unix//run/../etc").is_err());
        assert!(validate_path_matcher("/api/*").is_ok());
        assert!(validate_path_matcher("/api {").is_err());
    }

    #[test]
    fn renders_and_splices() {
        let routes = vec![
            route(
                "cloud.example.internal",
                "",
                "127.0.0.1:8080",
                TlsMode::Internal,
            ),
            route(
                "cloud.example.internal",
                "/api/*",
                "127.0.0.1:8081",
                TlsMode::Internal,
            ),
            route("legacy.example.internal", "", "10.0.0.5:80", TlsMode::Off),
        ];
        let block = render(&routes);
        assert!(block.starts_with(BEGIN));
        assert!(block.contains("http://legacy.example.internal {"));
        assert!(block.contains("\ttls internal\n"));
        let api = block.find("/api/*").unwrap();
        let root = block.find("reverse_proxy 127.0.0.1:8080").unwrap();
        assert!(api < root);

        let original =
            "{\n\temail ops@example.org\n}\n\nother.example.org {\n\trespond \"hi\"\n}\n";
        let first = splice(original, &block).unwrap();
        assert!(first.starts_with(original.trim_end()));
        let second = splice(&first, &render(&routes[..1])).unwrap();
        assert!(!second.contains("legacy"));
        assert!(second.contains("other.example.org"));
        assert_eq!(second.matches(BEGIN).count(), 1);
        assert!(splice(&format!("{END}\n{BEGIN}"), &block).is_err());
    }
}
