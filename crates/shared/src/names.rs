//! Validierte Bezeichner, die über die IPC-Grenze gehen.
//!
//! Jeder Typ prüft seine Regeln in `TryFrom<String>` und wird über
//! `#[serde(try_from = "String")]` deserialisiert. Ein `UnitName`, den der
//! Agent aus einem Frame liest, enthält also garantiert keine Pfadtrenner,
//! keine führenden Bindestriche (Optionen) und keine Steuerzeichen. Der Agent
//! muss das nicht noch einmal prüfen, wohl aber seine eigenen Allowlists
//! anwenden.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::NameError;

macro_rules! string_newtype {
    ($(#[$meta:meta])* $name:ident, $kind:literal, $validate:path) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            pub const KIND: &'static str = $kind;

            pub fn parse(value: impl Into<String>) -> Result<Self, NameError> {
                let value = value.into();
                $validate(&value).map_err(|reason| NameError::new($kind, reason))?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }

            pub fn into_inner(self) -> String {
                self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = NameError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::parse(value)
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> String {
                value.0
            }
        }

        impl FromStr for $name {
            type Err = NameError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::parse(s)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

// ---------------------------------------------------------------------------
// Systemd-Units
// ---------------------------------------------------------------------------

/// Unit-Typen, die OpsPulse anzeigen und steuern darf.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    Service,
    Timer,
    Socket,
    Target,
    Path,
    Mount,
}

impl UnitKind {
    pub const ALL: [UnitKind; 6] = [
        Self::Service,
        Self::Timer,
        Self::Socket,
        Self::Target,
        Self::Path,
        Self::Mount,
    ];

    pub fn suffix(self) -> &'static str {
        match self {
            Self::Service => "service",
            Self::Timer => "timer",
            Self::Socket => "socket",
            Self::Target => "target",
            Self::Path => "path",
            Self::Mount => "mount",
        }
    }

    pub fn from_suffix(suffix: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.suffix() == suffix)
    }
}

fn validate_unit_name(v: &str) -> Result<(), String> {
    if v.is_empty() || v.len() > 255 {
        return Err("length must be between 1 and 255".into());
    }
    if v.starts_with(['-', '.', '@']) {
        return Err("must not start with '-', '.' or '@'".into());
    }
    if let Some(c) = v
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_' | '.' | '\\' | '@')))
    {
        return Err(format!("character {c:?} is not allowed"));
    }
    if v.matches('@').count() > 1 {
        return Err("at most one '@' is allowed".into());
    }
    let (stem, suffix) = v.rsplit_once('.').ok_or("missing unit type suffix")?;
    if stem.is_empty() || stem.ends_with('.') {
        return Err("empty unit name".into());
    }
    if UnitKind::from_suffix(suffix).is_none() {
        return Err(format!("unit type '.{suffix}' is not supported"));
    }
    Ok(())
}

string_newtype!(
    /// Vollständiger Systemd-Unit-Name, z. B. `caddy.service` oder
    /// `backup@daily.timer`.
    UnitName,
    "unit name",
    validate_unit_name
);

impl UnitName {
    pub fn kind(&self) -> UnitKind {
        // Die Validierung garantiert ein bekanntes Suffix.
        let suffix = self.0.rsplit_once('.').map(|(_, s)| s).unwrap_or_default();
        UnitKind::from_suffix(suffix).unwrap_or(UnitKind::Service)
    }

    /// Template ohne Instanz (`foo@.service`). Lässt sich nicht starten.
    pub fn is_template(&self) -> bool {
        self.0.contains("@.")
    }
}

// ---------------------------------------------------------------------------
// Linux-Benutzer und Geltungsbereich
// ---------------------------------------------------------------------------

fn validate_linux_user(v: &str) -> Result<(), String> {
    let mut chars = v.chars();
    let first = chars.next().ok_or("must not be empty")?;
    if v.len() > 32 {
        return Err("at most 32 characters".into());
    }
    if !(first.is_ascii_lowercase() || first == '_') {
        return Err("must start with a lowercase letter or '_'".into());
    }
    if let Some(c) =
        chars.find(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-')))
    {
        return Err(format!("character {c:?} is not allowed"));
    }
    Ok(())
}

string_newtype!(
    /// Linux-Benutzername nach der konservativen POSIX-/shadow-utils-Regel.
    LinuxUserName,
    "user name",
    validate_linux_user
);

/// Geltungsbereich für Systemd- und Quadlet-Operationen.
///
/// `User` steht für rootless Podman: Quadlets unter
/// `~user/.config/containers/systemd/`, Units im User-Manager des Benutzers
/// (setzt `loginctl enable-linger` voraus).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Scope {
    System,
    User { user: LinuxUserName },
}

// ---------------------------------------------------------------------------
// Quadlets
// ---------------------------------------------------------------------------

/// Quadlet-Dateitypen von Podman.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuadletKind {
    Container,
    Network,
    Volume,
    Pod,
    Kube,
    Image,
    Build,
}

