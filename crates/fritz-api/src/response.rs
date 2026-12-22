use reqwest::header::{CONNECTION, CONTENT_LENGTH, CONTENT_TYPE, TRANSFER_ENCODING};
use reqwest::Response;

use crate::error::{FritzError, Result};

/// Reads router responses while tolerating close-delimited HTTPS replies from FRITZ!OS.
/// Some builds close the TLS socket without sending `close_notify`. Rustls reports that as an
/// unexpected EOF even when the HTTP response is explicitly delimited by connection closure.
/// Only accept that specific TLS EOF when HTTP declares `Connection: close` and provides no
/// content length or transfer encoding. Callers still parse/validate the received body.
pub(crate) async fn read_body_bytes(mut response: Response) -> Result<Vec<u8>> {
    let headers = response.headers().clone();
    let connection_closes = headers
        .get(CONNECTION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("close"))
        });
    let close_delimited = connection_closes
        && !headers.contains_key(CONTENT_LENGTH)
        && !headers.contains_key(TRANSFER_ENCODING);

    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => body.extend_from_slice(&chunk),
            Ok(None) => return Ok(body),
            Err(error) => {
                let is_missing_tls_close_notify = format!("{error:?}")
                    .contains("peer closed connection without sending TLS close_notify");
                if close_delimited && is_missing_tls_close_notify {
                    return Ok(body);
                }
                return Err(FritzError::Http(error));
            }
        }
    }
}

pub(crate) async fn read_body_text(response: Response) -> Result<String> {
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let charset = content_type.as_deref().and_then(|value| {
        value.split(';').skip(1).find_map(|parameter| {
            let (name, label) = parameter.trim().split_once('=')?;
            name.trim()
                .eq_ignore_ascii_case("charset")
                .then(|| label.trim().trim_matches('"'))
        })
    });
    let encoding = charset
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    let body = read_body_bytes(response).await?;
    let (text, _) = encoding.decode_with_bom_removal(&body);
    Ok(text.into_owned())
}
