use std::collections::HashMap;

use md5::{Digest as _, Md5};
use sha2::Sha256;

use crate::error::{FritzError, Result};

/// Parsed HTTP Digest challenge from a `WWW-Authenticate` header.
#[derive(Debug, Clone)]
pub struct DigestChallenge {
    pub realm: String,
    pub nonce: String,
    pub qop: Option<String>,
    pub algorithm: String,
    pub opaque: Option<String>,
}

impl DigestChallenge {
    pub fn parse(header: &str) -> Result<Self> {
        let rest = header
            .trim()
            .strip_prefix("Digest")
            .or_else(|| header.trim().strip_prefix("digest"))
            .ok_or_else(|| {
                FritzError::AuthFailed(format!(
                    "Erwarteter Digest-Header nicht gefunden: {header}"
                ))
            })?
            .trim();

        let params = parse_kv_pairs(rest);
        let realm = params
            .get("realm")
            .cloned()
            .ok_or_else(|| FritzError::AuthFailed("Digest-Header ohne 'realm'".into()))?;
        let nonce = params
            .get("nonce")
            .cloned()
            .ok_or_else(|| FritzError::AuthFailed("Digest-Header ohne 'nonce'".into()))?;
        let qop = params.get("qop").cloned();
        let algorithm = params
            .get("algorithm")
            .cloned()
            .unwrap_or_else(|| "MD5".to_string());
        let opaque = params.get("opaque").cloned();

        Ok(Self {
            realm,
            nonce,
            qop,
            algorithm,
            opaque,
        })
    }

    pub fn authorization_header(
        &self,
        username: &str,
        password: &str,
        method: &str,
        uri: &str,
        cnonce: &str,
        nc: u32,
    ) -> Result<String> {
        let algo_upper = self.algorithm.to_uppercase();
        let use_sha256 = algo_upper == "SHA-256" || algo_upper == "SHA256";
        let use_md5 = algo_upper == "MD5";
        if !use_md5 && !use_sha256 {
            return Err(FritzError::AuthFailed(format!(
                "Nicht unterstützter Digest-Algorithmus: {}",
                self.algorithm
            )));
        }

        let hash = |input: &str| -> String {
            if use_sha256 {
                let mut h = Sha256::new();
                h.update(input.as_bytes());
                hex::encode(h.finalize())
            } else {
                let mut h = Md5::new();
                h.update(input.as_bytes());
                hex::encode(h.finalize())
            }
        };

        let ha1 = hash(&format!("{username}:{}:{password}", self.realm));
        let ha2 = hash(&format!("{method}:{uri}"));
        let nc_str = format!("{nc:08x}");

        let selected_qop = self.qop.as_deref().and_then(|q| {
            q.split(',')
                .map(str::trim)
                .find(|part| *part == "auth")
        });

        let response = if let Some(qop) = selected_qop {
            hash(&format!(
                "{ha1}:{}:{nc_str}:{cnonce}:{qop}:{ha2}",
                self.nonce
            ))
        } else {
            hash(&format!("{ha1}:{}:{ha2}", self.nonce))
        };

        let mut parts = vec![
            format!("username=\"{}\"", escape_quoted(username)),
            format!("realm=\"{}\"", escape_quoted(&self.realm)),
            format!("nonce=\"{}\"", escape_quoted(&self.nonce)),
            format!("uri=\"{}\"", escape_quoted(uri)),
            format!("response=\"{response}\""),
            format!("algorithm={}", self.algorithm),
        ];

        if let Some(qop) = selected_qop {
            parts.push(format!("qop={qop}"));
            parts.push(format!("nc={nc_str}"));
            parts.push(format!("cnonce=\"{}\"", escape_quoted(cnonce)));
        }

        if let Some(opaque) = &self.opaque {
            parts.push(format!("opaque=\"{}\"", escape_quoted(opaque)));
        }

        Ok(format!("Digest {}", parts.join(", ")))
    }
}

fn escape_quoted(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn parse_kv_pairs(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut chars = input.chars().peekable();

    while chars.peek().is_some() {
        while matches!(chars.peek(), Some(c) if c.is_whitespace() || *c == ',') {
            chars.next();
        }
        let mut key = String::new();
        while let Some(&c) = chars.peek() {
            if c == '=' {
                chars.next();
                break;
            }
            key.push(c);
            chars.next();
        }
        let key = key.trim().to_lowercase();
        if key.is_empty() {
            break;
        }

        while matches!(chars.peek(), Some(c) if c.is_whitespace()) {
            chars.next();
        }

        let mut value = String::new();
        if matches!(chars.peek(), Some('"')) {
            chars.next();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(escaped) = chars.next() {
                        value.push(escaped);
                    }
                } else if c == '"' {
                    break;
                } else {
                    value.push(c);
                }
            }
        } else {
            while let Some(&c) = chars.peek() {
                if c == ',' {
                    break;
                }
                value.push(c);
                chars.next();
            }
            value = value.trim().to_string();
        }

        map.insert(key, value);
    }

    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fritzbox_digest_header_and_computes_response() {
        let header = r#"Digest realm="HTTPS Access", nonce="1234567890ABCDEF", qop="auth""#;
        let challenge = DigestChallenge::parse(header).expect("challenge parses");
        assert_eq!(challenge.realm, "HTTPS Access");
        assert_eq!(challenge.nonce, "1234567890ABCDEF");
        assert_eq!(challenge.qop.as_deref(), Some("auth"));

        let auth = challenge
            .authorization_header(
                "dslf-config",
                "secret",
                "POST",
                "/upnp/control/deviceinfo",
                "abcdef01",
                1,
            )
            .expect("auth header computes");

        assert!(auth.starts_with("Digest "));
        assert!(auth.contains(r#"username="dslf-config""#));
        assert!(auth.contains(r#"uri="/upnp/control/deviceinfo""#));
        assert!(auth.contains("qop=auth"));
        assert!(auth.contains("nc=00000001"));
    }
}
