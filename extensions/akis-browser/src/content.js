/**
 * Akış sayfa içi betiği (yalnızca kullanıcının izin verdiği sitelerde enjekte edilir — §10).
 * - L10: Alt / Option + tıklama yakalamayı atlar.
 * - L06: Sayfadaki video/ses/HLS/DASH ve DRM (Korumalı) medya taraması.
 * - L07: Sayfadaki resimler (srcset/<picture> en büyük aday, data-src, resim bağlantıları).
 * - L09: Video yanında sürüklenebilir, sayfa renklerine uyan, tam ekranda gizlenen,
 *        klavyeyle erişilebilir indirme düğmesi.
 */

(() => {
  if (window.__akisContentLoaded) return;
  window.__akisContentLoaded = true;

  const api = typeof browser !== "undefined" ? browser : chrome;
  const en = !(navigator.language || "").toLowerCase().startsWith("tr");
  const tr = (a, b) => (en ? b : a);

  // L10: Alt (macOS Option) + tıklama yakalamayı tek seferlik atlar.
  document.addEventListener(
    "click",
    (e) => {
      if (e.altKey) {
        api.runtime.sendMessage({ type: "alt_bypass" }).catch?.(() => {});
      }
    },
    true,
  );

  function pickLargestSrcset(srcset) {
    if (!srcset) return null;
    let best = null;
    let score = -1;
    for (const part of srcset.split(",")) {
      const [raw, desc = "1x"] = part.trim().split(/\s+/);
      if (!raw) continue;
      let href;
      try {
        href = new URL(raw, location.href).href;
      } catch {
        continue;
      }
      const s = desc.endsWith("w") ? parseFloat(desc) || 1 : (parseFloat(desc) || 1) * 1000;
      if (s > score) {
        score = s;
        best = href;
      }
    }
    return best;
  }

  /** L06: DOM'daki video/ses öğelerini ve DRM (mediaKeys) durumunu toplar. */
  function scanMedia() {
    const found = [];
    const seen = new Set();
    const title = (document.title || "").replace(/[\\/:*?"<>|]+/g, " ").trim().slice(0, 80);
    for (const el of document.querySelectorAll("video, audio")) {
      const drm = Boolean(el.mediaKeys);
      const isVideo = el.tagName === "VIDEO";
      const srcs = [];
      if (el.currentSrc && /^https?:\/\//i.test(el.currentSrc)) srcs.push(el.currentSrc);
      if (el.src && /^https?:\/\//i.test(el.src)) srcs.push(el.src);
      el.querySelectorAll("source[src]").forEach((s) => {
        if (/^https?:\/\//i.test(s.src)) srcs.push(s.src);
      });
      for (const u of srcs) {
        if (seen.has(u)) continue;
        seen.add(u);
        const kind = u.includes(".m3u8") ? "hls" : u.includes(".mpd") ? "dash" : isVideo ? "video" : "audio";
        found.push({
          url: u,
          kind,
          drm,
          duration: Number.isFinite(el.duration) ? Math.round(el.duration) : null,
          name: title ? `${title}.${kind === "audio" ? "m4a" : "mp4"}` : u.split("/").pop() || "media",
        });
      }
      if (srcs.length === 0 && drm) {
        found.push({
          url: location.href,
          kind: isVideo ? "video" : "audio",
          drm: true,
          duration: Number.isFinite(el.duration) ? Math.round(el.duration) : null,
          name: title || tr("Korumalı medya", "Protected media"),
        });
      }
    }
    return found;
  }

  /** L07: Sayfadaki tüm resimler (srcset/<picture> en büyüğü, data-src, resme giden <a>). */
  function scanImages() {
    const out = [];
    const seen = new Set();
    const push = (url, width, height) => {
      if (!url || !/^https?:\/\//i.test(url) || seen.has(url)) return;
      seen.add(url);
      out.push({ url, width: width || 0, height: height || 0 });
    };
    for (const pic of document.querySelectorAll("picture")) {
      for (const s of pic.querySelectorAll("source[srcset]")) {
        const best = pickLargestSrcset(s.getAttribute("srcset"));
        if (best) {
          const img = pic.querySelector("img");
          push(best, img?.naturalWidth || 0, img?.naturalHeight || 0);
        }
      }
    }
    for (const img of document.querySelectorAll("img")) {
      const fromSet = pickLargestSrcset(img.getAttribute("srcset"));
      const lazy = img.getAttribute("data-src") || img.getAttribute("data-original") || img.getAttribute("data-lazy-src");
      const raw = fromSet || lazy || img.currentSrc || img.src;
      if (!raw) continue;
      try {
        push(new URL(raw, location.href).href, img.naturalWidth || img.width || 0, img.naturalHeight || img.height || 0);
      } catch {
        // yok say
      }
    }
    for (const a of document.querySelectorAll("a[href]")) {
      if (/\.(png|jpe?g|webp|gif|avif|svg|bmp)(\?|#|$)/i.test(a.href)) {
        push(a.href, 0, 0);
      }
    }
    return out;
  }

  /** L09: Video yanına yerleştirilen, sürüklenebilir, temaya uyan, klavyeyle erişilebilir düğme. */
  const mounted = new WeakSet();
  let cfg = { video_button_size: "auto", hide_video_fullscreen: true, video_site_rules: [] };

  function siteDisabledForVideo() {
    const host = location.hostname.toLowerCase();
    return (cfg.video_site_rules || []).some((rule) => {
      const r = rule.trim().toLowerCase();
      if (!r) return false;
      if (r.startsWith("*.")) return host === r.slice(2) || host.endsWith("." + r.slice(2));
      return host === r || host.endsWith("." + r);
    });
  }

  function scaleForSize(size) {
    if (size === "small") return 0.8;
    if (size === "large") return 1.2;
    return 1;
  }

  function attachVideoButton(video) {
    if (mounted.has(video) || siteDisabledForVideo()) return;
    const rect = video.getBoundingClientRect();
    if (rect.width < 180 || rect.height < 110) return;
    mounted.add(video);

    const host = document.createElement("div");
    host.className = "akis-video-btn-host";
    host.style.cssText = "position:fixed;z-index:2147483640;pointer-events:auto;";
    const shadow = host.attachShadow({ mode: "closed" });
    const dark = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
    const scale = scaleForSize(cfg.video_button_size);
    const drm = Boolean(video.mediaKeys);

    const btn = document.createElement("button");
    btn.type = "button";
    btn.setAttribute("aria-label", drm ? tr("Korumalı video indirilemez", "Protected video cannot be downloaded") : tr("Bu videoyu Akış ile indir", "Download this video with Akış"));
    btn.textContent = drm ? tr("Korumalı", "Protected") : tr("Akış ile indir", "Download with Akış");
    btn.style.cssText = `
      display:inline-flex;align-items:center;gap:6px;padding:6px 10px;border-radius:10px;
      border:1px solid ${dark ? "rgba(255,255,255,.2)" : "rgba(0,0,0,.15)"};
      background:${drm ? "#b45309" : dark ? "rgba(18,18,22,.9)" : "rgba(255,255,255,.94)"};
      color:${drm ? "#fff" : dark ? "#f4f4f6" : "#171717"};
      font:600 12px/1 system-ui,-apple-system,sans-serif;cursor:${drm ? "not-allowed" : "grab"};
      box-shadow:0 6px 20px rgba(0,0,0,.22);transform:scale(${scale});transform-origin:top right;
      backdrop-filter:blur(8px);
    `;

    let dx = 0;
    let dy = 0;
    let dragging = false;
    let startX = 0;
    let startY = 0;

    btn.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      dragging = false;
      startX = e.clientX;
      startY = e.clientY;
      const onMove = (ev) => {
        if (Math.abs(ev.clientX - startX) + Math.abs(ev.clientY - startY) > 5) {
          dragging = true;
          dx += ev.movementX;
          dy += ev.movementY;
          position();
        }
      };
      const onUp = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
      };
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
    });

    btn.addEventListener("click", async () => {
      if (dragging || drm) return;
      const src = video.currentSrc || video.src || video.querySelector("source[src]")?.src;
      if (!src || !/^https?:\/\//i.test(src)) {
        btn.textContent = tr("Akış bulunamadı", "No stream URL");
        return;
      }
      btn.textContent = tr("Gönderiliyor…", "Sending…");
      const resp = await new Promise((res) =>
        api.runtime.sendMessage({ type: "add_url", url: src, referrer: location.href }, (r) => res(r || { ok: false })),
      );
      if (resp.ok) {
        btn.style.background = "#1f9d57";
        btn.style.color = "#fff";
        btn.textContent = tr("Eklendi ✓", "Added ✓");
      } else {
        btn.style.background = "#d4382c";
        btn.style.color = "#fff";
        btn.textContent = tr("Yanıt yok", "No response");
      }
      setTimeout(() => {
        btn.textContent = tr("Akış ile indir", "Download with Akış");
        btn.style.background = dark ? "rgba(18,18,22,.9)" : "rgba(255,255,255,.94)";
        btn.style.color = dark ? "#f4f4f6" : "#171717";
      }, 2500);
    });

    shadow.appendChild(btn);
    document.documentElement.appendChild(host);

    function position() {
      if (!document.contains(video)) {
        host.remove();
        return;
      }
      if (cfg.hide_video_fullscreen && document.fullscreenElement) {
        host.style.display = "none";
        return;
      }
      const r = video.getBoundingClientRect();
      if (r.width < 120 || r.bottom < 0 || r.top > window.innerHeight) {
        host.style.display = "none";
        return;
      }
      host.style.display = "block";
      // Videonun üst kenarının hemen dışına/yanına koy — oynatıcı denetimlerini kapatma (L09).
      const top = Math.max(8, r.top - 34) + dy;
      const left = Math.min(window.innerWidth - 150, Math.max(8, r.right - 140)) + dx;
      host.style.top = `${top}px`;
      host.style.left = `${left}px`;
    }

    position();
    window.addEventListener("scroll", position, { passive: true });
    window.addEventListener("resize", position, { passive: true });
    document.addEventListener("fullscreenchange", position);
  }

  function scanAndMount() {
    document.querySelectorAll("video").forEach(attachVideoButton);
  }

  api.runtime.sendMessage({ type: "get_config" }, (resp) => {
    if (resp?.config) cfg = { ...cfg, ...resp.config };
    scanAndMount();
    const obs = new MutationObserver(() => scanAndMount());
    obs.observe(document.documentElement, { childList: true, subtree: true });
  });

  api.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (msg?.type === "scan_page") {
      sendResponse({ ok: true, media: scanMedia(), images: scanImages(), host: location.hostname, url: location.href });
    }
  });
})();
