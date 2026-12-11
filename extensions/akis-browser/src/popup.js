/**
 * Akış tarayıcı açılır paneli (L05, L06, L07, L09, §10):
 * - Bağlantı durumu + Nasıl düzeltilir
 * - İndirmeler: aç, klasörde göster, duraklat/sürdür, adresi kopyala, yeniden indir, kaldır, sil, bitenleri temizle, Akış'ı aç
 * - Bu sayfa: medya (HLS/DASH/DRM), resimler (boyut/tür filtresi), "bu siteden asla alma", bu siteye izin ver
 * - Ayarlar: bu tarayıcıyı duraklat, proxy paylaşımı (D02), tam ekranda video düğmesini gizle, boyut, çerez/site izinleri
 */

import { filterImages, isEn, tr } from "./shared.js";

const api = typeof browser !== "undefined" ? browser : chrome;
const en = isEn();
const t = (a, b) => tr(en, a, b);

const $ = (id) => document.getElementById(id);
const send = (msg) => new Promise((res) => api.runtime.sendMessage(msg, (r) => res(r || { ok: false })));

let state = { status: null, tab: null, pageData: null };

$("tab-downloads").textContent = t("İndirmeler", "Downloads");
$("tab-page").textContent = t("Bu sayfa", "This page");
$("tab-settings").textContent = t("Ayarlar", "Settings");
$("btn-launch").textContent = t("Akış'ı başlat", "Launch Akış");
$("btn-fix").textContent = t("Nasıl düzeltilir?", "How to fix?");

function switchTab(name) {
  for (const btn of document.querySelectorAll(".tabs button")) {
    const on = btn.dataset.tab === name;
    btn.setAttribute("aria-selected", String(on));
  }
  for (const id of ["downloads", "page", "settings"]) {
    $(`panel-${id}`).hidden = id !== name;
  }
  if (name === "page") void renderPage();
  if (name === "settings") renderSettings();
}

for (const btn of document.querySelectorAll(".tabs button")) {
  btn.addEventListener("click", () => switchTab(btn.dataset.tab));
}

$("btn-launch").addEventListener("click", async () => {
  await send({ type: "action", kind: "open_main" });
  setTimeout(() => void refreshAll(), 600);
});

$("btn-fix").addEventListener("click", () => {
  const panel = $("fix-panel");
  panel.hidden = !panel.hidden;
  if (!panel.hidden) {
    panel.innerHTML = "";
    const p = document.createElement("p");
    p.style.margin = "0";
    p.textContent = t(
      "Akış'ı açın → Ayarlar → Tarayıcı entegrasyonu → bu tarayıcı için Kur ve ardından 'Test ve Onarım' sekmesinden sınayın.",
      "Open Akış → Settings → Browser integration → click Install for this browser, then run Test & Repair.",
    );
    panel.appendChild(p);
  }
});

function fmtBytes(n) {
  if (!n || n <= 0) return "";
  const u = ["B", "KB", "MB", "GB"];
  let v = n;
  let i = 0;
  while (v >= 1000 && i < u.length - 1) {
    v /= 1000;
    i++;
  }
  return `${v.toFixed(i === 0 ? 0 : 1)} ${u[i]}`;
}

