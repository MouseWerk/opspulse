//! opspulse-server: Einstiegspunkt.
//!
//! Stand Schritt 1: nur das Grundgerüst. Router, Auth, Datenbank,
//! Podman-Client und Worker kommen in Schritt 2.

fn main() {
    eprintln!(
        "opspulse-server {} (protocol v{}): not implemented yet",
        env!("CARGO_PKG_VERSION"),
        opspulse_shared::PROTOCOL_VERSION
    );
    std::process::exit(1);
}
