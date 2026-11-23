//! The IMAP mail source: implicit TLS (rustls, ring provider, the webpki
//! root set), LOGIN, then `UID SEARCH UNSEEN` and `BODY.PEEK` fetches, which
//! never mark a message read. Settling stores `\Seen` on exactly the UIDs it
//! was given, and only while the mailbox's UIDVALIDITY is unchanged; if it
//! changed, nothing is marked and the messages are fetched again (the inbox
//! dedupes them). Each fetch or settle opens its own short session. A fetch
//! leaves out the handles it is told to skip, and stops taking whole messages
//! once the next would pass its byte budget (the first is always taken).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use futures::TryStreamExt;
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

use super::connector::{
    FetchRequest, FetchedMail, MailFuture, MailHandle, MailSource, MailSourceError,
};

/// Mailbox connection settings (from `INBOUND_EMAIL_IMAP_*`).
#[derive(Clone)]
pub struct ImapConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub mailbox: String,
}

impl fmt::Debug for ImapConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImapConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("password", &"<redacted>")
            .field("mailbox", &self.mailbox)
            .finish()
    }
}

type Session = async_imap::Session<TlsStream<TcpStream>>;

/// An IMAP mailbox over TLS.
pub struct ImapSource {
    cfg: ImapConfig,
    tls: TlsConnector,
    /// Bound on one whole fetch or settle.
    timeout: Duration,
}

fn err(what: &str, e: impl fmt::Display) -> MailSourceError {
    MailSourceError(format!("imap_{what}:{e}"))
}

impl ImapSource {
    pub fn new(cfg: ImapConfig) -> Result<Self, MailSourceError> {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| err("tls_config", e))?
        .with_root_certificates(roots)
        .with_no_client_auth();
        Ok(Self {
            cfg,
            tls: TlsConnector::from(Arc::new(config)),
            timeout: Duration::from_secs(120),
        })
    }

    async fn open(&self) -> Result<(Session, Option<u32>), MailSourceError> {
        let tcp = TcpStream::connect((self.cfg.host.as_str(), self.cfg.port))
            .await
            .map_err(|e| err("connect", e))?;
        let name = rustls::pki_types::ServerName::try_from(self.cfg.host.clone())
            .map_err(|e| err("server_name", e))?;
        let tls = self
            .tls
            .connect(name, tcp)
            .await
            .map_err(|e| err("tls", e))?;
        let mut client = async_imap::Client::new(tls);
        client
            .read_response()
            .await
            .map_err(|e| err("greeting", e))?
            .ok_or_else(|| MailSourceError("imap_greeting:closed".into()))?;
        let mut session = client
            .login(&self.cfg.user, &self.cfg.password)
            .await
            .map_err(|(e, _)| err("login", e))?;
        let mailbox = session
            .select(&self.cfg.mailbox)
            .await
            .map_err(|e| err("select", e))?;
        Ok((session, mailbox.uid_validity))
    }

    async fn fetch_inner(
        &self,
        request: FetchRequest<'_>,
    ) -> Result<Vec<FetchedMail>, MailSourceError> {
        let (mut session, validity) = self.open().await?;
        let validity = validity.unwrap_or(0);
        let mut uids: Vec<u32> = session
            .uid_search("UNSEEN")
            .await
            .map_err(|e| err("search", e))?
            .into_iter()
            .collect();
        uids.sort_unstable();
        uids.retain(|uid| !request.skip.contains(&handle_of(validity, *uid)));
        uids.truncate(request.limit);
        let mut out = Vec::with_capacity(uids.len());
        if uids.is_empty() {
            let _ = session.logout().await;
            return Ok(out);
        }
        let set = uid_set(&uids);
        let heads: Vec<(u32, u32, Vec<u8>)> = {
            let stream = session
                .uid_fetch(&set, "(UID RFC822.SIZE BODY.PEEK[HEADER])")
                .await
                .map_err(|e| err("fetch_headers", e))?;
            let fetched: Vec<_> = stream
                .try_collect()
                .await
                .map_err(|e| err("fetch_headers", e))?;
            fetched
                .iter()
                .filter_map(|f| {
                    Some((
                        f.uid?,
                        f.size.unwrap_or(u32::MAX),
                        f.header().unwrap_or_default().to_vec(),
                    ))
                })
                .collect()
        };
        let mut held = 0usize;
        for (uid, size, header) in heads {
            let handle = handle_of(validity, uid);
            let truncated = size as usize > request.max_bytes;
            let cost = if truncated {
                header.len()
            } else {
                size as usize
            };
            if !out.is_empty() && held.saturating_add(cost) > request.budget {
                break;
            }
            held = held.saturating_add(cost);
            if truncated {
                out.push(FetchedMail {
                    handle,
                    raw: header,
                    truncated: true,
                });
                continue;
            }
            let body = {
                let stream = session
                    .uid_fetch(uid.to_string(), "BODY.PEEK[]")
                    .await
                    .map_err(|e| err("fetch_body", e))?;
                let fetched: Vec<_> = stream
                    .try_collect()
                    .await
                    .map_err(|e| err("fetch_body", e))?;
                fetched
                    .iter()
                    .find(|f| f.uid == Some(uid))
                    .and_then(|f| f.body().map(<[u8]>::to_vec))
            };
            if let Some(raw) = body {
                out.push(FetchedMail {
                    handle,
                    raw,
                    truncated: false,
                });
            }
        }
        let _ = session.logout().await;
        Ok(out)
    }

    async fn settle_inner(&self, handles: &[MailHandle]) -> Result<(), MailSourceError> {
        if handles.is_empty() {
            return Ok(());
        }
        let (mut session, validity) = self.open().await?;
        let validity = validity.unwrap_or(0);
        let uids: Vec<u32> = handles
            .iter()
            .filter_map(|h| {
                let (v, uid) = h.0.split_once(':')?;
                if v.parse::<u32>().ok()? != validity {
                    return None;
                }
                uid.parse().ok()
            })
            .collect();
        if !uids.is_empty() {
            let stream = session
                .uid_store(uid_set(&uids), "+FLAGS.SILENT (\\Seen)")
                .await
                .map_err(|e| err("store", e))?;
            let _: Vec<_> = stream.try_collect().await.map_err(|e| err("store", e))?;
        }
        let _ = session.logout().await;
        Ok(())
    }
}