async function renderDownloads() {
  const host = $("panel-downloads");
  host.innerHTML = "";
  if (!state.status?.connected) {
    const empty = document.createElement("div");
    empty.className = "empty";
    empty.textContent = t("Akış şu an çalışmıyor ya da köprü kurulu değil.", "Akış is not running or the bridge is not installed.");
    host.appendChild(empty);
    return;
  }
  const resp = await send({ type: "list_recent" });
  const active = resp.data?.active || [];
  const recent = resp.data?.recent || [];

  const bar = document.createElement("div");
  bar.className = "row-actions";
  const openBtn = mkBtn(t("Akış'ı aç", "Open Akış"), () => send({ type: "action", kind: "open_main" }), "primary");
  const clearBtn = mkBtn(t("Bitenleri temizle", "Clear finished"), async () => {
    await send({ type: "action", kind: "clear_done" });
    void renderDownloads();
  });
  bar.append(openBtn, clearBtn);
  host.appendChild(bar);

  if (active.length === 0 && recent.length === 0) {
    const empty = document.createElement("div");
    empty.className = "empty";
    empty.textContent = t("Henüz indirme yok.", "No downloads yet.");
    host.appendChild(empty);
    return;
  }

  const renderGroup = (title, items) => {
    if (!items.length) return;
    const h = document.createElement("div");
    h.className = "sec-title";
    h.textContent = title;
    host.appendChild(h);
    for (const r of items) {
      const card = document.createElement("div");
      card.className = "row";
      const head = document.createElement("div");
      head.className = "row-head";
      const nm = document.createElement("span");
      nm.className = "row-name";
      nm.textContent = (r.private ? "🕶 " : "") + r.name;
      nm.title = r.url;
      head.appendChild(nm);
      card.appendChild(head);

      const meta = document.createElement("div");
      meta.className = "row-meta";
      const pct = r.size && r.size > 0 ? Math.min(100, Math.round((r.downloaded / r.size) * 100)) : null;
      meta.textContent = [r.status, fmtBytes(r.size || r.downloaded), pct !== null && r.status !== "done" ? `%${pct}` : ""].filter(Boolean).join(" · ");
      card.appendChild(meta);

      if (pct !== null && r.status !== "done") {
        const pb = document.createElement("div");
        pb.className = "bar";
        const inner = document.createElement("i");
        inner.style.width = `${pct}%`;
        pb.appendChild(inner);
        card.appendChild(pb);
      }

      const acts = document.createElement("div");
      acts.className = "row-actions";
      if (r.status === "running") {
        acts.appendChild(mkBtn(t("Duraklat", "Pause"), () => actAndRefresh("pause", r.id)));
      } else if (r.status === "paused" || r.status === "failed" || r.status === "queued") {
        acts.appendChild(mkBtn(t("Sürdür", "Resume"), () => actAndRefresh("resume", r.id), "primary"));
      }
      if (r.status === "done" && r.exists) {
        acts.appendChild(mkBtn(t("Aç", "Open"), () => send({ type: "action", kind: "open", id: r.id }), "primary"));
        acts.appendChild(mkBtn(t("Klasör", "Folder"), () => send({ type: "action", kind: "reveal", id: r.id })));
      }
      acts.appendChild(
        mkBtn(t("Bağlantıyı kopyala", "Copy link"), () => {
          navigator.clipboard?.writeText(r.url).catch(() => {});
        }),
      );
      if (r.status !== "running") {
        acts.appendChild(mkBtn(t("Yeniden indir", "Redownload"), () => actAndRefresh("redownload", r.id)));
      }
      acts.appendChild(mkBtn(t("Kaldır", "Remove"), () => actAndRefresh("remove", r.id)));
      if (r.status === "done" && r.exists) {
        acts.appendChild(mkBtn(t("Dosyayı sil", "Delete file"), () => actAndRefresh("delete", r.id), "danger"));
      }
      card.appendChild(acts);
      host.appendChild(card);
    }
  };

  renderGroup(t("Etkin", "Active"), active);
  renderGroup(t("Son indirmeler", "Recent"), recent);
}

async function actAndRefresh(kind, id) {
  await send({ type: "action", kind, id });
  setTimeout(() => void renderDownloads(), 250);
}