impl QuadletKind {
    pub const ALL: [QuadletKind; 7] = [
        Self::Container,
        Self::Network,
        Self::Volume,
        Self::Pod,
        Self::Kube,
        Self::Image,
        Self::Build,
    ];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Container => "container",
            Self::Network => "network",
            Self::Volume => "volume",
            Self::Pod => "pod",
            Self::Kube => "kube",
            Self::Image => "image",
            Self::Build => "build",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.extension() == ext)
    }

    /// Suffix, das der Quadlet-Generator an den Service-Namen hängt.
    fn service_suffix(self) -> &'static str {
        match self {
            Self::Container | Self::Kube => "",
            Self::Network => "-network",
            Self::Volume => "-volume",
            Self::Pod => "-pod",
            Self::Image => "-image",
            Self::Build => "-build",
        }
    }
}

const QUADLET_STEM_MAX: usize = 200;

fn validate_quadlet_file(v: &str) -> Result<(), String> {
    let (stem, ext) = v.rsplit_once('.').ok_or("missing file extension")?;
    if QuadletKind::from_extension(ext).is_none() {
        return Err(format!("'.{ext}' is not a quadlet file type"));
    }
    if stem.is_empty() || stem.len() > QUADLET_STEM_MAX {
        return Err(format!(
            "name must be between 1 and {QUADLET_STEM_MAX} characters"
        ));
    }
    if stem.starts_with(['-', '.', '@']) {
        return Err("must not start with '-', '.' or '@'".into());
    }
    if let Some(c) = stem
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@')))
    {
        return Err(format!("character {c:?} is not allowed"));
    }
    if stem.matches('@').count() > 1 {
        return Err("at most one '@' is allowed".into());
    }
    Ok(())
}

string_newtype!(
    /// Dateiname einer Quadlet-Datei ohne Verzeichnis, z. B. `web.container`.
    QuadletFileName,
    "quadlet file name",
    validate_quadlet_file
);

impl QuadletFileName {
    pub fn kind(&self) -> QuadletKind {
        let ext = self.0.rsplit_once('.').map(|(_, e)| e).unwrap_or_default();
        QuadletKind::from_extension(ext).unwrap_or(QuadletKind::Container)
    }

    pub fn stem(&self) -> &str {
        self.0.rsplit_once('.').map(|(s, _)| s).unwrap_or(&self.0)
    }

    /// Name des Services, den der Quadlet-Generator erzeugt
    /// (`web.container` -> `web.service`, `app.network` -> `app-network.service`).
    ///
    /// Gilt nicht, wenn die Datei `ServiceName=` setzt. Der Agent liest das
    /// beim Auflisten aus und meldet dann den tatsächlichen Namen.
    pub fn default_service_name(&self) -> UnitName {
        // Der Stamm erfüllt bereits alle Regeln eines Unit-Namens und ist
        // höchstens 200 Zeichen lang, das Ergebnis also höchstens 216.
        UnitName(format!(
            "{}{}.service",
            self.stem(),
            self.kind().service_suffix()
        ))
    }
}

// ---------------------------------------------------------------------------
// Pfade, Hashes, Journal-Cursor
// ---------------------------------------------------------------------------

fn validate_absolute_path(v: &str) -> Result<(), String> {
    if v.len() > 4096 {
        return Err("longer than 4096 bytes".into());
    }
    let rest = v.strip_prefix('/').ok_or("must be absolute")?;
    if rest.is_empty() {
        return Err("the root directory itself is not allowed".into());
    }
    if v.chars().any(|c| c.is_control()) {
        return Err("control characters are not allowed".into());
    }
    for segment in rest.split('/') {
        match segment {
            "" => return Err("empty path segment ('//' or trailing '/')".into()),
            "." | ".." => return Err("'.' and '..' are not allowed".into()),
            _ => {}
        }
    }
    Ok(())
}

