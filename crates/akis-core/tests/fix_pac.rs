//! PAC değerlendiricisindeki sessiz hataların düzeltmesi: dize içindeki `//`, blok yorumlar,
//! `dnsDomainLevels`, `dnsResolve`, `host ==` karşılaştırması ve desteklenmeyen yapıda açık hata.

use std::fs;

use akis_core::manager::pac::{
    PAC_FAIL_CLOSED_PROXY, PacDirective, evaluate_pac, fetch_and_cache_pac, resolve_pac_for_url,
    try_evaluate_pac, try_resolve_pac_for_url, validate_pac,
};

fn proxy(hp: &str) -> Vec<PacDirective> {
    vec![PacDirective::HttpProxy(hp.into())]
}

fn eval(pac: &str, url: &str, host: &str) -> Vec<PacDirective> {
    try_evaluate_pac(pac, url, host).unwrap_or_else(|e| panic!("beklenmeyen hata: {e}"))
}

#[test]
fn double_slash_inside_string_is_not_a_comment() {
    let pac = r#"
function FindProxyForURL(url, host) {
    if (shExpMatch(url, "http://cdn.*")) return "PROXY p:8080";
    return "DIRECT";
}"#;
    assert_eq!(
        eval(pac, "http://cdn.example/a", "cdn.example"),
        proxy("p:8080")
    );
    assert_eq!(
        eval(pac, "https://other.example/", "other.example"),
        vec![PacDirective::Direct]
    );
}

#[test]
fn block_and_line_comments_respect_string_bounds() {
    let pac = r#"
/* Üst açıklama: "tırnak" ve // burada yok sayılır.
   return "PROXY yanlis:1";
*/
var p = "PROXY a:1"; // satır sonu yorum, don't "kır"
function FindProxyForURL(url, host) {
    var s = 'x/*y*/z'; /* satır içi */ var t = "a\"b//c";
    if (s == "x/*y*/z" && t.length == 6 && t.indexOf("//") == 3) {
        return p; // dönüş
    }
    return "DIRECT";
}"#;
    assert_eq!(eval(pac, "https://h/", "h"), proxy("a:1"));
}

#[test]
fn unterminated_comment_or_string_is_an_error() {
    let e = try_evaluate_pac("function FindProxyForURL(u, h) { /* açık", "u", "h").unwrap_err();
    assert!(e.contains("kapanmamış /*"), "{e}");
    let e = try_evaluate_pac(
        "function FindProxyForURL(u, h) { return \"DIRECT; }",
        "u",
        "h",
    )
    .unwrap_err();
    assert!(e.contains("kapanmamış dize"), "{e}");
}

#[test]
fn dns_domain_levels_and_host_comparison() {
    let pac = r#"
function FindProxyForURL(url, host) {
    if (host == "exact.example") return "PROXY eq:1";
    if (host === "strict.example") return "PROXY seq:1";
    if (dnsDomainLevels(host) == 0) return "DIRECT";
    if (dnsDomainLevels(host) >= 3 && host != "skip.a.b.c") return "PROXY deep:1";
    return "PROXY default:1";
}"#;
    assert_eq!(
        eval(pac, "https://exact.example/", "exact.example"),
        proxy("eq:1")
    );
    assert_eq!(
        eval(pac, "https://strict.example/", "strict.example"),
        proxy("seq:1")
    );
    assert_eq!(
        eval(pac, "https://intranet/", "intranet"),
        vec![PacDirective::Direct]
    );
    assert_eq!(eval(pac, "https://x.a.b.c/", "x.a.b.c"), proxy("deep:1"));
    assert_eq!(
        eval(pac, "https://skip.a.b.c/", "skip.a.b.c"),
        proxy("default:1")
    );
    assert_eq!(eval(pac, "https://a.b/", "a.b"), proxy("default:1"));
}

#[test]
fn dns_resolve_uses_local_names_only() {
    let pac = r#"
function FindProxyForURL(url, host) {
    var ip = dnsResolve(host);
    if (ip == null) return "PROXY none:1";
    if (ip == "127.0.0.1" && isResolvable(host) && isInNet(host, "127.0.0.0", "255.0.0.0"))
        return "PROXY loop:1";
    return "PROXY other:1";
}"#;
    assert_eq!(eval(pac, "http://localhost/", "localhost"), proxy("loop:1"));
    assert_eq!(eval(pac, "http://127.0.0.1/", "127.0.0.1"), proxy("loop:1"));
    // `.invalid` hiçbir zaman çözümlenmez (RFC 2606).
    assert_eq!(
        eval(pac, "http://yok.invalid/", "yok.invalid"),
        proxy("none:1")
    );
}

