//! Paketupdates (dnf4, dnf5, apt) und Reboot-Bedarf.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::Path;

use chrono::Utc;
use opspulse_shared::model::host::DistroFamily;
use opspulse_shared::model::packages::{
    PackageManager, PendingUpdate, RebootReason, RebootStatus, UpdateReport,
};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::exec::{Cmd, Output, which};
use crate::host;

const KNOWN_ARCHES: [&str; 12] = [
    "x86_64", "noarch", "aarch64", "i686", "i386", "i586", "ppc64le", "s390x", "src", "armv7hl",
    "armhfp", "riscv64",
];

fn is_arch(s: &str) -> bool {
    KNOWN_ARCHES.contains(&s)
}

// --- Versionsvergleich -----------------------------------------------------------------

/// Vergleicht Versionen nach dem Schema von `rpmvercmp`: abwechselnd
/// Ziffern- und Buchstabenblöcke, Trennzeichen zählen nicht, Zahlen sind
/// neuer als Buchstaben. Passt auf RHEL-Kernel (`5.14.0-503.15.1.el9_5.x86_64`)
/// und Debian-Kernel (`6.12.57+deb13-amd64`).
pub fn version_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        while a.first().is_some_and(|c| !c.is_ascii_alphanumeric()) {
            a = &a[1..];
        }
        while b.first().is_some_and(|c| !c.is_ascii_alphanumeric()) {
            b = &b[1..];
        }
        match (a.is_empty(), b.is_empty()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            _ => {}
        }
        let numeric = a[0].is_ascii_digit();
        let take = |s: &mut &[u8]| -> Vec<u8> {
            let n = s
                .iter()
                .take_while(|c| {
                    if numeric {
                        c.is_ascii_digit()
                    } else {
                        c.is_ascii_alphabetic()
                    }
                })
                .count();
            let seg = s[..n].to_vec();
            *s = &s[n..];
            seg
        };
        let seg_a = take(&mut a);
        let seg_b = take(&mut b);
        if seg_b.is_empty() {
            return if numeric {
                Ordering::Greater
            } else {
                Ordering::Less
            };
        }
        let ord = if numeric {
            let sa = strip_zeros(&seg_a);
            let sb = strip_zeros(&seg_b);
            sa.len().cmp(&sb.len()).then_with(|| sa.cmp(sb))
        } else {
            seg_a.cmp(&seg_b)
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
}

fn strip_zeros(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|c| **c == b'0').count();
    &s[n..]
}

/// Kernel-Variante (`generic`, `cloud-amd64`, `+debug`, ...). Nur Kernel
/// derselben Variante sind für den Vergleich mit dem laufenden relevant.
pub fn kernel_flavor(release: &str) -> String {
    let dashed: Vec<&str> = release
        .split('-')
        .skip(1)
        .filter(|t| !t.starts_with(|c: char| c.is_ascii_digit()))
        .collect();
    let plus = release
        .rsplit_once('+')
        .map(|(_, p)| p)
        .filter(|p| !is_debian_revision(p) && !p.contains('-'))
        .unwrap_or_default();
    format!("{}+{}", dashed.join("-"), plus)
}

/// `deb13` aus `6.12.57+deb13-amd64` ist eine Debian-Revision, keine Variante.
fn is_debian_revision(s: &str) -> bool {
    s.strip_prefix("deb")
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// Neuester installierter Kernel gleicher Variante, falls er neuer ist als der laufende.
pub fn newer_kernel<'a>(running: &str, installed: &'a [String]) -> Option<&'a String> {
    let flavor = kernel_flavor(running);
    installed
        .iter()
        .filter(|k| kernel_flavor(k) == flavor)
        .max_by(|a, b| version_cmp(a, b))
        .filter(|k| version_cmp(k, running) == Ordering::Greater)
}

fn installed_kernels() -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir("/boot")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = name.strip_prefix("vmlinuz-")?;
            (!rel.contains("rescue")).then(|| rel.to_string())
        })
        .collect();
    if found.is_empty() {
        found = std::fs::read_dir("/lib/modules")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join("modules.dep").exists())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
    }
    found
}

// --- apt ---------------------------------------------------------------------------------

