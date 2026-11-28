//! TLS-Radar: Endpunkte prüfen, Zertifikate auswerten, gestaffelt warnen.
//!
//! Die Prüfung akzeptiert jedes Zertifikat im Handshake, damit sie auch
//! abgelaufene, selbstsignierte oder falsch ausgestellte Zertifikate
//! auslesen kann. Ob die Kette gültig ist, ermittelt ein umschließender
//! Verifier und hält das Ergebnis fest.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use serde::Serialize;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use x509_parser::prelude::*;

use crate::alerts::{AlertSpec, Severity};
use crate::db;
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Tls,
    SmtpStarttls,
    ImapStarttls,
    Pop3Starttls,
    LdapStarttls,
}

impl Protocol {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tls" => Some(Self::Tls),
            "smtp_starttls" => Some(Self::SmtpStarttls),
            "imap_starttls" => Some(Self::ImapStarttls),
            "pop3_starttls" => Some(Self::Pop3Starttls),
            "ldap_starttls" => Some(Self::LdapStarttls),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Target {
    pub host: String,
    pub port: u16,
    pub sni: String,
    pub protocol: Protocol,
    pub custom_ca_pem: Option<String>,
    pub timeout: Duration,
}

#[derive(Debug, Clone, Serialize)]
pub struct CertInfo {
    pub subject: String,
    pub issuer: String,
    pub san: Vec<String>,
    pub serial_hex: String,
    pub fingerprint_sha256: String,
    pub not_before: DateTime<Utc>,
    pub not_after: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbeResult {
    pub reachable: bool,
    pub chain_valid: Option<bool>,
    pub chain_error: Option<String>,
    pub hostname_matches: Option<bool>,
    pub error: Option<String>,
    pub latency_ms: i64,
    pub tls_version: Option<String>,
    pub leaf: Option<CertInfo>,
}

impl ProbeResult {
    fn failed(error: String, started: Instant) -> Self {
        Self {
            reachable: false,
            chain_valid: None,
            chain_error: None,
            hostname_matches: None,
            error: Some(error),
            latency_ms: started.elapsed().as_millis() as i64,
            tls_version: None,
            leaf: None,
        }
    }
}

fn native_roots() -> &'static Vec<CertificateDer<'static>> {
    static ROOTS: OnceLock<Vec<CertificateDer<'static>>> = OnceLock::new();
    ROOTS.get_or_init(|| {
        let r = rustls_native_certs::load_native_certs();
        if !r.errors.is_empty() {
            tracing::warn!(
                errors = r.errors.len(),
                "some system root certificates could not be loaded"
            );
        }
        r.certs
    })
}

/// Merkt sich das Ergebnis der echten Kettenprüfung und lässt den Handshake trotzdem zu.
#[derive(Debug)]
struct RecordingVerifier {
    inner: Option<Arc<WebPkiServerVerifier>>,
    provider: Arc<rustls::crypto::CryptoProvider>,
    outcome: Mutex<Option<Result<(), String>>>,
}

impl ServerCertVerifier for RecordingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let res = match &self.inner {
            Some(v) => v
                .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            None => Err("no trusted root certificates available".into()),
        };
        if let Ok(mut o) = self.outcome.lock() {
            *o = Some(res);
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn build_verifier(custom_ca_pem: Option<&str>) -> Result<Arc<RecordingVerifier>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = RootCertStore::empty();
    for c in native_roots() {
        let _ = roots.add(c.clone());
    }
    if let Some(pem) = custom_ca_pem.filter(|p| !p.trim().is_empty()) {
        let mut reader = std::io::Cursor::new(pem.as_bytes());
        let mut added = 0;
        for cert in rustls_pemfile_certs(&mut reader)? {
            roots
                .add(cert)
                .map_err(|e| format!("custom CA rejected: {e}"))?;
            added += 1;
        }
        if added == 0 {
            return Err("custom CA PEM contains no certificate".into());
        }
    }
    let inner = if roots.is_empty() {
        None
    } else {
        Some(
            WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone())
                .build()
                .map_err(|e| e.to_string())?,
        )
    };
    Ok(Arc::new(RecordingVerifier {
        inner,
        provider,
        outcome: Mutex::new(None),
    }))
}

/// Liest alle `CERTIFICATE`-Blöcke aus einem PEM-Text.
fn rustls_pemfile_certs(
    reader: &mut std::io::Cursor<&[u8]>,
) -> Result<Vec<CertificateDer<'static>>, String> {
    let text = std::str::from_utf8(reader.get_ref()).map_err(|_| "PEM is not UTF-8".to_string())?;
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("-----BEGIN CERTIFICATE-----") {
        let after = &rest[start + 27..];
        let end = after
            .find("-----END CERTIFICATE-----")
            .ok_or("unterminated PEM block")?;
        let b64: String = after[..end]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        use base64::Engine;
        let der = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| format!("invalid PEM: {e}"))?;
        out.push(CertificateDer::from(der));
        rest = &after[end + 25..];
    }
    Ok(out)
}

