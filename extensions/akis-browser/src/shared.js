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
    "zip", "rar", "7z", "tar", "gz", "xz", "bz2", "zst", "iso", "img", "dmg", "pkg",
    "exe", "msi", "msix", "deb", "rpm", "appimage", "apk", "pdf", "epub", "mp3",
    "flac", "wav", "m4a", "ogg", "mp4", "mkv", "webm", "mov", "avi", "bin", "torrent",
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
  en = false,
}) {
  const cfg = { ...DEFAULT_CONFIG, ...(config || {}) };
  if (altBypass) {
    return { capture: false, reason: tr(en, "Alt/Option+tık ile atlandı", "Bypassed with Alt/Option+click") };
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

/** L08: Bağlantı listesini ≤ 1 MB parçalar halinde native messaging çerçevelerine böler. */
export function chunkBatch(items, batchId, maxBytes = MAX_CHUNK_BYTES) {
  const chunks = [];
  let cur = [];
  let curSize = 64;
  for (const item of items) {
    const entry = typeof item === "string" ? { url: item } : item;
    const est = Buffer.byteLength ? new TextEncoder().encode(JSON.stringify(entry)).length + 2 : JSON.stringify(entry).length * 2;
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