/// Parst `apt list --upgradable`.
pub fn parse_apt_upgradable(text: &str) -> Vec<PendingUpdate> {
    text.lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let (name, suites) = it.next()?.split_once('/')?;
            let available = it.next()?.to_string();
            let arch = it.next()?.to_string();
            let installed = line
                .split_once("[upgradable from:")
                .map(|(_, r)| r.trim().trim_end_matches(']').trim().to_string())
                .filter(|v| !v.is_empty());
            Some(PendingUpdate {
                name: name.to_string(),
                arch: Some(arch),
                installed_version: installed,
                available_version: available,
                repository: Some(suites.to_string()),
                security: suites.split(',').any(|s| s.ends_with("-security")),
                advisory: None,
                severity: None,
            })
        })
        .collect()
}

// --- dnf ---------------------------------------------------------------------------------

/// `dnf --version`: dnf5 meldet sich mit `dnf5 version ...`.
pub fn is_dnf5(version_output: &str) -> bool {
    version_output
        .lines()
        .next()
        .is_some_and(|l| l.trim_start().starts_with("dnf5"))
}

fn split_name_arch(token: &str) -> Option<(&str, &str)> {
    let (name, arch) = token.rsplit_once('.')?;
    (is_arch(arch) && !name.is_empty()).then_some((name, arch))
}

/// Parst `dnf -q check-update` (dnf4: `name.arch version repo`, dnf5 auch
/// `name arch version repo`). Zeilen unter „Obsoleting Packages“ zählen nicht.
pub fn parse_dnf_check_update(text: &str) -> Vec<PendingUpdate> {
    let mut out = Vec::new();
    // dnf4 bricht lange Paketnamen um: Name allein, Version und Repo in der nächsten Zeile.
    let mut pending: Option<(String, String)> = None;
    for line in text.lines() {
        let t: Vec<&str> = line.split_whitespace().collect();
        if t.is_empty() {
            continue;
        }
        if line.trim_start().starts_with("Obsoleting Packages") {
            break;
        }
        let entry = if let (Some((name, arch)), true) = (pending.take(), t.len() == 2) {
            Some((name, arch, t[0], t[1]))
        } else if t.len() == 1 {
            if let Some((n, a)) = split_name_arch(t[0]) {
                pending = Some((n.to_string(), a.to_string()));
            }
            None
        } else if t.len() >= 3 {
            if let Some((n, a)) = split_name_arch(t[0]) {
                Some((n.to_string(), a.to_string(), t[1], t[2]))
            } else if is_arch(t[1]) && t.len() >= 4 {
                Some((t[0].to_string(), t[1].to_string(), t[2], t[3]))
            } else {
                None
            }
        } else {
            None
        };
        if let Some((name, arch, version, repo)) = entry {
            out.push(PendingUpdate {
                name,
                arch: Some(arch),
                installed_version: None,
                available_version: version.to_string(),
                repository: Some(repo.to_string()),
                security: false,
                advisory: None,
                severity: None,
            });
        }
    }
    out
}

/// Ein Eintrag aus `dnf updateinfo list --security`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Advisory {
    pub id: String,
    pub severity: Option<String>,
    pub name: String,
    pub arch: String,
    /// Version-Release ohne Epoch.
    pub version: String,
}

fn looks_like_advisory_id(t: &str) -> bool {
    t.starts_with(|c: char| c.is_ascii_uppercase())
        && t.contains('-')
        && (t.contains(':') || t.starts_with("FEDORA-"))
}

fn strip_epoch(v: &str) -> &str {
    match v.split_once(':') {
        Some((e, rest)) if e.bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => v,
    }
}

/// Zerlegt `name-[epoch:]version-release.arch`.
pub fn split_nevra(nevra: &str) -> Option<(String, String, String)> {
    let (rest, arch) = nevra.rsplit_once('.')?;
    if !is_arch(arch) {
        return None;
    }
    let (name_ver, release) = rest.rsplit_once('-')?;
    let (name, version) = name_ver.rsplit_once('-')?;
    Some((
        name.to_string(),
        format!("{}-{release}", strip_epoch(version)),
        arch.to_string(),
    ))
}

