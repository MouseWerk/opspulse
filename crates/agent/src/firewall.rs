//! Firewall: firewalld, ufw und nftables lesen.

use std::collections::{HashMap, HashSet};

use opspulse_shared::model::security::{
    FirewallBackend, FirewallBackendStatus, FirewallDetail, FirewallReport, FirewalldZone,
    NftChain, UfwRule,
};
use serde_json::Value;

use crate::config::Config;
use crate::error::Result;
use crate::exec::{Cmd, Output, which};

/// Obergrenze für Regeln, die ein nftables-Bericht enthält.
const MAX_NFT_RULES: usize = 5000;

// --- firewalld -------------------------------------------------------------------

/// Namen der aktiven Zonen aus `firewall-cmd --get-active-zones`
/// (Zonenname unverändert in der Zeile, Details eingerückt).
pub fn parse_active_zones(text: &str) -> HashSet<String> {
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with(char::is_whitespace))
        .map(|l| l.trim().to_string())
        .collect()
}

fn words(v: &str) -> Vec<String> {
    v.split_whitespace().map(str::to_string).collect()
}

/// Parst `firewall-cmd --list-all-zones`.
pub fn parse_firewalld_zones(
    text: &str,
    default_zone: &str,
    active: &HashSet<String>,
) -> Vec<FirewalldZone> {
    let mut zones: Vec<FirewalldZone> = Vec::new();
    // Schlüssel der laufenden mehrzeiligen Eigenschaft (Rich Rules, Forward-Ports).
    let mut multi: Option<&'static str> = None;
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let indented = line.starts_with(char::is_whitespace);
        if !indented {
            let (name, flags) = match line.split_once(" (") {
                Some((n, f)) => (n.trim(), f.trim_end_matches(')')),
                None => (line.trim(), ""),
            };
            zones.push(FirewalldZone {
                name: name.to_string(),
                active: active.contains(name) || flags.split(", ").any(|f| f == "active"),
                target: String::new(),
                interfaces: vec![],
                sources: vec![],
                services: vec![],
                ports: vec![],
                forward_ports: vec![],
                rich_rules: vec![],
                masquerade: false,
            });
            multi = None;
            continue;
        }
        let Some(zone) = zones.last_mut() else {
            continue;
        };
        // Eigenschaftszeilen sind mit zwei Leerzeichen eingerückt, Folgezeilen tiefer.
        let deep = line.starts_with('\t') || line.starts_with("    ");
        if deep {
            let item = line.trim().to_string();
            match multi {
                Some("rich rules") => zone.rich_rules.push(item),
                Some("forward-ports") => zone.forward_ports.push(item),
                _ => {}
            }
            continue;
        }
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        let value = value.trim();
        multi = None;
        match key {
            "target" => zone.target = value.to_string(),
            "interfaces" => zone.interfaces = words(value),
            "sources" => zone.sources = words(value),
            "services" => zone.services = words(value),
            "ports" => zone.ports = words(value),
            "masquerade" => zone.masquerade = value == "yes",
            "forward-ports" => {
                multi = Some("forward-ports");
                if !value.is_empty() {
                    zone.forward_ports.push(value.to_string());
                }
            }
            "rich rules" => {
                multi = Some("rich rules");
                if !value.is_empty() {
                    zone.rich_rules.push(value.to_string());
                }
            }
            _ => {}
        }
    }
    // Die Standardzone ist immer aktiv, auch ohne Schnittstelle.
    for z in &mut zones {
        if z.name == default_zone && !z.active && !z.interfaces.is_empty() {
            z.active = true;
        }
    }
    zones
}

async fn run_ok(cfg: &Config, program: &str, args: &[&str]) -> std::result::Result<Output, String> {
    match Cmd::new(program, cfg.limits.command_timeout())
        .args(args.iter().map(|a| a.to_string()))
        .max_output(4 * 1024 * 1024)
        .run()
        .await
    {
        Ok(o) if o.success() => Ok(o),
        Ok(o) => Err(format!(
            "{program} {} exited with status {:?}: {}",
            args.join(" "),
            o.status,
            o.combined_text().trim()
        )),
        Err(e) => Err(e.to_string()),
    }
}

