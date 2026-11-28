//! Hilfen für D-Bus-Zugriffe auf den Systembus (zbus).

use std::collections::HashMap;
use std::time::Duration;

use zbus::Connection;
use zbus::zvariant::{OwnedValue, Value};

use crate::error::{Error, Result};

/// Obergrenze für einen einzelnen Methodenaufruf.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(15);

pub async fn system_bus() -> Result<Connection> {
    match tokio::time::timeout(CALL_TIMEOUT, Connection::system()).await {
        Ok(r) => r.map_err(Error::from),
        Err(_) => Err(Error::Timeout(
            "connecting to the system bus timed out".into(),
        )),
    }
}

/// Wandelt skalare D-Bus-Werte in Text. Alles andere wird übersprungen.
pub fn value_to_string(v: &Value<'_>) -> Option<String> {
    Some(match v {
        Value::Str(s) => s.as_str().to_string(),
        Value::U64(n) => n.to_string(),
        Value::U32(n) => n.to_string(),
        Value::U16(n) => n.to_string(),
        Value::U8(n) => n.to_string(),
        Value::I64(n) => n.to_string(),
        Value::I32(n) => n.to_string(),
        Value::I16(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::ObjectPath(p) => p.to_string(),
        _ => return None,
    })
}

/// `org.freedesktop.DBus.Properties.GetAll`, Werte als Text.
pub async fn get_all(
    conn: &Connection,
    destination: &str,
    path: &str,
    interface: &str,
) -> Result<HashMap<String, String>> {
    let proxy = zbus::Proxy::new(
        conn,
        destination.to_owned(),
        path.to_owned(),
        "org.freedesktop.DBus.Properties",
    )
    .await?;
    let args = (interface,);
    let call = proxy.call::<_, _, HashMap<String, OwnedValue>>("GetAll", &args);
    let props = tokio::time::timeout(CALL_TIMEOUT, call)
        .await
        .map_err(|_| Error::Timeout("D-Bus call timed out".into()))??;
    Ok(props
        .iter()
        .filter_map(|(k, v)| value_to_string(v).map(|s| (k.clone(), s)))
        .collect())
}
