//! Framing auf dem Agent-Socket.
//!
//! Jede Nachricht ist ein JSON-Dokument mit vorangestellter Länge als
//! `u32` (Big Endian). Das Limit [`MAX_FRAME_LEN`] wird vor dem Allozieren
//! geprüft, ein Client kann den Agent also nicht mit einer riesigen
//! Längenangabe zum Speichern zwingen.

use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::error::CodecError;

/// Größter zulässiger Frame (8 MiB). Reicht für große Caddyfiles und
/// Journal-Seiten mit 5000 Einträgen.
pub const MAX_FRAME_LEN: usize = 8 * 1024 * 1024;

/// Serialisiert `msg` und schreibt es als einen Frame.
pub async fn write_frame<W, T>(writer: &mut W, msg: &T) -> Result<(), CodecError>
where
    W: AsyncWrite + Unpin,
    T: Serialize + ?Sized,
{
    let body = serde_json::to_vec(msg)?;
    if body.len() > MAX_FRAME_LEN {
        return Err(CodecError::FrameTooLarge {
            len: body.len(),
            max: MAX_FRAME_LEN,
        });
    }
    // Die Länge passt sicher in u32, weil MAX_FRAME_LEN < u32::MAX.
    let len = u32::try_from(body.len()).map_err(|_| CodecError::FrameTooLarge {
        len: body.len(),
        max: MAX_FRAME_LEN,
    })?;
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(&body).await?;
    writer.flush().await?;
    Ok(())
}

/// Liest einen Frame und deserialisiert ihn.
///
/// Gibt `Ok(None)` zurück, wenn die Gegenseite die Verbindung sauber
/// zwischen zwei Frames geschlossen hat.
pub async fn read_frame<R, T>(reader: &mut R) -> Result<Option<T>, CodecError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut header = [0u8; 4];
    let mut filled = 0;
    while filled < header.len() {
        let n = reader.read(&mut header[filled..]).await?;
        if n == 0 {
            return if filled == 0 {
                Ok(None)
            } else {
                Err(CodecError::UnexpectedEof)
            };
        }
        filled += n;
    }

    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_FRAME_LEN {
        return Err(CodecError::FrameTooLarge {
            len,
            max: MAX_FRAME_LEN,
        });
    }

    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            CodecError::UnexpectedEof
        } else {
            CodecError::Io(e)
        }
    })?;
    Ok(Some(serde_json::from_slice(&body)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{AgentRequest, RequestEnvelope};

    #[tokio::test]
    async fn roundtrip_over_duplex() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let sent = RequestEnvelope::new(7, AgentRequest::Ping);
        write_frame(&mut a, &sent).await.unwrap();
        drop(a);
        let got: RequestEnvelope = read_frame(&mut b).await.unwrap().unwrap();
        assert_eq!(got, sent);
        let eof: Option<RequestEnvelope> = read_frame(&mut b).await.unwrap();
        assert!(eof.is_none());
    }

    #[tokio::test]
    async fn rejects_oversized_length_before_allocating() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&(u32::MAX).to_be_bytes()).await.unwrap();
        let err = read_frame::<_, RequestEnvelope>(&mut b).await.unwrap_err();
        assert!(matches!(err, CodecError::FrameTooLarge { .. }));
    }

    #[tokio::test]
    async fn truncated_header_is_an_error() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&[0, 0]).await.unwrap();
        drop(a);
        let err = read_frame::<_, RequestEnvelope>(&mut b).await.unwrap_err();
        assert!(matches!(err, CodecError::UnexpectedEof));
    }

    #[tokio::test]
    async fn truncated_body_is_an_error() {
        let (mut a, mut b) = tokio::io::duplex(64);
        a.write_all(&10u32.to_be_bytes()).await.unwrap();
        a.write_all(b"{}").await.unwrap();
        drop(a);
        let err = read_frame::<_, RequestEnvelope>(&mut b).await.unwrap_err();
        assert!(matches!(err, CodecError::UnexpectedEof));
    }
}
