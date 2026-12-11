//! PAC (`FindProxyForURL`) proxy çözümleyici, sistem proxy algılama (`scutil`/env) ve
//! `SecretStore` tabanlı proxy kimlik doğrulama yardımcıları (D01, C03).
//!
//! PAC betiği gerçek bir JavaScript motorunda çalışmaz: PAC'larda kullanılan küçük bir alt küme
//! (işlev tanımı, `var`, `if/else`, `return`, `&& || !`, `== != === !==`, `+`, `?:`, dize
//! yöntemleri ve standart PAC işlevleri) burada yorumlanır. Tanınmayan yapı ya da işlev görülünce
//! sessizce `DIRECT` dönülmez, açık hata verilir. Yönlendirme sırasında hata olursa bağlantı
//! kapalı tutulur (bkz. [`PAC_FAIL_CLOSED_PROXY`]) ve günlüğe yazılır.

use std::collections::HashMap;
use std::fs;
use std::hash::{Hash as _, Hasher as _};
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs as _};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use url::Url;

const MAX_PAC_BYTES: usize = 1024 * 1024;

/// PAC değerlendirilemediğinde dönen, bilerek ulaşılamayan proxy adresi (`.invalid` hiçbir zaman
/// çözümlenmez). Trafik sessizce doğrudan gitmez; bağlantı bu adla başarısız olur.
pub const PAC_FAIL_CLOSED_PROXY: &str = "http://akis-pac-hatasi.invalid:9";
const PAC_FAIL_CLOSED_HOSTPORT: &str = "akis-pac-hatasi.invalid:9";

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
/// Hoşgörülü sürüm: tanınmayan girişleri atlar. Değerlendirici [`parse_pac_result_strict`] kullanır.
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

/// PAC dönüş dizesini katı ayrıştırır: tanınmayan giriş hatadır. Boş dize `DIRECT` sayılır.
pub fn parse_pac_result_strict(raw: &str) -> Result<Vec<PacDirective>, String> {
    let mut out = Vec::new();
    for entry in raw.split(';') {
        let parts: Vec<&str> = entry.split_whitespace().collect();
        let d = match (parts.first().map(|k| k.to_ascii_uppercase()), parts.get(1)) {
            (None, _) => continue,
            (Some(k), None) if k == "DIRECT" && parts.len() == 1 => PacDirective::Direct,
            (Some(k), Some(hp)) if parts.len() == 2 => match k.as_str() {
                "PROXY" | "HTTP" => PacDirective::HttpProxy((*hp).to_string()),
                "HTTPS" => PacDirective::HttpsProxy((*hp).to_string()),
                "SOCKS" | "SOCKS4" => PacDirective::Socks4((*hp).to_string()),
                "SOCKS5" => PacDirective::Socks5((*hp).to_string()),
                _ => return Err(bad_entry(entry)),
            },
            _ => return Err(bad_entry(entry)),
        };
        out.push(d);
    }
    if out.is_empty() {
        out.push(PacDirective::Direct);
    }
    Ok(out)
}

fn bad_entry(entry: &str) -> String {
    format!("PAC dönüşünde tanınmayan giriş: \"{}\"", entry.trim())
}

fn wildcard_match(text: &str, pat: &str) -> bool {
    let t: Vec<char> = text.chars().collect();
    let p: Vec<char> = pat.chars().collect();
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star, mut m) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            m = ti;
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            ti += 1;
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

fn is_in_net(ip: Ipv4Addr, net: &str, mask: &str) -> bool {
    let (Ok(n), Ok(m)) = (
        net.trim().parse::<Ipv4Addr>(),
        mask.trim().parse::<Ipv4Addr>(),
    ) else {
        return false;
    };
    (u32::from(ip) & u32::from(m)) == (u32::from(n) & u32::from(m))
}

// ============================================================================
// DNS yardımcıları (`dnsResolve`, `isResolvable`, `isInNet`, `myIpAddress`)
// ============================================================================

const DNS_TIMEOUT: Duration = Duration::from_secs(2);
const DNS_TTL: Duration = Duration::from_secs(60);

type DnsCache = Mutex<HashMap<String, (Option<IpAddr>, Instant)>>;

/// Sistem çözümleyicisiyle ad çözer (IPv4 öncelikli). Değerlendirme senkron olduğundan sorgu ayrı
/// iş parçacığında yapılır ve en çok [`DNS_TIMEOUT`] beklenir; sonuç kısa süre önbellekte tutulur.
fn dns_resolve(host: &str) -> Option<IpAddr> {
    let h = host.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    if h.is_empty() {
        return None;
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return Some(ip);
    }
    static CACHE: OnceLock<DnsCache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((ip, at)) = cache.lock().unwrap().get(&h)
        && at.elapsed() < DNS_TTL
    {
        return *ip;
    }
    let (tx, rx) = mpsc::channel();
    let name = h.clone();
    let spawned = std::thread::Builder::new()
        .name("akis-pac-dns".into())
        .spawn(move || {
            let ips: Vec<IpAddr> = (name.as_str(), 0u16)
                .to_socket_addrs()
                .map(|it| it.map(|a| a.ip()).collect())
                .unwrap_or_default();
            let _ = tx.send(ips);
        });
    let ip = match spawned.ok().and_then(|_| rx.recv_timeout(DNS_TIMEOUT).ok()) {
        Some(ips) => ips
            .iter()
            .find(|ip| ip.is_ipv4())
            .or_else(|| ips.first())
            .copied(),
        None => None,
    };
    let mut c = cache.lock().unwrap();
    if c.len() >= 256 {
        c.clear();
    }
    c.insert(h, (ip, Instant::now()));
    ip
}

/// Varsayılan yoldaki yerel IPv4 adresi. UDP `connect` paket göndermez, yalnızca yönlendirme
/// tablosuna bakar (192.0.2.1 belgeleme ağıdır).
fn my_ip_address() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("192.0.2.1:9")?;
            s.local_addr()
        })
        .ok()
        .map(|a| a.ip())
        .filter(|ip| !ip.is_unspecified())
        .map_or_else(|| "127.0.0.1".to_string(), |ip| ip.to_string())
}

// ============================================================================
// Simgeleyici: dizeler, kaçışlar, `//` ve `/* */` yorumları dize sınırlarına göre ayrılır.
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(f64),
    Punct(&'static str),
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    line: usize,
}

const PUNCTS: [&str; 33] = [
    "===", "!==", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "++", "--", "(", ")", "{", "}",
    "[", "]", ",", ";", "!", "<", ">", "+", "-", "*", "/", "%", "=", "?", ":", ".", "&",
];