#[test]
fn common_pac_constructs() {
    let pac = r#"
var corp = ".corp.example";
function isCorp(h) { return dnsDomainIs(h, corp) || localHostOrDomainIs(h, "www.corp.example"); }
function FindProxyForURL(url, host) {
    host = host.toLowerCase();
    if (isPlainHostName(host)) { return "DIRECT"; }
    else if (isCorp(host)) return "SOCKS5 s:1080; DIRECT";
    if (url.substring(0, 5) == "http:" && !shExpMatch(host, "*.secure.*"))
        return "PROXY " + "plain" + ":" + (8000 + 80);
    if (convert_addr("10.0.0.1") === 167772161) return isInNet(host, "10.0.0.0", "255.0.0.0") ? "DIRECT" : "HTTPS tls:443";
    return "DIRECT"
}"#;
    assert_eq!(eval(pac, "https://www/", "WWW"), vec![PacDirective::Direct]);
    assert_eq!(
        eval(pac, "https://a.corp.example/", "a.corp.example"),
        vec![PacDirective::Socks5("s:1080".into()), PacDirective::Direct]
    );
    assert_eq!(
        eval(pac, "http://x.example/", "x.example"),
        proxy("plain:8080")
    );
    assert_eq!(
        eval(pac, "https://10.1.2.3/", "10.1.2.3"),
        vec![PacDirective::Direct]
    );
    assert_eq!(
        eval(pac, "https://x.example/", "x.example"),
        vec![PacDirective::HttpsProxy("tls:443".into())]
    );
}

#[test]
fn unsupported_function_or_construct_is_an_explicit_error() {
    let pac = r#"
function FindProxyForURL(url, host) {
    if (foo(host)) return "PROXY p:1";
    return "DIRECT";
}"#;
    let e = try_evaluate_pac(pac, "https://a/", "a").unwrap_err();
    assert!(e.contains("desteklenmeyen işlev: foo()"), "{e}");
    assert!(validate_pac(pac).is_err());

    for (src, want) in [
        ("for (var i = 0; i < 1; i++) {}", "desteklenmeyen yapı: for"),
        ("var r = /cdn/;", "düzenli ifade"),
        ("var a = [1];", "dizi"),
        (
            "if (host.match(\"x\")) {}",
            "desteklenmeyen yöntem: .match()",
        ),
        (
            "if (dnsResolveEx(host)) {}",
            "desteklenmeyen işlev: dnsResolveEx()",
        ),
        ("if (bilinmeyen) {}", "tanımsız ad: bilinmeyen"),
    ] {
        let pac = format!("function FindProxyForURL(url, host) {{ {src} return \"DIRECT\"; }}");
        let e = try_evaluate_pac(&pac, "https://a/", "a").unwrap_err();
        assert!(e.contains(want), "{src}: {e}");
    }

    let e = try_evaluate_pac("var x = 1;", "u", "h").unwrap_err();
    assert!(e.contains("FindProxyForURL"), "{e}");
    let e = try_evaluate_pac("function FindProxyForURL(u, h) { return 1; }", "u", "h").unwrap_err();
    assert!(e.contains("metin döndürmedi"), "{e}");
    let e = try_evaluate_pac(
        "function FindProxyForURL(u, h) { return \"PROXIE p:1\"; }",
        "u",
        "h",
    )
    .unwrap_err();
    assert!(e.contains("tanınmayan giriş"), "{e}");

    // Hata dönmeyen sürüm de sessizce DIRECT demez: ulaşılamayan adresle bağlantıyı kapatır.
    assert_eq!(
        evaluate_pac(pac, "https://a/", "a")[0]
            .to_proxy_url()
            .as_deref(),
        Some(PAC_FAIL_CLOSED_PROXY)
    );
}

#[tokio::test]
async fn resolver_fails_closed_and_reports_error() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.pac");
    fs::write(
        &bad,
        "function FindProxyForURL(url, host) { if (foo()) return \"PROXY p:1\"; return \"DIRECT\"; }",
    )
    .unwrap();
    let bad = bad.to_string_lossy().into_owned();
    assert_eq!(
        resolve_pac_for_url(&bad, "https://a/", "a").as_deref(),
        Some(PAC_FAIL_CLOSED_PROXY)
    );
    assert!(try_resolve_pac_for_url(&bad, "https://a/", "a").is_err());
    let e = fetch_and_cache_pac(&reqwest::Client::new(), &bad)
        .await
        .unwrap_err();
    assert!(e.contains("foo()"), "{e}");

    // Okunamayan yerel dosya da doğrudan bağlantıya düşmez.
    let missing = dir.path().join("yok.pac").to_string_lossy().into_owned();
    assert_eq!(
        resolve_pac_for_url(&missing, "https://a/", "a").as_deref(),
        Some(PAC_FAIL_CLOSED_PROXY)
    );

    // İlk giriş geçerli: "DIRECT; PROXY" doğrudandır.
    let good = dir.path().join("good.pac");
    fs::write(
        &good,
        "function FindProxyForURL(url, host) { return host == \"d\" ? \"DIRECT; PROXY p:1\" : \"PROXY p:1; DIRECT\"; }",
    )
    .unwrap();
    let good = good.to_string_lossy().into_owned();
    assert_eq!(resolve_pac_for_url(&good, "https://d/", "d"), None);
    assert_eq!(
        resolve_pac_for_url(&good, "https://e/", "e").as_deref(),
        Some("http://p:1")
    );
    assert!(
        fetch_and_cache_pac(&reqwest::Client::new(), &good)
            .await
            .is_ok()
    );
}
