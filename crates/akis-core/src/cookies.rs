//! Tek bir indirme sürerken sunucuların verdiği çerezler. Bazı siteler dosyayı ancak yönlendirme
//! sırasında verdikleri çerez geri gelince gönderir. Çerezler yalnızca bellekte durur, indirme
//! bitince silinir ve verildikleri siteden başkasına gitmez.

use std::sync::Mutex;
use std::time::SystemTime;

/// Bir indirmenin tuttuğu en çok çerez (sınırsız büyümesin).
const MAX_COOKIES: usize = 100;

#[derive(Debug, Clone, PartialEq)]
struct Cookie {
    name: String,
    value: String,
    /// Çerezin sitesi; `sub` ise alt alan adları da.
    host: String,
    sub: bool,
    path: String,
    secure: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Jar(Mutex<Vec<Cookie>>);

/// `path`, çerezin yolunun altında mı (RFC 6265 §5.1.4).
fn path_matches(path: &str, want: &str) -> bool {
    path.strip_prefix(want)
        .is_some_and(|rest| rest.is_empty() || want.ends_with('/') || rest.starts_with('/'))
}

/// Adresin çerez yolu: son `/`'dan öncesi.
fn default_path(url: &url::Url) -> String {
    match url.path().rfind('/') {
        Some(i) if i > 0 => url.path()[..i].to_string(),
        _ => "/".into(),
    }
}

impl Jar {
    /// `url`'nin yanıtındaki bir `Set-Cookie` başlığını saklar. Başka site için verilen,
    /// `com` gibi tek parçalı alan adına yazılan ya da adı boş çerez alınmaz.
    pub(crate) fn store(&self, url: &url::Url, header: &str) {
        let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
            return;
        };
        let mut parts = header.split(';');
        let Some((name, value)) = parts.next().and_then(|p| p.split_once('=')) else {
            return;
        };
        let mut c = Cookie {
            name: name.trim().to_string(),
            value: value.trim().to_string(),
            host: host.clone(),
            sub: false,
            path: default_path(url),
            secure: false,
        };
        if c.name.is_empty() || header.chars().any(char::is_control) {
            return;
        }
        let (mut max_age, mut expired) = (None, false);
        for p in parts {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            let v = v.trim();
            match k.trim().to_ascii_lowercase().as_str() {
                "domain" if !v.is_empty() => {
                    let d = v.trim_start_matches('.').to_ascii_lowercase();
                    if d != host {
                        let inside = host.strip_suffix(&d).is_some_and(|h| h.ends_with('.'));
                        let is_name = matches!(url.host(), Some(url::Host::Domain(_)));
                        if !inside || !is_name || !d.contains('.') {
                            return;
                        }
                        c.host = d;
                    }
                    c.sub = true;
                }
                "path" if v.starts_with('/') => c.path = v.to_string(),
                "secure" => c.secure = true,
                "max-age" => max_age = v.parse::<i64>().ok(),
                "expires" => {
                    expired = httpdate::parse_http_date(v).is_ok_and(|t| t <= SystemTime::now());
                }
                _ => {}
            }
        }
        let mut all = self.0.lock().unwrap();
        all.retain(|o| (&o.name, &o.host, &o.path) != (&c.name, &c.host, &c.path));
        // `Max-Age`, `Expires`'tan önce gelir; süresi geçmiş çerez silme isteğidir.
        if max_age.map_or(expired, |s| s <= 0) || all.len() >= MAX_COOKIES {
            return;
        }
        all.push(c);
    }

    /// `url`'ye gidecek `Cookie` değeri. `own`: isteğin kendi çerezleri (tarayıcıdan gelen);
    /// aynı adlısının yerine sunucunun son verdiği geçer.
    pub(crate) fn header(&self, url: &url::Url, own: Option<&str>) -> Option<String> {
        let host = url.host_str()?.to_ascii_lowercase();
        let all = self.0.lock().unwrap();
        let mut fresh: Vec<&Cookie> = all
            .iter()
            .filter(|c| {
                let site = host == c.host
                    || c.sub && host.strip_suffix(&c.host).is_some_and(|h| h.ends_with('.'));
                site && path_matches(url.path(), &c.path) && (!c.secure || url.scheme() == "https")
            })
            .collect();
        // Daha özel yol önce (RFC 6265 §5.4).
        fresh.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        let mut out: Vec<String> = own
            .into_iter()
            .flat_map(|o| o.split(';'))
            .map(str::trim)
            .filter(|p| {
                let name = p.split('=').next().unwrap_or_default();
                !p.is_empty() && !fresh.iter().any(|c| c.name == name)
            })
            .map(str::to_string)
            .collect();
        out.extend(fresh.iter().map(|c| format!("{}={}", c.name, c.value)));
        (!out.is_empty()).then(|| out.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> url::Url {
        url::Url::parse(s).unwrap()
    }

    #[test]
    fn cookies_go_back_only_to_their_site_and_path() {
        let j = Jar::default();
        j.store(&u("https://dl.site.com/a/b"), "s=1; HttpOnly");
        j.store(
            &u("https://dl.site.com/a/b"),
            "t=2; Domain=.site.com; Path=/",
        );
        let get = |s: &str| j.header(&u(s), None);
        assert_eq!(get("https://dl.site.com/a/c").as_deref(), Some("s=1; t=2"));
        assert_eq!(get("https://dl.site.com/ab").as_deref(), Some("t=2"));
        assert_eq!(get("https://cdn.site.com/x").as_deref(), Some("t=2"));
        assert_eq!(get("https://kotusite.com/x"), None);
        assert_eq!(get("https://baska.com/a/b"), None);
    }

    #[test]
    fn foreign_and_too_wide_domains_are_refused() {
        let j = Jar::default();
        j.store(&u("https://a.com/"), "x=1; Domain=b.com");
        j.store(&u("https://a.com/"), "y=1; Domain=com");
        j.store(&u("https://127.0.0.1/"), "z=1; Domain=0.0.1");
        for s in ["https://a.com/", "https://b.com/", "https://127.0.0.1/"] {
            assert_eq!(j.header(&u(s), None), None, "{s}");
        }
    }

    #[test]
    fn secure_expired_and_replaced_cookies() {
        let j = Jar::default();
        let a = u("https://a.com/");
        j.store(&a, "gizli=1; Secure; Path=/");
        assert_eq!(j.header(&u("http://a.com/"), None), None);
        j.store(&a, "gizli=2; Secure; Path=/");
        assert_eq!(j.header(&a, None).as_deref(), Some("gizli=2"));
        j.store(&a, "gizli=; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(j.header(&a, None), None);
        j.store(&a, "k=1; Max-Age=0");
        assert_eq!(j.header(&a, None), None);
    }

    #[test]
    fn newer_server_cookie_wins_over_the_browsers() {
        let j = Jar::default();
        let a = u("https://a.com/");
        assert_eq!(
            j.header(&a, Some("o=1; s=eski")).as_deref(),
            Some("o=1; s=eski")
        );
        j.store(&a, "s=yeni");
        assert_eq!(
            j.header(&a, Some("o=1; s=eski")).as_deref(),
            Some("o=1; s=yeni")
        );
    }
}
