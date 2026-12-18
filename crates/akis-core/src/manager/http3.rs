//! HTTP/3 (QUIC, RFC 9114) istemcisi (#1): `h3` + `h3-quinn` üstünde, yalnızca indirmenin kendi
//! sunucusu için. Yanıtlar `reqwest::Response`'a çevrilir; motorun geri kalanı (aralıklar, hız
//! ölçümü, sürdürme) aynı kalır.
//!
//! - UDP soketi yalnızca HTTP/3 denenen indirmede açılır (reqwest'in `http3` özelliği her
//!   istemcide soket açıyordu).
//! - Aynı sunucuya tek QUIC bağlantısı (RFC 9114 §3.3): indirmenin bağlantıları ayrı akışlardır.
//! - QUIC proxy'yi ve bağdaştırıcı seçimini atlar: proxy ya da bağdaştırıcı seçiliyse hiç
//!   kullanılmaz ([`allowed`]).
//! - Hata ya da yönlendirmede istek sessizce TCP'den (HTTP/2 / 1.1) yinelenir ve indirmenin
//!   geri kalanı TCP'den sürer (bkz. `download::Req::send`).

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{Buf, Bytes};
use reqwest::ResponseBuilderExt;
use reqwest::header::{self, HeaderMap, HeaderValue};

use crate::download::RunReport;
use crate::net::Network;

/// QUIC el sıkışması için süre: UDP engelli ağda TCP'ye geç kalmadan düşülsün.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
/// Akış başına alma penceresi: varsayılan 1,25 MB uzak ve hızlı sunucuda akışı kısıyordu.
const STREAM_WINDOW: u32 = 8 << 20;

/// Bu ağ ayarlarıyla `host`a HTTP/3 ile gidilebilir mi: proxy'siz (sistem proxy'si ya da PAC
/// bu sunucu için doğrudan diyorsa da) ve çıkış bağdaştırıcısı seçilmemiş. Engelleyici olabilir
/// (`scutil`); `spawn_blocking` içinde çağrılır.
pub(crate) fn allowed(network: &Network, host: &str) -> bool {
    network.config().interface.is_none() && network.proxy_for(host).is_none()
}

/// İndirmenin sunucusuna açık HTTP/3 bağlantısı. Klonlar aynı bağlantıyı paylaşır.
#[derive(Clone)]
pub(crate) struct H3(Arc<Inner>);

struct Inner {
    send: h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>,
    host: String,
    port: u16,
    /// Bağlantı bozuldu ya da sunucu yönlendirdi: sonraki istekler TCP'den.
    broken: AtomicBool,
    report: Arc<Mutex<RunReport>>,
    driver: tokio::task::JoinHandle<()>,
    endpoint: quinn::Endpoint,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.driver.abort();
        self.endpoint.close(0u32.into(), b"");
    }
}

