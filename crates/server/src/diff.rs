//! Unified Diffs für Audit-Log, Caddy-Verlauf und Config-Drift.

use similar::TextDiff;

/// Größter Text, für den ein Diff berechnet wird (je Seite).
const MAX_DIFF_INPUT: usize = 1024 * 1024;

pub fn unified(old: &str, new: &str, old_name: &str, new_name: &str) -> String {
    if old.len() > MAX_DIFF_INPUT || new.len() > MAX_DIFF_INPUT {
        return format!(
            "--- {old_name}\n+++ {new_name}\n@@ Diff ausgelassen: Datei größer als {} KiB @@\n",
            MAX_DIFF_INPUT / 1024
        );
    }
    TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .header(old_name, new_name)
        .to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn produces_unified_diff() {
        let d = super::unified("a\nb\n", "a\nc\n", "alt", "neu");
        assert!(d.contains("--- alt"));
        assert!(d.contains("-b"));
        assert!(d.contains("+c"));
    }
}