async fn firewalld(cfg: &Config) -> FirewallBackendStatus {
    let mut st = FirewallBackendStatus {
        backend: FirewallBackend::Firewalld,
        installed: which("firewall-cmd").is_some(),
        active: false,
        detail: None,
        error: None,
    };
    if !st.installed {
        return st;
    }
    // Exit 252: der Daemon läuft nicht. Das ist ein Zustand, kein Fehler.
    match Cmd::new("firewall-cmd", cfg.limits.command_timeout())
        .arg("--state")
        .run()
        .await
    {
        Ok(o) if o.success() => st.active = true,
        Ok(_) => return st,
        Err(e) => {
            st.error = Some(e.to_string());
            return st;
        }
    }
    let result = async {
        let default = run_ok(cfg, "firewall-cmd", &["--get-default-zone"]).await?;
        let active = run_ok(cfg, "firewall-cmd", &["--get-active-zones"]).await?;
        let all = run_ok(cfg, "firewall-cmd", &["--list-all-zones"]).await?;
        let default_zone = default.stdout_text().trim().to_string();
        let zones = parse_firewalld_zones(
            &all.stdout_text(),
            &default_zone,
            &parse_active_zones(&active.stdout_text()),
        );
        Ok::<_, String>(FirewallDetail::Firewalld {
            default_zone,
            zones,
        })
    }
    .await;
    match result {
        Ok(d) => st.detail = Some(d),
        Err(e) => st.error = Some(e),
    }
    st
}

// --- ufw ---------------------------------------------------------------------------

/// `Default: deny (incoming), allow (outgoing), disabled (routed)`.
pub fn parse_ufw_defaults(text: &str) -> (String, String, String) {
    let mut incoming = String::new();
    let mut outgoing = String::new();
    let mut routed = String::new();
    if let Some(line) = text.lines().find_map(|l| l.strip_prefix("Default:")) {
        for part in line.split(',') {
            let part = part.trim();
            let Some((policy, rest)) = part.split_once(' ') else {
                continue;
            };
            match rest.trim().trim_matches(|c| c == '(' || c == ')') {
                "incoming" => incoming = policy.to_string(),
                "outgoing" => outgoing = policy.to_string(),
                "routed" => routed = policy.to_string(),
                _ => {}
            }
        }
    }
    (incoming, outgoing, routed)
}

pub fn ufw_is_active(text: &str) -> bool {
    text.lines()
        .any(|l| l.trim().eq_ignore_ascii_case("status: active"))
}

/// Parst `ufw status numbered`.
pub fn parse_ufw_rules(text: &str) -> Vec<UfwRule> {
    text.lines()
        .filter_map(|line| {
            let rest = line.trim_start().strip_prefix('[')?;
            let (num, rest) = rest.split_once(']')?;
            let number: u32 = num.trim().parse().ok()?;
            let cols: Vec<&str> = rest
                .split("  ")
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .collect();
            if cols.len() < 3 {
                return None;
            }
            let strip_v6 = |s: &str| -> (String, bool) {
                match s.strip_suffix("(v6)") {
                    Some(base) => (base.trim().to_string(), true),
                    None => (s.to_string(), false),
                }
            };
            let (to, to_v6) = strip_v6(cols[0]);
            let (from, from_v6) = strip_v6(cols[2]);
            let comment = cols
                .get(3)
                .and_then(|c| c.strip_prefix('#'))
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty());
            Some(UfwRule {
                number,
                to,
                action: cols[1].to_string(),
                from,
                ipv6: to_v6 || from_v6,
                comment,
            })
        })
        .collect()
}