/// Parst `dnf updateinfo list --security` (dnf4 und dnf5).
pub fn parse_dnf_updateinfo(text: &str) -> Vec<Advisory> {
    text.lines()
        .filter_map(|line| {
            let t: Vec<&str> = line.split_whitespace().collect();
            let id = t.iter().find(|x| looks_like_advisory_id(x))?;
            let severity = t.iter().find_map(|x| {
                let base = x.split('/').next().unwrap_or_default();
                ["Critical", "Important", "Moderate", "Low"]
                    .iter()
                    .find(|s| s.eq_ignore_ascii_case(base))
                    .map(|s| s.to_string())
            });
            let (name, version, arch) = t
                .iter()
                .filter(|x| !looks_like_advisory_id(x))
                .find_map(|x| split_nevra(x))?;
            Some(Advisory {
                id: id.to_string(),
                severity,
                name,
                arch,
                version,
            })
        })
        .collect()
}

fn severity_rank(s: Option<&str>) -> u8 {
    match s {
        Some("Critical") => 4,
        Some("Important") => 3,
        Some("Moderate") => 2,
        Some("Low") => 1,
        _ => 0,
    }
}

/// Markiert Updates, für die ein Sicherheits-Advisory vorliegt, und wählt
/// bei mehreren Advisories das schwerste.
pub fn apply_advisories(updates: &mut [PendingUpdate], advisories: &[Advisory]) {
    let mut best: HashMap<(String, String, String), &Advisory> = HashMap::new();
    for a in advisories {
        let key = (a.name.clone(), a.arch.clone(), a.version.clone());
        let better = best.get(&key).is_none_or(|cur| {
            severity_rank(a.severity.as_deref()) > severity_rank(cur.severity.as_deref())
        });
        if better {
            best.insert(key, a);
        }
    }
    for u in updates {
        let key = (
            u.name.clone(),
            u.arch.clone().unwrap_or_default(),
            strip_epoch(&u.available_version).to_string(),
        );
        if let Some(a) = best.get(&key) {
            u.security = true;
            u.advisory = Some(a.id.clone());
            u.severity.clone_from(&a.severity);
        }
    }
}

/// Paketnamen aus der Ausgabe von `dnf needs-restarting -r`.
pub fn parse_needs_restarting(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("* "))
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

// --- Reboot ------------------------------------------------------------------------------

/// Fasst die Einzelbefunde zu Gründen zusammen.
pub fn reboot_reasons(
    running: &str,
    installed_kernels: &[String],
    reboot_required_flag: bool,
    core_packages: Vec<String>,
) -> Vec<RebootReason> {
    let mut reasons = Vec::new();
    if let Some(k) = newer_kernel(running, installed_kernels) {
        reasons.push(RebootReason::NewerKernel {
            running: running.to_string(),
            installed: k.clone(),
        });
    }
    if reboot_required_flag {
        reasons.push(RebootReason::RebootRequiredFlag);
    }
    if !core_packages.is_empty() {
        reasons.push(RebootReason::CorePackagesUpdated {
            packages: core_packages,
        });
    }
    reasons
}

fn read_reboot_packages() -> Vec<String> {
    let mut pkgs: Vec<String> = std::fs::read_to_string("/var/run/reboot-required.pkgs")
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    pkgs.sort();
    pkgs.dedup();
    pkgs
}

async fn dnf_core_packages(cfg: &Config) -> Vec<String> {
    let Ok(out) = Cmd::new("dnf", cfg.limits.command_timeout())
        .args(["-q", "--cacheonly", "needs-restarting", "-r"])
        .run()
        .await
    else {
        return Vec::new();
    };
    // Exit 1: Neustart nötig. Bei fehlendem Plugin endet der Aufruf ebenfalls
    // mit 1, dann fehlt aber die Paketliste.
    if out.status == Some(1) {
        parse_needs_restarting(&out.stdout_text())
    } else {
        Vec::new()
    }
}

