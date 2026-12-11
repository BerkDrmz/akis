//! BitTorrent RSS otomasyonu (K04).
//!
//! - İçermeli / içermemeli süzgeçleri: joker (`*`, `?`) veya temel düzenli ifade (regex).
//! - Bölüm aralıkları: `1x5-8`, `S01E05`, `S01E01-E12`, virgüllü listeler (`1x1-3, 1x5`).
//! - Her bölümü bir kez alma (bölüm ve GUID tekilleştirme), kural başına klasör, başlatmadan ekleme,
//!   besleme seçimi.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::torrent::TorrentAddOptions;
use super::{Manager, ManagerError};

pub const TORRENT_RSS_KEY: &str = "torrent_rss";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    #[default]
    Wildcard,
    Regex,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RssFeed {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub last_checked: Option<i64>,
    pub last_error: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RssRule {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub include: String,
    #[serde(default)]
    pub exclude: String,
    #[serde(default)]
    pub mode: MatchMode,
    /// Ör. `1x5-8`, `S01E05`, `S01E01-E10`
    #[serde(default)]
    pub episode_filter: Option<String>,
    /// Her bölümü bir kez alma (K04).
    #[serde(default = "default_true")]
    pub dedupe_episodes: bool,
    /// Kural başına kaydetme klasörü.
    #[serde(default)]
    pub save_dir: Option<PathBuf>,
    /// Başlatmadan (duraklatılmış) ekleme.
    #[serde(default)]
    pub add_paused: bool,
    /// Hangi beslemelerde geçerli (boşsa tüm etkin beslemeler).
    #[serde(default)]
    pub feed_ids: Vec<String>,
    /// Daha önce indirilmiş bölüm anahtarları (`S01E05` veya GUID).
    #[serde(default)]
    pub seen_keys: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RssState {
    pub feeds: Vec<RssFeed>,
    pub rules: Vec<RssRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RssItem {
    pub title: String,
    pub link: String,
    pub guid: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RssPollSummary {
    pub checked_feeds: usize,
    pub matched_items: usize,
    pub added_torrents: usize,
    pub errors: Vec<String>,
}

/// Başlıktan `(sezon, bölüm)` bilgisini ayıklar (`S01E05`, `1x08`, `s2e12`).
pub fn parse_episode(title: &str) -> Option<(u32, u32)> {
    let bytes = title.as_bytes();
    let n = bytes.len();
    for i in 0..n {
        // S01E05 biçimi
        if matches!(bytes[i], b'S' | b's') && i + 3 < n && bytes[i + 1].is_ascii_digit() {
            let mut j = i + 1;
            while j < n && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j < n
                && matches!(bytes[j], b'E' | b'e')
                && j + 1 < n
                && bytes[j + 1].is_ascii_digit()
            {
                let mut k = j + 1;
                while k < n && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if let (Ok(s), Ok(e)) = (
                    title[i + 1..j].parse::<u32>(),
                    title[j + 1..k].parse::<u32>(),
                ) {
                    return Some((s, e));
                }
            }
        }
        // 1x05 biçimi (sözcük başında)
        if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let mut j = i;
            while j < n && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j < n
                && matches!(bytes[j], b'x' | b'X')
                && j + 1 < n
                && bytes[j + 1].is_ascii_digit()
            {
                let mut k = j + 1;
                while k < n && bytes[k].is_ascii_digit() {
                    k += 1;
                }
                if (k == n || !bytes[k].is_ascii_alphanumeric())
                    && let (Ok(s), Ok(e)) =
                        (title[i..j].parse::<u32>(), title[j + 1..k].parse::<u32>())
                    && s <= 99
                    && e <= 999
                {
                    return Some((s, e));
                }
            }
        }
    }
    None
}

/// Bölüm aralığı süzgecini doğrular (`1x5-8`, `S01E05`, `S01E01-E12`, `1x1-3, 2x1-`).
pub fn matches_episode_filter(ep: (u32, u32), filter: &str) -> bool {
    let trimmed = filter.trim();
    if trimmed.is_empty() {
        return true;
    }
    for part in trimmed.split([',', ';']) {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        if matches_single_ep_spec(ep, p) {
            return true;
        }
    }
    false
}

fn matches_single_ep_spec((season, episode): (u32, u32), spec: &str) -> bool {
    let low = spec.trim().to_ascii_lowercase();
    // `1x5-8` veya `1x5` veya `1x5-`
    if let Some((s_str, rest)) = low.split_once('x')
        && let Ok(s) = s_str.trim().parse::<u32>()
    {
        if s != season {
            return false;
        }
        return match_ep_range(episode, rest);
    }
    // `s01e05-e08` veya `s01e05-08` veya `s01e05`
    if let Some(after_s) = low.strip_prefix('s')
        && let Some((s_str, rest)) = after_s.split_once('e')
        && let Ok(s) = s_str.trim().parse::<u32>()
    {
        if s != season {
            return false;
        }
        return match_ep_range(episode, rest);
    }
    false
}

fn match_ep_range(ep: u32, raw: &str) -> bool {
    let cleaned = raw.trim().replace('e', "");
    if let Some((a, b)) = cleaned.split_once('-') {
        let Ok(start) = a.trim().parse::<u32>() else {
            return false;
        };
        if b.trim().is_empty() {
            return ep >= start;
        }
        let Ok(end) = b.trim().parse::<u32>() else {
            return false;
        };
        ep >= start && ep <= end
    } else {
        cleaned.parse::<u32>().is_ok_and(|target| ep == target)
    }
}

/// Joker (`*`, `?`) büyük/küçük harf duyarsız eşleştirici (DP, geri izleme patlaması yok).
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Hafif düzenli ifade eşleştirici (`|`, `^`, `$`, `.`, `.*`, `.+`, `\d`, `\w`, `?`, `*`, `+`, `[abc]`, harf duyarsız).
pub fn simple_regex_match(pattern: &str, text: &str) -> bool {
    let text_l: Vec<char> = text.to_lowercase().chars().collect();
    for branch in pattern.split('|') {
        let b = branch.trim();
        if b.is_empty() {
            continue;
        }
        let anchored_start = b.starts_with('^');
        let anchored_end = b.ends_with('$');
        let inner = b.trim_start_matches('^').trim_end_matches('$');
        let toks = compile_regex_tokens(inner);
        let starts: std::ops::RangeInclusive<usize> = if anchored_start {
            0..=0
        } else {
            0..=text_l.len()
        };
        for st in starts {
            if regex_match_at(&toks, 0, &text_l, st, anchored_end, 0) {
                return true;
            }
        }
    }
    false
}

#[derive(Clone)]
enum Atom {
    Any,
    Digit,
    Word,
    Char(char),
    Set(Vec<char>),
}

#[derive(Clone)]
struct Tok {
    atom: Atom,
    min: usize,
    max: Option<usize>,
}

fn compile_regex_tokens(pat: &str) -> Vec<Tok> {
    let chars: Vec<char> = pat.to_lowercase().chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let atom = match chars[i] {
            '.' => {
                i += 1;
                Atom::Any
            }
            '\\' if i + 1 < chars.len() => {
                let c = chars[i + 1];
                i += 2;
                match c {
                    'd' => Atom::Digit,
                    'w' => Atom::Word,
                    other => Atom::Char(other),
                }
            }
            '[' => {
                i += 1;
                let mut set = Vec::new();
                while i < chars.len() && chars[i] != ']' {
                    if i + 2 < chars.len() && chars[i + 1] == '-' && chars[i + 2] != ']' {
                        for c in chars[i]..=chars[i + 2] {
                            set.push(c);
                        }
                        i += 3;
                    } else {
                        set.push(chars[i]);
                        i += 1;
                    }
                }
                if i < chars.len() && chars[i] == ']' {
                    i += 1;
                }
                Atom::Set(set)
            }
            '(' | ')' => {
                i += 1;
                continue;
            }
            c => {
                i += 1;
                Atom::Char(c)
            }
        };
        let (min, max) = match chars.get(i) {
            Some('*') => {
                i += 1;
                (0, None)
            }
            Some('+') => {
                i += 1;
                (1, None)
            }
            Some('?') => {
                i += 1;
                (0, Some(1))
            }
            _ => (1, Some(1)),
        };
        out.push(Tok { atom, min, max });
    }
    out
}

fn atom_matches(a: &Atom, c: char) -> bool {
    match a {
        Atom::Any => true,
        Atom::Digit => c.is_ascii_digit(),
        Atom::Word => c.is_alphanumeric() || c == '_',
        Atom::Char(x) => *x == c,
        Atom::Set(v) => v.contains(&c),
    }
}

fn regex_match_at(
    toks: &[Tok],
    ti: usize,
    text: &[char],
    pos: usize,
    anchored_end: bool,
    steps: usize,
) -> bool {
    if steps > 10_000 {
        return false;
    }
    if ti == toks.len() {
        return !anchored_end || pos == text.len();
    }
    let tok = &toks[ti];
    let mut max_take = 0usize;
    while pos + max_take < text.len()
        && tok.max.is_none_or(|m| max_take < m)
        && atom_matches(&tok.atom, text[pos + max_take])
    {
        max_take += 1;
    }
    for take in (tok.min..=max_take).rev() {
        if regex_match_at(toks, ti + 1, text, pos + take, anchored_end, steps + 1) {
            return true;
        }
    }
    false
}

/// Bir RSS öğesinin kurala uyup uymadığını sınar; eşleşirse tekilleştirme anahtarını döner.
pub fn rule_matches_item(rule: &RssRule, item: &RssItem) -> Option<String> {
    if !rule.enabled {
        return None;
    }
    let matcher = |pat: &str| -> bool {
        if pat.trim().is_empty() {
            return false;
        }
        match rule.mode {
            MatchMode::Wildcard => {
                let p = if pat.contains('*') || pat.contains('?') {
                    pat.to_string()
                } else {
                    format!("*{pat}*")
                };
                wildcard_match(&p, &item.title)
            }
            MatchMode::Regex => simple_regex_match(pat, &item.title),
        }
    };

    if !rule.include.trim().is_empty() && !matcher(&rule.include) {
        return None;
    }
    if !rule.exclude.trim().is_empty() && matcher(&rule.exclude) {
        return None;
    }
    let ep = parse_episode(&item.title);
    if let Some(ref ef) = rule.episode_filter
        && !ef.trim().is_empty()
    {
        let parsed = ep?;
        if !matches_episode_filter(parsed, ef) {
            return None;
        }
    }
    let dedupe_key = if rule.dedupe_episodes
        && let Some((s, e)) = ep
    {
        format!("S{s:02}E{e:02}")
    } else if !item.guid.is_empty() {
        item.guid.clone()
    } else {
        item.link.clone()
    };
    if rule.seen_keys.contains(&dedupe_key) {
        return None;
    }
    Some(dedupe_key)
}

/// RSS 2.0 ve Atom beslemelerinden `<item>` / `<entry>` öğelerini güvenle ayıklar.
pub fn parse_rss_xml(xml: &str) -> Vec<RssItem> {
    let mut items = Vec::new();
    for tag in ["item", "entry"] {
        let open = format!("<{tag}");
        let close = format!("</{tag}>");
        let mut rest = xml;
        while let Some(start) = rest.find(&open) {
            let after_open = &rest[start..];
            let Some(end) = after_open.find(&close) else {
                break;
            };
            let block = &after_open[..end];
            let title = extract_xml_text(block, "title").unwrap_or_default();
            let link = extract_enclosure_url(block)
                .or_else(|| extract_xml_text(block, "link"))
                .or_else(|| extract_atom_href(block))
                .unwrap_or_default();
            let guid = extract_xml_text(block, "guid")
                .or_else(|| extract_xml_text(block, "id"))
                .unwrap_or_else(|| link.clone());
            if !title.is_empty() && !link.is_empty() {
                items.push(RssItem { title, link, guid });
            }
            rest = &after_open[end + close.len()..];
            if items.len() >= 500 {
                break;
            }
        }
    }
    items
}

fn extract_xml_text(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let pos = block.find(&open)?;
    let after = &block[pos + open.len()..];
    let gt = after.find('>')?;
    let body = &after[gt + 1..];
    let end = body.find(&close)?;
    let raw = body[..end].trim();
    let un_cdata = raw
        .strip_prefix("<![CDATA[")
        .and_then(|s| s.strip_suffix("]]>"))
        .unwrap_or(raw);
    Some(
        un_cdata
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .trim()
            .to_string(),
    )
}

fn extract_enclosure_url(block: &str) -> Option<String> {
    let pos = block.find("<enclosure")?;
    let slice = &block[pos..(pos + 600).min(block.len())];
    let u = slice.find("url=\"")?;
    let after = &slice[u + 5..];
    let end = after.find('"')?;
    Some(after[..end].replace("&amp;", "&"))
}

fn extract_atom_href(block: &str) -> Option<String> {
    let pos = block.find("<link")?;
    let slice = &block[pos..(pos + 500).min(block.len())];
    let h = slice.find("href=\"")?;
    let after = &slice[h + 6..];
    let end = after.find('"')?;
    Some(after[..end].replace("&amp;", "&"))
}

impl Manager {
    pub fn rss_state(&self) -> RssState {
        self.store
            .setting::<RssState>(TORRENT_RSS_KEY)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn save_rss_state(&self, st: &RssState) -> Result<(), ManagerError> {
        self.store.set_setting(TORRENT_RSS_KEY, st)?;
        Ok(())
    }

    pub fn save_rss_feed(&self, feed: RssFeed) -> Result<RssState, ManagerError> {
        let mut st = self.rss_state();
        st.feeds.retain(|f| f.id != feed.id);
        st.feeds.push(feed);
        self.save_rss_state(&st)?;
        Ok(st)
    }

    pub fn delete_rss_feed(&self, id: &str) -> Result<RssState, ManagerError> {
        let mut st = self.rss_state();
        st.feeds.retain(|f| f.id != id);
        self.save_rss_state(&st)?;
        Ok(st)
    }

    pub fn save_rss_rule(&self, rule: RssRule) -> Result<RssState, ManagerError> {
        let mut st = self.rss_state();
        st.rules.retain(|r| r.id != rule.id);
        st.rules.push(rule);
        self.save_rss_state(&st)?;
        Ok(st)
    }

    pub fn delete_rss_rule(&self, id: &str) -> Result<RssState, ManagerError> {
        let mut st = self.rss_state();
        st.rules.retain(|r| r.id != id);
        self.save_rss_state(&st)?;
        Ok(st)
    }

    /// Etkin RSS beslemelerini tarar, kurallarla eşleşen yeni bölümleri tekilleştirerek ekler.
    pub async fn poll_rss_feeds(&self) -> Result<RssPollSummary, ManagerError> {
        let mut st = self.rss_state();
        let allow_http = self
            .allow_insecure_http
            .load(std::sync::atomic::Ordering::Relaxed);
        let client = self.network().client_with(allow_http, &[], None)?;
        let mut checked_feeds = 0usize;
        let mut matched_items = 0usize;
        let mut added_torrents = 0usize;
        let mut errors = Vec::new();

        for feed in &mut st.feeds {
            if !feed.enabled {
                continue;
            }
            checked_feeds += 1;
            let resp =
                match tokio::time::timeout(Duration::from_secs(15), client.get(&feed.url).send())
                    .await
                {
                    Ok(Ok(r)) if r.status().is_success() => r,
                    Ok(Ok(r)) => {
                        let msg = format!("{}: HTTP {}", feed.name, r.status().as_u16());
                        feed.last_error = Some(msg.clone());
                        errors.push(msg);
                        continue;
                    }
                    Ok(Err(e)) => {
                        let msg = format!("{}: {e}", feed.name);
                        feed.last_error = Some(msg.clone());
                        errors.push(msg);
                        continue;
                    }
                    Err(_) => {
                        let msg = format!("{}: zaman aşımı", feed.name);
                        feed.last_error = Some(msg.clone());
                        errors.push(msg);
                        continue;
                    }
                };
            let Ok(xml) = resp.text().await else {
                continue;
            };
            feed.last_error = None;
            feed.last_checked = Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0),
            );

            let items = parse_rss_xml(&xml);
            for item in items {
                for rule in &mut st.rules {
                    if !rule.feed_ids.is_empty() && !rule.feed_ids.contains(&feed.id) {
                        continue;
                    }
                    let Some(key) = rule_matches_item(rule, &item) else {
                        continue;
                    };
                    matched_items += 1;
                    let opts = TorrentAddOptions {
                        save_dir: rule.save_dir.clone(),
                        start_paused: rule.add_paused,
                        ..Default::default()
                    };
                    let ok = if item.link.starts_with("magnet:?") {
                        self.add_magnet(&item.link, opts).is_ok()
                    } else if let Ok(Ok(r)) =
                        tokio::time::timeout(Duration::from_secs(15), client.get(&item.link).send())
                            .await
                        && r.status().is_success()
                        && let Ok(bytes) = r.bytes().await
                        && bytes.len() <= super::torrent::MAX_TORRENT_BYTES
                    {
                        self.add_torrent_bytes(&bytes, opts).is_ok()
                    } else {
                        false
                    };
                    if ok {
                        added_torrents += 1;
                        rule.seen_keys.push(key);
                        if rule.seen_keys.len() > 2000 {
                            rule.seen_keys.drain(0..500);
                        }
                    }
                }
            }
        }

        self.save_rss_state(&st)?;
        Ok(RssPollSummary {
            checked_feeds,
            matched_items,
            added_torrents,
            errors,
        })
    }
}