fn handle_of(validity: u32, uid: u32) -> MailHandle {
    MailHandle(format!("{validity}:{uid}"))
}

/// `1,5,9` for a UID list.
fn uid_set(uids: &[u32]) -> String {
    uids.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

impl MailSource for ImapSource {
    fn fetch<'a>(&'a self, request: FetchRequest<'a>) -> MailFuture<'a, Vec<FetchedMail>> {
        Box::pin(async move {
            tokio::time::timeout(self.timeout, self.fetch_inner(request))
                .await
                .map_err(|_| MailSourceError("imap_fetch:timeout".into()))?
        })
    }

    fn settle<'a>(&'a self, handles: &'a [MailHandle]) -> MailFuture<'a, ()> {
        Box::pin(async move {
            tokio::time::timeout(self.timeout, self.settle_inner(handles))
                .await
                .map_err(|_| MailSourceError("imap_settle:timeout".into()))?
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_never_prints() {
        let cfg = ImapConfig {
            host: "imap.example.net".into(),
            port: 993,
            user: "bills@in.example.com".into(),
            password: "hunter2-secret".into(),
            mailbox: "INBOX".into(),
        };
        let shown = format!("{cfg:?}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.contains("<redacted>"));
    }

    #[test]
    fn a_tls_client_builds_with_the_ring_provider() {
        let cfg = ImapConfig {
            host: "imap.example.net".into(),
            port: 993,
            user: "u".into(),
            password: "p".into(),
            mailbox: "INBOX".into(),
        };
        assert!(ImapSource::new(cfg).is_ok());
        assert_eq!(uid_set(&[3, 7, 11]), "3,7,11");
        assert_eq!(handle_of(9, 42), MailHandle("9:42".into()));
    }
}
