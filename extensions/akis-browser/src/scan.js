/**
 * Panel açılınca ya da sağ tıkta sayfaya bir kez çalıştırılır (kalıcı değil; `activeTab` yeter).
 * Son ifadenin değeri çağırana döner: medya (L06), resimler (L07) ve bağlantılar (L08).
 */
(() => {
  const web = (u) => /^https?:\/\//i.test(u || "");
  const abs = (u) => {
    try {
      return new URL(u, location.href).href;
    } catch {
      return "";
    }
  };
  const largest = (srcset) => {
    let best = "";
    let score = -1;
    for (const part of (srcset || "").split(/,\s+/)) {
      const [raw, d = "1x"] = part.trim().split(/\s+/);
      const s = d.endsWith("w") ? parseFloat(d) || 1 : (parseFloat(d) || 1) * 1000;
      if (raw && s > score) [score, best] = [s, abs(raw)];
    }
    return best;
  };

  const title = (document.title || "").replace(/[\\/:*?"<>|]+/g, " ").replace(/\s+/g, " ").trim().slice(0, 80);
  const media = new Map();
  let player = null;
  for (const el of document.querySelectorAll("video, audio")) {
    const isVideo = el.tagName === "VIDEO";
    const drm = Boolean(el.mediaKeys);
    const duration = Number.isFinite(el.duration) ? Math.round(el.duration) : null;
    if (isVideo && el.clientWidth >= 180) player ??= { src: web(el.currentSrc) ? el.currentSrc : "", drm };
    for (const u of [el.currentSrc, el.src, ...[...el.querySelectorAll("source[src]")].map((s) => s.src)]) {
      if (!web(u) || media.has(u)) continue;
      const kind = /\.m3u8/i.test(u) ? "hls" : /\.mpd/i.test(u) ? "dash" : isVideo ? "video" : "audio";
      media.set(u, { url: u, kind, drm, duration, name: "" });
    }
  }

  const images = new Map();
  const image = (url, w = 0, h = 0) => web(url) && !images.has(url) && images.set(url, { url, width: w, height: h });
  for (const img of document.querySelectorAll("img")) {
    const sources = [...(img.closest("picture")?.querySelectorAll("source[srcset]") || [])].map((s) => s.getAttribute("srcset"));
    const lazy = img.dataset.src || img.dataset.original || img.dataset.lazySrc;
    const url = largest(sources[0] || img.getAttribute("srcset")) || abs(lazy || img.currentSrc || img.src);
    image(url, img.naturalWidth, img.naturalHeight);
  }
  const links = new Set();
  for (const a of document.querySelectorAll("a[href]")) {
    if (!web(a.href)) continue;
    links.add(a.href);
    if (/\.(png|jpe?g|webp|gif|avif|svg|bmp)(\?|#|$)/i.test(a.href)) image(a.href, 9999, 9999);
  }

  const selected = new Set();
  const sel = getSelection();
  if (sel && !sel.isCollapsed) {
    for (let i = 0; i < sel.rangeCount; i++) {
      const range = sel.getRangeAt(i);
      for (const a of document.querySelectorAll("a[href]")) if (web(a.href) && range.intersectsNode(a)) selected.add(a.href);
    }
    for (const m of sel.toString().matchAll(/https?:\/\/[^\s"'<>]+/gi)) selected.add(m[0]);
  }
  return { title, player, media: [...media.values()], images: [...images.values()], links: [...links], selected: [...selected] };
})();