/// `url`un sunucusuna QUIC bağlantısı kurar. Adres ayarlardaki DNS ile çözülür (şifreli DNS
/// seçiliyse onunla); sertifika HTTPS ile aynı kurallarla (onaylı parmak izleri dahil) doğrulanır.
pub(crate) async fn connect(
    network: &Network,
    url: &url::Url,
    trusted: &[String],
    report: Arc<Mutex<RunReport>>,
) -> Result<H3, String> {
    let host = url.host_str().ok_or("adreste sunucu yok")?.to_string();
    let port = url.port_or_known_default().unwrap_or(443);
    let ips: Vec<IpAddr> = match url.host() {
        Some(url::Host::Ipv4(ip)) => vec![ip.into()],
        Some(url::Host::Ipv6(ip)) => vec![ip.into()],
        _ => network.resolve(&host).await?,
    };
    let tls = crate::net::quic_tls(trusted).map_err(|e| e.to_string())?;
    let quic = quinn::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|e| e.to_string())?;
    let mut cfg = quinn::ClientConfig::new(Arc::new(quic));
    let mut transport = quinn::TransportConfig::default();
    transport
        .keep_alive_interval(Some(Duration::from_secs(10)))
        .stream_receive_window(quinn::VarInt::from_u32(STREAM_WINDOW));
    cfg.transport_config(Arc::new(transport));
    // SNI: köşeli parantezsiz ad ya da IP.
    let server_name = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let mut last = String::from("adres bulunamadı");
    for ip in ips.into_iter().take(4) {
        // Aileye göre ayrı soket: Windows'ta `[::]` IPv4'e gidemez.
        let bind: SocketAddr = if ip.is_ipv4() {
            (IpAddr::from([0u8; 4]), 0).into()
        } else {
            (IpAddr::from([0u16; 8]), 0).into()
        };
        let mut endpoint = match quinn::Endpoint::client(bind) {
            Ok(e) => e,
            Err(e) => {
                last = e.to_string();
                continue;
            }
        };
        endpoint.set_default_client_config(cfg.clone());
        let connecting = match endpoint.connect(SocketAddr::new(ip, port), &server_name) {
            Ok(c) => c,
            Err(e) => {
                last = e.to_string();
                continue;
            }
        };
        let conn = match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => {
                last = e.to_string();
                continue;
            }
            Err(_) => {
                last = format!("{} sn içinde QUIC yanıtı yok", CONNECT_TIMEOUT.as_secs());
                continue;
            }
        };
        let (mut driver, send) = h3::client::new(h3_quinn::Connection::new(conn))
            .await
            .map_err(|e| e.to_string())?;
        let driver = tokio::spawn(async move {
            let _ = std::future::poll_fn(|cx| driver.poll_close(cx)).await;
        });
        return Ok(H3(Arc::new(Inner {
            send,
            host: host.to_ascii_lowercase(),
            port,
            broken: AtomicBool::new(false),
            report,
            driver,
            endpoint,
        })));
    }
    Err(last)
}

impl H3 {
    /// Bu istek bu bağlantıdan gidebilir mi (aynı sunucu ve port, bağlantı sağlam).
    pub(crate) fn serves(&self, url: &url::Url) -> bool {
        !self.0.broken.load(Ordering::Relaxed)
            && url.scheme() == "https"
            && url
                .host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case(&self.0.host))
            && url.port_or_known_default() == Some(self.0.port)
    }

    /// Bundan sonra TCP kullanılır. `failure` varsa sunucu HTTP/3'ü bir süre denenmez
    /// (yönetici `RunReport::h3_failed`'i görür); yönlendirmede yalnızca bu indirme TCP'ye geçer.
    pub(crate) fn give_up(&self, failure: Option<&str>) {
        self.0.broken.store(true, Ordering::Relaxed);
        if let Some(why) = failure {
            let mut r = self.0.report.lock().unwrap();
            r.h3_failed = true;
            r.h3_error.get_or_insert_with(|| why.to_string());
        }
    }

    /// `GET` isteği gönderir; yanıt başlıkları gelince döner, gövde akış olarak okunur.
    pub(crate) async fn get(
        &self,
        url: &url::Url,
        mut headers: HeaderMap,
    ) -> Result<reqwest::Response, String> {
        headers
            .entry(header::USER_AGENT)
            .or_insert(HeaderValue::from_static(crate::net::USER_AGENT));
        headers
            .entry(header::ACCEPT)
            .or_insert(HeaderValue::from_static("*/*"));
        let mut req = http::Request::get(url.as_str())
            .body(())
            .map_err(|e| e.to_string())?;
        *req.headers_mut() = headers;
        let mut send = self.0.send.clone();
        let mut stream = send.send_request(req).await.map_err(|e| e.to_string())?;
        stream.finish().await.map_err(|e| e.to_string())?;
        let head = stream.recv_response().await.map_err(|e| e.to_string())?;
        let (parts, ()) = head.into_parts();
        let body = futures_util::stream::unfold(Some(stream), |st| async move {
            let mut s = st?;
            match s.recv_data().await {
                Ok(Some(mut chunk)) => {
                    let n = chunk.remaining();
                    Some((
                        Ok::<Bytes, h3::error::StreamError>(chunk.copy_to_bytes(n)),
                        Some(s),
                    ))
                }
                Ok(None) => None,
                Err(e) => Some((Err(e), None)),
            }
        });
        let mut rb = http::Response::builder()
            .status(parts.status)
            .version(http::Version::HTTP_3)
            .url(url.clone());
        if let Some(h) = rb.headers_mut() {
            *h = parts.headers;
        }
        let resp = rb
            .body(reqwest::Body::wrap_stream(body))
            .map_err(|e| e.to_string())?;
        Ok(reqwest::Response::from(resp))
    }
}