/// Prüft, ob `host` von den Namen im Zertifikat abgedeckt ist.
pub fn hostname_matches(host: &str, names: &[String]) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = host.parse::<IpAddr>() {
        return names.iter().any(|n| n.parse::<IpAddr>().ok() == Some(ip));
    }
    names.iter().any(|n| {
        let n = n.trim_end_matches('.').to_ascii_lowercase();
        if let Some(suffix) = n.strip_prefix("*.") {
            // Wildcard deckt genau ein Label ab.
            host.split_once('.')
                .is_some_and(|(first, rest)| !first.is_empty() && rest == suffix)
        } else {
            n == host
        }
    })
}

fn parse_leaf(der: &[u8]) -> Result<CertInfo, String> {
    let (_, cert) = X509Certificate::from_der(der).map_err(|e| format!("certificate: {e}"))?;
    let mut san = Vec::new();
    if let Ok(Some(ext)) = cert.subject_alternative_name() {
        for name in &ext.value.general_names {
            match name {
                GeneralName::DNSName(d) => san.push(d.to_string()),
                GeneralName::IPAddress(b) => {
                    let ip = match b.len() {
                        4 => <[u8; 4]>::try_from(*b).ok().map(IpAddr::from),
                        16 => <[u8; 16]>::try_from(*b).ok().map(IpAddr::from),
                        _ => None,
                    };
                    if let Some(ip) = ip {
                        san.push(ip.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    if san.is_empty() {
        if let Some(cn) = cert
            .subject()
            .iter_common_name()
            .next()
            .and_then(|c| c.as_str().ok())
        {
            san.push(cn.to_string());
        }
    }
    let ts = |t: ASN1Time| DateTime::from_timestamp(t.timestamp(), 0).unwrap_or_default();
    Ok(CertInfo {
        subject: cert.subject().to_string(),
        issuer: cert.issuer().to_string(),
        san,
        serial_hex: hex::encode(cert.raw_serial()),
        fingerprint_sha256: crate::crypto::sha256_hex(der),
        not_before: ts(cert.validity().not_before),
        not_after: ts(cert.validity().not_after),
    })
}

// --- STARTTLS ------------------------------------------------------------------

async fn read_line(s: &mut TcpStream) -> Result<String, String> {
    let mut buf = Vec::with_capacity(128);
    let mut b = [0u8; 1];
    loop {
        let n = s.read(&mut b).await.map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("connection closed during STARTTLS".into());
        }
        buf.push(b[0]);
        if b[0] == b'\n' || buf.len() > 4096 {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buf).trim_end().to_string())
}

/// SMTP-Antwort lesen (mehrzeilig: `250-...` bis `250 ...`).
async fn smtp_reply(s: &mut TcpStream) -> Result<(u16, String), String> {
    let mut all = String::new();
    loop {
        let line = read_line(s).await?;
        all.push_str(&line);
        all.push('\n');
        if line.len() < 4 || line.as_bytes()[3] != b'-' {
            let code = line.get(..3).and_then(|c| c.parse().ok()).unwrap_or(0);
            return Ok((code, all));
        }
    }
}

async fn send(s: &mut TcpStream, data: &[u8]) -> Result<(), String> {
    s.write_all(data).await.map_err(|e| e.to_string())
}

async fn starttls(s: &mut TcpStream, p: Protocol) -> Result<(), String> {
    match p {
        Protocol::Tls => Ok(()),
        Protocol::SmtpStarttls => {
            let (c, _) = smtp_reply(s).await?;
            if c != 220 {
                return Err(format!("SMTP greeting {c}"));
            }
            send(s, b"EHLO opspulse.invalid\r\n").await?;
            let (c, body) = smtp_reply(s).await?;
            if c != 250 {
                return Err(format!("SMTP EHLO {c}"));
            }
            if !body.to_ascii_uppercase().contains("STARTTLS") {
                return Err("server does not offer STARTTLS".into());
            }
            send(s, b"STARTTLS\r\n").await?;
            let (c, _) = smtp_reply(s).await?;
            if c != 220 {
                return Err(format!("SMTP STARTTLS {c}"));
            }
            Ok(())
        }
        Protocol::ImapStarttls => {
            let greet = read_line(s).await?;
            if !greet.starts_with("* OK") {
                return Err(format!("IMAP greeting: {greet}"));
            }
            send(s, b"a1 STARTTLS\r\n").await?;
            loop {
                let line = read_line(s).await?;
                if let Some(rest) = line.strip_prefix("a1 ") {
                    return if rest.starts_with("OK") {
                        Ok(())
                    } else {
                        Err(format!("IMAP STARTTLS: {rest}"))
                    };
                }
            }
        }
        Protocol::Pop3Starttls => {
            let greet = read_line(s).await?;
            if !greet.starts_with("+OK") {
                return Err(format!("POP3 greeting: {greet}"));
            }
            send(s, b"STLS\r\n").await?;
            let r = read_line(s).await?;
            if r.starts_with("+OK") {
                Ok(())
            } else {
                Err(format!("POP3 STLS: {r}"))
            }
        }
        Protocol::LdapStarttls => {
            send(s, &ldap_starttls_request()).await?;
            let msg = read_ber(s).await?;
            ldap_result_code(&msg).and_then(|c| {
                if c == 0 {
                    Ok(())
                } else {
                    Err(format!("LDAP StartTLS result code {c}"))
                }
            })
        }
    }
}

const LDAP_STARTTLS_OID: &[u8] = b"1.3.6.1.4.1.1466.20037";

/// `LDAPMessage { messageID 1, ExtendedRequest { requestName StartTLS-OID } }` in BER.
pub fn ldap_starttls_request() -> Vec<u8> {
    let oid_len = LDAP_STARTTLS_OID.len() as u8; // 22
    let ext_len = 2 + oid_len; // [0] tag + len + oid
    let seq_len = 3 + 2 + ext_len; // messageID + ExtendedRequest-Header + Inhalt
    let mut v = vec![
        0x30, seq_len, 0x02, 0x01, 0x01, 0x77, ext_len, 0x80, oid_len,
    ];
    v.extend_from_slice(LDAP_STARTTLS_OID);
    v
}

async fn read_ber(s: &mut TcpStream) -> Result<Vec<u8>, String> {
    let mut head = [0u8; 2];
    s.read_exact(&mut head).await.map_err(|e| e.to_string())?;
    if head[0] != 0x30 {
        return Err("unexpected LDAP response".into());
    }
    let len = if head[1] & 0x80 == 0 {
        head[1] as usize
    } else {
        let n = (head[1] & 0x7f) as usize;
        if n == 0 || n > 3 {
            return Err("unsupported BER length".into());
        }
        let mut b = vec![0u8; n];
        s.read_exact(&mut b).await.map_err(|e| e.to_string())?;
        b.iter().fold(0usize, |acc, x| (acc << 8) | *x as usize)
    };
    if len > 64 * 1024 {
        return Err("LDAP response too large".into());
    }
    let mut body = vec![0u8; len];
    s.read_exact(&mut body).await.map_err(|e| e.to_string())?;
    Ok(body)
}

/// Liest den resultCode aus dem Inhalt einer LDAP-ExtendedResponse.
pub fn ldap_result_code(body: &[u8]) -> Result<u8, String> {
    // messageID: 0x02 len value...
    if body.first() != Some(&0x02) {
        return Err("LDAP: missing messageID".into());
    }
    let id_len = *body.get(1).ok_or("LDAP: truncated")? as usize;
    let mut i = 2 + id_len;
    if body.get(i) != Some(&0x78) {
        return Err("LDAP: not an ExtendedResponse".into());
    }
    i += 1;
    let l = *body.get(i).ok_or("LDAP: truncated")?;
    i += 1 + if l & 0x80 != 0 {
        (l & 0x7f) as usize
    } else {
        0
    };
    if body.get(i) != Some(&0x0a) || body.get(i + 1) != Some(&0x01) {
        return Err("LDAP: missing resultCode".into());
    }
    body.get(i + 2)
        .copied()
        .ok_or_else(|| "LDAP: truncated".into())
}

/// Verbindet, führt ggf. STARTTLS aus und liest das Zertifikat.
pub async fn probe(t: &Target) -> ProbeResult {
    let started = Instant::now();
    match tokio::time::timeout(t.timeout, probe_inner(t, started)).await {
        Ok(r) => r,
        Err(_) => ProbeResult::failed(
            format!("timeout after {} ms", t.timeout.as_millis()),
            started,
        ),
    }
}

async fn probe_inner(t: &Target, started: Instant) -> ProbeResult {
    let verifier = match build_verifier(t.custom_ca_pem.as_deref()) {
        Ok(v) => v,
        Err(e) => return ProbeResult::failed(e, started),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config =
        match ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions() {
            Ok(b) => b
                .dangerous()
                .with_custom_certificate_verifier(verifier.clone())
                .with_no_client_auth(),
            Err(e) => return ProbeResult::failed(e.to_string(), started),
        };
    let sni_host = if t.sni.is_empty() {
        t.host.clone()
    } else {
        t.sni.clone()
    };
    let server_name = match ServerName::try_from(sni_host.clone()) {
        Ok(n) => n,
        Err(e) => return ProbeResult::failed(format!("invalid server name: {e}"), started),
    };
    let mut tcp = match TcpStream::connect((t.host.as_str(), t.port)).await {
        Ok(s) => s,
        Err(e) => return ProbeResult::failed(format!("connect: {e}"), started),
    };
    if let Err(e) = starttls(&mut tcp, t.protocol).await {
        return ProbeResult::failed(e, started);
    }
    let tls = match TlsConnector::from(Arc::new(config))
        .connect(server_name, tcp)
        .await
    {
        Ok(s) => s,
        Err(e) => return ProbeResult::failed(format!("TLS handshake: {e}"), started),
    };
    let latency_ms = started.elapsed().as_millis() as i64;
    let (_, conn) = tls.get_ref();
    let version = conn.protocol_version().map(|v| format!("{v:?}"));
    let leaf = conn
        .peer_certificates()
        .and_then(|c| c.first())
        .map(|c| parse_leaf(c.as_ref()));
    let chain = verifier.outcome.lock().ok().and_then(|o| o.clone());
    match leaf {
        Some(Ok(info)) => {
            let matches = hostname_matches(&sni_host, &info.san);
            ProbeResult {
                reachable: true,
                chain_valid: chain.as_ref().map(Result::is_ok),
                chain_error: chain.and_then(Result::err),
                hostname_matches: Some(matches),
                error: None,
                latency_ms,
                tls_version: version,
                leaf: Some(info),
            }
        }
        Some(Err(e)) => ProbeResult::failed(e, started),
        None => ProbeResult::failed("server sent no certificate".into(), started),
    }
}

// --- Bewertung -----------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warning,
    Critical,
    Expired,
    Invalid,
    Unreachable,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Critical => "critical",
            Self::Expired => "expired",
            Self::Invalid => "invalid",
            Self::Unreachable => "unreachable",
        }
    }
}

/// Bewertet ein Prüfergebnis. `warn_days` absteigend oder beliebig sortiert.
pub fn evaluate(
    r: &ProbeResult,
    warn_days: &[i64],
    verify_chain: bool,
    now: DateTime<Utc>,
) -> (Status, Option<i64>) {
    let Some(leaf) = r.leaf.as_ref().filter(|_| r.reachable) else {
        return (Status::Unreachable, None);
    };
    let days = (leaf.not_after - now).num_days();
    if leaf.not_after <= now {
        return (Status::Expired, Some(days));
    }
    if verify_chain && (r.chain_valid == Some(false) || r.hostname_matches == Some(false)) {
        return (Status::Invalid, Some(days));
    }
    let max = warn_days.iter().copied().max().unwrap_or(30);
    let min = warn_days.iter().copied().min().unwrap_or(3);
    let status = if days <= min {
        Status::Critical
    } else if days <= max {
        Status::Warning
    } else {
        Status::Ok
    };
    (status, Some(days))
}

/// Kleinste Warnstufe, die `days` unterschritten hat.
pub fn crossed_threshold(days: i64, warn_days: &[i64]) -> Option<i64> {
    warn_days.iter().copied().filter(|t| days <= *t).min()
}

#[derive(sqlx::FromRow)]
struct EndpointRow {
    id: i64,
    name: String,
    host: String,
    port: i64,
    sni: String,
    protocol: String,
    verify_chain: i64,
    custom_ca_pem: Option<String>,
    warn_days: String,
    check_interval_seconds: i64,
    timeout_ms: i64,
    notified_threshold_days: Option<i64>,
    last_not_after: Option<String>,
}

/// Prüft einen Endpunkt, speichert das Ergebnis und aktualisiert Alerts.
pub async fn check_endpoint(app: &AppState, id: i64) -> Result<Option<ProbeResult>, sqlx::Error> {
    let row: Option<EndpointRow> = sqlx::query_as(
        "SELECT id, name, host, port, sni, protocol, verify_chain, custom_ca_pem, warn_days, check_interval_seconds,
                timeout_ms, notified_threshold_days, last_not_after FROM tls_endpoints WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let Some(ep) = row else {
        return Ok(None);
    };
    let target = Target {
        host: ep.host.clone(),
        port: u16::try_from(ep.port).unwrap_or(443),
        sni: ep.sni.clone(),
        protocol: Protocol::parse(&ep.protocol).unwrap_or(Protocol::Tls),
        custom_ca_pem: ep.custom_ca_pem.clone(),
        timeout: Duration::from_millis(u64::try_from(ep.timeout_ms).unwrap_or(10_000)),
    };
    let result = probe(&target).await;
    let now = Utc::now();
    let warn: Vec<i64> = serde_json::from_str(&ep.warn_days).unwrap_or_else(|_| vec![30, 14, 3]);
    let (status, days) = evaluate(&result, &warn, ep.verify_chain != 0, now);
    let leaf = result.leaf.as_ref();

    sqlx::query(
        "INSERT INTO tls_checks (endpoint_id, checked_at, reachable, chain_valid, hostname_matches, error, latency_ms,
            tls_version, subject, issuer, san, serial_hex, fingerprint_sha256, not_before, not_after)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(ep.id)
    .bind(db::ts(now))
    .bind(result.reachable)
    .bind(result.chain_valid)
    .bind(result.hostname_matches)
    .bind(result.error.as_ref().or(result.chain_error.as_ref()))
    .bind(result.latency_ms)
    .bind(&result.tls_version)
    .bind(leaf.map(|l| l.subject.clone()))
    .bind(leaf.map(|l| l.issuer.clone()))
    .bind(leaf.map(|l| json!(l.san).to_string()))
    .bind(leaf.map(|l| l.serial_hex.clone()))
    .bind(leaf.map(|l| l.fingerprint_sha256.clone()))
    .bind(leaf.map(|l| db::ts(l.not_before)))
    .bind(leaf.map(|l| db::ts(l.not_after)))
    .execute(&app.db)
    .await?;

    let new_not_after = leaf.map(|l| db::ts(l.not_after));
    // Neues Zertifikat (anderes Ablaufdatum) setzt die Warnstufen zurück.
    let mut notified = ep.notified_threshold_days;
    if new_not_after.is_some() && new_not_after != ep.last_not_after {
        notified = None;
    }

    let fp = |kind: &str| format!("tls:{}:{kind}", ep.id);
    let label = format!("{} ({}:{})", ep.name, ep.host, ep.port);
    let labels = json!({ "endpoint_id": ep.id, "host": ep.host, "port": ep.port });

    match status {
        Status::Unreachable => {
            app.alerts
                .fire(
                    AlertSpec::new(
                        "tls",
                        ep.id,
                        fp("unreachable"),
                        Severity::Warning,
                        format!("TLS-Endpunkt nicht erreichbar: {label}"),
                    )
                    .message(result.error.clone().unwrap_or_default())
                    .labels(labels.clone()),
                    false,
                )
                .await?;
        }
        _ => {
            app.alerts.resolve(&fp("unreachable")).await?;
        }
    }
    if status == Status::Invalid {
        let msg = match (result.chain_valid, result.hostname_matches) {
            (Some(false), _) => format!(
                "Kette ungültig: {}",
                result.chain_error.clone().unwrap_or_default()
            ),
            (_, Some(false)) => "Der Hostname ist nicht im Zertifikat enthalten.".to_string(),
            _ => String::new(),
        };
        app.alerts
            .fire(
                AlertSpec::new(
                    "tls",
                    ep.id,
                    fp("invalid"),
                    Severity::Critical,
                    format!("Zertifikat ungültig: {label}"),
                )
                .message(msg)
                .labels(labels.clone()),
                false,
            )
            .await?;
    } else if status != Status::Unreachable {
        app.alerts.resolve(&fp("invalid")).await?;
    }

    match (status, days) {
        (Status::Expired, Some(d)) => {
            if notified != Some(0) {
                app.alerts
                    .fire(
                        AlertSpec::new(
                            "tls",
                            ep.id,
                            fp("expiry"),
                            Severity::Critical,
                            format!("Zertifikat abgelaufen: {label}"),
                        )
                        .message(format!("Abgelaufen seit {} Tagen.", -d))
                        .labels(labels.clone()),
                        true,
                    )
                    .await?;
                notified = Some(0);
            }
        }
        (Status::Unreachable, _) => {}
        (_, Some(d)) => match crossed_threshold(d, &warn) {
            Some(t) => {
                if notified.is_none_or(|n| t < n) {
                    let min = warn.iter().copied().min().unwrap_or(3);
                    let sev = if t <= min {
                        Severity::Critical
                    } else {
                        Severity::Warning
                    };
                    app.alerts
                        .fire(
                            AlertSpec::new(
                                "tls",
                                ep.id,
                                fp("expiry"),
                                sev,
                                format!("Zertifikat läuft in {d} Tagen ab: {label}"),
                            )
                            .message(format!(
                                "Gültig bis {}.",
                                leaf.map(|l| l.not_after.format("%d.%m.%Y").to_string())
                                    .unwrap_or_default()
                            ))
                            .labels(labels.clone()),
                            true,
                        )
                        .await?;
                    notified = Some(t);
                }
            }
            None => {
                app.alerts.resolve(&fp("expiry")).await?;
                notified = None;
            }
        },
        _ => {}
    }

    let next = db::ts(now + chrono::Duration::seconds(ep.check_interval_seconds));
    sqlx::query(
        "UPDATE tls_endpoints SET last_checked_at = ?, next_check_at = ?, last_status = ?, last_not_after = COALESCE(?, last_not_after),
            last_error = ?, notified_threshold_days = ? WHERE id = ?",
    )
    .bind(db::ts(now))
    .bind(next)
    .bind(status.as_str())
    .bind(new_not_after)
    .bind(result.error.as_ref().or(result.chain_error.as_ref()))
    .bind(notified)
    .bind(ep.id)
    .execute(&app.db)
    .await?;
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(days: i64, chain: Option<bool>, host_ok: bool) -> ProbeResult {
        let now = Utc::now();
        ProbeResult {
            reachable: true,
            chain_valid: chain,
            chain_error: None,
            hostname_matches: Some(host_ok),
            error: None,
            latency_ms: 5,
            tls_version: None,
            leaf: Some(CertInfo {
                subject: String::new(),
                issuer: String::new(),
                san: vec![],
                serial_hex: String::new(),
                fingerprint_sha256: String::new(),
                not_before: now - chrono::Duration::days(10),
                not_after: now + chrono::Duration::days(days) + chrono::Duration::hours(1),
            }),
        }
    }

    #[test]
    fn evaluation() {
        let w = [30, 14, 3];
        let now = Utc::now();
        assert_eq!(
            evaluate(&result(60, Some(true), true), &w, true, now).0,
            Status::Ok
        );
        assert_eq!(
            evaluate(&result(20, Some(true), true), &w, true, now).0,
            Status::Warning
        );
        assert_eq!(
            evaluate(&result(2, Some(true), true), &w, true, now).0,
            Status::Critical
        );
        assert_eq!(
            evaluate(&result(-1, Some(true), true), &w, true, now).0,
            Status::Expired
        );
        assert_eq!(
            evaluate(&result(60, Some(false), true), &w, true, now).0,
            Status::Invalid
        );
        assert_eq!(
            evaluate(&result(60, Some(false), true), &w, false, now).0,
            Status::Ok
        );
        assert_eq!(
            evaluate(&result(60, Some(true), false), &w, true, now).0,
            Status::Invalid
        );
        let mut down = result(60, None, true);
        down.reachable = false;
        assert_eq!(evaluate(&down, &w, true, now).0, Status::Unreachable);
    }

    #[test]
    fn thresholds() {
        let w = [30, 14, 3];
        assert_eq!(crossed_threshold(40, &w), None);
        assert_eq!(crossed_threshold(30, &w), Some(30));
        assert_eq!(crossed_threshold(13, &w), Some(14));
        assert_eq!(crossed_threshold(1, &w), Some(3));
    }

    #[test]
    fn hostnames() {
        let names = vec![
            "example.org".to_string(),
            "*.example.org".to_string(),
            "10.0.0.1".to_string(),
        ];
        assert!(hostname_matches("example.org", &names));
        assert!(hostname_matches("WWW.example.org", &names));
        assert!(!hostname_matches("a.b.example.org", &names));
        assert!(!hostname_matches("example.com", &names));
        assert!(hostname_matches("10.0.0.1", &names));
        assert!(!hostname_matches("10.0.0.2", &names));
    }

    #[test]
    fn ldap_ber() {
        let req = ldap_starttls_request();
        assert_eq!(req[0], 0x30);
        assert_eq!(req[1] as usize, req.len() - 2);
        assert_eq!(&req[req.len() - 22..], LDAP_STARTTLS_OID);
        // messageID 1, ExtendedResponse, resultCode success (0)
        let ok = [
            0x02, 0x01, 0x01, 0x78, 0x07, 0x0a, 0x01, 0x00, 0x04, 0x00, 0x04, 0x00,
        ];
        assert_eq!(ldap_result_code(&ok), Ok(0));
        let fail = [
            0x02, 0x01, 0x01, 0x78, 0x07, 0x0a, 0x01, 0x02, 0x04, 0x00, 0x04, 0x00,
        ];
        assert_eq!(ldap_result_code(&fail), Ok(2));
        assert!(ldap_result_code(&[0x02, 0x01]).is_err());
    }

    #[test]
    fn pem_parsing() {
        let pem = "-----BEGIN CERTIFICATE-----\nAAEC\n-----END CERTIFICATE-----\n";
        let mut c = std::io::Cursor::new(pem.as_bytes());
        let certs = rustls_pemfile_certs(&mut c).unwrap();
        assert_eq!(certs.len(), 1);
        assert_eq!(certs[0].as_ref(), &[0, 1, 2]);
    }
}