pub async fn reboot_status(cfg: &Config) -> Result<RebootStatus> {
    let running = host::kernel_release();
    let flag = Path::new("/var/run/reboot-required").exists();
    let triggering_packages = if flag {
        read_reboot_packages()
    } else {
        Vec::new()
    };
    let installed = tokio::task::spawn_blocking(installed_kernels)
        .await
        .map_err(|e| Error::internal(format!("kernel scan failed: {e}")))?;
    let core = if host::family() == DistroFamily::RedHat && which("dnf").is_some() {
        dnf_core_packages(cfg).await
    } else {
        Vec::new()
    };
    let reasons = reboot_reasons(&running, &installed, flag, core);
    Ok(RebootStatus {
        required: !reasons.is_empty(),
        reasons,
        running_kernel: running,
        triggering_packages,
        checked_at: Utc::now(),
    })
}

// --- Update-Prüfung ----------------------------------------------------------------------

pub fn pick_manager(family: DistroFamily, has_apt: bool, has_dnf: bool) -> Option<PackageManager> {
    match family {
        DistroFamily::Debian if has_apt => Some(PackageManager::Apt),
        DistroFamily::RedHat if has_dnf => Some(PackageManager::Dnf),
        DistroFamily::Other | DistroFamily::Debian | DistroFamily::RedHat => {
            if has_apt {
                Some(PackageManager::Apt)
            } else if has_dnf {
                Some(PackageManager::Dnf)
            } else {
                None
            }
        }
    }
}

fn failed(what: &str, out: &Output) -> Error {
    Error::command_failed(
        format!("{what} failed: {}", out.combined_text().trim()),
        Some(serde_json::json!({ "exit_code": out.status })),
    )
}

async fn apt_updates(cfg: &Config, refresh: bool) -> Result<Vec<PendingUpdate>> {
    if refresh {
        let out = Cmd::new("apt-get", cfg.limits.long_command_timeout())
            .args(["-qq", "update"])
            .run()
            .await?;
        if !out.success() {
            return Err(failed("apt-get update", &out));
        }
    }
    let out = Cmd::new("apt", cfg.limits.command_timeout())
        .args(["list", "--upgradable"])
        .max_output(8 * 1024 * 1024)
        .run()
        .await?;
    if !out.success() {
        return Err(failed("apt list --upgradable", &out));
    }
    Ok(parse_apt_upgradable(&out.stdout_text()))
}

async fn dnf_updates(cfg: &Config, refresh: bool) -> Result<Vec<PendingUpdate>> {
    let dnf5 = match Cmd::new("dnf", cfg.limits.command_timeout())
        .arg("--version")
        .run()
        .await
    {
        Ok(o) => is_dnf5(&o.stdout_text()),
        Err(e) => return Err(e.into()),
    };
    tracing::debug!(dnf5, "detected dnf generation");
    if refresh {
        let out = Cmd::new("dnf", cfg.limits.long_command_timeout())
            .args(["-q", "makecache"])
            .run()
            .await?;
        if !out.success() {
            return Err(failed("dnf makecache", &out));
        }
    }
    // Ohne Aktualisierung nur aus dem Cache arbeiten: kein Netzzugriff.
    let mut base = vec!["-q".to_string()];
    if !refresh {
        base.push("--cacheonly".into());
    }
    let check = Cmd::new("dnf", cfg.limits.long_command_timeout())
        .args(base.clone())
        .arg("check-update")
        .max_output(8 * 1024 * 1024)
        .run()
        .await?;
    // Exit 100: Updates vorhanden, 0: keine, alles andere ist ein Fehler.
    let mut updates = match check.status {
        Some(0) => Vec::new(),
        Some(100) => parse_dnf_check_update(&check.stdout_text()),
        _ => {
            let hint = if check.combined_text().contains("Cache-only")
                || check.combined_text().contains("cacheonly")
            {
                " (no metadata cache yet; run once with refresh_metadata)"
            } else {
                ""
            };
            return Err(Error::command_failed(
                format!(
                    "dnf check-update failed{hint}: {}",
                    check.combined_text().trim()
                ),
                Some(serde_json::json!({ "exit_code": check.status })),
            ));
        }
    };
    if !updates.is_empty() {
        let info = Cmd::new("dnf", cfg.limits.command_timeout())
            .args(base)
            .args(["updateinfo", "list", "--security"])
            .max_output(8 * 1024 * 1024)
            .run()
            .await;
        match info {
            Ok(o) if o.success() => {
                apply_advisories(&mut updates, &parse_dnf_updateinfo(&o.stdout_text()));
            }
            Ok(o) => {
                tracing::warn!(status = ?o.status, "dnf updateinfo failed; security flags unknown")
            }
            Err(e) => tracing::warn!(error = %e, "dnf updateinfo failed; security flags unknown"),
        }
    }
    Ok(updates)
}