async function renderPage() {
  const host = $("panel-page");
  host.innerHTML = "";
  const tabs = api.tabs ? await api.tabs.query({ active: true, currentWindow: true }).catch(() => []) : [];
  const tab = tabs[0];
  state.tab = tab;
  if (!tab?.url || !/^https?:\/\//i.test(tab.url)) {
    const e = document.createElement("div");
    e.className = "empty";
    e.textContent = t("Bu sekme bir web sayfası değil.", "This tab is not a web page.");
    host.appendChild(e);
    return;
  }
  const hostname = new URL(tab.url).hostname.toLowerCase();
  const originPattern = new URL(tab.url).origin + "/*";
  const excluded = (state.status?.config?.excluded_sites || []).includes(hostname);

  const siteRow = document.createElement("div");
  siteRow.className = "row";
  const siteActions = document.createElement("div");
  siteActions.className = "row-actions";
  siteActions.appendChild(
    mkBtn(
      excluded ? t(`"${hostname}" engelini kaldır`, `Allow "${hostname}" again`) : t(`"${hostname}" sitesinden asla alma`, `Never capture from "${hostname}"`),
      async () => {
        await send({ type: "exclude_site", host: hostname, add: !excluded });
        await refreshStatus();
        void renderPage();
      },
      excluded ? "" : "danger",
    ),
  );
  siteActions.appendChild(
    mkBtn(t("Bu sitede etkinleştir", "Enable on this site"), async () => {
      api.permissions.request({ permissions: ["scripting"], origins: [originPattern] }, async (granted) => {
        if (granted) {
          await send({ type: "inject_tab", tabId: tab.id, url: tab.url });
          void renderPage();
        }
      });
    }, "primary"),
  );
  siteRow.appendChild(siteActions);
  host.appendChild(siteRow);

  // Medya (background webRequest + content DOM)
  const bgMedia = (await send({ type: "get_tab_media", tabId: tab.id })).items || [];
  let pageScan = null;
  if (tab.id != null) {
    pageScan = await new Promise((res) =>
      api.tabs.sendMessage(tab.id, { type: "scan_page" }, (r) => {
        void api.runtime.lastError;
        res(r || null);
      }),
    );
  }
  const allMedia = [...bgMedia, ...(pageScan?.media || [])];
  const uniqueMedia = [];
  const seen = new Set();
  for (const m of allMedia) {
    if (!seen.has(m.url)) {
      seen.add(m.url);
      uniqueMedia.push(m);
    }
  }

  const mh = document.createElement("div");
  mh.className = "sec-title";
  mh.textContent = `${t("Bu sayfadaki medya", "Media on this page")} (${uniqueMedia.length})`;
  host.appendChild(mh);

  if (uniqueMedia.length === 0) {
    const mEmpty = document.createElement("div");
    mEmpty.className = "row-meta";
    mEmpty.textContent = pageScan
      ? t("Bu sayfada indirilebilir video veya ses bulunamadı.", "No downloadable video or audio found on this page.")
      : t("Sayfayı taramak için yukarıdan 'Bu sitede etkinleştir'e basın.", "Click 'Enable on this site' above to scan this page.");
    host.appendChild(mEmpty);
  } else {
    for (const m of uniqueMedia) {
      const row = document.createElement("div");
      row.className = "row";
      const nm = document.createElement("div");
      nm.className = "row-name";
      nm.textContent = m.name;
      const meta = document.createElement("div");
      meta.className = "row-meta";
      meta.textContent = [m.kind.toUpperCase(), m.drm ? t("Korumalı (DRM)", "Protected (DRM)") : ""].filter(Boolean).join(" · ");
      row.append(nm, meta);
      if (!m.drm) {
        const acts = document.createElement("div");
        acts.className = "row-actions";
        acts.appendChild(mkBtn(t("Akış ile indir", "Download with Akış"), () => send({ type: "add_url", url: m.url, filename: m.name, referrer: tab.url }), "primary"));
        row.appendChild(acts);
      }
      host.appendChild(row);
    }
  }

  // Resimler (L07)
  const imgs = filterImages(pageScan?.images || [], { minWidth: 100, minHeight: 100 });
  const ih = document.createElement("div");
  ih.className = "sec-title";
  ih.textContent = `${t("Bu sayfadaki resimler", "Images on this page")} (${imgs.length})`;
  host.appendChild(ih);
  if (imgs.length > 0) {
    const sendAll = mkBtn(
      t(`Tüm ${imgs.length} resmi Akış'a gönder`, `Send all ${imgs.length} images to Akış`),
      () => send({ type: "add_batch", items: imgs.map((i) => ({ url: i.url, referrer: tab.url })) }),
      "primary",
    );
    host.appendChild(sendAll);
  }
}