async fn ufw(cfg: &Config) -> FirewallBackendStatus {
    let mut st = FirewallBackendStatus {
        backend: FirewallBackend::Ufw,
        installed: which("ufw").is_some(),
        active: false,
        detail: None,
        error: None,
    };
    if !st.installed {
        return st;
    }
    let verbose = match run_ok(cfg, "ufw", &["status", "verbose"]).await {
        Ok(o) => o.stdout_text(),
        Err(e) => {
            st.error = Some(e);
            return st;
        }
    };
    st.active = ufw_is_active(&verbose);
    if !st.active {
        return st;
    }
    match run_ok(cfg, "ufw", &["status", "numbered"]).await {
        Ok(o) => {
            let (default_incoming, default_outgoing, default_routed) = parse_ufw_defaults(&verbose);
            st.detail = Some(FirewallDetail::Ufw {
                default_incoming,
                default_outgoing,
                default_routed,
                rules: parse_ufw_rules(&o.stdout_text()),
            });
        }
        Err(e) => st.error = Some(e),
    }
    st
}

// --- nftables -----------------------------------------------------------------------

type ChainKey = (String, String, String);

/// Parst `nft -j list ruleset` (Ketten mit Hook, Priorität und Policy).
pub fn parse_nft_json(text: &str) -> std::result::Result<Vec<NftChain>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid nft JSON: {e}"))?;
    let items = v
        .get("nftables")
        .and_then(Value::as_array)
        .ok_or("nft JSON has no `nftables` array")?;
    let s = |c: &Value, k: &str| c.get(k).and_then(Value::as_str).map(str::to_string);
    Ok(items
        .iter()
        .filter_map(|item| item.get("chain"))
        .map(|c| NftChain {
            family: s(c, "family").unwrap_or_default(),
            table: s(c, "table").unwrap_or_default(),
            name: s(c, "name").unwrap_or_default(),
            hook: s(c, "hook"),
            priority: c
                .get("prio")
                .and_then(Value::as_i64)
                .and_then(|p| i32::try_from(p).ok()),
            policy: s(c, "policy"),
            rules: Vec::new(),
        })
        .collect())
}

fn has_tables(text: &str) -> bool {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| {
            v.get("nftables")?
                .as_array()
                .map(|a| a.iter().any(|i| i.get("table").is_some()))
        })
        .unwrap_or(false)
}

/// Regeln je Kette aus der Textform von `nft list ruleset`.
pub fn parse_nft_rules(text: &str) -> HashMap<ChainKey, Vec<String>> {
    const BLOCKS: [&str; 10] = [
        "table",
        "chain",
        "set",
        "map",
        "flowtable",
        "counter",
        "quota",
        "limit",
        "synproxy",
        "ct",
    ];
    let mut out: HashMap<ChainKey, Vec<String>> = HashMap::new();
    let mut table: Option<(String, String)> = None;
    let mut chain: Option<ChainKey> = None;
    let mut depth_other = 0usize;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if depth_other > 0 {
            // Nur eine alleinstehende `}` schließt einen Block: umbrochene
            // `elements = { a, b,\n c }`-Zeilen enden ebenfalls auf `}`.
            if line == "}" {
                depth_other -= 1;
            } else if line.ends_with('{') {
                depth_other += 1;
            }
            continue;
        }
        let first = line.split_whitespace().next().unwrap_or_default();
        if line.ends_with('{') && BLOCKS.contains(&first) {
            let parts: Vec<&str> = line.trim_end_matches('{').split_whitespace().collect();
            match first {
                "table" if parts.len() >= 3 => {
                    table = Some((parts[1].to_string(), parts[2].to_string()));
                }
                "chain" if parts.len() >= 2 && chain.is_none() => {
                    if let Some((f, t)) = &table {
                        let key = (f.clone(), t.clone(), parts[1].to_string());
                        out.entry(key.clone()).or_default();
                        chain = Some(key);
                    } else {
                        depth_other += 1;
                    }
                }
                _ => depth_other += 1,
            }
            continue;
        }
        if line == "}" {
            if chain.take().is_none() {
                table = None;
            }
            continue;
        }
        if let Some(key) = &chain {
            // Die Zeile mit Typ, Hook und Policy gehört zur Kettendefinition.
            if (first == "type" && line.contains(" hook ")) || first == "policy" {
                continue;
            }
            out.entry(key.clone()).or_default().push(line.to_string());
        }
    }
    out
}

