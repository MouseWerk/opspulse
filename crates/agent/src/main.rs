//! opspulse-agent: Einstiegspunkt.
//!
//! Stand Schritt 1: nur das Grundgerüst. Unix-Socket-Server, D-Bus,
//! Telemetrie und die Distro-Prüfungen kommen in Schritt 2.

fn main() {
    eprintln!(
        "opspulse-agent {} (protocol v{}): not implemented yet",
        env!("CARGO_PKG_VERSION"),
        opspulse_shared::PROTOCOL_VERSION
    );
    std::process::exit(1);
}