string_newtype!(
    /// Normalisierter absoluter Pfad ohne `.`/`..`-Segmente.
    ///
    /// Der Agent gleicht ihn zusätzlich gegen seine Allowlist ab und öffnet
    /// Dateien ohne Symlink-Verfolgung am letzten Segment.
    AbsolutePath,
    "absolute path",
    validate_absolute_path
);

fn validate_sha256_hex(v: &str) -> Result<(), String> {
    if v.len() != 64 || !v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("expected 64 lowercase hex characters".into());
    }
    Ok(())
}

string_newtype!(
    /// SHA-256-Digest als Kleinbuchstaben-Hex.
    Sha256Hex,
    "sha256 digest",
    validate_sha256_hex
);

impl Sha256Hex {
    pub fn digest(data: impl AsRef<[u8]>) -> Self {
        Self(hex::encode(Sha256::digest(data.as_ref())))
    }
}

fn validate_journal_cursor(v: &str) -> Result<(), String> {
    if v.is_empty() || v.len() > 1024 {
        return Err("length must be between 1 and 1024".into());
    }
    if !v.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("only printable ASCII is allowed".into());
    }
    Ok(())
}

string_newtype!(
    /// Undurchsichtiger Cursor von `systemd-journald`.
    JournalCursor,
    "journal cursor",
    validate_journal_cursor
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_names() {
        for ok in [
            "caddy.service",
            "backup@daily.timer",
            "foo@.service",
            "dev-disk-by\\x2duuid.mount",
            "podman.socket",
            "multi-user.target",
        ] {
            assert!(UnitName::parse(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "caddy",
            "-caddy.service",
            ".service",
            "../etc/passwd.service",
            "foo bar.service",
            "foo;rm.service",
            "foo.scope",
            "a@b@c.service",
            "foo.service\n",
        ] {
            assert!(UnitName::parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(UnitName::parse("x.timer").unwrap().kind(), UnitKind::Timer);
        assert!(UnitName::parse("foo@.service").unwrap().is_template());
    }

    #[test]
    fn unit_name_is_validated_on_deserialize() {
        let err = serde_json::from_str::<UnitName>(r#""--now.service""#);
        assert!(err.is_err());
        let ok: UnitName = serde_json::from_str(r#""caddy.service""#).unwrap();
        assert_eq!(ok.as_str(), "caddy.service");
    }

    #[test]
    fn linux_users() {
        assert!(LinuxUserName::parse("opspulse").is_ok());
        assert!(LinuxUserName::parse("_svc-1").is_ok());
        assert!(LinuxUserName::parse("Root").is_err());
        assert!(LinuxUserName::parse("1abc").is_err());
        assert!(LinuxUserName::parse("a/b").is_err());
        assert!(LinuxUserName::parse("a".repeat(33)).is_err());
    }

    #[test]
    fn quadlet_names_and_services() {
        let cases = [
            ("web.container", "web.service"),
            ("app.network", "app-network.service"),
            ("data.volume", "data-volume.service"),
            ("stack.pod", "stack-pod.service"),
            ("k.kube", "k.service"),
            ("base.image", "base-image.service"),
            ("site.build", "site-build.service"),
        ];
        for (file, service) in cases {
            let q = QuadletFileName::parse(file).unwrap();
            assert_eq!(q.default_service_name().as_str(), service);
            // Der erzeugte Name muss auch die eigene Validierung bestehen.
            assert!(UnitName::parse(service).is_ok());
        }
        for bad in [
            "web.service",
            "../web.container",
            ".web.container",
            "web",
            "a b.pod",
        ] {
            assert!(QuadletFileName::parse(bad).is_err(), "{bad}");
        }
        let long = format!("{}.network", "a".repeat(QUADLET_STEM_MAX));
        let q = QuadletFileName::parse(long).unwrap();
        assert!(UnitName::parse(q.default_service_name().into_inner()).is_ok());
    }

    #[test]
    fn absolute_paths() {
        assert!(AbsolutePath::parse("/etc/caddy/Caddyfile").is_ok());
        for bad in [
            "etc/x",
            "/",
            "/etc/../shadow",
            "/etc/./x",
            "/etc//x",
            "/etc/x/",
            "/etc/\u{0}x",
        ] {
            assert!(AbsolutePath::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn sha256() {
        let d = Sha256Hex::digest(b"abc");
        assert_eq!(
            d.as_str(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(Sha256Hex::parse("ABC").is_err());
        assert!(Sha256Hex::parse(d.as_str().to_uppercase()).is_err());
    }
}
