/** Araç çubuğu paneli (L05–L07, D02, N04): bu sayfa, indirmeler ve az sayıda ayar. */

import { isEn, tr } from "./shared.js";

const api = globalThis.chrome ?? browser;
const en = isEn();
const t = (a, b) => tr(en, a, b);
const $ = (id) => document.getElementById(id);
const send = (msg) =>
  new Promise((res) =>
    api.runtime.sendMessage(msg, (r) => {
      void api.runtime.lastError;
      res(r || { ok: false });
    }),
  );
const ALL_SITES = ["http://*/*", "https://*/*"];

/** Küçük eleman kurucu: metin her zaman metin olarak yazılır. */
function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (v === undefined || v === null || v === false) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k in el && k !== "list") el[k] = v;
    else el.setAttribute(k, v);
  }
  el.append(...kids.flat().filter((x) => x !== null && x !== undefined && x !== false));
  return el;
}
const btn = (text, onclick, cls = "") => h("button", { type: "button", className: `btn ${cls}`.trim(), onclick }, text);

function bytes(n) {
  if (!n || n <= 0) return "";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1000 && i < u.length - 1) {
    n /= 1000;
    i++;
  }
  const s = `${n.toFixed(i < 2 || n >= 100 ? 0 : 1)} ${u[i]}`;
  return en ? s : s.replace(".", ",");
}

let status = null;
let tab = null;
let current = "";

/** Düğmeye basınca sonucu düğmenin üstünde gösterir. */
async function press(button, run, done = t("Eklendi ✓", "Added ✓")) {
  const old = [...button.childNodes];
  button.disabled = true;
  const r = await run();
  button.replaceChildren(r.ok ? (r.data?.setup ? t("Akış'ta aç", "Open in Akış") : done) : t("Olmadı", "Failed"));
  if (!r.ok && r.error) button.title = r.error;
  setTimeout(() => {
    button.disabled = false;
    button.replaceChildren(...old);
  }, 1800);
}

/* ---------- Bu sayfa ---------- */

function qualityGrid(target, info) {
  const get = (e, height, audio) => press(e.currentTarget, () => send({ type: "video_get", target, height, audio, title: (target.referrer && tab.title) || info?.title }));
  const cell = (label, size, run) => h("button", { type: "button", className: "q", onclick: run }, h("b", {}, label), h("small", {}, bytes(size)));
  const live = info?.qualities?.length ? info.qualities.filter((q) => q.height >= 240).slice(0, 7) : null;
  return h(
    "div",
    { className: "qualities" },
    cell(t("En iyi", "Best"), live?.[0]?.size, (e) => get(e, null, false)),
    (live || [{ height: 1080 }, { height: 720 }, { height: 480 }]).map((q) => cell(`${q.height}p`, q.size, (e) => get(e, q.height, false))),
    cell(t("Ses (MP3)", "Audio (MP3)"), info?.audio_size, (e) => get(e, null, true)),
  );
}

async function videoCard(host, page) {
  const { target } = page;
  const title = h("p", { className: "video-title" }, page.title || tab.url);
  const body = h("div", { className: "stack" });
  host.append(h("section", { className: "stack" }, title, body));
  if (page.drm) return void body.append(h("p", { className: "dim" }, t("Bu video korumalı (DRM), indirilemez.", "This video is protected (DRM) and can't be downloaded.")));
  if (target.kind === "file") {
    return void body.append(btn(t("Videoyu indir", "Download video"), (e) => press(e.currentTarget, () => send({ type: "add_url", url: target.url, referrer: tab.url })), "primary wide"));
  }
  const options = h("button", { type: "button", className: "text-btn", onclick: () => void send({ type: "video_open", url: target.url }).then(() => window.close()) }, t("Altyazı, kesim ve diğer seçenekler", "Subtitles, trimming and more"));
  const note = h("p", { className: "dim" }, t("Kaliteler alınıyor…", "Getting qualities…"));
  let grid = qualityGrid(target, null);
  body.append(grid, note, options);
  const r = await send({ type: "video_info", url: target.url });
  if (!body.isConnected) return;
  if (r.ok && r.data?.setup) {
    grid.replaceWith(btn(t("Video indirmeyi kur", "Set up video downloads"), () => void send({ type: "video_open", url: target.url }).then(() => window.close()), "primary wide"));
    note.textContent = t("Bir kereliktir; Akış gereken araçları kendisi indirir.", "One time only; Akış downloads the tools it needs.");
    return;
  }
  if (r.ok) {
    if (r.data.title && !target.referrer) title.textContent = r.data.title;
    const next = qualityGrid(target, r.data);
    grid.replaceWith(next);
    grid = next;
    note.remove();
  } else {
    note.textContent = t("Kaliteler alınamadı; yine de deneyebilirsiniz.", "Could not get qualities; you can still try.");
    note.title = r.error || "";
  }
}

