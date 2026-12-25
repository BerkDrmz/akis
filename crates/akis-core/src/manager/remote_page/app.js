// Akış'ın uzaktan kontrol sayfası. Dosya, kuyruk ve cihaz adları dışarıdan gelir: sayfaya yalnızca
// metin olarak yazılır, hiçbiri HTML olarak yorumlanmaz. Sayfanın içerik kuralı (CSP) satır içi
// betiği ayrıca engeller.
"use strict";
const tr = navigator.language.toLowerCase().startsWith("tr");
const t = (a, b) => (tr ? a : b);
const TEXT = {
  title: t("Akış Uzaktan Kontrol", "Akış Remote Control"),
  pairHint: t("Eşleştirmek için Akış'taki 6 haneli kodu girin.", "Enter the 6-digit code shown in Akış to pair."),
  code: t("6 haneli kod", "6-digit code"),
  device: t("Cihaz adı", "Device name"),
  pair: t("Eşleştir", "Pair"),
  url: t("Bağlantı ya da magnet yapıştırın", "Paste a link or magnet"),
  add: t("Ekle", "Add"),
  torrent: t(".torrent ekle", "Add .torrent"),
  forget: t("Bu cihazı unut", "Forget this device"),
  downloads: t("İndirmeler", "Downloads"),
  queuesTitle: t("Kuyruklar", "Queues"),
};
const STATUS = {
  queued: t("Sırada", "Queued"),
  running: t("İniyor", "Downloading"),
  paused: t("Duraklatıldı", "Paused"),
  done: t("Bitti", "Done"),
  failed: t("Hata", "Failed"),
};
const KEY = "akis_remote_tok";
const $ = (id) => document.getElementById(id);
let token = localStorage.getItem(KEY) || "";
let timer = 0;

/** Öğe kurar; metin her zaman `textContent` ile yazılır. */
function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = String(text);
  return e;
}
/** `key`: liste yeniden çizilince odak aynı düğmede kalsın. */
function button(key, text, run) {
  const b = el("button", "sec", text);
  b.type = "button";
  b.dataset.key = key;
  b.addEventListener("click", run);
  return b;
}
function row(name, detail, buttons) {
  const r = el("div", "row");
  const what = el("div", "what");
  what.append(el("div", "name", name));
  for (const d of detail) what.append(d);
  const side = el("div", "flex");
  side.append(...buttons);
  r.append(what, side);
  return r;
}
function say(text) {
  $("note").textContent = text || "";
  $("note").hidden = !text;
}

async function call(path, body) {
  const r = await fetch(path, {
    method: body === undefined ? "GET" : "POST",
    headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
  });
  const data = await r.json().catch(() => ({}));
  if (r.status === 401 && token) signOut();
  if (!r.ok) throw new Error(data.error || `HTTP ${r.status}`);
  return data;
}
/** Bir işi yapar; hata olursa sayfada gösterir, sonra listeyi yeniler. */
async function act(path, body = null) {
  try {
    await call(path, body);
    say("");
  } catch (e) {
    say(e.message);
  }
  await refresh();
}

function drawDownloads(items) {
  const rows = items.map((x) => {
    const id = Number(x.id);
    const pct = x.size > 0 ? Math.min(100, Math.floor((x.downloaded / x.size) * 100)) : null;
    const active = x.status === "running" || x.status === "queued";
    const state = STATUS[x.status] || x.status;
    const detail = [el("p", "mut", active && pct != null ? `${state} · %${pct}` : state)];
    if (x.status === "running" && pct != null) {
      const bar = el("progress");
      bar.max = 100;
      bar.value = pct;
      detail.push(bar);
    }
    const buttons = [];
    if (active) buttons.push(button(`d${id}`, t("Duraklat", "Pause"), () => act(`/api/downloads/${id}/pause`)));
    else if (x.status !== "done") buttons.push(button(`d${id}`, t("Sürdür", "Resume"), () => act(`/api/downloads/${id}/resume`)));
    return row(x.name || x.url, detail, buttons);
  });
  $("list").replaceChildren(...(rows.length ? rows : [el("p", "mut", t("İndirme yok.", "No downloads."))]));
}
function drawQueues(queues) {
  $("queues").replaceChildren(
    ...queues.map((q) => {
      const id = Number(q.id);
      const b = q.running
        ? button(`q${id}`, t("Durdur", "Stop"), () => act(`/api/queues/${id}/stop`))
        : button(`q${id}`, t("Başlat", "Start"), () => act(`/api/queues/${id}/start`));
      return row(q.name, [], [b]);
    }),
  );
}
async function refresh() {
  if (!token) return;
  try {
    const [d, q] = await Promise.all([call("/api/downloads"), call("/api/queues")]);
    const key = document.activeElement?.dataset?.key;
    drawDownloads(d.items || []);
    drawQueues(q.queues || []);
    if (key) document.querySelector(`[data-key="${key}"]`)?.focus();
  } catch {
    // Bağlantı koptu; bir sonraki turda yeniden denenir.
  }
}

function show() {
  $("pairBox").hidden = Boolean(token);
  $("app").hidden = !token;
  clearInterval(timer);
  if (token) {
    void refresh();
    timer = setInterval(refresh, 4000);
  }
}
function signOut() {
  token = "";
  localStorage.removeItem(KEY);
  show();
}

for (const e of document.querySelectorAll("[data-t]")) e.textContent = TEXT[e.dataset.t];
for (const e of document.querySelectorAll("[data-p]")) {
  e.placeholder = TEXT[e.dataset.p];
  e.setAttribute("aria-label", TEXT[e.dataset.p]);
}
document.documentElement.lang = tr ? "tr" : "en";
document.title = TEXT.title;
$("dname").value = t("Telefon", "Phone");

$("pairBox").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  try {
    const d = await call("/api/pair", { code: $("code").value.trim(), name: $("dname").value.trim() });
    token = d.token;
    localStorage.setItem(KEY, token);
    show();
  } catch (e) {
    $("code").setCustomValidity(e.message);
    $("code").reportValidity();
  }
});
$("code").addEventListener("input", () => $("code").setCustomValidity(""));
$("addBox").addEventListener("submit", (ev) => {
  ev.preventDefault();
  const url = $("url").value.trim();
  $("url").value = "";
  if (url) void act("/api/add", { url });
});
$("tfile").addEventListener("change", async () => {
  const f = $("tfile").files[0];
  if (!f) return;
  let s = "";
  for (const b of new Uint8Array(await f.arrayBuffer())) s += String.fromCharCode(b);
  $("tfile").value = "";
  await act("/api/add", { torrent_base64: btoa(s) });
});
$("forget").addEventListener("click", async () => {
  await call("/api/forget-self", {}).catch(() => {});
  signOut();
});
show();