fn tokenize(src: &str) -> Result<Vec<Token>, String> {
    let c: Vec<char> = src.chars().collect();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut out: Vec<Token> = Vec::new();
    while i < c.len() {
        let ch = c[i];
        let next = c.get(i + 1).copied();
        if ch == '\n' {
            line += 1;
            i += 1;
        } else if ch.is_whitespace() || ch == '\u{feff}' {
            i += 1;
        } else if ch == '/' && next == Some('/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && next == Some('*') {
            let start = line;
            i += 2;
            loop {
                if i + 1 >= c.len() {
                    return Err(format!(
                        "PAC betiğinde kapanmamış /* yorumu (satır {start})"
                    ));
                }
                if c[i] == '*' && c[i + 1] == '/' {
                    i += 2;
                    break;
                }
                if c[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
        } else if ch == '"' || ch == '\'' {
            let (s, end) = read_string(&c, i, line)?;
            out.push(Token {
                tok: Tok::Str(s),
                line,
            });
            i = end;
        } else if ch.is_ascii_digit() || (ch == '.' && next.is_some_and(|n| n.is_ascii_digit())) {
            let start = i;
            if ch == '0' && matches!(next, Some('x' | 'X')) {
                i += 2;
                while i < c.len() && c[i].is_ascii_hexdigit() {
                    i += 1;
                }
                let hex: String = c[start + 2..i].iter().collect();
                let n = u64::from_str_radix(&hex, 16)
                    .map_err(|_| format!("PAC betiğinde geçersiz sayı (satır {line})"))?;
                out.push(Token {
                    tok: Tok::Num(n as f64),
                    line,
                });
                continue;
            }
            while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.') {
                i += 1;
            }
            if i < c.len() && matches!(c[i], 'e' | 'E') {
                i += 1;
                if i < c.len() && matches!(c[i], '+' | '-') {
                    i += 1;
                }
                while i < c.len() && c[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let text: String = c[start..i].iter().collect();
            let n = text
                .parse::<f64>()
                .map_err(|_| format!("PAC betiğinde geçersiz sayı \"{text}\" (satır {line})"))?;
            out.push(Token {
                tok: Tok::Num(n),
                line,
            });
        } else if ch.is_alphabetic() || ch == '_' || ch == '$' {
            let start = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_' || c[i] == '$') {
                i += 1;
            }
            out.push(Token {
                tok: Tok::Ident(c[start..i].iter().collect()),
                line,
            });
        } else if ch == '/' && regex_allowed(out.last()) {
            return Err(format!(
                "PAC betiğinde düzenli ifade (/.../) desteklenmiyor (satır {line})"
            ));
        } else if let Some(p) = PUNCTS.iter().find(|p| {
            p.chars()
                .enumerate()
                .all(|(k, pc)| c.get(i + k) == Some(&pc))
        }) {
            out.push(Token {
                tok: Tok::Punct(p),
                line,
            });
            i += p.len();
        } else {
            return Err(format!(
                "PAC betiğinde beklenmeyen karakter '{ch}' (satır {line})"
            ));
        }
    }
    Ok(out)
}

/// `/` bir değerden sonra bölmedir; işleç, `(`, `,` ya da `return` sonrasında düzenli ifadedir.
fn regex_allowed(prev: Option<&Token>) -> bool {
    match prev.map(|t| &t.tok) {
        None => true,
        Some(Tok::Punct(p)) => !matches!(*p, ")" | "]" | "}"),
        Some(Tok::Ident(k)) => matches!(k.as_str(), "return" | "typeof" | "case"),
        Some(_) => false,
    }
}

fn read_string(c: &[char], start: usize, line: usize) -> Result<(String, usize), String> {
    let q = c[start];
    let mut s = String::new();
    let mut i = start + 1;
    let unclosed = || format!("PAC betiğinde kapanmamış dize (satır {line})");
    loop {
        let ch = *c.get(i).ok_or_else(unclosed)?;
        match ch {
            '\n' => return Err(unclosed()),
            '\\' => {
                let e = *c.get(i + 1).ok_or_else(unclosed)?;
                i += 2;
                match e {
                    'n' => s.push('\n'),
                    't' => s.push('\t'),
                    'r' => s.push('\r'),
                    'b' => s.push('\u{8}'),
                    'f' => s.push('\u{c}'),
                    'v' => s.push('\u{b}'),
                    '0' => s.push('\0'),
                    '\n' => {}
                    'x' | 'u' => {
                        let n = if e == 'x' { 2 } else { 4 };
                        let hex: String = c.get(i..i + n).ok_or_else(unclosed)?.iter().collect();
                        let v = u32::from_str_radix(&hex, 16)
                            .ok()
                            .and_then(char::from_u32)
                            .ok_or_else(|| {
                                format!("PAC betiğinde geçersiz kaçış \\{e}{hex} (satır {line})")
                            })?;
                        s.push(v);
                        i += n;
                    }
                    other => s.push(other),
                }
            }
            _ if ch == q => return Ok((s, i + 1)),
            _ => {
                s.push(ch);
                i += 1;
            }
        }
    }
}

// ============================================================================
// Ayrıştırıcı
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
}

impl Value {
    fn truthy(&self) -> bool {
        match self {
            Self::Undef | Self::Null => false,
            Self::Bool(b) => *b,
            Self::Num(n) => *n != 0.0 && !n.is_nan(),
            Self::Str(s) => !s.is_empty(),
        }
    }

    fn to_js_string(&self) -> String {
        match self {
            Self::Undef => "undefined".into(),
            Self::Null => "null".into(),
            Self::Bool(b) => b.to_string(),
            Self::Num(n) => num_to_string(*n),
            Self::Str(s) => s.clone(),
        }
    }

    fn to_num(&self) -> f64 {
        match self {
            Self::Undef => f64::NAN,
            Self::Null => 0.0,
            Self::Bool(b) => f64::from(u8::from(*b)),
            Self::Num(n) => *n,
            Self::Str(s) => {
                let t = s.trim();
                if t.is_empty() {
                    0.0
                } else if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                    u64::from_str_radix(h, 16).map_or(f64::NAN, |n| n as f64)
                } else {
                    t.parse().unwrap_or(f64::NAN)
                }
            }
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            Self::Undef => "undefined",
            Self::Null => "null",
            Self::Bool(_) => "boolean",
            Self::Num(_) => "number",
            Self::Str(_) => "string",
        }
    }
}