pub async fn update_check(cfg: &Config, refresh_metadata: bool) -> Result<UpdateReport> {
    let family = host::family();
    let manager = pick_manager(family, which("apt-get").is_some(), which("dnf").is_some())
        .ok_or_else(|| Error::unsupported("neither apt nor dnf is installed on this host"))?;
    let mut updates = match manager {
        PackageManager::Apt => apt_updates(cfg, refresh_metadata).await?,
        PackageManager::Dnf => dnf_updates(cfg, refresh_metadata).await?,
    };
    updates.sort_by(|a, b| a.name.cmp(&b.name).then(a.arch.cmp(&b.arch)));
    let security_count =
        u32::try_from(updates.iter().filter(|u| u.security).count()).unwrap_or(u32::MAX);
    Ok(UpdateReport {
        manager,
        checked_at: Utc::now(),
        metadata_refreshed: refresh_metadata,
        updates,
        security_count,
        reboot: reboot_status(cfg).await?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_ordering() {
        use Ordering::*;
        assert_eq!(
            version_cmp(
                "5.14.0-503.15.1.el9_5.x86_64",
                "5.14.0-427.13.1.el9_4.x86_64"
            ),
            Greater
        );
        assert_eq!(
            version_cmp(
                "5.14.0-503.15.1.el9_5.x86_64",
                "5.14.0-503.15.1.el9_5.x86_64"
            ),
            Equal
        );
        assert_eq!(
            version_cmp(
                "5.14.0-503.9.1.el9_5.x86_64",
                "5.14.0-503.15.1.el9_5.x86_64"
            ),
            Less
        );
        assert_eq!(
            version_cmp("6.12.57+deb13-amd64", "6.12.48+deb13-amd64"),
            Greater
        );
        assert_eq!(
            version_cmp("6.12.9+deb13-amd64", "6.12.57+deb13-amd64"),
            Less
        );
        assert_eq!(version_cmp("6.1.0-37-amd64", "6.12.57+deb13-amd64"), Less);
        assert_eq!(version_cmp("6.8.0-48-generic", "6.8.0-100-generic"), Less);
        assert_eq!(version_cmp("1.0", "1.0.1"), Less);
        assert_eq!(version_cmp("1.0a", "1.0"), Greater);
        assert_eq!(version_cmp("007", "7"), Equal);
    }

    #[test]
    fn flavors() {
        assert_eq!(kernel_flavor("5.14.0-503.15.1.el9_5.x86_64"), "+");
        assert_eq!(
            kernel_flavor("5.14.0-503.15.1.el9_5.x86_64+debug"),
            "+debug"
        );
        assert_eq!(kernel_flavor("6.12.57+deb13-amd64"), "amd64+");
        assert_eq!(kernel_flavor("6.12.57+deb13-cloud-amd64"), "cloud-amd64+");
        assert_eq!(kernel_flavor("6.8.0-48-generic"), "generic+");
    }

    #[test]
    fn newer_kernel_detection() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let rhel = v(&[
            "5.14.0-427.13.1.el9_4.x86_64",
            "5.14.0-503.15.1.el9_5.x86_64",
            "5.14.0-503.15.1.el9_5.x86_64+debug",
        ]);
        assert_eq!(
            newer_kernel("5.14.0-427.13.1.el9_4.x86_64", &rhel).map(String::as_str),
            Some("5.14.0-503.15.1.el9_5.x86_64")
        );
        assert_eq!(newer_kernel("5.14.0-503.15.1.el9_5.x86_64", &rhel), None);
        let deb = v(&[
            "6.12.48+deb13-amd64",
            "6.12.57+deb13-amd64",
            "6.12.99+deb13-cloud-amd64",
        ]);
        assert_eq!(
            newer_kernel("6.12.48+deb13-amd64", &deb).map(String::as_str),
            Some("6.12.57+deb13-amd64")
        );
        // Neuerer Kernel einer anderen Variante zählt nicht.
        assert_eq!(newer_kernel("6.12.57+deb13-amd64", &deb), None);
        assert_eq!(newer_kernel("6.12.57+deb13-amd64", &[]), None);
    }

    #[test]
    fn reasons_combine() {
        let kernels = vec!["6.12.57+deb13-amd64".to_string()];
        let r = reboot_reasons("6.12.48+deb13-amd64", &kernels, true, vec!["glibc".into()]);
        assert_eq!(r.len(), 3);
        assert!(matches!(r[0], RebootReason::NewerKernel { .. }));
        assert_eq!(r[1], RebootReason::RebootRequiredFlag);
        assert!(reboot_reasons("6.12.57+deb13-amd64", &kernels, false, vec![]).is_empty());
    }

    const APT: &str = "Listing...
base-files/stable-security 13.8+deb13u1 amd64 [upgradable from: 13.8]
libc6/stable-security,stable-updates 2.41-12+deb13u1 amd64 [upgradable from: 2.41-12]
tzdata/stable-updates 2025c-0+deb13u1 all [upgradable from: 2025b-4+deb13u1]
linux-image-amd64/noble-updates,noble-security 6.8.0-48.48 amd64 [upgradable from: 6.8.0-47.47]
";

    #[test]
    fn apt_output() {
        let u = parse_apt_upgradable(APT);
        assert_eq!(u.len(), 4);
        assert_eq!(u[0].name, "base-files");
        assert_eq!(u[0].available_version, "13.8+deb13u1");
        assert_eq!(u[0].installed_version.as_deref(), Some("13.8"));
        assert_eq!(u[0].arch.as_deref(), Some("amd64"));
        assert!(u[0].security);
        assert!(u[1].security, "one of several suites is -security");
        assert_eq!(
            u[1].repository.as_deref(),
            Some("stable-security,stable-updates")
        );
        assert!(!u[2].security);
        assert_eq!(u[2].arch.as_deref(), Some("all"));
        assert!(u[3].security);
        assert!(
            parse_apt_upgradable(
                "Listing... Done\nWARNING: apt does not have a stable CLI interface.\n"
            )
            .is_empty()
        );
    }

    const DNF4_CHECK: &str = "
kernel.x86_64                      5.14.0-503.15.1.el9_5     baseos
kernel-core.x86_64                 5.14.0-503.15.1.el9_5     baseos
openssl.x86_64                     1:3.2.2-6.el9_5           baseos
tzdata.noarch                      2024b-1.el9               appstream
very-long-package-name-that-wraps-the-column-width.x86_64
                                   2.0-1.el9                 epel
Obsoleting Packages
newpkg.x86_64                      1.0-1.el9                 baseos
    oldpkg.x86_64                  0.9-1.el9                 @baseos
";

    const DNF5_CHECK: &str = "Name                    Arch   Version                    Repository
kernel                  x86_64 5.14.0-503.15.1.el9_5      baseos
openssl                 x86_64 1:3.2.2-6.el9_5            baseos
tzdata                  noarch 2024b-1.el9                appstream
";

    #[test]
    fn dnf4_check_update() {
        let u = parse_dnf_check_update(DNF4_CHECK);
        assert_eq!(u.len(), 5);
        assert_eq!(u[0].name, "kernel");
        assert_eq!(u[0].arch.as_deref(), Some("x86_64"));
        assert_eq!(u[0].available_version, "5.14.0-503.15.1.el9_5");
        assert_eq!(u[0].repository.as_deref(), Some("baseos"));
        assert_eq!(u[2].available_version, "1:3.2.2-6.el9_5");
        assert_eq!(u[3].arch.as_deref(), Some("noarch"));
        assert_eq!(
            u[4].name,
            "very-long-package-name-that-wraps-the-column-width"
        );
        assert_eq!(u[4].repository.as_deref(), Some("epel"));
        assert!(
            !u.iter().any(|p| p.name == "newpkg"),
            "obsoletes are not updates"
        );
    }

    #[test]
    fn dnf5_check_update() {
        let u = parse_dnf_check_update(DNF5_CHECK);
        assert_eq!(u.len(), 3);
        assert_eq!(u[0].name, "kernel");
        assert_eq!(u[0].arch.as_deref(), Some("x86_64"));
        assert_eq!(u[1].available_version, "1:3.2.2-6.el9_5");
        assert_eq!(u[2].repository.as_deref(), Some("appstream"));
    }

    const UPDATEINFO4: &str = "RLSA-2024:9999 Important/Sec. kernel-5.14.0-503.15.1.el9_5.x86_64
RLSA-2025:0001 Moderate/Sec.  openssl-1:3.2.2-6.el9_5.x86_64
RLSA-2025:0002 Critical/Sec.  openssl-1:3.2.2-6.el9_5.x86_64
FEDORA-2024-abcdef0123 Low/Sec. foo-1.0-1.fc41.noarch
";
    const UPDATEINFO5: &str =
        "Name           Type     Severity  Package                                Issued
RLSA-2024:9999 security Important kernel-5.14.0-503.15.1.el9_5.x86_64   2024-12-02 10:00:00
";

    #[test]
    fn dnf_updateinfo_formats() {
        let a = parse_dnf_updateinfo(UPDATEINFO4);
        assert_eq!(a.len(), 4);
        assert_eq!(a[0].id, "RLSA-2024:9999");
        assert_eq!(a[0].severity.as_deref(), Some("Important"));
        assert_eq!(a[0].name, "kernel");
        assert_eq!(a[0].version, "5.14.0-503.15.1.el9_5");
        assert_eq!(a[1].version, "3.2.2-6.el9_5", "epoch is stripped");
        assert_eq!(a[3].id, "FEDORA-2024-abcdef0123");
        let b = parse_dnf_updateinfo(UPDATEINFO5);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].severity.as_deref(), Some("Important"));
        assert_eq!(b[0].arch, "x86_64");
    }

    #[test]
    fn advisories_mark_security_updates() {
        let mut updates = parse_dnf_check_update(DNF4_CHECK);
        apply_advisories(&mut updates, &parse_dnf_updateinfo(UPDATEINFO4));
        let kernel = &updates[0];
        assert!(kernel.security);
        assert_eq!(kernel.advisory.as_deref(), Some("RLSA-2024:9999"));
        let openssl = &updates[2];
        assert!(openssl.security);
        assert_eq!(
            openssl.severity.as_deref(),
            Some("Critical"),
            "worst advisory wins"
        );
        assert!(!updates[1].security);
        assert!(!updates[3].security);
    }

    #[test]
    fn nevra_split() {
        assert_eq!(
            split_nevra("kernel-core-5.14.0-503.15.1.el9_5.x86_64"),
            Some((
                "kernel-core".into(),
                "5.14.0-503.15.1.el9_5".into(),
                "x86_64".into()
            ))
        );
        assert_eq!(split_nevra("kernel-core"), None);
    }

    #[test]
    fn dnf_generation_detection() {
        assert!(is_dnf5(
            "dnf5 version 5.2.8.1\ndnf5 plugin API version 2.0\n"
        ));
        assert!(!is_dnf5(
            "4.14.0\n  Installed: dnf-0:4.14.0-9.el9.noarch at Wed 2024\n"
        ));
    }

    #[test]
    fn needs_restarting_output() {
        let text = "Core libraries or services have been updated since boot-up:\n  * kernel\n  * glibc\n  * systemd\n\nReboot is required to fully utilize these updates.\nMore information: https://access.redhat.com/solutions/27943\n";
        assert_eq!(
            parse_needs_restarting(text),
            vec!["kernel", "glibc", "systemd"]
        );
        assert!(parse_needs_restarting("No core libraries or services have been updated since boot-up.\nReboot should not be necessary.\n").is_empty());
    }

    #[test]
    fn manager_choice() {
        assert_eq!(
            pick_manager(DistroFamily::Debian, true, false),
            Some(PackageManager::Apt)
        );
        assert_eq!(
            pick_manager(DistroFamily::RedHat, false, true),
            Some(PackageManager::Dnf)
        );
        assert_eq!(
            pick_manager(DistroFamily::Other, false, true),
            Some(PackageManager::Dnf)
        );
        assert_eq!(pick_manager(DistroFamily::Debian, false, false), None);
    }
}