function renderSettings() {
  const host = $("panel-settings");
  host.innerHTML = "";
  const cfg = state.status?.config;
  const bid = state.status?.browserId || "chrome";
  if (!cfg) return;

  const paused = (cfg.paused_browsers || []).includes(bid);
  host.appendChild(
    mkCheck(t("Bu tarayıcıdan yakalamayı duraklat", "Pause capture for this browser"), paused, async (v) => {
      await send({ type: "set_paused", paused: v });
      await refreshStatus();
      renderSettings();
    }),
  );
  host.appendChild(
    mkCheck(t("Tarayıcı proxy'sini paylaş (VPN dahil)", "Share browser proxy (including VPN)"), Boolean(cfg.use_browser_proxy), async (v) => {
      await send({ type: "update_settings", patch: { use_browser_proxy: v } });
      await refreshStatus();
    }),
  );
  host.appendChild(
    mkCheck(t("Tam ekranda video düğmesini gizle", "Hide video button in fullscreen"), Boolean(cfg.hide_video_fullscreen), async (v) => {
      await send({ type: "update_settings", patch: { hide_video_fullscreen: v } });
      await refreshStatus();
    }),
  );

  const permTitle = document.createElement("div");
  permTitle.className = "sec-title";
  permTitle.textContent = t("İsteğe bağlı izinler (gizlilik)", "Optional permissions (privacy)");
  host.appendChild(permTitle);

  const permRow = document.createElement("div");
  permRow.className = "row-actions";
  permRow.appendChild(
    mkBtn(t("Çerez izni ver (oturum gerektiren siteler)", "Grant cookies (signed-in sites)"), () => {
      api.permissions.request({ permissions: ["cookies"] }, () => {});
    }),
  );
  permRow.appendChild(
    mkBtn(t("Tüm sitelerde etkinleştir", "Enable on all sites"), () => {
      api.permissions.request({ permissions: ["scripting", "webRequest"], origins: ["http://*/*", "https://*/*"] }, () => {});
    }),
  );
  host.appendChild(permRow);

  // N04: Eşleşmiş uzak sunucuya gönderme ve listesini görme
  const remTitle = document.createElement("div");
  remTitle.className = "sec-title";
  remTitle.textContent = t("Uzak Akış sunucusu (N04)", "Remote Akış server (N04)");
  host.appendChild(remTitle);

  const rem = state.status?.remote || {};
  if (rem.url && (rem.enabled || rem.hasToken)) {
    host.appendChild(
      mkCheck(
        t(`İndirmeleri uzak sunucuya gönder (${rem.name || rem.url})`, `Send downloads to remote server (${rem.name || rem.url})`),
        Boolean(rem.enabled),
        async (v) => {
          await send({ type: "remote_toggle", enabled: v });
          await refreshAll();
          renderSettings();
        },
      ),
    );
    const forgetRow = document.createElement("div");
    forgetRow.className = "row-actions";
    forgetRow.appendChild(
      mkBtn(
        t("Uzak sunucu eşleşmesini unut", "Forget remote server"),
        async () => {
          await send({ type: "remote_forget" });
          await refreshAll();
          renderSettings();
        },
        "danger",
      ),
    );
    host.appendChild(forgetRow);
  } else {
    const pairRow = document.createElement("div");
    pairRow.className = "row";
    const urlInput = document.createElement("input");
    urlInput.placeholder = "http://192.168.1.10:8463";
    urlInput.style.width = "100%";
    urlInput.style.marginBottom = "4px";
    const codeInput = document.createElement("input");
    codeInput.placeholder = t("6 haneli eşleştirme kodu", "6-digit pairing code");
    codeInput.style.width = "100%";
    codeInput.style.marginBottom = "6px";
    const pairBtn = mkBtn(
      t("Sunucuyla eşleş", "Pair with server"),
      async () => {
        const res = await send({ type: "remote_pair", url: urlInput.value, code: codeInput.value });
        if (res.ok) {
          await refreshAll();
          renderSettings();
        }
      },
      "primary",
    );
    pairRow.append(urlInput, codeInput, pairBtn);
    host.appendChild(pairRow);
  }

  if (state.status?.logs?.length) {
    const lh = document.createElement("div");
    lh.className = "sec-title";
    lh.textContent = t("Son kararlar", "Recent decisions");
    host.appendChild(lh);
    for (const entry of state.status.logs.slice(0, 6)) {
      const p = document.createElement("div");
      p.className = "row-meta";
      p.textContent = entry.msg;
      host.appendChild(p);
    }
  }
}

function mkBtn(label, onClick, cls = "") {
  const b = document.createElement("button");
  b.type = "button";
  b.className = `btn ${cls}`.trim();
  b.textContent = label;
  b.addEventListener("click", onClick);
  return b;
}

function mkCheck(label, checked, onChange) {
  const wrap = document.createElement("label");
  wrap.className = "check";
  const cb = document.createElement("input");
  cb.type = "checkbox";
  cb.checked = checked;
  cb.addEventListener("change", () => onChange(cb.checked));
  const span = document.createElement("span");
  span.textContent = label;
  wrap.append(cb, span);
  return wrap;
}

async function refreshStatus() {
  state.status = await send({ type: "status" });
  const ok = Boolean(state.status?.connected);
  $("status-dot").className = `dot ${ok ? "ok" : "err"}`;
  $("status-text").textContent = ok
    ? t(`Bağlı (${state.status.version || "Akış"})`, `Connected (${state.status.version || "Akış"})`)
    : t("Bağlı değil", "Disconnected");
  $("btn-launch").hidden = ok;
  $("btn-fix").hidden = ok;
}

async function refreshAll() {
  await refreshStatus();
  await renderDownloads();
}

void refreshAll();