fn num_to_string(n: f64) -> String {
    if n.is_nan() {
        "NaN".into()
    } else if n.is_infinite() {
        if n > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else if n.fract() == 0.0 && n.abs() < 1e21 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

#[derive(Debug, Clone)]
enum Expr {
    Lit(Value),
    Var(String, usize),
    Call(String, Vec<Expr>, usize),
    Method(Box<Expr>, String, Vec<Expr>, usize),
    Length(Box<Expr>, usize),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Logic(bool, Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Assign(String, bool, Box<Expr>),
}

#[derive(Debug, Clone)]
enum Stmt {
    Var(Vec<(String, Option<Expr>)>),
    Expr(Expr),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    Block(Vec<Stmt>),
    Return(Option<Expr>),
    Empty,
}

#[derive(Debug)]
struct Func {
    params: Vec<String>,
    body: Vec<Stmt>,
}

#[derive(Debug)]
struct Program {
    funcs: HashMap<String, Func>,
    top: Vec<Stmt>,
}

const ENTRY: &str = "FindProxyForURL";

/// Desteklenen standart PAC işlevleri.
const BUILTINS: [&str; 14] = [
    "isPlainHostName",
    "dnsDomainIs",
    "localHostOrDomainIs",
    "isResolvable",
    "isInNet",
    "dnsResolve",
    "convert_addr",
    "myIpAddress",
    "dnsDomainLevels",
    "shExpMatch",
    "weekdayRange",
    "dateRange",
    "timeRange",
    "alert",
];

/// Desteklenen dize yöntemleri (ek olarak `.length` özelliği).
const METHODS: [&str; 12] = [
    "toLowerCase",
    "toUpperCase",
    "trim",
    "indexOf",
    "lastIndexOf",
    "substring",
    "substr",
    "slice",
    "charAt",
    "startsWith",
    "endsWith",
    "includes",
];

const UNSUPPORTED_KEYWORDS: [&str; 26] = [
    "for",
    "while",
    "do",
    "switch",
    "case",
    "default",
    "try",
    "catch",
    "finally",
    "throw",
    "new",
    "delete",
    "typeof",
    "instanceof",
    "in",
    "void",
    "this",
    "class",
    "break",
    "continue",
    "with",
    "yield",
    "await",
    "async",
    "import",
    "export",
];

struct Parser {
    toks: Vec<Token>,
    pos: usize,
    calls: Vec<(String, usize)>,
    in_func: bool,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }

    fn line(&self) -> usize {
        self.toks
            .get(self.pos)
            .or_else(|| self.toks.last())
            .map_or(1, |t| t.line)
    }

    fn is_punct(&self, p: &str) -> bool {
        matches!(self.peek(), Some(Tok::Punct(q)) if *q == p)
    }

    fn is_ident(&self, k: &str) -> bool {
        matches!(self.peek(), Some(Tok::Ident(q)) if q == k)
    }

    fn eat_punct(&mut self, p: &str) -> bool {
        let yes = self.is_punct(p);
        if yes {
            self.pos += 1;
        }
        yes
    }

    fn expect_punct(&mut self, p: &str) -> Result<(), String> {
        if self.eat_punct(p) {
            Ok(())
        } else {
            Err(format!(
                "PAC betiğinde '{p}' bekleniyordu (satır {})",
                self.line()
            ))
        }
    }

    fn ident(&mut self) -> Result<String, String> {
        match self.peek() {
            Some(Tok::Ident(s)) => {
                let s = s.clone();
                self.pos += 1;
                Ok(s)
            }
            _ => Err(format!(
                "PAC betiğinde ad bekleniyordu (satır {})",
                self.line()
            )),
        }
    }

    fn program(mut self) -> Result<Program, String> {
        let mut funcs = HashMap::new();
        let mut top = Vec::new();
        while self.peek().is_some() {
            if self.is_ident("function") {
                let (name, f) = self.function()?;
                funcs.insert(name, f);
            } else {
                top.push(self.statement()?);
            }
        }
        for (name, line) in &self.calls {
            if !funcs.contains_key(name) && !BUILTINS.contains(&name.as_str()) {
                return Err(format!(
                    "PAC betiğinde desteklenmeyen işlev: {name}() (satır {line})"
                ));
            }
        }
        if !funcs.contains_key(ENTRY) {
            return Err("PAC betiğinde FindProxyForURL(url, host) işlevi yok".into());
        }
        Ok(Program { funcs, top })
    }

    fn function(&mut self) -> Result<(String, Func), String> {
        let line = self.line();
        if self.in_func {
            return Err(format!(
                "PAC betiğinde iç içe işlev tanımı desteklenmiyor (satır {line})"
            ));
        }
        self.pos += 1; // function
        let name = self.ident()?;
        self.expect_punct("(")?;
        let mut params = Vec::new();
        if !self.eat_punct(")") {
            loop {
                params.push(self.ident()?);
                if self.eat_punct(")") {
                    break;
                }
                self.expect_punct(",")?;
            }
        }
        self.expect_punct("{")?;
        self.in_func = true;
        let body = self.block_rest();
        self.in_func = false;
        Ok((
            name,
            Func {
                params,
                body: body?,
            },
        ))
    }

    /// `{` tüketilmiş olarak `}`'e kadar deyimleri okur.
    fn block_rest(&mut self) -> Result<Vec<Stmt>, String> {
        let start = self.line();
        let mut out = Vec::new();
        loop {
            if self.eat_punct("}") {
                return Ok(out);
            }
            if self.peek().is_none() {
                return Err(format!("PAC betiğinde kapanmamış {{ bloğu (satır {start})"));
            }
            out.push(self.statement()?);
        }
    }

    fn statement(&mut self) -> Result<Stmt, String> {
        let line = self.line();
        let s = match self.peek() {
            Some(Tok::Punct("{")) => {
                self.pos += 1;
                return Ok(Stmt::Block(self.block_rest()?));
            }
            Some(Tok::Punct(";")) => {
                self.pos += 1;
                return Ok(Stmt::Empty);
            }
            Some(Tok::Ident(k)) => match k.as_str() {
                "var" | "let" | "const" => {
                    self.pos += 1;
                    let mut decls = Vec::new();
                    loop {
                        let name = self.ident()?;
                        let init = if self.eat_punct("=") {
                            Some(self.expr()?)
                        } else {
                            None
                        };
                        decls.push((name, init));
                        if !self.eat_punct(",") {
                            break;
                        }
                    }
                    Stmt::Var(decls)
                }
                "if" => {
                    self.pos += 1;
                    self.expect_punct("(")?;
                    let cond = self.expr()?;
                    self.expect_punct(")")?;
                    let then = Box::new(self.statement()?);
                    let other = if self.is_ident("else") {
                        self.pos += 1;
                        Some(Box::new(self.statement()?))
                    } else {
                        None
                    };
                    return Ok(Stmt::If(cond, then, other));
                }
                "return" => {
                    if !self.in_func {
                        return Err(format!("PAC betiğinde işlev dışında return (satır {line})"));
                    }
                    self.pos += 1;
                    // JS'teki gibi: `return` sonrası satır sonu ifadeyi bitirir.
                    let ends = self.peek().is_none()
                        || self.is_punct(";")
                        || self.is_punct("}")
                        || self.line() > line;
                    Stmt::Return(if ends { None } else { Some(self.expr()?) })
                }
                "function" => {
                    return Err(format!(
                        "PAC betiğinde iç içe işlev tanımı desteklenmiyor (satır {line})"
                    ));
                }
                "else" => {
                    return Err(format!("PAC betiğinde beklenmeyen else (satır {line})"));
                }
                kw if UNSUPPORTED_KEYWORDS.contains(&kw) => {
                    return Err(format!(
                        "PAC betiğinde desteklenmeyen yapı: {kw} (satır {line})"
                    ));
                }
                _ => Stmt::Expr(self.expr()?),
            },
            _ => Stmt::Expr(self.expr()?),
        };
        self.eat_punct(";");
        Ok(s)
    }

    fn expr(&mut self) -> Result<Expr, String> {
        let line = self.line();
        let lhs = self.conditional()?;
        let add = if self.eat_punct("=") {
            false
        } else if self.eat_punct("+=") {
            true
        } else {
            return Ok(lhs);
        };
        let Expr::Var(name, _) = lhs else {
            return Err(format!("PAC betiğinde geçersiz atama (satır {line})"));
        };
        Ok(Expr::Assign(name, add, Box::new(self.expr()?)))
    }

    fn conditional(&mut self) -> Result<Expr, String> {
        let c = self.logic(false)?;
        if !self.eat_punct("?") {
            return Ok(c);
        }
        let a = self.expr()?;
        self.expect_punct(":")?;
        let b = self.expr()?;
        Ok(Expr::Cond(Box::new(c), Box::new(a), Box::new(b)))
    }

    /// `and == false`: `||` düzeyi, `true`: `&&` düzeyi.
    fn logic(&mut self, and: bool) -> Result<Expr, String> {
        let op = if and { "&&" } else { "||" };
        let mut lhs = if and {
            self.binary(0)?
        } else {
            self.logic(true)?
        };
        while self.eat_punct(op) {
            let rhs = if and {
                self.binary(0)?
            } else {
                self.logic(true)?
            };
            lhs = Expr::Logic(and, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn binary(&mut self, level: usize) -> Result<Expr, String> {
        const LEVELS: [&[&str]; 4] = [
            &["===", "!==", "==", "!="],
            &["<=", ">=", "<", ">"],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        if level == LEVELS.len() {
            return self.unary();
        }
        let mut lhs = self.binary(level + 1)?;
        loop {
            let Some(op) = LEVELS[level].iter().find(|op| self.is_punct(op)) else {
                return Ok(lhs);
            };
            self.pos += 1;
            let rhs = self.binary(level + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        for op in ["!", "-", "+"] {
            if self.eat_punct(op) {
                return Ok(Expr::Unary(op, Box::new(self.unary()?)));
            }
        }
        self.postfix()
    }

    fn args(&mut self) -> Result<Vec<Expr>, String> {
        let mut args = Vec::new();
        if self.eat_punct(")") {
            return Ok(args);
        }
        loop {
            args.push(self.expr()?);
            if self.eat_punct(")") {
                return Ok(args);
            }
            self.expect_punct(",")?;
        }
    }

    fn postfix(&mut self) -> Result<Expr, String> {
        let mut e = self.primary()?;
        loop {
            let line = self.line();
            if self.eat_punct(".") {
                let name = self.ident()?;
                if self.eat_punct("(") {
                    if !METHODS.contains(&name.as_str()) {
                        return Err(format!(
                            "PAC betiğinde desteklenmeyen yöntem: .{name}() (satır {line})"
                        ));
                    }
                    let args = self.args()?;
                    e = Expr::Method(Box::new(e), name, args, line);
                } else if name == "length" {
                    e = Expr::Length(Box::new(e), line);
                } else {
                    return Err(format!(
                        "PAC betiğinde desteklenmeyen özellik: .{name} (satır {line})"
                    ));
                }
            } else if self.is_punct("(") {
                return Err(format!(
                    "PAC betiğinde yalnızca adla işlev çağrısı desteklenir (satır {line})"
                ));
            } else {
                return Ok(e);
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let line = self.line();
        let Some(tok) = self.peek().cloned() else {
            return Err(format!(
                "PAC betiği beklenmedik biçimde bitti (satır {line})"
            ));
        };
        self.pos += 1;
        Ok(match tok {
            Tok::Num(n) => Expr::Lit(Value::Num(n)),
            Tok::Str(s) => Expr::Lit(Value::Str(s)),
            Tok::Ident(k) => match k.as_str() {
                "true" => Expr::Lit(Value::Bool(true)),
                "false" => Expr::Lit(Value::Bool(false)),
                "null" => Expr::Lit(Value::Null),
                "undefined" => Expr::Lit(Value::Undef),
                "function" => {
                    return Err(format!(
                        "PAC betiğinde işlev ifadesi desteklenmiyor (satır {line})"
                    ));
                }
                kw if UNSUPPORTED_KEYWORDS.contains(&kw) || kw == "else" => {
                    return Err(format!(
                        "PAC betiğinde desteklenmeyen yapı: {kw} (satır {line})"
                    ));
                }
                _ if self.eat_punct("(") => {
                    self.calls.push((k.clone(), line));
                    Expr::Call(k, self.args()?, line)
                }
                _ => Expr::Var(k, line),
            },
            Tok::Punct("(") => {
                let e = self.expr()?;
                self.expect_punct(")")?;
                e
            }
            Tok::Punct("[") => {
                return Err(format!("PAC betiğinde dizi desteklenmiyor (satır {line})"));
            }
            Tok::Punct("{") => {
                return Err(format!("PAC betiğinde nesne desteklenmiyor (satır {line})"));
            }
            Tok::Punct(p) => {
                return Err(format!(
                    "PAC betiğinde desteklenmeyen işleç: {p} (satır {line})"
                ));
            }
        })
    }
}

fn parse_program(script: &str) -> Result<Program, String> {
    Parser {
        toks: tokenize(script)?,
        pos: 0,
        calls: Vec::new(),
        in_func: false,
    }
    .program()
}

type ParsedCache = Mutex<HashMap<u64, Result<Arc<Program>, String>>>;

/// Aynı betik her istekte yeniden ayrıştırılmasın diye son birkaç sonucu tutar.
fn parsed_program(script: &str) -> Result<Arc<Program>, String> {
    static PARSED: OnceLock<ParsedCache> = OnceLock::new();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    script.hash(&mut h);
    let key = h.finish();
    let cache = PARSED.get_or_init(Default::default);
    if let Some(r) = cache.lock().unwrap().get(&key) {
        return r.clone();
    }
    let r = parse_program(script).map(Arc::new);
    let mut c = cache.lock().unwrap();
    if c.len() >= 16 {
        c.clear();
    }
    c.insert(key, r.clone());
    r
}

// ============================================================================
// Yorumlayıcı
// ============================================================================

const MAX_STEPS: u32 = 200_000;
const MAX_DEPTH: usize = 64;
const WEEKDAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

enum Flow {
    Normal,
    Return(Value),
}

enum DatePart {
    Day(i64),
    Month(i64),
    Year(i64),
}

struct Interp<'a> {
    prog: &'a Program,
    globals: HashMap<String, Value>,
    frames: Vec<HashMap<String, Value>>,
    steps: u32,
    now: Option<jiff::ZonedDateTime>,
}

impl<'a> Interp<'a> {
    fn tick(&mut self) -> Result<(), String> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err("PAC betiği çok uzun sürdü".into());
        }
        Ok(())
    }

    fn call_user(&mut self, f: &'a Func, args: Vec<Value>) -> Result<Value, String> {
        if self.frames.len() >= MAX_DEPTH {
            return Err("PAC betiğinde özyineleme çok derin".into());
        }
        let mut frame = HashMap::new();
        let mut args = args.into_iter();
        for p in &f.params {
            frame.insert(p.clone(), args.next().unwrap_or(Value::Undef));
        }
        self.frames.push(frame);
        let mut out = Ok(Value::Undef);
        for s in &f.body {
            match self.exec(s) {
                Ok(Flow::Normal) => {}
                Ok(Flow::Return(v)) => {
                    out = Ok(v);
                    break;
                }
                Err(e) => {
                    out = Err(e);
                    break;
                }
            }
        }
        self.frames.pop();
        out
    }

    fn exec(&mut self, s: &'a Stmt) -> Result<Flow, String> {
        self.tick()?;
        match s {
            Stmt::Empty => {}
            Stmt::Expr(e) => {
                self.eval(e)?;
            }
            Stmt::Var(decls) => {
                for (name, init) in decls {
                    let v = match init {
                        Some(e) => self.eval(e)?,
                        None => Value::Undef,
                    };
                    match self.frames.last_mut() {
                        Some(f) => f.insert(name.clone(), v),
                        None => self.globals.insert(name.clone(), v),
                    };
                }
            }
            Stmt::If(c, then, other) => {
                if self.eval(c)?.truthy() {
                    return self.exec(then);
                } else if let Some(o) = other {
                    return self.exec(o);
                }
            }
            Stmt::Block(b) => {
                for s in b {
                    if let Flow::Return(v) = self.exec(s)? {
                        return Ok(Flow::Return(v));
                    }
                }
            }
            Stmt::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(e)?,
                    None => Value::Undef,
                };
                return Ok(Flow::Return(v));
            }
        }
        Ok(Flow::Normal)
    }

    fn lookup(&self, name: &str) -> Option<&Value> {
        self.frames
            .last()
            .and_then(|f| f.get(name))
            .or_else(|| self.globals.get(name))
    }

    fn eval(&mut self, e: &'a Expr) -> Result<Value, String> {
        self.tick()?;
        Ok(match e {
            Expr::Lit(v) => v.clone(),
            Expr::Var(name, line) => self
                .lookup(name)
                .cloned()
                .ok_or_else(|| format!("PAC betiğinde tanımsız ad: {name} (satır {line})"))?,
            Expr::Assign(name, add, rhs) => {
                let mut v = self.eval(rhs)?;
                if *add {
                    let cur = self.lookup(name).cloned().unwrap_or(Value::Undef);
                    v = binary_op("+", &cur, &v);
                }
                match self.frames.last_mut() {
                    Some(f) if f.contains_key(name) => {
                        f.insert(name.clone(), v.clone());
                    }
                    _ => {
                        self.globals.insert(name.clone(), v.clone());
                    }
                }
                v
            }
            Expr::Unary(op, x) => {
                let v = self.eval(x)?;
                match *op {
                    "!" => Value::Bool(!v.truthy()),
                    "-" => Value::Num(-v.to_num()),
                    _ => Value::Num(v.to_num()),
                }
            }
            Expr::Logic(and, a, b) => {
                let l = self.eval(a)?;
                if l.truthy() == *and { self.eval(b)? } else { l }
            }
            Expr::Cond(c, a, b) => {
                if self.eval(c)?.truthy() {
                    self.eval(a)?
                } else {
                    self.eval(b)?
                }
            }
            Expr::Binary(op, a, b) => {
                let l = self.eval(a)?;
                let r = self.eval(b)?;
                binary_op(op, &l, &r)
            }
            Expr::Length(x, line) => {
                let v = self.eval(x)?;
                let s = string_receiver(&v, "length", *line)?;
                Value::Num(s.chars().count() as f64)
            }
            Expr::Method(x, name, args, line) => {
                let v = self.eval(x)?;
                let s = string_receiver(&v, name, *line)?;
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval(a)?);
                }
                string_method(&s, name, &vals)
            }
            Expr::Call(name, args, line) => {
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval(a)?);
                }
                let prog = self.prog;
                match prog.funcs.get(name) {
                    Some(f) => self.call_user(f, vals)?,
                    None => self.builtin(name, &vals, *line)?,
                }
            }
        })
    }

    fn builtin(&self, name: &str, a: &[Value], line: usize) -> Result<Value, String> {
        let need = |n: usize| -> Result<(), String> {
            if a.len() < n {
                Err(format!(
                    "PAC betiğinde {name}() en az {n} bağımsız değişken ister (satır {line})"
                ))
            } else {
                Ok(())
            }
        };
        let s = |i: usize| a.get(i).map(Value::to_js_string).unwrap_or_default();
        Ok(match name {
            "isPlainHostName" => {
                need(1)?;
                Value::Bool(!s(0).contains('.'))
            }
            "dnsDomainIs" => {
                need(2)?;
                let h = s(0).to_ascii_lowercase();
                let d = s(1).to_ascii_lowercase();
                Value::Bool(h.ends_with(&d) || (d.starts_with('.') && h == d[1..]))
            }
            "localHostOrDomainIs" => {
                need(2)?;
                let h = s(0).to_ascii_lowercase();
                let full = s(1).to_ascii_lowercase();
                Value::Bool(h == full || full.starts_with(&format!("{h}.")))
            }
            "isResolvable" => {
                need(1)?;
                Value::Bool(dns_resolve(&s(0)).is_some())
            }
            "dnsResolve" => {
                need(1)?;
                dns_resolve(&s(0)).map_or(Value::Null, |ip| Value::Str(ip.to_string()))
            }
            "isInNet" => {
                need(3)?;
                let h = s(0);
                let ip = match h.trim().parse::<Ipv4Addr>() {
                    Ok(ip) => Some(ip),
                    Err(_) => match dns_resolve(&h) {
                        Some(IpAddr::V4(v4)) => Some(v4),
                        _ => None,
                    },
                };
                Value::Bool(ip.is_some_and(|ip| is_in_net(ip, &s(1), &s(2))))
            }
            "convert_addr" => {
                need(1)?;
                let ip = s(0).trim().parse::<Ipv4Addr>().map_err(|_| {
                    format!(
                        "PAC betiğinde convert_addr(): geçersiz IPv4 adresi \"{}\" (satır {line})",
                        s(0)
                    )
                })?;
                Value::Num(f64::from(u32::from(ip)))
            }
            "myIpAddress" => Value::Str(my_ip_address()),
            "dnsDomainLevels" => {
                need(1)?;
                Value::Num(s(0).matches('.').count() as f64)
            }
            "shExpMatch" => {
                need(2)?;
                Value::Bool(wildcard_match(&s(0), &s(1)))
            }
            "weekdayRange" => Value::Bool(self.weekday_range(a, line)?),
            "dateRange" => Value::Bool(self.date_range(a, line)?),
            "timeRange" => Value::Bool(self.time_range(a, line)?),
            "alert" => {
                log::info!("PAC alert: {}", s(0));
                Value::Undef
            }
            _ => {
                return Err(format!(
                    "PAC betiğinde desteklenmeyen işlev: {name}() (satır {line})"
                ));
            }
        })
    }

    fn clock(&self, gmt: bool) -> jiff::civil::DateTime {
        let z = self.now.clone().unwrap_or_else(jiff::ZonedDateTime::now);
        if gmt {
            z.with_time_zone(jiff::tz::TimeZone::UTC).datetime()
        } else {
            z.datetime()
        }
    }

    fn weekday_range(&self, a: &[Value], line: usize) -> Result<bool, String> {
        let (a, gmt) = split_gmt(a);
        let day = |v: &Value| {
            let s = v.to_js_string();
            WEEKDAYS
                .iter()
                .position(|w| w.eq_ignore_ascii_case(s.trim()))
                .map(|p| p as i64)
                .ok_or_else(|| {
                    format!("PAC betiğinde weekdayRange(): geçersiz gün \"{s}\" (satır {line})")
                })
        };
        let today = i64::from(self.clock(gmt).weekday().to_sunday_zero_offset());
        match a {
            [d] => Ok(today == day(d)?),
            [d1, d2] => Ok(in_range(today, day(d1)?, day(d2)?)),
            _ => Err(format!(
                "PAC betiğinde weekdayRange() 1 ya da 2 gün ister (satır {line})"
            )),
        }
    }

    fn time_range(&self, a: &[Value], line: usize) -> Result<bool, String> {
        let (a, gmt) = split_gmt(a);
        let mut n = Vec::with_capacity(a.len());
        for v in a {
            let x = v.to_num();
            if !x.is_finite() {
                return Err(format!(
                    "PAC betiğinde timeRange(): geçersiz sayı \"{}\" (satır {line})",
                    v.to_js_string()
                ));
            }
            n.push(x as i64);
        }
        let t = self.clock(gmt);
        let (h, m, s) = (
            i64::from(t.hour()),
            i64::from(t.minute()),
            i64::from(t.second()),
        );
        let cur = h * 3600 + m * 60 + s;
        let (lo, hi) = match n.as_slice() {
            [h1] => return Ok(h == *h1),
            [h1, h2] => (h1 * 3600, h2 * 3600 + 3599),
            [h1, m1, h2, m2] => (h1 * 3600 + m1 * 60, h2 * 3600 + m2 * 60 + 59),
            [h1, m1, s1, h2, m2, s2] => (h1 * 3600 + m1 * 60 + s1, h2 * 3600 + m2 * 60 + s2),
            _ => {
                return Err(format!(
                    "PAC betiğinde timeRange() 1, 2, 4 ya da 6 sayı ister (satır {line})"
                ));
            }
        };
        Ok(in_range(cur, lo, hi))
    }

    fn date_range(&self, a: &[Value], line: usize) -> Result<bool, String> {
        let (a, gmt) = split_gmt(a);
        let bad = || {
            format!("PAC betiğinde dateRange(): desteklenmeyen bağımsız değişkenler (satır {line})")
        };
        let mut parts = Vec::with_capacity(a.len());
        for v in a {
            parts.push(date_part(v).ok_or_else(bad)?);
        }
        let t = self.clock(gmt);
        let (y, m, d) = (
            i64::from(t.year()),
            i64::from(t.month()) - 1,
            i64::from(t.day()),
        );
        if let [p] = parts.as_slice() {
            return Ok(match p {
                DatePart::Day(x) => d == *x,
                DatePart::Month(x) => m == *x,
                DatePart::Year(x) => y == *x,
            });
        }
        if parts.is_empty() || parts.len() % 2 != 0 || parts.len() > 6 {
            return Err(bad());
        }
        let (k1, k2) = parts.split_at(parts.len() / 2);
        let (Some(k1), Some(k2)) = (date_key(k1), date_key(k2)) else {
            return Err(bad());
        };
        let shape = |k: &[Option<i64>; 3]| k.map(|x| x.is_some());
        if shape(&k1) != shape(&k2) {
            return Err(bad());
        }
        let compose = |k: [Option<i64>; 3]| {
            k[0].unwrap_or(0) * 10_000 + k[1].unwrap_or(0) * 100 + k[2].unwrap_or(0)
        };
        let cur = compose([k1[0].map(|_| y), k1[1].map(|_| m), k1[2].map(|_| d)]);
        let (lo, hi) = (compose(k1), compose(k2));
        Ok(if k1[0].is_some() {
            lo <= cur && cur <= hi
        } else {
            in_range(cur, lo, hi)
        })
    }
}

fn split_gmt(a: &[Value]) -> (&[Value], bool) {
    match a.split_last() {
        Some((Value::Str(s), rest)) if s.eq_ignore_ascii_case("GMT") => (rest, true),
        _ => (a, false),
    }
}

/// Alt sınır üst sınırdan büyükse aralık sarar (ör. 22–6 saat, FRI–MON).
fn in_range(cur: i64, lo: i64, hi: i64) -> bool {
    if lo <= hi {
        lo <= cur && cur <= hi
    } else {
        cur >= lo || cur <= hi
    }
}

fn date_part(v: &Value) -> Option<DatePart> {
    let n = match v {
        Value::Num(n) => Some(*n),
        Value::Str(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    if let Some(n) = n.filter(|n| n.is_finite()) {
        let n = n as i64;
        return Some(if n < 32 {
            DatePart::Day(n)
        } else {
            DatePart::Year(n)
        });
    }
    let s = v.to_js_string();
    MONTHS
        .iter()
        .position(|m| m.eq_ignore_ascii_case(s.trim()))
        .map(|p| DatePart::Month(p as i64))
}

/// `[yıl, ay, gün]`; sıra gün → ay → yıl olmalı, aynı alan iki kez gelemez.
fn date_key(parts: &[DatePart]) -> Option<[Option<i64>; 3]> {
    let mut k = [None; 3];
    let mut rank = 0;
    for p in parts {
        let (r, idx, v) = match p {
            DatePart::Day(v) => (1, 2, *v),
            DatePart::Month(v) => (2, 1, *v),
            DatePart::Year(v) => (3, 0, *v),
        };
        if r <= rank {
            return None;
        }
        rank = r;
        k[idx] = Some(v);
    }
    Some(k)
}

fn string_receiver(v: &Value, name: &str, line: usize) -> Result<String, String> {
    match v {
        Value::Undef | Value::Null => Err(format!(
            "PAC betiğinde {} üzerinde .{name} kullanılamaz (satır {line})",
            v.type_name()
        )),
        Value::Str(s) => Ok(s.clone()),
        other => Err(format!(
            "PAC betiğinde .{name} yalnızca dizede desteklenir, {} verildi (satır {line})",
            other.type_name()
        )),
    }
}

fn binary_op(op: &str, l: &Value, r: &Value) -> Value {
    match op {
        "+" => match (l, r) {
            (Value::Str(_), _) | (_, Value::Str(_)) => {
                Value::Str(l.to_js_string() + &r.to_js_string())
            }
            _ => Value::Num(l.to_num() + r.to_num()),
        },
        "-" => Value::Num(l.to_num() - r.to_num()),
        "*" => Value::Num(l.to_num() * r.to_num()),
        "/" => Value::Num(l.to_num() / r.to_num()),
        "%" => Value::Num(l.to_num() % r.to_num()),
        "==" => Value::Bool(loose_eq(l, r)),
        "!=" => Value::Bool(!loose_eq(l, r)),
        "===" => Value::Bool(strict_eq(l, r)),
        "!==" => Value::Bool(!strict_eq(l, r)),
        _ => {
            let ord = match (l, r) {
                (Value::Str(a), Value::Str(b)) => Some(a.cmp(b)),
                _ => l.to_num().partial_cmp(&r.to_num()),
            };
            Value::Bool(ord.is_some_and(|o| match op {
                "<" => o.is_lt(),
                ">" => o.is_gt(),
                "<=" => o.is_le(),
                _ => o.is_ge(),
            }))
        }
    }
}

fn strict_eq(l: &Value, r: &Value) -> bool {
    match (l, r) {
        (Value::Num(a), Value::Num(b)) => a == b,
        _ => l == r,
    }
}

fn loose_eq(l: &Value, r: &Value) -> bool {
    match (l, r) {
        (Value::Undef | Value::Null, Value::Undef | Value::Null) => true,
        (Value::Undef | Value::Null, _) | (_, Value::Undef | Value::Null) => false,
        (Value::Str(a), Value::Str(b)) => a == b,
        _ => l.to_num() == r.to_num(),
    }
}

fn char_index(hay: &str, needle: &str, last: bool) -> f64 {
    let pos = if last {
        hay.rfind(needle)
    } else {
        hay.find(needle)
    };
    pos.map_or(-1.0, |b| hay[..b].chars().count() as f64)
}

fn string_method(s: &str, name: &str, a: &[Value]) -> Value {
    let chars: Vec<char> = s.chars().collect();
    let len = chars.len() as i64;
    let arg_s = |i: usize| a.get(i).map(Value::to_js_string).unwrap_or_default();
    let arg_n = |i: usize| -> Option<i64> {
        a.get(i).filter(|v| **v != Value::Undef).map(|v| {
            let n = v.to_num();
            if n.is_nan() {
                0
            } else {
                n.trunc().clamp(-1e15, 1e15) as i64
            }
        })
    };
    let sub = |from: i64, to: i64| -> Value {
        let (from, to) = (from.clamp(0, len) as usize, to.clamp(0, len) as usize);
        Value::Str(if from < to {
            chars[from..to].iter().collect()
        } else {
            String::new()
        })
    };
    let rel = |n: i64| if n < 0 { (len + n).max(0) } else { n.min(len) };
    match name {
        "toLowerCase" => Value::Str(s.to_lowercase()),
        "toUpperCase" => Value::Str(s.to_uppercase()),
        "trim" => Value::Str(s.trim().to_string()),
        "indexOf" => Value::Num(char_index(s, &arg_s(0), false)),
        "lastIndexOf" => Value::Num(char_index(s, &arg_s(0), true)),
        "substring" => {
            let x = arg_n(0).unwrap_or(0).clamp(0, len);
            let y = arg_n(1).unwrap_or(len).clamp(0, len);
            sub(x.min(y), x.max(y))
        }
        "substr" => {
            let start = rel(arg_n(0).unwrap_or(0));
            sub(start, start + arg_n(1).unwrap_or(len).max(0))
        }
        "slice" => sub(rel(arg_n(0).unwrap_or(0)), rel(arg_n(1).unwrap_or(len))),
        "charAt" => {
            let i = arg_n(0).unwrap_or(0);
            sub(i, i + 1)
        }
        "startsWith" => Value::Bool(s.starts_with(&arg_s(0))),
        "endsWith" => Value::Bool(s.ends_with(&arg_s(0))),
        _ => Value::Bool(s.contains(&arg_s(0))),
    }
}

fn evaluate_at(
    script: &str,
    url: &str,
    host: &str,
    now: Option<jiff::ZonedDateTime>,
) -> Result<Vec<PacDirective>, String> {
    let prog = parsed_program(script)?;
    let mut it = Interp {
        prog: &prog,
        globals: HashMap::new(),
        frames: Vec::new(),
        steps: 0,
        now,
    };
    for s in &prog.top {
        it.exec(s)?;
    }
    let entry = &prog.funcs[ENTRY];
    match it.call_user(entry, vec![Value::Str(url.into()), Value::Str(host.into())])? {
        Value::Str(s) => parse_pac_result_strict(&s),
        other => Err(format!(
            "FindProxyForURL metin döndürmedi ({} döndü)",
            other.type_name()
        )),
    }
}

/// Güvenli, kum havuzlu PAC (`FindProxyForURL`) değerlendirici (keyfi JS çalıştırmaz!).
/// Desteklenmeyen yapı, işlev ya da geçersiz dönüş açık hata olarak döner.
pub fn try_evaluate_pac(script: &str, url: &str, host: &str) -> Result<Vec<PacDirective>, String> {
    evaluate_at(script, url, host, None)
}

/// [`try_evaluate_pac`]'ın hata dönmeyen sürümü. Hata olursa sessizce `DIRECT` dönmez: günlüğe
/// yazar ve ulaşılamayan [`PAC_FAIL_CLOSED_PROXY`] adresini döner (bağlantı kapalı kalır).
pub fn evaluate_pac(script: &str, url: &str, host: &str) -> Vec<PacDirective> {
    try_evaluate_pac(script, url, host).unwrap_or_else(|e| {
        warn_limited(&format!("PAC hatası, bağlantı engellendi: {e}"));
        vec![PacDirective::HttpProxy(PAC_FAIL_CLOSED_HOSTPORT.into())]
    })
}

/// Aynı uyarı her istekte günlüğü doldurmasın: bir ileti 5 dakikada en çok bir kez yazılır.
fn warn_limited(msg: &str) {
    static SEEN: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    let mut seen = SEEN.get_or_init(Default::default).lock().unwrap();
    if seen
        .get(msg)
        .is_some_and(|t| t.elapsed() < Duration::from_secs(300))
    {
        return;
    }
    if seen.len() >= 64 {
        seen.clear();
    }
    seen.insert(msg.to_string(), Instant::now());
    log::warn!("{msg}");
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
        // Geçersiz betik de önbelleğe girer: eski sürüm sessizce kullanılmasın, yönlendirme
        // hatayı görüp bağlantıyı kapalı tutsun.
        cache_pac_script(trimmed, text.clone());
        validate_pac(&text)?;
        Ok(text)
    } else {
        let text = load_pac_script_sync(trimmed)
            .ok_or_else(|| format!("Yerel PAC dosyası okunamadı: {trimmed}"))?;
        validate_pac(&text)?;
        Ok(text)
    }
}

/// Betiği çalıştırmadan ayrıştırır: söz dizimi, desteklenmeyen yapı ve işlevler burada yakalanır.
pub fn validate_pac(script: &str) -> Result<(), String> {
    parsed_program(script)
        .map(|_| ())
        .map_err(|e| format!("PAC betiği kullanılamıyor: {e}"))
}

/// Verilen PAC kaynağı için hedef adresin proxy'sini çözer; `Ok(None)` doğrudan bağlantıdır.
/// İlk giriş geçerlidir (`"DIRECT; PROXY a:1"` doğrudandır; yedeğe geçiş yapılmaz).
pub fn try_resolve_pac_for_url(
    source: &str,
    url: &str,
    host: &str,
) -> Result<Option<String>, String> {
    let key = source.trim();
    let script = load_pac_script_sync(key).ok_or_else(|| {
        if key.starts_with("http://") || key.starts_with("https://") {
            format!("PAC betiği henüz indirilmedi: {key}")
        } else {
            format!("Yerel PAC dosyası okunamadı: {key}")
        }
    })?;
    let dirs = try_evaluate_pac(&script, url, host)?;
    Ok(dirs.first().and_then(PacDirective::to_proxy_url))
}

/// Uzak PAC önbellekte ya da yerel PAC dosyası diskte mi.
fn pac_available(source: &str) -> bool {
    let key = source.trim();
    if key.starts_with("http://") || key.starts_with("https://") {
        pac_cache().lock().unwrap().contains_key(key)
    } else {
        true
    }
}

/// Verilen PAC kaynağı için hedef URL/host proxy adresini senkron çözer (`reqwest::Proxy::custom` ve `geo.rs`).
///
/// Hata davranışı (günlüğe uyarı yazılır):
/// - Betik hatası ya da okunamayan yerel dosya: bağlantı kapalı tutulur, [`PAC_FAIL_CLOSED_PROXY`]
///   döner. Kullanıcı PAC seçtiyse trafiği sessizce doğrudan göndermek güvenli değil.
/// - Uzak PAC henüz indirilmemiş (önbellekte yok): yine kapalı. Betiği açılışta ve ayar
///   değişince [`Manager::run_pac_keeper`] proxy'siz indirir; her indirme de başlamadan önce
///   [`Manager::ensure_pac_loaded`] ile bekler. İndirilemiyorsa trafik sessizce doğrudan gitmez.
///   (Sistem PAC'ı `system_proxy_for_host` içinde yalnızca yüklüyse kullanılır.)
pub fn resolve_pac_for_url(source: &str, url: &str, host: &str) -> Option<String> {
    let key = source.trim();
    if !pac_available(key) {
        warn_limited(&format!(
            "PAC betiği henüz indirilmedi, bağlantı engellendi: {key}"
        ));
        return Some(PAC_FAIL_CLOSED_PROXY.to_string());
    }
    match try_resolve_pac_for_url(key, url, host) {
        Ok(p) => p,
        Err(e) => {
            warn_limited(&format!("PAC hatası, bağlantı engellendi: {e}"));
            Some(PAC_FAIL_CLOSED_PROXY.to_string())
        }
    }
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
    // Yüklenmiş sistem PAC'ının kararı geçerlidir: `DIRECT` derse elle proxy'ye düşülmez.
    if let Some(ref pac) = info.pac_url
        && pac_available(pac)
    {
        return resolve_pac_for_url(pac, &format!("https://{host}/"), host);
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

/// Uzak (`http(s)://`) PAC kaynağı mı; yerel dosya her istekte diskten okunur, indirilmez.
fn is_remote_pac(source: &str) -> bool {
    let s = source.trim();
    s.starts_with("http://") || s.starts_with("https://")
}

/// PAC indirme isteğinin üst süresi (açılışta ve indirme başlamadan önce beklenir).
const PAC_FETCH_TIMEOUT: Duration = Duration::from_secs(15);
/// Yüklü PAC'ın tazelenme aralığı (kurum betiği değişebilir).
const PAC_REFRESH: Duration = Duration::from_secs(60 * 60);
/// Başarısız indirmeden sonra yeniden deneme aralığı.
const PAC_RETRY: Duration = Duration::from_secs(30);

impl super::Manager {
    /// Seçili ağ ayarının uzak PAC kaynağı (`Proxy::Pac`), yoksa `None`.
    pub fn configured_remote_pac(&self) -> Option<String> {
        match &self.network().config().proxy {
            crate::net::Proxy::Pac { url } if is_remote_pac(url) => Some(url.trim().to_string()),
            _ => None,
        }
    }

    /// Uzak PAC betiğini indirir, denetler ve önbelleğe yazar. İstek proxy'siz gider (aynı DNS
    /// ve bağdaştırıcıyla): PAC'ın kendisinden geçseydi, betik yüklenmeden hiç indirilemezdi.
    pub async fn load_remote_pac(&self, source: &str) -> Result<String, String> {
        let client = self
            .network()
            .with_proxy(crate::net::Proxy::None)
            .client(source.trim().starts_with("http://"))
            .map_err(|e| e.to_string())?;
        tokio::time::timeout(PAC_FETCH_TIMEOUT, fetch_and_cache_pac(&client, source))
            .await
            .map_err(|_| {
                format!(
                    "PAC dosyası {} sn içinde indirilemedi: {}",
                    PAC_FETCH_TIMEOUT.as_secs(),
                    source.trim()
                )
            })?
    }

    /// Seçili uzak PAC önbellekte yoksa indirir (indirme başlamadan önce çağrılır). Hata olursa
    /// bağlantı kapalı kalır; neden günlüğe yazılır ve döndürülür.
    pub async fn ensure_pac_loaded(&self) -> Result<(), String> {
        let Some(src) = self.configured_remote_pac() else {
            return Ok(());
        };
        if pac_available(&src) {
            return Ok(());
        }
        self.load_remote_pac(&src)
            .await
            .map(|_| ())
            .inspect_err(|e| {
                warn_limited(&format!("PAC yüklenemedi, bağlantı engellendi: {e}"));
            })
    }

    /// Açılışta bir kez çağrılır (Tokio içinden): seçili uzak PAC'ı ve sistem PAC'ını hemen
    /// yükler, sonra saatte bir tazeler; başarısız olursa 30 sn'de bir yeniden dener. Ağ ayarı
    /// değişince yeni kaynak birkaç saniye içinde fark edilir.
    pub fn run_pac_keeper(self: &Arc<Self>) {
        if self
            .pac_keeper
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            return;
        }
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            const TICK: Duration = Duration::from_secs(5);
            // Kaynak → (son deneme, başarılı mı).
            let mut state: HashMap<String, (Instant, bool)> = HashMap::new();
            let mut system_checked: Option<Instant> = None;
            let mut system_pac: Option<String> = None;
            loop {
                let Some(m) = me.upgrade() else { return };
                let mut sources: Vec<String> = m.configured_remote_pac().into_iter().collect();
                if matches!(m.network().config().proxy, crate::net::Proxy::System) {
                    // `scutil --proxy` bir süreç açar; dakikada bir yeter.
                    if system_checked.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                        system_checked = Some(Instant::now());
                        system_pac = tokio::task::spawn_blocking(detect_system_proxy)
                            .await
                            .ok()
                            .and_then(|i| i.pac_url)
                            .filter(|u| is_remote_pac(u));
                    }
                    sources.extend(system_pac.clone());
                }
                for src in sources {
                    let due = match state.get(&src) {
                        None => true,
                        Some((at, true)) => at.elapsed() >= PAC_REFRESH,
                        Some((at, false)) => at.elapsed() >= PAC_RETRY,
                    };
                    if !due {
                        continue;
                    }
                    let ok = match m.load_remote_pac(&src).await {
                        Ok(_) => true,
                        Err(e) => {
                            warn_limited(&format!("PAC yüklenemedi: {e}"));
                            false
                        }
                    };
                    state.insert(src, (Instant::now(), ok));
                }
                drop(m);
                tokio::time::sleep(TICK).await;
            }
        });
    }

    /// Verilen PAC kaynağı (dosya yolu veya HTTP(S) URL) üzerinde hedef adresi değerlendirir.
    pub async fn test_pac_source(
        &self,
        pac_src: &str,
        target_url: &str,
    ) -> Result<Vec<PacDirective>, super::ManagerError> {
        let script = if is_remote_pac(pac_src) {
            self.load_remote_pac(pac_src).await
        } else {
            load_pac_script_sync(pac_src)
                .ok_or_else(|| format!("Yerel PAC dosyası okunamadı: {}", pac_src.trim()))
                .and_then(|t| validate_pac(&t).map(|_| t))
        }
        .map_err(super::ManagerError::Refused)?;
        let host = Url::parse(target_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| target_url.to_string());
        try_evaluate_pac(&script, target_url, &host).map_err(super::ManagerError::Refused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-11 Cuma 10:30:15, UTC+3 (UTC'de 07:30:15).
    fn at() -> Option<jiff::ZonedDateTime> {
        let tz = jiff::tz::TimeZone::fixed(jiff::tz::offset(3));
        Some(
            jiff::civil::date(2026, 12, 11)
                .at(10, 30, 15, 0)
                .to_zoned_datetime(tz)
                .unwrap(),
        )
    }

    fn check(cond: &str) -> bool {
        let pac = format!(
            "function FindProxyForURL(url, host) {{ return ({cond}) ? \"PROXY y:1\" : \"DIRECT\"; }}"
        );
        match evaluate_at(&pac, "https://a/", "a", at()) {
            Ok(d) => d[0] != PacDirective::Direct,
            Err(e) => panic!("{cond}: {e}"),
        }
    }

    #[test]
    fn weekday_date_and_time_ranges() {
        for (cond, want) in [
            ("weekdayRange(\"FRI\")", true),
            ("weekdayRange(\"MON\", \"FRI\")", true),
            ("weekdayRange(\"SAT\", \"MON\")", false),
            ("weekdayRange(\"THU\", \"MON\")", true),
            ("timeRange(10)", true),
            ("timeRange(7, \"GMT\")", true),
            ("timeRange(9, 10)", true),
            ("timeRange(11, 12)", false),
            ("timeRange(22, 11)", true),
            ("timeRange(10, 30, 10, 31)", true),
            ("timeRange(10, 0, 0, 10, 30, 14)", false),
            ("dateRange(11)", true),
            ("dateRange(\"DEC\")", true),
            ("dateRange(2026)", true),
            ("dateRange(1, 15)", true),
            ("dateRange(\"NOV\", \"FEB\")", true),
            ("dateRange(1, \"JAN\", 1, \"JUN\")", false),
            ("dateRange(\"JAN\", 2026, \"DEC\", 2026)", true),
            ("dateRange(1, \"DEC\", 2026, 31, \"DEC\", 2026)", true),
            ("dateRange(2020, 2025)", false),
        ] {
            assert_eq!(check(cond), want, "{cond}");
        }
        let pac = "function FindProxyForURL(u, h) { return weekdayRange(\"CUMA\") ? \"DIRECT\" : \"DIRECT\"; }";
        assert!(
            evaluate_at(pac, "u", "h", at())
                .unwrap_err()
                .contains("geçersiz gün")
        );
        let pac = "function FindProxyForURL(u, h) { return dateRange(1, 2, 3) ? \"DIRECT\" : \"DIRECT\"; }";
        assert!(
            evaluate_at(pac, "u", "h", at())
                .unwrap_err()
                .contains("dateRange")
        );
    }

    #[test]
    fn string_methods_and_operators() {
        for (cond, want) in [
            ("\"Ab.Cd\".toLowerCase() == \"ab.cd\"", true),
            ("\"abcdef\".substring(4, 1) == \"bcd\"", true),
            ("\"abcdef\".substr(-2) == \"ef\"", true),
            ("\"abcdef\".slice(1, -1) == \"bcde\"", true),
            ("\"a.b.c\".lastIndexOf(\".\") == 3", true),
            (
                "\"host\".startsWith(\"ho\") && \"host\".endsWith(\"st\")",
                true,
            ),
            ("1 == \"1\" && !(1 === \"1\") && null == undefined", true),
            ("\"b\" > \"a\" && 2 > 10 == false", true),
        ] {
            assert_eq!(check(cond), want, "{cond}");
        }
        // Paket göndermez, yalnızca yönlendirme tablosuna bakar.
        assert!(my_ip_address().parse::<Ipv4Addr>().is_ok());
    }
}
