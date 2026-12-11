//! PAC (`FindProxyForURL`) proxy çözümleyici, sistem proxy algılama (`scutil`/env) ve
//! `SecretStore` tabanlı proxy kimlik doğrulama yardımcıları (D01, C03).

use std::collections::HashMap;
use std::fs;
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use url::Url;

const MAX_PAC_BYTES: usize = 1024 * 1024;

static PAC_CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();

fn pac_cache() -> &'static Mutex<HashMap<String, String>> {
    PAC_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PacDirective {
    Direct,
    HttpProxy(String),
    HttpsProxy(String),
    Socks4(String),
    Socks5(String),
}

impl PacDirective {
    pub fn to_proxy_url(&self) -> Option<String> {
        match self {
            Self::Direct => None,
            Self::HttpProxy(hp) => Some(format!("http://{hp}")),
            Self::HttpsProxy(hp) => Some(format!("https://{hp}")),
            Self::Socks4(hp) => Some(format!("socks4a://{hp}")),
            Self::Socks5(hp) => Some(format!("socks5h://{hp}")),
        }
    }
}

/// `"PROXY a:3128; SOCKS5 b:1080; DIRECT"` biçimindeki PAC dönüş dizesini ayrıştırır.
pub fn parse_pac_result(raw: &str) -> Vec<PacDirective> {
    let mut out = Vec::new();
    for entry in raw.split(';') {
        let mut parts = entry.split_whitespace();
        let Some(kind) = parts.next() else { continue };
        let hp = parts.next().unwrap_or("").trim().to_string();
        match kind.to_ascii_uppercase().as_str() {
            "DIRECT" => out.push(PacDirective::Direct),
            "PROXY" | "HTTP" if !hp.is_empty() => out.push(PacDirective::HttpProxy(hp)),
            "HTTPS" if !hp.is_empty() => out.push(PacDirective::HttpsProxy(hp)),
            "SOCKS" | "SOCKS4" if !hp.is_empty() => out.push(PacDirective::Socks4(hp)),
            "SOCKS5" if !hp.is_empty() => out.push(PacDirective::Socks5(hp)),
            _ => {}
        }
    }
    if out.is_empty() {
        out.push(PacDirective::Direct);
    }
    out
}

fn wildcard_match(text: &str, pat: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star, mut m) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            m = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            m += 1;
            ti = m;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn is_in_net(host: &str, net: &str, mask: &str) -> bool {
    let (Ok(h), Ok(n), Ok(m)) = (
        host.parse::<Ipv4Addr>(),
        net.parse::<Ipv4Addr>(),
        mask.parse::<Ipv4Addr>(),
    ) else {
        return false;
    };
    (u32::from(h) & u32::from(m)) == (u32::from(n) & u32::from(m))
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if (t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')) {
        t[1..t.len().saturating_sub(1)].to_string()
    } else {
        t.to_string()
    }
}

fn eval_atom(expr: &str, url: &str, host: &str) -> bool {
    let e = expr.trim();
    if let Some(inner) = e.strip_prefix('!') {
        return !eval_atom(inner, url, host);
    }
    if e.starts_with('(') && e.ends_with(')') {
        return eval_cond(&e[1..e.len() - 1], url, host);
    }
    if e.eq_ignore_ascii_case("true") {
        return true;
    }
    if e.eq_ignore_ascii_case("false") {
        return false;
    }
    let Some(lp) = e.find('(') else {
        return false;
    };
    let Some(rp) = e.rfind(')') else {
        return false;
    };
    let fname = e[..lp].trim();
    let args: Vec<&str> = e[lp + 1..rp].split(',').map(str::trim).collect();
    let resolve_arg = |a: &str| -> String {
        if a == "host" {
            host.to_string()
        } else if a == "url" {
            url.to_string()
        } else {
            unquote(a)
        }
    };
    match fname {
        "isPlainHostName" => args.first().is_some_and(|a| !resolve_arg(a).contains('.')),
        "dnsDomainIs" => {
            if args.len() < 2 {
                return false;
            }
            let h = resolve_arg(args[0]).to_ascii_lowercase();
            let d = resolve_arg(args[1]).to_ascii_lowercase();
            h.ends_with(&d) || (d.starts_with('.') && h == d[1..])
        }
        "localHostOrDomainIs" => {
            if args.len() < 2 {
                return false;
            }
            let h = resolve_arg(args[0]).to_ascii_lowercase();
            let full = resolve_arg(args[1]).to_ascii_lowercase();
            h == full || full.starts_with(&format!("{h}."))
        }
        "shExpMatch" => {
            if args.len() < 2 {
                return false;
            }
            wildcard_match(&resolve_arg(args[0]), &resolve_arg(args[1]))
        }
        "isInNet" => {
            if args.len() < 3 {
                return false;
            }
            is_in_net(
                &resolve_arg(args[0]),
                &resolve_arg(args[1]),
                &resolve_arg(args[2]),
            )
        }
        _ => false,
    }
}