async fn nftables(cfg: &Config) -> FirewallBackendStatus {
    let mut st = FirewallBackendStatus {
        backend: FirewallBackend::Nftables,
        installed: which("nft").is_some(),
        active: false,
        detail: None,
        error: None,
    };
    if !st.installed {
        return st;
    }
    let json = match run_ok(cfg, "nft", &["-j", "list", "ruleset"]).await {
        Ok(o) => o.stdout_text(),
        Err(e) => {
            st.error = Some(e);
            return st;
        }
    };
    st.active = has_tables(&json);
    if !st.active {
        return st;
    }
    match parse_nft_json(&json) {
        Ok(mut chains) => {
            let rules = match run_ok(cfg, "nft", &["list", "ruleset"]).await {
                Ok(o) => parse_nft_rules(&o.stdout_text()),
                Err(_) => HashMap::new(),
            };
            let mut budget = MAX_NFT_RULES;
            for c in &mut chains {
                let key = (c.family.clone(), c.table.clone(), c.name.clone());
                if let Some(mut r) = rules.get(&key).cloned() {
                    r.truncate(budget);
                    budget -= r.len();
                    c.rules = r;
                }
            }
            st.detail = Some(FirewallDetail::Nftables { chains });
        }
        Err(e) => st.error = Some(e),
    }
    st
}

/// Wählt das Frontend, über das Regeln gepflegt werden: firewalld vor ufw
/// vor nackten nftables (beide setzen auf nftables auf).
pub fn choose_primary(backends: &[FirewallBackendStatus]) -> Option<FirewallBackend> {
    [
        FirewallBackend::Firewalld,
        FirewallBackend::Ufw,
        FirewallBackend::Nftables,
    ]
    .into_iter()
    .find(|b| backends.iter().any(|s| s.backend == *b && s.active))
}

