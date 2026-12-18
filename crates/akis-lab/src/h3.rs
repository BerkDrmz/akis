//! HTTP/3 (QUIC) test sunucusu: yalnızca 127.0.0.1 UDP, kendinden imzalı sertifika, `Range`
//! destekli `GET`. Bağlantı ve istek sayısını tutar (indirmenin gerçekten QUIC'ten geldiğini
//! görmek için).

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;

pub struct H3Lab {
    pub addr: SocketAddr,
    pub cert_der: Vec<u8>,
    /// Kabul edilen QUIC bağlantıları.
    pub connections: Arc<AtomicUsize>,
    /// Yanıtlanan istekler.
    pub requests: Arc<AtomicUsize>,
    endpoint: quinn::Endpoint,
}

impl H3Lab {
    pub fn url(&self, name: &str) -> String {
        format!("https://{}/{name}", self.addr)
    }
}

impl Drop for H3Lab {
    fn drop(&mut self) {
        self.endpoint.close(0u32.into(), b"");
    }
}

/// `port` 0 ise boş bir port seçilir. `rate`: akış başına bayt/sn (0 = sınırsız).
pub async fn start(body: Vec<u8>, port: u16, rate: u64) -> H3Lab {
    let ck = rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])
        .expect("sertifika");
    let der = ck.cert.der().to_vec();
    let key = rustls::pki_types::PrivateKeyDer::try_from(ck.signing_key.serialize_der()).unwrap();
    #[allow(deprecated)] // ring sağlayıcısı istemciyle aynı; test için yeterli.
    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![der.clone().into()], key)
    .expect("tls");
    tls.alpn_protocols = vec![b"h3".to_vec()];
    let quic = quinn::crypto::rustls::QuicServerConfig::try_from(tls).expect("quic");
    let cfg = quinn::ServerConfig::with_crypto(Arc::new(quic));
    let endpoint =
        quinn::Endpoint::server(cfg, SocketAddr::from(([127, 0, 0, 1], port))).expect("udp bind");
    let addr = endpoint.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(AtomicUsize::new(0));
    let body = Arc::new(body);
    let ep = endpoint.clone();
    let (c, r) = (connections.clone(), requests.clone());
    tokio::spawn(async move {
        while let Some(incoming) = ep.accept().await {
            let (c, r, body) = (c.clone(), r.clone(), body.clone());
            tokio::spawn(async move {
                let Ok(conn) = incoming.await else { return };
                c.fetch_add(1, Ordering::SeqCst);
                let Ok(mut h3c) =
                    h3::server::Connection::<_, Bytes>::new(h3_quinn::Connection::new(conn)).await
                else {
                    return;
                };
                while let Ok(Some(resolver)) = h3c.accept().await {
                    let (r, body) = (r.clone(), body.clone());
                    tokio::spawn(async move {
                        let Ok((req, mut stream)) = resolver.resolve_request().await else {
                            return;
                        };
                        r.fetch_add(1, Ordering::SeqCst);
                        let len = body.len() as u64;
                        let range = req
                            .headers()
                            .get("range")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| v.strip_prefix("bytes="))
                            .and_then(|v| v.split_once('-'))
                            .and_then(|(a, b)| {
                                let a = a.parse::<u64>().ok()?;
                                let b = if b.is_empty() {
                                    len - 1
                                } else {
                                    b.parse::<u64>().ok()?.min(len - 1)
                                };
                                (a <= b && a < len).then_some((a, b))
                            });
                        let (status, a, b) = match range {
                            Some((a, b)) => (206, a, b + 1),
                            None => (200, 0, len),
                        };
                        let mut resp = http::Response::builder()
                            .status(status)
                            .header("content-length", (b - a).to_string())
                            .header("accept-ranges", "bytes")
                            .header("etag", "\"lab-h3\"")
                            .header("content-type", "application/octet-stream");
                        if status == 206 {
                            resp =
                                resp.header("content-range", format!("bytes {a}-{}/{len}", b - 1));
                        }
                        if stream.send_response(resp.body(()).unwrap()).await.is_err() {
                            return;
                        }
                        let mut pos = a;
                        while pos < b {
                            let end = (pos + 16 * 1024).min(b);
                            let chunk = Bytes::copy_from_slice(&body[pos as usize..end as usize]);
                            if stream.send_data(chunk).await.is_err() {
                                return;
                            }
                            if rate > 0 {
                                tokio::time::sleep(Duration::from_secs_f64(
                                    (end - pos) as f64 / rate as f64,
                                ))
                                .await;
                            }
                            pos = end;
                        }
                        let _ = stream.finish().await;
                    });
                }
            });
        }
    });
    H3Lab {
        addr,
        cert_der: der,
        connections,
        requests,
        endpoint,
    }
}