async function renderPage(panel) {
  if (!tab?.url || !/^https?:/i.test(tab.url)) return void panel.append(h("p", { className: "empty" }, t("Bu sekme bir web sayfası değil.", "This tab is not a web page.")));
  const host = new URL(tab.url).hostname.toLowerCase();
  const wait = h("p", { className: "empty" }, t("Sayfaya bakılıyor…", "Looking at the page…"));
  panel.append(wait);
  const page = await send({ type: "scan", tabId: tab.id, url: tab.url });
  if (!wait.isConnected) return;
  wait.remove();
  if (!page.ok) return void panel.append(h("p", { className: "empty" }, t("Tarayıcı bu sayfaya erişime izin vermiyor.", "The browser doesn't allow access to this page.")));

  if (page.target) void videoCard(panel, page);
  if (page.media.length) {
    const kinds = { hls: t("Yayın akışı", "Stream"), dash: t("Yayın akışı", "Stream"), video: "Video", audio: t("Ses", "Audio") };
    panel.append(
      h(
        "section",
        { className: "stack" },
        h("h2", {}, t("Sayfadaki diğer medya", "Other media on this page")),
        h(
          "ul",
          { className: "list" },
          page.media.slice(0, 12).map((m) => {
            const get = () =>
              m.kind === "hls" || m.kind === "dash"
                ? send({ type: "video_get", target: { url: m.url, referrer: tab.url }, title: page.title })
                : send({ type: "add_url", url: m.url, referrer: tab.url });
            const name = m.name || decodeURIComponent(m.url.split(/[?#]/)[0].split("/").pop() || "") || page.title;
            return h(
              "li",
              {},
              h("div", { className: "grow" }, h("div", { className: "name", title: m.url }, name), h("p", { className: "dim" }, m.drm ? t("Korumalı", "Protected") : kinds[m.kind])),
              !m.drm && btn(t("İndir", "Download"), (e) => press(e.currentTarget, get)),
            );
          }),
        ),
      ),
    );
  }
  const many = (count, text, items) => count > 0 && btn(text, (e) => press(e.currentTarget, () => send({ type: "add_batch", items }), t("Akış'ta açıldı", "Opened in Akış")), "wide");
  const picks = [
    many(page.links.length, t(`${page.links.length} bağlantı`, `${page.links.length} links`), page.links.map((url) => ({ url, referrer: tab.url }))),
    many(page.images.length, t(`${page.images.length} resim`, `${page.images.length} images`), page.images.map((i) => ({ url: i.url, referrer: tab.url }))),
  ].filter(Boolean);
  if (picks.length) panel.append(h("section", { className: "stack" }, h("h2", {}, t("Akış'ta seçip indir", "Pick in Akış and download")), h("div", { className: "split" }, picks)));
  if (!page.target && !page.media.length && !picks.length) panel.append(h("p", { className: "empty" }, t("Bu sayfada indirilecek bir şey bulunamadı.", "Nothing to download on this page.")));

  const off = (status?.config?.excluded_sites || []).includes(host);
  panel.append(
    toggle(t(`${host} indirmelerini Akış alsın`, `Akış handles downloads from ${host}`), null, !off, (v) => send({ type: "exclude_site", host, add: !v })),
  );
}

/* ---------- İndirmeler ---------- */

const STATUS = {
  running: t("İniyor", "Downloading"),
  queued: t("Sırada", "Queued"),
  paused: t("Duraklatıldı", "Paused"),
  failed: t("Başarısız", "Failed"),
  done: t("Tamamlandı", "Completed"),
};

async function renderDownloads(panel) {
  const r = await send({ type: "list_recent" });
  if (current !== "downloads") return;
  const items = [...(r.data?.active || []), ...(r.data?.recent || [])];
  const act = (kind, id) => async () => {
    await send({ type: "action", kind, id });
    setTimeout(() => current === "downloads" && void renderDownloads(panel), 250);
  };
  if (!items.length) return void panel.replaceChildren(h("p", { className: "empty" }, r.ok ? t("Henüz indirme yok.", "No downloads yet.") : t("Akış'a ulaşılamadı.", "Akış not reachable.")));
  panel.replaceChildren(
    h(
      "ul",
      { className: "list" },
      items.map((x) => {
        const pct = x.size > 0 ? Math.min(100, Math.floor((x.downloaded / x.size) * 100)) : null;
        const open = x.status !== "done";
        const meta = [x.status === "done" && !x.exists ? t("Dosya yerinde değil", "File is missing") : STATUS[x.status] || x.status, open && pct !== null ? (en ? `${pct}%` : `%${pct}`) : "", bytes(x.size || x.downloaded)];
        return h(
          "li",
          {},
          h("div", { className: "grow" }, h("div", { className: "name", title: x.name }, x.name), h("p", { className: "dim" }, meta.filter(Boolean).join(" · ")), open && pct !== null && h("div", { className: "bar" }, h("i", { style: `width:${pct}%` }))),
          x.status === "running" && btn(t("Duraklat", "Pause"), act("pause", x.id)),
          (x.status === "paused" || x.status === "queued") && btn(t("Başlat", "Start"), act("resume", x.id)),
          x.status === "failed" && btn(t("Yeniden dene", "Retry"), act("resume", x.id)),
          x.status === "done" && x.exists && btn(t("Aç", "Open"), act("open", x.id)),
          x.status === "done" && x.exists && btn(t("Klasör", "Folder"), act("reveal", x.id)),
          x.status === "done" && !x.exists && btn(t("Yeniden indir", "Redownload"), act("redownload", x.id)),
        );
      }),
    ),
  );
}

/* ---------- Ayarlar ---------- */

function toggle(label, hint, checked, change) {
  const input = h("input", { type: "checkbox", checked: Boolean(checked), role: "switch" });
  input.addEventListener("change", async () => {
    const want = input.checked;
    const r = await change(want);
    if (r === false || r?.ok === false) input.checked = !want;
    status = await send({ type: "status" });
  });
  return h("label", { className: "check" }, h("span", {}, label), input, hint && h("p", { className: "dim" }, hint));
}

/** İzin penceresi yalnızca kullanıcı tıklamasının içinde açılır; önünde `await` olmamalı. */
const permit = (want) => (on) => (on ? api.permissions.request(want) : api.permissions.remove(want)).catch(() => false);

async function renderSettings(panel) {
  const cfg = status?.config || {};
  // Safari `webRequest` tanımaz; bildirilmeyen izin istenince istek bütünüyle reddedilir.
  const watch = (api.runtime.getManifest().optional_permissions || []).includes("webRequest");
  const everywhere = { origins: ALL_SITES, permissions: watch ? ["webRequest"] : [] };
  const [sites, cookies] = await Promise.all([api.permissions.contains({ origins: ALL_SITES }), api.permissions.contains({ permissions: ["cookies"], origins: ALL_SITES })]);
  if (current !== "settings") return;
  const setting = (key) => (v) => send({ type: "update_settings", patch: { [key]: v } });
  panel.append(
    toggle(t("Dosyaları Akış indirsin", "Let Akış download files"), t("Kapatınca indirmeler tarayıcıda kalır.", "When off, downloads stay in the browser."), !(cfg.paused_browsers || []).includes(status?.browserId), (v) => send({ type: "set_paused", paused: !v })),
    toggle(watch ? t("Videoların yanında İndir düğmesi", "Download button next to videos") : t("Dosyaları yakala, videolara İndir düğmesi koy", "Catch files and add a Download button to videos"), t("Bütün sitelere erişim izni ister. İndirmeler de daha erken başlar.", "Asks for access to all sites. Downloads also start sooner."), sites, permit(everywhere)),
    toggle(t("Oturum açtığım sitelerden de indir", "Also download from sites I'm signed in to"), t("Çerezler yalnızca bu bilgisayardaki Akış'a verilir.", "Cookies go only to Akış on this computer."), cookies, (on) => permit(on ? { permissions: ["cookies"], origins: ALL_SITES } : { permissions: ["cookies"] })(on)),
    ...(watch ? [toggle(t("Tarayıcıda açılan PDF ve medyayı da al", "Also take PDFs and media the browser opens"), sites ? null : t("Önce yukarıdaki site izni gerekir.", "Needs the site permission above first."), cfg.capture_inline, setting("capture_inline"))] : []),
  );

  const logs = status?.logs || [];
  const remote = status?.remote || {};
  const error = h("p", { className: "error" });
  const addr = h("input", { className: "field", placeholder: "https://sunucu:8463", "aria-label": t("Sunucu adresi", "Server address") });
  const code = h("input", { className: "field", placeholder: t("6 haneli kod", "6-digit code"), inputMode: "numeric", "aria-label": t("Eşleştirme kodu", "Pairing code") });
  const reload = async () => {
    status = await send({ type: "status" });
    show("settings");
  };
  const pair = async () => {
    let origin;
    try {
      origin = `${new URL(addr.value.trim()).origin}/*`;
    } catch {
      return void (error.textContent = t("Geçersiz sunucu adresi", "Invalid server address"));
    }
    if (!(await api.permissions.request({ origins: [origin.replace(/:\d+(?=\/)/, "")] }).catch(() => false))) return;
    const r = await send({ type: "remote_pair", url: addr.value, code: code.value });
    if (r.ok) await reload();
    else error.textContent = r.error || t("Eşleşme başarısız", "Pairing failed");
  };
  panel.append(
    h(
      "details",
      {},
      h("summary", {}, t("Gelişmiş", "Advanced")),
      h(
        "div",
        { className: "stack" },
        toggle(t("Tam ekranda video düğmesini gizle", "Hide the video button in full screen"), null, cfg.hide_video_fullscreen, setting("hide_video_fullscreen")),
        status?.browserId === "firefox" && toggle(t("Tarayıcının proxy'sini kullan", "Use the browser's proxy"), null, cfg.use_browser_proxy, setting("use_browser_proxy")),
        h("h2", {}, t("Başka bir bilgisayardaki Akış", "Akış on another computer")),
        remote.paired
          ? [
              toggle(t(`İndirmeleri oraya gönder (${remote.name})`, `Send downloads there (${remote.name})`), null, remote.enabled, async (v) => {
                await send({ type: "remote_toggle", enabled: v });
                await reload();
              }),
              h("button", { type: "button", className: "text-btn danger", onclick: () => void send({ type: "remote_forget" }).then(reload) }, t("Eşleşmeyi kaldır", "Remove pairing")),
            ]
          : [h("div", { className: "split" }, addr, code), btn(t("Eşleştir", "Pair"), () => void pair(), "wide"), error],
        h("h2", {}, t("Son kararlar", "Recent decisions")),
        logs.length ? logs.slice(0, 8).map((l) => h("p", { className: "dim" }, l.msg)) : h("p", { className: "dim" }, t("Henüz yok.", "None yet.")),
      ),
    ),
  );
}

/* ---------- İskelet ---------- */

const TABS = { page: [t("Bu sayfa", "This page"), renderPage], downloads: [t("İndirmeler", "Downloads"), renderDownloads], settings: [t("Ayarlar", "Settings"), renderSettings] };

function show(name) {
  current = name;
  for (const b of document.querySelectorAll("[data-tab]")) {
    const on = b.dataset.tab === name;
    b.setAttribute("aria-selected", String(on));
    b.tabIndex = on ? 0 : -1;
  }
  $("panel").replaceChildren();
  $("panel").setAttribute("aria-labelledby", `tab-${name}`);
  void TABS[name][1]($("panel"));
}

function renderStatus() {
  const on = Boolean(status?.connected);
  $("status").dataset.on = String(on);
  $("status").textContent = on ? (status.remote?.enabled ? status.remote.name : t("Bağlı", "Connected")) : status?.unlinked ? t("Bağlı değil", "Not linked") : t("Akış kapalı", "Akış is closed");
  $("open").hidden = Boolean(status?.unlinked);
  $("open").textContent = on ? t("Akış'ı aç", "Open Akış") : t("Akış'ı başlat", "Start Akış");
  $("notice").hidden = !status?.unlinked;
  $("notice").replaceChildren(
    h("p", {}, t("Bu tarayıcı Akış'a henüz bağlanmamış:", "This browser isn't linked to Akış yet:")),
    h("ol", {}, h("li", {}, t("Akış'ı aç, Ayarlar → Tarayıcı uzantısı'na git.", "Open Akış and go to Settings → Browser extension.")), h("li", {}, t("Tarayıcının yanındaki Bağla'ya bas.", "Press Connect next to this browser."))),
  );
}

for (const b of document.querySelectorAll("[data-tab]")) {
  b.textContent = TABS[b.dataset.tab][0];
  b.addEventListener("click", () => show(b.dataset.tab));
  b.addEventListener("keydown", (e) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!step) return;
    const names = Object.keys(TABS);
    const next = names[(names.indexOf(current) + step + names.length) % names.length];
    show(next);
    $(`tab-${next}`).focus();
  });
}
$("open").addEventListener("click", async () => {
  $("open").disabled = true;
  await send({ type: "action", kind: "open_main" });
  status = await send({ type: "status" });
  $("open").disabled = false;
  renderStatus();
});

document.documentElement.lang = en ? "en" : "tr";
[tab] = await api.tabs.query({ active: true, currentWindow: true });
const ask = send({ type: "status" });
show("page");
status = await ask;
renderStatus();
if (current === "settings") show("settings");