fn eval_cond(cond: &str, url: &str, host: &str) -> bool {
    // Önce `||`, sonra `&&` önceliği.
    for or_part in cond.split("||") {
        if or_part
            .split("&&")
            .all(|and_part| eval_atom(and_part, url, host))
        {
            return true;
        }
    }
    false
}

fn extract_return_literal(block: &str) -> Option<String> {
    let idx = block.find("return")?;
    let rest = block[idx + 6..].trim();
    let q = rest.chars().next()?;
    if q == '"' || q == '\'' {
        let after = &rest[1..];
        let end = after.find(q)?;
        return Some(after[..end].to_string());
    }
    None
}

/// Güvenli, kum havuzlu PAC (`FindProxyForURL`) değerlendirici (keyfi JS çalıştırmaz!).
pub fn evaluate_pac(script: &str, url: &str, host: &str) -> Vec<PacDirective> {
    // Satır yorumlarını temizle.
    let cleaned: String = script
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");

    let mut pos = 0usize;
    let bytes = cleaned.as_bytes();
    while pos < bytes.len() {
        let rest = &cleaned[pos..];
        let next_if = rest.find("if");
        let next_ret = rest.find("return");
        match (next_if, next_ret) {
            (Some(i), r) if r.is_none_or(|ri| i < ri) => {
                // `if (` kelime sınırı denetimi.
                let after_if = rest[i + 2..].trim_start();
                if !after_if.starts_with('(') {
                    pos += i + 2;
                    continue;
                }
                // Eşleşen `)` parantezini bul.
                let mut depth = 0i32;
                let mut cond_end = None;
                for (ci, ch) in after_if.char_indices() {
                    match ch {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                cond_end = Some(ci);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let Some(ce) = cond_end else { break };
                let cond_str = &after_if[1..ce];
                let after_cond = after_if[ce + 1..].trim_start();
                let (body_str, consumed_after_cond) = if after_cond.starts_with('{') {
                    if let Some(brace_end) = after_cond.find('}') {
                        (&after_cond[1..brace_end], brace_end + 1)
                    } else {
                        break;
                    }
                } else if let Some(semi) = after_cond.find(';') {
                    (&after_cond[..semi], semi + 1)
                } else {
                    break;
                };
                if eval_cond(cond_str, url, host)
                    && let Some(lit) = extract_return_literal(body_str)
                {
                    return parse_pac_result(&lit);
                }
                let advance = (after_cond.as_ptr() as usize - rest.as_ptr() as usize)
                    + consumed_after_cond;
                pos += advance.max(i + 2);
            }
            (_, Some(r)) => {
                if let Some(lit) = extract_return_literal(&rest[r..]) {
                    return parse_pac_result(&lit);
                }
                pos += r + 6;
            }
            _ => break,
        }
    }
    vec![PacDirective::Direct]
}

/// PAC kaynağını önbelleğe yazar (uzak HTTP/HTTPS PAC dosyaları için).
pub fn cache_pac_script(source: &str, script: String) {
    pac_cache()
        .lock()
        .unwrap()
        .insert(source.trim().to_string(), script);
}

/// Yerel dosya (`file://` veya disk yolu) ya da önbellekteki PAC betiğini senkron okur.
pub fn load_pac_script_sync(source: &str) -> Option<String> {
    let key = source.trim();
    if let Some(cached) = pac_cache().lock().unwrap().get(key).cloned() {
        return Some(cached);
    }
    let path_str = key.strip_prefix("file://").unwrap_or(key);
    if !key.starts_with("http://") && !key.starts_with("https://") {
        let p = Path::new(path_str);
        if p.is_file()
            && let Ok(meta) = fs::metadata(p)
            && meta.len() as usize <= MAX_PAC_BYTES
            && let Ok(text) = fs::read_to_string(p)
        {
            return Some(text);
        }
    }
    None
}

/// Uzak `http(s)://` veya yerel PAC dosyasını yükleyip önbelleğe alır.
pub async fn fetch_and_cache_pac(client: &reqwest::Client, source: &str) -> Result<String, String> {
    let trimmed = source.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let resp = client
            .get(trimmed)
            .send()
            .await
            .map_err(|e| format!("PAC dosyası indirilemedi: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("PAC sunucusu HTTP {} döndü", resp.status()));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("PAC gövdesi okunamadı: {e}"))?;
        if bytes.len() > MAX_PAC_BYTES {
            return Err("PAC dosyası 1 MiB sınırını aşıyor.".into());
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        cache_pac_script(trimmed, text.clone());
        Ok(text)
    } else {
        load_pac_script_sync(trimmed)
            .ok_or_else(|| format!("Yerel PAC dosyası okunamadı: {trimmed}"))
    }
}

/// Verilen PAC kaynağı için hedef URL/host proxy adresini senkron çözer (`reqwest::Proxy::custom` ve `geo.rs`).
pub fn resolve_pac_for_url(source: &str, url: &str, host: &str) -> Option<String> {
    let script = load_pac_script_sync(source)?;
    let dirs = evaluate_pac(&script, url, host);
    dirs.into_iter().find_map(|d| d.to_proxy_url())
}

// ============================================================================
// Sistem Proxy Algılama (macOS `scutil --proxy` + Ortam Değişkenleri) (D01, C03)
// ============================================================================

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemProxyInfo {
    pub http_proxy: Option<String>,
    pub https_proxy: Option<String>,
    pub socks_proxy: Option<String>,
    pub pac_url: Option<String>,
    pub no_proxy: String,
}

impl SystemProxyInfo {
    /// Birincil proxy URL'si (öncelik: HTTPS → HTTP → SOCKS).
    pub fn primary_proxy(&self) -> Option<String> {
        self.https_proxy
            .clone()
            .or_else(|| self.http_proxy.clone())
            .or_else(|| self.socks_proxy.clone())
    }
}

/// macOS `scutil --proxy` çıktısını ayrıştırır.
pub fn parse_scutil_proxy(text: &str) -> SystemProxyInfo {
    let mut kv: HashMap<String, String> = HashMap::new();
    let mut exceptions: Vec<String> = Vec::new();
    let mut in_exceptions = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("ExceptionsList") {
            in_exceptions = true;
            continue;
        }
        if in_exceptions {
            if t == "}" {
                in_exceptions = false;
                continue;
            }
            if let Some((_, val)) = t.split_once(':') {
                let v = val.trim().to_string();
                if !v.is_empty() {
                    exceptions.push(v);
                }
            }
            continue;
        }
        if let Some((k, v)) = t.split_once(':') {
            kv.insert(k.trim().to_string(), v.trim().to_string());
        }
    }

    let enabled = |k: &str| kv.get(k).is_some_and(|v| v == "1");
    let http_proxy = if enabled("HTTPEnable") {
        kv.get("HTTPProxy").map(|h| match kv.get("HTTPPort") {
            Some(p) => format!("http://{h}:{p}"),
            None => format!("http://{h}:8080"),
        })
    } else {
        None
    };
    let https_proxy = if enabled("HTTPSEnable") {
        kv.get("HTTPSProxy").map(|h| match kv.get("HTTPSPort") {
            Some(p) => format!("http://{h}:{p}"),
            None => format!("http://{h}:8080"),
        })
    } else {
        None
    };
    let socks_proxy = if enabled("SOCKSEnable") {
        kv.get("SOCKSProxy").map(|h| match kv.get("SOCKSPort") {
            Some(p) => format!("socks5h://{h}:{p}"),
            None => format!("socks5h://{h}:1080"),
        })
    } else {
        None
    };
    let pac_url = if enabled("ProxyAutoConfigEnable") {
        kv.get("ProxyAutoConfigURLString").cloned()
    } else {
        None
    };
    SystemProxyInfo {
        http_proxy,
        https_proxy,
        socks_proxy,
        pac_url,
        no_proxy: exceptions.join(","),
    }
}

/// İşletim sistemindeki etkin proxy / PAC ayarını okur (`scutil --proxy` + ortam değişkenleri).
pub fn detect_system_proxy() -> SystemProxyInfo {
    let mut info = SystemProxyInfo::default();

    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .output()
        && out.status.success()
    {
        info = parse_scutil_proxy(&String::from_utf8_lossy(&out.stdout));
    }

    let env_var = |names: &[&str]| -> Option<String> {
        names
            .iter()
            .find_map(|n| std::env::var(n).ok().filter(|v| !v.trim().is_empty()))
    };
    if info.https_proxy.is_none() {
        info.https_proxy = env_var(&["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]);
    }
    if info.http_proxy.is_none() {
        info.http_proxy = env_var(&["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]);
    }
    if info.no_proxy.is_empty()
        && let Some(np) = env_var(&["NO_PROXY", "no_proxy"])
    {
        info.no_proxy = np;
    }
    info
}

/// C03: Sistem proxy'si (veya sistem PAC'ı) verilmiş sunucu için etkinse proxy adresini döner.
pub fn system_proxy_for_host(host: &str) -> Option<String> {
    let info = detect_system_proxy();
    let h = host.to_ascii_lowercase();
    let bypassed = info.no_proxy.split(',').map(str::trim).any(|e| {
        let e = e.to_ascii_lowercase();
        !e.is_empty()
            && (e == "*"
                || e == h
                || (e.starts_with('.') && (h.ends_with(&e) || h == e[1..]))
                || (e.starts_with("*.") && h.ends_with(&e[1..])))
    });
    if bypassed {
        return None;
    }
    if let Some(ref pac) = info.pac_url
        && let Some(resolved) = resolve_pac_for_url(pac, &format!("https://{host}/"), host)
    {
        return Some(resolved);
    }
    info.primary_proxy()
}

/// Kullanıcı adı ve parolayı proxy URL'sine güvenli biçimde gömer (`transfer.rs` dışa aktarımda siler).
pub fn apply_proxy_credentials(proxy_url: &str, user: &str, pass: &str) -> Result<String, String> {
    let mut u = Url::parse(proxy_url.trim()).map_err(|e| format!("Geçersiz proxy adresi: {e}"))?;
    if !user.is_empty() {
        u.set_username(user)
            .map_err(|_| "Proxy kullanıcı adı ayarlanamadı.")?;
        u.set_password(Some(pass))
            .map_err(|_| "Proxy parolası ayarlanamadı.")?;
    }
    Ok(u.to_string())
}

impl super::Manager {
    /// Verilen PAC kaynağı (dosya yolu veya HTTP(S) URL) üzerinde hedef adresi değerlendirir.
    pub async fn test_pac_source(
        &self,
        pac_src: &str,
        target_url: &str,
    ) -> Result<Vec<PacDirective>, super::ManagerError> {
        let client = self
            .network()
            .client(pac_src.trim().starts_with("http://"))
            .map_err(|e| super::ManagerError::Refused(e.to_string()))?;
        let script = fetch_and_cache_pac(&client, pac_src)
            .await
            .map_err(super::ManagerError::Refused)?;
        let host = Url::parse(target_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| target_url.to_string());
        Ok(evaluate_pac(&script, target_url, &host))
    }
}