pub async fn report(cfg: &Config) -> Result<FirewallReport> {
    let (fw, ufw, nft) = tokio::join!(firewalld(cfg), ufw(cfg), nftables(cfg));
    let backends = vec![fw, ufw, nft];
    Ok(FirewallReport {
        primary: choose_primary(&backends),
        backends,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ZONES: &str = "block
  target: %%REJECT%%
  icmp-block-inversion: no
  interfaces: 
  sources: 
  services: 
  ports: 
  protocols: 
  forward: yes
  masquerade: no
  forward-ports: 
  source-ports: 
  icmp-blocks: 
  rich rules: 

public (default, active)
  target: default
  icmp-block-inversion: no
  interfaces: eth0
  sources: 
  services: cockpit dhcpv6-client ssh
  ports: 8080/tcp 443/tcp 51820/udp
  protocols: 
  forward: yes
  masquerade: yes
  forward-ports: 
\tport=80:proto=tcp:toport=8080:toaddr=
  source-ports: 
  icmp-blocks: 
  rich rules: 
\trule family=\"ipv4\" source address=\"203.0.113.9\" reject
\trule service name=\"ssh\" accept

trusted (active)
  target: ACCEPT
  icmp-block-inversion: no
  interfaces: 
  sources: 10.8.0.0/24
  services: 
  ports: 
  masquerade: no
";

    #[test]
    fn firewalld_zones() {
        let active =
            parse_active_zones("public\n  interfaces: eth0\ntrusted\n  sources: 10.8.0.0/24\n");
        assert_eq!(active.len(), 2);
        let zones = parse_firewalld_zones(ZONES, "public", &active);
        assert_eq!(zones.len(), 3);
        let block = &zones[0];
        assert_eq!(block.name, "block");
        assert_eq!(block.target, "%%REJECT%%");
        assert!(!block.active);
        assert!(block.interfaces.is_empty());
        let public = &zones[1];
        assert_eq!(public.name, "public");
        assert!(public.active);
        assert_eq!(public.interfaces, vec!["eth0"]);
        assert_eq!(public.services, vec!["cockpit", "dhcpv6-client", "ssh"]);
        assert_eq!(public.ports, vec!["8080/tcp", "443/tcp", "51820/udp"]);
        assert!(public.masquerade);
        assert_eq!(
            public.forward_ports,
            vec!["port=80:proto=tcp:toport=8080:toaddr="]
        );
        assert_eq!(public.rich_rules.len(), 2);
        assert!(public.rich_rules[0].starts_with("rule family=\"ipv4\""));
        let trusted = &zones[2];
        assert!(trusted.active);
        assert_eq!(trusted.sources, vec!["10.8.0.0/24"]);
        assert_eq!(trusted.target, "ACCEPT");
    }

    const UFW_VERBOSE: &str = "Status: active
Logging: on (low)
Default: deny (incoming), allow (outgoing), disabled (routed)
New profiles: skip

To                         Action      From
--                         ------      ----
22/tcp                     ALLOW IN    Anywhere
443                        ALLOW IN    Anywhere
22/tcp (v6)                ALLOW IN    Anywhere (v6)
";
    const UFW_NUMBERED: &str = "Status: active

     To                         Action      From
     --                         ------      ----
[ 1] 22/tcp                     ALLOW IN    Anywhere
[ 2] 443                        ALLOW IN    192.168.1.0/24             # lan https
[ 3] 22/tcp (v6)                ALLOW IN    Anywhere (v6)
[ 4] Anywhere on wg0            ALLOW FWD   10.8.0.0/24
[10] 8080/tcp                   DENY IN     Anywhere                   # no web
";

    #[test]
    fn ufw_output() {
        assert!(ufw_is_active(UFW_VERBOSE));
        assert!(!ufw_is_active("Status: inactive\n"));
        assert_eq!(
            parse_ufw_defaults(UFW_VERBOSE),
            (
                "deny".to_string(),
                "allow".to_string(),
                "disabled".to_string()
            )
        );
        let rules = parse_ufw_rules(UFW_NUMBERED);
        assert_eq!(rules.len(), 5);
        assert_eq!(rules[0].number, 1);
        assert_eq!(rules[0].to, "22/tcp");
        assert_eq!(rules[0].action, "ALLOW IN");
        assert_eq!(rules[0].from, "Anywhere");
        assert!(!rules[0].ipv6);
        assert_eq!(rules[1].from, "192.168.1.0/24");
        assert_eq!(rules[1].comment.as_deref(), Some("lan https"));
        assert!(rules[2].ipv6);
        assert_eq!(rules[2].to, "22/tcp");
        assert_eq!(rules[2].from, "Anywhere");
        assert_eq!(rules[3].to, "Anywhere on wg0");
        assert_eq!(rules[3].action, "ALLOW FWD");
        assert_eq!(rules[4].number, 10);
        assert_eq!(rules[4].comment.as_deref(), Some("no web"));
    }

    const NFT_JSON: &str = r#"{"nftables": [{"metainfo": {"version": "1.0.9", "release_name": "Old Doc Yak #3", "json_schema_version": 1}}, {"table": {"family": "inet", "name": "filter", "handle": 1}}, {"chain": {"family": "inet", "table": "filter", "name": "input", "handle": 1, "type": "filter", "hook": "input", "prio": 0, "policy": "drop"}}, {"chain": {"family": "inet", "table": "filter", "name": "forward", "handle": 2, "type": "filter", "hook": "forward", "prio": -150, "policy": "accept"}}, {"chain": {"family": "inet", "table": "filter", "name": "allowed", "handle": 3}}, {"rule": {"family": "inet", "table": "filter", "chain": "input", "handle": 4, "expr": [{"match": {"op": "==", "left": {"meta": {"key": "iif"}}, "right": "lo"}}, {"accept": null}]}}]}"#;
    const NFT_TEXT: &str = "table inet filter {
\tset blocked {
\t\ttype ipv4_addr
\t\telements = { 203.0.113.5, 203.0.113.6 }
\t}

\tchain input {
\t\ttype filter hook input priority filter; policy drop;
\t\tiif \"lo\" accept
\t\tct state established,related accept
\t\ttcp dport { 22, 443 } accept
\t\tip saddr @blocked drop
\t}

\tchain forward {
\t\ttype filter hook forward priority -150; policy accept;
\t}

\tchain allowed {
\t\tcounter packets 0 bytes 0
\t}
}
table ip nat {
\tchain postrouting {
\t\ttype nat hook postrouting priority srcnat; policy accept;
\t\toifname \"eth0\" masquerade
\t}
}
";

    #[test]
    fn nftables_json_and_text() {
        let chains = parse_nft_json(NFT_JSON).unwrap();
        assert_eq!(chains.len(), 3);
        assert_eq!(chains[0].hook.as_deref(), Some("input"));
        assert_eq!(chains[0].priority, Some(0));
        assert_eq!(chains[0].policy.as_deref(), Some("drop"));
        assert_eq!(chains[1].priority, Some(-150));
        assert_eq!(chains[2].hook, None);
        assert!(has_tables(NFT_JSON));
        assert!(!has_tables(
            r#"{"nftables": [{"metainfo": {"version": "1.0.9"}}]}"#
        ));
        assert!(parse_nft_json("nope").is_err());

        let rules = parse_nft_rules(NFT_TEXT);
        let key = |f: &str, t: &str, c: &str| (f.to_string(), t.to_string(), c.to_string());
        assert_eq!(
            rules[&key("inet", "filter", "input")],
            vec![
                "iif \"lo\" accept",
                "ct state established,related accept",
                "tcp dport { 22, 443 } accept",
                "ip saddr @blocked drop",
            ]
        );
        assert!(rules[&key("inet", "filter", "forward")].is_empty());
        assert_eq!(rules[&key("inet", "filter", "allowed")].len(), 1);
        assert_eq!(
            rules[&key("ip", "nat", "postrouting")],
            vec!["oifname \"eth0\" masquerade"]
        );
        assert!(!rules.contains_key(&key("inet", "filter", "blocked")));
    }

    #[test]
    fn wrapped_set_elements_do_not_end_the_table() {
        let text = "table inet f2b {
\tset banned {
\t\ttype ipv4_addr
\t\telements = { 203.0.113.1, 203.0.113.2,
\t\t\t     203.0.113.3 }
\t}

\tchain input {
\t\ttype filter hook input priority filter; policy accept;
\t\tip saddr @banned drop
\t}
}
";
        let rules = parse_nft_rules(text);
        let key = ("inet".to_string(), "f2b".to_string(), "input".to_string());
        assert_eq!(rules[&key], vec!["ip saddr @banned drop"]);
    }

    #[test]
    fn primary_selection() {
        let st = |backend, active| FirewallBackendStatus {
            backend,
            installed: true,
            active,
            detail: None,
            error: None,
        };
        let b = vec![
            st(FirewallBackend::Firewalld, false),
            st(FirewallBackend::Ufw, true),
            st(FirewallBackend::Nftables, true),
        ];
        assert_eq!(choose_primary(&b), Some(FirewallBackend::Ufw));
        let b = vec![
            st(FirewallBackend::Firewalld, true),
            st(FirewallBackend::Nftables, true),
        ];
        assert_eq!(choose_primary(&b), Some(FirewallBackend::Firewalld));
        assert_eq!(choose_primary(&[st(FirewallBackend::Ufw, false)]), None);
    }
}
