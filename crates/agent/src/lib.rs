//! opspulse-agent: privilegierter Host-Daemon.
//!
//! Der Agent lauscht nur auf einem Unix-Socket und beantwortet die
//! typisierten Anfragen aus `opspulse-shared`. Er führt nie freie Befehle
//! aus: externe Programme laufen mit festem Argument-Array und leerer
//! Umgebung (siehe [`exec`]).

pub mod caddy;
pub mod config;
pub mod dbus;
pub mod drift;
pub mod error;
pub mod exec;
pub mod firewall;
pub mod fsio;
pub mod handler;
pub mod host;
pub mod journal;
pub mod packages;
pub mod ports;
pub mod quadlet;
pub mod selinux;
pub mod server;
pub mod sessions;
pub mod systemd;
