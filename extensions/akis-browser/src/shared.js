/**
 * Akış tarayıcı uzantısı ortak saf mantık (L02, L04, L06, L07, L08, L09, L10).
 * Tarayıcı API'si gerektirmez; Node birim testleriyle doğrudan sınanır.
 */

export const HOST_NAME = "local.akis.downloads";
export const MAX_CHUNK_BYTES = 950_000; // 1 MiB native messaging sınırının altında güvenli pay (L08).

export const DEFAULT_CONFIG = {
  enabled: true,
  paused_browsers: [],
  extensions: [
    "zip", "zipx", "rar", "7z", "tar", "gz", "tgz", "xz", "txz", "bz2", "tbz2", "zst",
    "iso", "img", "dmg", "pkg", "exe", "msi", "msix", "deb", "rpm", "appimage", "apk",
    "jar", "bin", "torrent", "pdf", "epub", "mobi", "azw3", "doc", "docx", "xls",
    "xlsx", "ppt", "pptx", "odt", "ods", "odp", "psd", "mp3", "flac", "wav", "m4a",
    "aac", "ogg", "opus", "mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "flv",
    "safetensors", "gguf", "onnx",
  ],
  min_size_kb: 0,
  excluded_sites: [],
  capture_inline: false,
  use_browser_proxy: true,
  video_button_size: "auto",
  hide_video_fullscreen: true,
  video_site_rules: [],
};

export function isEn(lang) {
  const s = (lang || (typeof navigator !== "undefined" ? navigator.language : "tr") || "").toLowerCase();
  return !s.startsWith("tr");
}

export function tr(en, trText, enText) {
  return en ? enText : trText;
}

/** Joker karakterli (`*`) site/adres kalıbı eşleştirme (alt alan adları dahil; L02, L09). */
export function matchesPattern(pattern, rawUrl) {
  const p = String(pattern || "").trim().toLowerCase();
  if (!p) return false;
  let parsed;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return false;
  }
  const host = parsed.hostname.toLowerCase();
  const full = rawUrl.toLowerCase();
  if (p.includes("://") || p.includes("/")) {
    return globMatch(p, full);
  }
  if (p.startsWith("*.")) {
    const suffix = p.slice(2);
    return host === suffix || host.endsWith("." + suffix);
  }
  if (p.includes("*")) {
    return globMatch(p, host);
  }
  return host === p || host.endsWith("." + p);
}

export function globMatch(pattern, text) {
  let pi = 0;
  let si = 0;
  let star = -1;
  let mark = 0;
  while (si < text.length) {
    if (pi < pattern.length && pattern[pi] === "*") {
      star = pi++;
      mark = si;
    } else if (pi < pattern.length && pattern[pi] === text[si]) {
      pi++;
      si++;
    } else if (star !== -1) {
      pi = star + 1;
      si = ++mark;
    } else {
      return false;
    }
  }
  while (pi < pattern.length && pattern[pi] === "*") pi++;
  return pi === pattern.length;
}

