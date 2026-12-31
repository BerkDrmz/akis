/**
 * Videoların yanındaki "İndir" düğmesi (L09) ve Alt/Option+tık ile yakalamayı atlatma (L10).
 * Yalnızca kullanıcının izin verdiği sitelerde çalışır (§10); arayüz kapalı Shadow DOM içindedir.
 */
(() => {
  if (window.__akisContentLoaded) return;
  window.__akisContentLoaded = true;

  const api = globalThis.chrome ?? browser;
  const tr = (navigator.language || "").toLowerCase().startsWith("tr");
  const t = (a, b) => (tr ? a : b);
  /** Uzantı güncellenince eski betik köksüz kalır; o zaman sessizce çekilir. */
  const ask = (msg) =>
    new Promise((res) => {
      try {
        api.runtime.sendMessage(msg, (r) => {
          void api.runtime.lastError;
          res(r || { ok: false });
        });
      } catch {
        res({ ok: false });
      }
    });

  document.addEventListener("click", (e) => e.isTrusted && e.altKey && void ask({ type: "alt_bypass" }), true);

  let cfg = { video_button_size: "auto", hide_video_fullscreen: true, button_off: false };
  const mounted = new Map();
  /** Ana sayfa önizlemeleri gibi tek bir videoyu göstermeyen adreslerde düğme çıkmaz. */
  let feed = false;

  const CSS = `
    :host { all: initial }
    * { box-sizing: border-box; font: 500 12px/1.3 system-ui, -apple-system, "Segoe UI", sans-serif }
    .wrap { --bg: rgba(255,255,255,.96); --fg: #17181b; --dim: #6a6d75; --line: rgba(0,0,0,.12); --hover: rgba(0,0,0,.06); color: var(--fg) }
    @media (prefers-color-scheme: dark) { .wrap { --bg: rgba(24,25,29,.96); --fg: #f3f4f6; --dim: #9da1ab; --line: rgba(255,255,255,.16); --hover: rgba(255,255,255,.09) } }
    button { all: unset; box-sizing: border-box; cursor: pointer; color: inherit; font: inherit }
    button:focus-visible { outline: 2px solid #4c8dff; outline-offset: 1px }
    .pill { display: inline-flex; align-items: center; gap: 6px; height: 28px; padding: 0 11px 0 9px; border-radius: 14px; background: var(--bg); border: 1px solid var(--line); box-shadow: 0 2px 10px rgba(0,0,0,.18); font-weight: 600; touch-action: none; user-select: none; transition: background .15s }
    .pill svg { width: 14px; height: 14px }
    .pill[data-state=ok] { background: #1f9d57; color: #fff } .pill[data-state=bad] { background: #d4382c; color: #fff }
    .pill[data-state=drm] { color: var(--dim); cursor: default }
    .menu { position: fixed; inset: auto; margin: 0; color: var(--fg); width: 216px; max-height: 340px; overflow: auto; padding: 5px; border-radius: 12px; background: var(--bg); border: 1px solid var(--line); box-shadow: 0 10px 30px rgba(0,0,0,.28) }
    .wrap[data-in] { --fg: #0f0f0f; --bg: #fff; --chip: rgba(0,0,0,.05); --chip-hover: rgba(0,0,0,.1); --dim: #606060; --line: rgba(0,0,0,.1); --hover: rgba(0,0,0,.05) }
    .wrap[data-in][data-dark] { --fg: #f1f1f1; --bg: #282828; --chip: rgba(255,255,255,.1); --chip-hover: rgba(255,255,255,.2); --dim: #aaa; --line: rgba(255,255,255,.2); --hover: rgba(255,255,255,.1) }
    .wrap[data-in] .pill { font: 500 14px/1 Roboto, Arial, sans-serif; border: 0; box-shadow: none; touch-action: auto; white-space: nowrap }
    .wrap[data-in] .pill:not([data-state=ok]):not([data-state=bad]) { background: var(--chip) }
    .wrap[data-in] .pill:not([data-state=ok]):not([data-state=bad]):hover { background: var(--chip-hover) }
    .wrap[data-in] .pill svg { width: 20px; height: 20px; stroke-width: 1.8 }
    .wrap[data-in] .pill span { font: inherit }
    .wrap[data-in=row] .pill { height: 40px; border-radius: 20px; padding: 0 16px 0 12px }
    .wrap[data-in=column] .pill { width: 48px; height: 48px; border-radius: 24px; padding: 0; justify-content: center; position: relative; margin-bottom: 30px }
    .wrap[data-in=column] .pill span { font: 400 12px/18px Roboto, Arial, sans-serif; position: absolute; top: 54px; left: 50%; transform: translateX(-50%); color: var(--fg); max-width: 84px; overflow: hidden; text-overflow: ellipsis }
    .row { display: flex; width: 100%; align-items: center; justify-content: space-between; gap: 10px; padding: 7px 9px; border-radius: 8px }
    .row:hover, .row:focus-visible { background: var(--hover) }
    .row span:last-child { color: var(--dim); font-weight: 400; font-variant-numeric: tabular-nums }
    .note { padding: 6px 9px; color: var(--dim); font-weight: 400 }
    hr { border: 0; border-top: 1px solid var(--line); margin: 4px 6px }
    @media (prefers-reduced-motion: no-preference) { .menu:popover-open { animation: in .12s ease-out } @keyframes in { from { opacity: 0; transform: translateY(-4px) } } }
  `;
  const ICON = '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 4v11m0 0 5-5m-5 5-5-5M5 20h14"/></svg>';

  const YOUTUBE = /(^|\.)youtube\.com$/.test(location.hostname);
  /**
   * Abonelikli dizi/film ve canlı TV platformları: içerik korumalıdır, düğme yalnız izlemeyi böler
   * (31 Aralık 2026, kullanıcı isteği). Korumalı (DRM) ve canlı yayın videolarında da düğme çıkmaz.
   */
  const STREAMING = /(^|\.)(netflix\.com|tvplus\.com\.tr|primevideo\.com|disneyplus\.com|tv\.apple\.com|max\.com|hbomax\.com|blutv\.com|exxen\.com|gain\.tv|tabii\.com|todtv\.com\.tr|beinconnect\.com\.tr|mubi\.com|hulu\.com|paramountplus\.com|peacocktv\.com|crunchyroll\.com)$/.test(location.hostname);
  const unwanted = (video) => STREAMING || Boolean(video.mediaKeys) || video.duration === Infinity;
  /**
   * YouTube'da düğme, beğen düğmesinin hemen yanında durur (Shorts'ta altında). Satır bulunamazsa
   * `null`: düğme her sitedeki gibi videonun üstünde kalır.
   */
  function likeSpot() {
    if (!YOUTUBE) return null;
    if (location.pathname === "/watch") {
      const like = document.querySelector("ytd-watch-metadata #top-level-buttons-computed > segmented-like-dislike-button-view-model");
      return like?.offsetWidth ? { like, kind: "row" } : null;
    }
    if (!location.pathname.startsWith("/shorts/")) return null;
    const seen = [...document.querySelectorAll("reel-action-bar-view-model > like-button-view-model")].find((e) => {
      const r = e.getBoundingClientRect();
      return r.height > 0 && r.top >= 0 && r.bottom <= innerHeight;
    });
    return seen ? { like: seen, kind: "column" } : null;
  }

  const size = (n) => (!n ? "" : n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : `${Math.max(1, Math.round(n / 1e6))} MB`).replace(".", tr ? "," : ".");

  function mount(video) {
    const host = document.createElement("div");
    host.style.cssText = "all:initial;position:fixed;z-index:2147483640;display:none";
    const root = host.attachShadow({ mode: "closed" });
    const style = document.createElement("style");
    style.textContent = CSS;
    const wrap = document.createElement("div");
    wrap.className = "wrap";
    const pill = document.createElement("button");
    pill.className = "pill";
    pill.type = "button";
    pill.setAttribute("aria-haspopup", "menu");
    // Sabit SVG; sayfadan gelen hiçbir metin HTML olarak yazılmaz.
    pill.innerHTML = ICON;
    const label = document.createElement("span");
    pill.append(label);
    const menu = document.createElement("div");
    menu.className = "menu";
    menu.setAttribute("role", "menu");
    // Üst katmanda açılır: site düğmenin satırını kırpsa da menü kesilmez.
    menu.popover = "manual";
    wrap.append(pill, menu);
    root.append(style, wrap);
    document.documentElement.append(host);

    const say = (state, text) => {
      pill.dataset.state = state;
      label.textContent = text;
      pill.setAttribute("aria-label", state === "idle" ? t("Bu videoyu Akış ile indir", "Download this video with Akış") : text);
    };
    const idle = () => (video.mediaKeys ? say("drm", t("Korumalı", "Protected")) : say("idle", t("İndir", "Download")));
    idle();

    let drag = { x: 0, y: 0 };
    let moved = false;
    let opened = 0;
    let target = null;
    let spot = null;

    const isOpen = () => menu.matches(":popover-open");
    const placeMenu = () => {
      const r = pill.getBoundingClientRect();
      const box = menu.getBoundingClientRect();
      const below = r.bottom + 6 + box.height <= innerHeight || r.top < box.height + 6;
      menu.style.top = `${below ? r.bottom + 6 : r.top - 6 - box.height}px`;
      const left = spot ? r.left : r.right - box.width;
      menu.style.left = `${Math.max(6, Math.min(innerWidth - box.width - 6, left))}px`;
    };
    const place = () => {
      settle();
      if (isOpen()) placeMenu();
    };
    const settle = () => {
      if (!video.isConnected) {
        host.remove();
        mounted.delete(video);
        watcher.disconnect();
        return;
      }
      const r = video.getBoundingClientRect();
      // Yandaki önizlemeler de `video`dur ama sayfanın adresi onlarınki değildir.
      if ((YOUTUBE && location.pathname === "/watch" && !video.closest("#movie_player")) || unwanted(video)) {
        host.style.display = "none";
        return;
      }
      spot = r.width >= 180 && !cfg.button_off ? likeSpot() : null;
      if (spot) {
        if (spot.like.nextElementSibling !== host) spot.like.after(host);
        host.style.cssText = `all:initial;display:block;flex:none;${spot.kind === "row" ? "margin:0 8px" : "margin:0"}`;
        wrap.style.cssText = "";
        wrap.dataset.in = spot.kind;
        wrap.toggleAttribute("data-dark", document.documentElement.hasAttribute("dark"));
        return;
      }
      if (wrap.dataset.in || host.parentElement !== document.documentElement) {
        delete wrap.dataset.in;
        document.documentElement.append(host);
        host.style.cssText = "all:initial;position:fixed;z-index:2147483640;display:none";
      }
      const seen = r.width >= 180 && r.height >= 110 && r.bottom > 40 && r.top < innerHeight - 40;
      if (!seen || cfg.button_off || (cfg.hide_video_fullscreen && document.fullscreenElement) || feed) {
        host.style.display = "none";
        return;
      }
      host.style.display = "block";
      if (pill.dataset.state === "idle" && video.mediaKeys) idle();
      // Üstte yer varsa videonun dışında durur; sitenin üst çubuğuna binecekse sağ üst köşesinde.
      const outside = r.top >= 110;
      const top = outside ? r.top - 34 : Math.max(8, r.top + 10);
      host.style.top = `${Math.min(innerHeight - 40, Math.max(4, top + drag.y))}px`;
      host.style.right = `${Math.min(innerWidth - 110, Math.max(6, document.documentElement.clientWidth - r.right + (outside ? 0 : 10) - drag.x))}px`;
      const k = { small: 0.8, medium: 1, large: 1.2 }[cfg.video_button_size] ?? (r.width < 420 ? 0.85 : 1);
      wrap.style.cssText = `transform:scale(${k});transform-origin:top right;position:relative`;
    };
    const watcher = new ResizeObserver(place);
    watcher.observe(video);
    // Koruma (EME) ve canlı yayın süresi oynatma başladıktan sonra belli olur.
    for (const event of ["encrypted", "loadedmetadata", "durationchange"]) video.addEventListener(event, place);

    pill.addEventListener("pointerdown", (e) => {
      moved = false;
      if (e.button !== 0 || spot) return;
      const from = { x: e.clientX - drag.x, y: e.clientY - drag.y };
      const start = { x: e.clientX, y: e.clientY };
      pill.setPointerCapture(e.pointerId);
      pill.onpointermove = (m) => {
        if (!moved && Math.hypot(m.clientX - start.x, m.clientY - start.y) < 6) return;
        moved = true;
        drag = { x: m.clientX - from.x, y: m.clientY - from.y };
        place();
      };
      pill.onpointerup = pill.onpointercancel = () => (pill.onpointermove = null);
    });

    const close = () => isOpen() && menu.hidePopover();
    const row = (text, right, run) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "row";
      b.setAttribute("role", "menuitem");
      const [l, r] = [document.createElement("span"), document.createElement("span")];
      l.textContent = text;
      r.textContent = right || "";
      b.append(l, r);
      b.addEventListener("click", () => {
        close();
        void run();
      });
      return b;
    };
    const note = (text) => {
      const d = document.createElement("div");
      d.className = "note";
      d.textContent = text;
      return d;
    };

    const send = async (msg) => {
      say("busy", t("Gönderiliyor…", "Sending…"));
      const r = await ask(msg);
      if (r.ok) say("ok", r.data?.setup ? t("Akış'ta kurulumu bitir", "Finish setup in Akış") : t("Akış'a eklendi", "Added to Akış"));
      else say("bad", r.fallback || !r.error ? t("Akış'a ulaşılamadı", "Akış not reachable") : t("Eklenemedi", "Could not add"));
      if (!r.ok && r.error) pill.title = r.error;
      setTimeout(idle, 3000);
    };
    /** Doğrudan yayın adresinin başlığı "master" gibi bir dosya adıdır; o zaman sayfanınki alınır. */
    const get = (height, audio, title) =>
      send({ type: "video_get", target, height, audio, title: target.referrer ? document.title || title : title });

    /** Kaliteler gelene kadar genel seçenekler hemen basılabilir; "en çok 1080p" her videoda geçerlidir. */
    const fill = (info) => {
      const live = info?.qualities?.length ? info.qualities : null;
      const items = [row(t("En iyi kalite", "Best quality"), live ? size(live[0].size) : "", () => get(null, false, info?.title))];
      for (const q of live ? live.filter((x) => x.height >= 240).slice(0, 7) : [{ height: 1080 }, { height: 720 }, { height: 480 }]) {
        items.push(row(`${q.height}p`, size(q.size), () => get(q.height, false, info?.title)));
      }
      items.push(row(t("Yalnızca ses (MP3)", "Audio only (MP3)"), size(info?.audio_size), () => get(null, true, info?.title)));
      items.push(document.createElement("hr"));
      if (!info) items.push(note(t("Kaliteler alınıyor…", "Getting qualities…")));
      items.push(row(t("Diğer seçenekler…", "More options…"), "", () => send({ type: "video_open", url: target.url })));
      menu.replaceChildren(...items);
    };

    pill.addEventListener("click", async (e) => {
      // Sayfanın kendi betiği düğmeye basamasın.
      if (!e.isTrusted || moved || pill.dataset.state !== "idle") return;
      if (isOpen()) return close();
      const mine = ++opened;
      const src = video.currentSrc || video.src || "";
      target = (await ask({ type: "video_target", pageUrl: location.href, src })).target;
      if (mine !== opened) return;
      if (!target) return void send({ type: "video_open", url: location.href });
      if (target.kind === "file") return void send({ type: "add_url", url: target.url, referrer: location.href });
      fill(null);
      menu.showPopover();
      placeMenu();
      const asked = target.url;
      const r = await ask({ type: "video_info", url: asked });
      if (!isOpen() || mine !== opened || target.url !== asked) return;
      if (r.data?.drm) {
        close();
        return say("drm", t("Korumalı", "Protected"));
      }
      if (r.ok && r.data?.setup) menu.replaceChildren(note(t("Video indirmek için Akış'ta bir kez kurulum gerekiyor.", "Akış needs a one-time setup to download videos.")), row(t("Kurulumu aç", "Open setup"), "", () => send({ type: "video_open", url: asked })));
      else if (r.ok) fill(r.data);
      else {
        fill({});
        menu.append(note(t("Kaliteler alınamadı; yine de deneyebilirsiniz.", "Could not get qualities; you can still try.")));
      }
      placeMenu();
    });
    root.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        close();
        pill.focus();
      } else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && isOpen()) {
        e.preventDefault();
        const rows = [...menu.querySelectorAll(".row")];
        const i = rows.indexOf(root.activeElement);
        rows[(i + (e.key === "ArrowDown" ? 1 : rows.length - 1) + (i < 0 && e.key === "ArrowUp" ? 1 : 0)) % rows.length]?.focus();
      }
      e.stopPropagation();
    });
    document.addEventListener("pointerdown", (e) => e.target !== host && close(), true);
    mounted.set(video, place);
    place();
  }

  let lastUrl = "";
  async function refresh() {
    if (location.href !== lastUrl) {
      lastUrl = location.href;
      const asked = lastUrl;
      const r = await ask({ type: "video_page", url: asked });
      if (asked !== lastUrl) return;
      feed = Boolean(r.site && !r.single);
    }
    for (const v of STREAMING ? [] : document.querySelectorAll("video")) {
      const r = v.getBoundingClientRect();
      if (!mounted.has(v) && r.width >= 180 && r.height >= 110) mount(v);
    }
    for (const place of [...mounted.values()]) place();
  }
  let queued = 0;
  const later = () => {
    queued ||= setTimeout(() => {
      queued = 0;
      void refresh();
    }, 400);
  };
  const follow = () => mounted.forEach((place) => place());

  /** Tıklanan bağlantı bir dosyaysa adı, değilse `null`. Karar beklemeden verilmeli. */
  function clickedFile(a) {
    if (!/^https?:$/.test(a.protocol)) return null;
    let name = a.pathname.split("/").pop();
    try {
      name = decodeURIComponent(name);
    } catch {
      // Bozuk kaçış dizisi: ad olduğu gibi kalır.
    }
    if (a.hasAttribute("download")) return a.download.split(/[\\/]/).pop() || name || null;
    const ext = /\.([a-z0-9]+)$/i.exec(name)?.[1];
    return ext && (cfg.extensions || []).includes(ext.toLowerCase()) ? name : null;
  }
  /**
   * Safari indirmeleri uzantılara bildirmez; dosya bağlantısı tıklandığı anda alınır. Akış alamazsa
   * aynı tıklama sayfada yinelenir ve dosya Safari'de iner.
   */
  function catchClick(e) {
    if (!e.isTrusted || e.defaultPrevented || e.button || e.altKey || e.metaKey || e.ctrlKey || e.shiftKey) return;
    const a = e.composedPath().find((n) => n instanceof HTMLAnchorElement && n.href);
    const filename = a && clickedFile(a);
    if (!filename) return;
    e.preventDefault();
    void ask({ type: "click_download", url: a.href, filename }).then((r) => {
      if (r.taken) return;
      const target = a.getAttribute("target");
      // Bekledikten sonra açılan yeni sekme engellenir; dosya aynı sekmeden iner.
      a.target = "_self";
      a.click();
      if (target === null) a.removeAttribute("target");
      else a.target = target;
    });
  }

  function fileLink(e) {
    if (!e.isTrusted || e.altKey) return null;
    const a = e.composedPath().find((n) => n instanceof HTMLAnchorElement && n.href);
    const filename = a && clickedFile(a);
    return filename ? { url: a.href, filename, download: a.hasAttribute("download"), a } : null;
  }
  /** Dosya bağlantısına basılıyor: Akış sunucuya bağlanmış olsun. İstek gitmez. */
  function warmUp(e) {
    const f = !e.button && fileLink(e);
    if (f) void ask({ type: "warm", url: f.url, filename: f.filename });
  }
  let hover = 0;
  /** Fare dosya bağlantısının üstünde durdu; geçip giden fare sayılmaz. */
  function hoverUp(e) {
    clearTimeout(hover);
    if (e.pointerType === "touch") return;
    const f = fileLink(e);
    if (f) hover = setTimeout(() => void ask({ type: "warm", url: f.url, filename: f.filename }), 60);
  }
  /**
   * Tıklandı: Akış inmeye tarayıcıyla aynı anda başlar, dosyayı ancak tarayıcı indirmeyi onaylayınca
   * yayımlar. Tıklama engellenmez; sayfa kendisi ele aldıysa hiç başlanmaz.
   */
  function startEarly(e) {
    if (e.defaultPrevented || e.button || e.metaKey || e.ctrlKey || e.shiftKey) return;
    const f = fileLink(e);
    // Başka siteye sayfanın adresi verilmez: tarayıcının kuralı (Referrer-Policy) burada bilinmez.
    const own = f && new URL(f.url).origin === location.origin && !/no-referrer/.test(f.a.referrerPolicy + f.a.rel.replace("noreferrer", "no-referrer"));
    if (f) void ask({ type: "early", url: f.url, filename: f.filename, download: f.download, referrer: own ? location.href.split("#")[0] : null });
  }

  void ask({ type: "get_config", url: location.href }).then((r) => {
    if (r?.config) cfg = { ...cfg, ...r.config, button_off: Boolean(r.button_off) };
    if (r?.click_capture) addEventListener("click", catchClick);
    addEventListener("pointerdown", warmUp, { passive: true, capture: true });
    addEventListener("pointerover", hoverUp, { passive: true, capture: true });
    if (!r?.click_capture) addEventListener("click", startEarly);
    void refresh();
    new MutationObserver(later).observe(document.documentElement, { childList: true, subtree: true });
    for (const ev of ["play", "loadedmetadata"]) document.addEventListener(ev, later, true);
    addEventListener("scroll", follow, { passive: true, capture: true });
    addEventListener("resize", follow, { passive: true });
    document.addEventListener("fullscreenchange", follow);
  });
})();