export function extractExtension(filename, rawUrl) {
  const candidate = filename || (() => {
    try {
      return decodeURIComponent(new URL(rawUrl).pathname.split("/").pop() || "");
    } catch {
      return "";
    }
  })();
  const base = candidate.split(/[?#]/)[0].trim();
  const dot = base.lastIndexOf(".");
  if (dot <= 0 || dot === base.length - 1) return "";
  return base.slice(dot + 1).toLowerCase();
}

/** Tarayıcının zararlı bulduğu dosyalar (`DownloadItem.danger`): uyarısı kaybolmasın diye orada kalır. */
const DANGEROUS = ["url", "content", "host", "unwanted", "accountCompromise"];

/** Tarayıcının indirmek yerine sekmede açabildiği türler: tıklamak indirme demek değildir. */
const OPENS_IN_TAB = ["pdf", "mp3", "flac", "wav", "m4a", "aac", "ogg", "opus", "mp4", "m4v", "webm", "mov", "mkv"];

/**
 * Tıklanan bağlantı, tarayıcı indirmeyi bildirmeden Akış'ta başlatılabilir mi? Yalnız indirme olduğu
 * belli olanlar: tarayıcı aynı adresi kendisi de ister, boşa giden istek sayfa açtırmasın.
 */
export function canStartEarly({ url, filename = "", download = false }) {
  if (!/^https?:\/\//i.test(url || "")) return false;
  return download || !OPENS_IN_TAB.includes(extractExtension(filename, url));
}

/**
 * L02 yakalama kararı: tüm koşullar ve yönlendirme zinciri denetlenir.
 * Dönen `{ capture: boolean, reason: string }` günlükte ve panelde gösterilir.
 */
export function shouldCaptureDownload({
  config,
  browserId,
  url,
  finalUrl,
  redirectChain = [],
  filename = "",
  fileSize = -1,
  altBypass = false,
  danger = "safe",
  en = false,
}) {
  const cfg = { ...DEFAULT_CONFIG, ...(config || {}) };
  if (altBypass) {
    return { capture: false, reason: tr(en, "Alt/Option+tık ile atlandı", "Bypassed with Alt/Option+click") };
  }
  if (DANGEROUS.includes(danger)) {
    return { capture: false, reason: tr(en, "Tarayıcı bu dosyayı tehlikeli buldu", "The browser flagged this file as dangerous") };
  }
  if (!cfg.enabled) {
    return { capture: false, reason: tr(en, "Tarayıcı yakalaması kapalı", "Browser capture is disabled") };
  }
  if (browserId && cfg.paused_browsers.includes(browserId.toLowerCase())) {
    return { capture: false, reason: tr(en, "Bu tarayıcı için yakalama duraklatıldı", "Capture is paused for this browser") };
  }
  const targetUrl = finalUrl || url;
  if (!/^https?:\/\//i.test(targetUrl) && !/^ftps?:\/\//i.test(targetUrl)) {
    return { capture: false, reason: tr(en, "Desteklenmeyen şema (blob/data)", "Unsupported scheme (blob/data)") };
  }
  const chain = [url, finalUrl, ...redirectChain].filter(Boolean);
  for (const rule of cfg.excluded_sites) {
    if (chain.some((u) => matchesPattern(rule, u))) {
      return { capture: false, reason: tr(en, `Hariç tutulan site: ${rule}`, `Excluded site: ${rule}`) };
    }
  }
  if (cfg.min_size_kb > 0 && fileSize > 0 && fileSize < cfg.min_size_kb * 1024) {
    return {
      capture: false,
      reason: tr(en, `En küçük boyut sınırının (${cfg.min_size_kb} KB) altında`, `Below minimum size (${cfg.min_size_kb} KB)`),
    };
  }
  const ext = extractExtension(filename, targetUrl);
  if (cfg.extensions.length > 0 && (!ext || !cfg.extensions.includes(ext))) {
    return {
      capture: false,
      reason: ext
        ? tr(en, `Uzantı yakalama listesinde değil (.${ext})`, `Extension not in capture list (.${ext})`)
        : tr(en, "Dosya uzantısı yok", "No file extension"),
    };
  }
  return { capture: true, reason: tr(en, "Akış'a devredildi", "Handed off to Akış") };
}

/**
 * L04: Tarayıcının açacağı PDF/ses/video dosyalarını yakalama kararı.
 * Google Drive yazdırma sekmeleri ve gömülü PDF görüntüleyicileri hariç tutulur.
 */
export function shouldCaptureInline({ config, url, pageUrl = "", contentType = "", contentDisposition = "" }) {
  const cfg = { ...DEFAULT_CONFIG, ...(config || {}) };
  if (!cfg.enabled || !cfg.capture_inline) return false;
  if (/attachment/i.test(contentDisposition)) return false;
  // Google Drive yazdırma / belge önizleme ve gömülü PDF görüntüleyiciler hariç (L04).
  const checkUrls = [url, pageUrl].filter(Boolean);
  for (const u of checkUrls) {
    if (
      /drive\.google\.com|docs\.google\.com/i.test(u) &&
      /(print|export|preview|viewer)/i.test(u)
    ) {
      return false;
    }
    if (/pdfjs|viewer\.html/i.test(u)) return false;
    for (const rule of cfg.excluded_sites) {
      if (matchesPattern(rule, u)) return false;
    }
  }
  const ct = contentType.split(";")[0].trim().toLowerCase();
  return ct === "application/pdf" || ct.startsWith("audio/") || ct.startsWith("video/");
}

/** Video siteleri (`video.rs` `looks_like_video_url` ile aynı liste). */
export const VIDEO_HOSTS = [
  "youtube.com", "youtu.be", "vimeo.com", "twitch.tv", "dailymotion.com", "tiktok.com", "bilibili.com",
  "soundcloud.com", "bandcamp.com", "rumble.com", "odysee.com", "kick.com", "x.com", "twitter.com",
  "instagram.com", "facebook.com", "fb.watch", "reddit.com", "ted.com", "loom.com", "streamable.com",
  "vk.com", "ok.ru", "bsky.app", "threads.net", "threads.com", "9gag.com", "coub.com", "vidyard.com",
  "wistia.com", "puhutv.com", "trtizle.com", "ntv.com.tr", "izlesene.com",
];

/** Akışlarında çok video olan sitelerde tek bir videoyu gösteren adresler. */
const SINGLE_VIDEO = [
  ["youtube.com", /^\/(watch|shorts\/|live\/|embed\/|clip\/)/],
  ["x.com", /\/status\/\d+/],
  ["twitter.com", /\/status\/\d+/],
  ["instagram.com", /\/(p|reel|reels|tv)\/[^/]+/],
  ["tiktok.com", /\/video\/\d+/],
  ["reddit.com", /\/comments\//],
  ["facebook.com", /\/(watch|reel|videos|share)\b/],
  ["bsky.app", /\/post\//],
];

function hostMatches(host, h) {
  return host === h || host.endsWith("." + h);
}

/** `site`: bilinen video sitesi; `single`: adres tek bir videoyu gösteriyor. */
export function videoPage(rawUrl) {
  let u;
  try {
    u = new URL(rawUrl);
  } catch {
    return { site: false, single: false };
  }
  const host = u.hostname.toLowerCase();
  const site = /^https?:$/.test(u.protocol) && VIDEO_HOSTS.some((h) => hostMatches(host, h));
  if (!site) return { site: false, single: false };
  const rule = SINGLE_VIDEO.find(([h]) => hostMatches(host, h));
  return { site: true, single: rule ? rule[1].test(u.pathname) : u.pathname.length > 1 };
}

const MANIFEST = /\.(m3u8|mpd)(\?|#|$)/i;

/**
 * Bir videonun nereden indirileceği. YouTube gibi siteler oynatıcıya `blob:` adresi verir; onlarda
 * sayfanın adresi gönderilir, Akış videoyu oradan çözer.
 */
export function videoTarget({ pageUrl, src = "", streams = [] }) {
  const page = videoPage(pageUrl);
  if (page.single) return { kind: "video", url: pageUrl };
  // Akış sayfasında (ana sayfa, zaman tüneli) hangi videonun istendiği adresten bilinemez.
  if (page.site) return null;
  if (/^https?:/i.test(src)) {
    return MANIFEST.test(src) ? { kind: "video", url: src, referrer: pageUrl } : { kind: "file", url: src, referrer: pageUrl };
  }
  const stream = streams.find((m) => !m.drm && (m.kind === "hls" || m.kind === "dash"));
  if (stream) return { kind: "video", url: stream.url, referrer: pageUrl };
  return /^https?:/i.test(pageUrl) ? { kind: "video", url: pageUrl } : null;
}

/** Akışın birkaç saniyelik parçaları; listede gösterilmez. */
export function isSegment(url, mime = "") {
  return /mp2t|iso\.segment/i.test(mime) || /\.(ts|m4s|cmfv|cmfa)(\?|#|$)/i.test(url) || /\.googlevideo\.com\//i.test(url);
}

/**
 * Tarayıcı kendi kopyasını bırakmadan önce Akış'taki indirmeye bakar.
 * `ok`: gerçekten iniyor, `bad`: tarayıcıda kalsın, `wait`: henüz belli değil.
 */
export function handoffVerdict(state, expectedSize = -1) {
  if (!state) return "bad";
  if (state.status === "failed" || state.page) return "bad";
  // Sunucu devamını vermedi: Akış yeni bağlantı bekliyor, sağlam kopya tarayıcıda.
  if (state.status === "paused" && state.error) return "bad";
  if (expectedSize > 0 && state.size > 0 && state.size !== expectedSize) return "bad";
  if (state.status === "done" || state.status === "queued") return "ok";
  // Tek kullanımlık adres: sunucu yalnızca dosyanın başını verdi, gerisini henüz kabul etmedi.
  if (state.status === "running" && state.confirmed === false) return "wait";
  // Tarayıcı boyu söylemediyse küçük bir yanıt oturum sayfası olabilir; bitince belli olur.
  const enough = expectedSize > 0 ? 1 : 256 * 1024;
  return state.status === "running" && state.downloaded >= enough ? "ok" : "wait";
}

/** Bu boya kadar dosyayı önce tarayıcı indirir (bkz. `background.js`, `browserFirst`). */
export const RACE_LIMIT = 32 * 1024 * 1024;

/**
 * Tarayıcı bu hızla giderse kaç ms'de bitirir? `track`: `[ms, bayt]` örnekleri; Chrome ilerlemeyi
 * ~0,5 sn'de bir bildirdiğinden örnek yalnız yeni bilgi gelince eklenir. Son ~1 sn'ye bakılır.
 */
export function timeLeft(track, size) {
  const [at, got] = track.at(-1);
  const from = track.findLast(([t]) => at - t >= 1000) ?? track[0];
  return got >= size ? 0 : ((size - got) * (at - from[0])) / Math.max(1, got - from[1]);
}

/**
 * Baştan başlamak ~2 sn sürer: tarayıcı 2 sn sonra hâlâ 4 sn'den uzaksa Akış alır. Bağlantı yavaş
 * başlar, ilk saniye yanıltır; o anda ancak açıkça takılmışsa (12 sn'den uzak) alır.
 */
export function stalled(track, size) {
  const age = track.at(-1)[0], left = timeLeft(track, size);
  return (age >= 2000 && left >= 4000) || (age >= 1000 && left >= 12_000);
}

/** L06: Akış/medya türünü uzantı, MIME veya ilk birkaç KB içerikten (HLS/DASH) tanır. */
export function classifyMedia({ url, mime = "", headBytes = "", title = "", drm = false }) {
  const u = (url || "").toLowerCase();
  const m = (mime || "").toLowerCase();
  const head = (headBytes || "").trimStart();
  let kind = null;
  if (u.includes(".m3u8") || m.includes("mpegurl") || head.startsWith("#EXTM3U")) {
    kind = "hls";
  } else if (u.includes(".mpd") || m.includes("dash+xml") || head.startsWith("<MPD") || head.includes("<MPD ")) {
    kind = "dash";
  } else if (m.startsWith("video/") || /\.(mp4|mkv|webm|mov|m4v)(\?|#|$)/i.test(u)) {
    kind = "video";
  } else if (m.startsWith("audio/") || /\.(mp3|m4a|flac|ogg|opus|wav)(\?|#|$)/i.test(u)) {
    kind = "audio";
  }
  if (!kind) return null;
  const rawName = extractBaseName(url);
  const cleanTitle = (title || "").replace(/[\\/:*?"<>|]+/g, " ").trim().slice(0, 80);
  const name = rawName && !/^(index|master|playlist|video|stream|media)(\.[a-z0-9]+)?$/i.test(rawName)
    ? rawName
    : cleanTitle
      ? `${cleanTitle}.${kind === "hls" ? "mp4" : kind === "dash" ? "mp4" : kind === "audio" ? "m4a" : "mp4"}`
      : rawName || "media";
  return { url, kind, name, drm: Boolean(drm) };
}

function extractBaseName(rawUrl) {
  try {
    return decodeURIComponent(new URL(rawUrl).pathname.split("/").filter(Boolean).pop() || "");
  } catch {
    return "";
  }
}

/** L07: `srcset` içinden en büyük aday URL'yi seçer. */
export function pickLargestSrcset(srcset, baseUrl) {
  if (!srcset) return null;
  let best = null;
  let bestScore = -1;
  for (const part of srcset.split(",")) {
    const tokens = part.trim().split(/\s+/);
    if (!tokens[0]) continue;
    let url = tokens[0];
    try {
      url = new URL(url, baseUrl).href;
    } catch {
      continue;
    }
    const desc = tokens[1] || "1x";
    let score = 1;
    if (desc.endsWith("w")) score = parseFloat(desc) || 1;
    else if (desc.endsWith("x")) score = (parseFloat(desc) || 1) * 1000;
    if (score > bestScore) {
      bestScore = score;
      best = url;
    }
  }
  return best;
}

/** L07: Resim listesini en küçük boyut ve tür filtresine göre süzer. */
export function filterImages(images, { minWidth = 0, minHeight = 0, types = [] } = {}) {
  const wanted = new Set(types.map((x) => x.toLowerCase()));
  const seen = new Set();
  const out = [];
  for (const img of images) {
    if (!img || !img.url || seen.has(img.url)) continue;
    if (minWidth > 0 && (img.width || 0) < minWidth) continue;
    if (minHeight > 0 && (img.height || 0) < minHeight) continue;
    const ext = extractExtension("", img.url);
    if (wanted.size > 0 && (!ext || !wanted.has(ext))) continue;
    seen.add(img.url);
    out.push(img);
  }
  return out;
}

const utf8 = new TextEncoder();

/** L08: Bağlantı listesini ≤ 1 MB parçalar halinde native messaging çerçevelerine böler. */
export function chunkBatch(items, batchId, maxBytes = MAX_CHUNK_BYTES) {
  const chunks = [];
  let cur = [];
  let curSize = 64;
  for (const item of items) {
    const entry = typeof item === "string" ? { url: item } : item;
    const est = utf8.encode(JSON.stringify(entry)).length + 2;
    if (cur.length > 0 && curSize + est > maxBytes) {
      chunks.push(cur);
      cur = [];
      curSize = 64;
    }
    cur.push(entry);
    curSize += est;
  }
  if (cur.length > 0) chunks.push(cur);
  const total = chunks.length;
  return chunks.map((part, idx) => ({
    op: "add_batch",
    batch_id: batchId,
    chunk_index: idx,
    chunk_total: total,
    items: part,
  }));
}

/** N04: Eşleşmiş uzak Akış sunucusu yapılandırmasını normalize eder ve güvenli şemayı doğrular. */
export function normalizeRemoteTarget(raw) {
  if (!raw || typeof raw !== "object") {
    return { enabled: false, url: "", token: "", name: "" };
  }
  const url = String(raw.url || "").trim().replace(/\/+$/, "");
  let validUrl = "";
  if (url) {
    try {
      const u = new URL(url);
      if (u.protocol === "http:" || u.protocol === "https:") {
        validUrl = u.origin;
      }
    } catch {
      validUrl = "";
    }
  }
  return {
    enabled: Boolean(raw.enabled && validUrl && raw.token),
    url: validUrl,
    token: String(raw.token || "").trim(),
    name: String(raw.name || validUrl).trim(),
  };
}

/** N04: Uzak Akış sunucusundan dönen `/api/downloads` yanıtını popup panel biçimine dönüştürür. */
export function splitRemoteDownloads(apiResponse) {
  const items = Array.isArray(apiResponse?.items) ? apiResponse.items : [];
  const active = [];
  const recent = [];
  for (const it of items) {
    const mapped = {
      id: it.id,
      name: it.name || it.url,
      url: it.url,
      status: it.status,
      downloaded: it.downloaded ?? 0,
      size: it.size ?? null,
    };
    if (it.status === "running" || it.status === "queued") active.push(mapped);
    else recent.push(mapped);
  }
  return { active, recent: recent.slice(0, 25) };
}
