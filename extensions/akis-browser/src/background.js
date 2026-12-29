/**
 * Akış MV3 arka plan betiği (L01–L11, D02, B16, §10).
 *
 * - Zorunlu izinler sayfa okumaz: `activeTab` + `scripting` yalnızca kullanıcı paneli açınca ya da
 *   sağ tıklayınca o sekmeye erişir. Bütün siteler, çerezler ve `webRequest` ayrıca sorulur.
 * - Tarayıcı bu betiği boşta kapatır: bellekteki hiçbir şeye güvenilmez, ayarlar `storage`dadır.
 * - İndirme ancak Akış gerçekten indirmeye başlayınca tarayıcıdan silinir; başlayamazsa (oturum
 *   isteyen site, tek kullanımlık adres) tarayıcıda kaldığı yerden sürer.
 */

import {
  DEFAULT_CONFIG,
  RACE_LIMIT,
  HOST_NAME,
  canStartEarly,
  chunkBatch,
  classifyMedia,
  filterImages,
  handoffVerdict,
  isEn,
  isSegment,
  matchesPattern,
  normalizeRemoteTarget,
  shouldCaptureDownload,
  shouldCaptureInline,
  splitRemoteDownloads,
  stalled,
  tr,
  videoPage,
  videoTarget,
} from "./shared.js";

// `chrome` her üç tarayıcıda da hem geri çağrım hem söz (promise) kabul eder; Firefox'un `browser`
// nesnesi geri çağrımı reddeder.
const api = globalThis.chrome ?? browser;
const EXT_VERSION = api.runtime.getManifest().version;
const ALL_SITES = ["http://*/*", "https://*/*"];
const CONFIG_TTL = 45_000;
const t = (a, b) => tr(isEn(), a, b);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const has = (perm) => api.permissions.contains(perm).catch(() => false);

const BROWSER_ID = (() => {
  const ua = (navigator.userAgent || "").toLowerCase();
  if (navigator.brave) return "brave";
  if (ua.includes("edg/")) return "edge";
  if (ua.includes("opr/")) return "opera";
  if (ua.includes("vivaldi")) return "vivaldi";
  if (ua.includes("firefox")) return "firefox";
  if (/^(safari-web|webkit)-extension:/.test(api.runtime.getURL("")) || (ua.includes("safari") && !ua.includes("chrome"))) return "safari";
  return "chrome";
})();
const HELLO = { browser: BROWSER_ID, ext_version: EXT_VERSION };

let altBypassUntil = 0;
let handoffs = 0;
const redirectChains = new Map();
const posted = new Map();
/** Tıklanınca başlatılan, tarayıcının onayını bekleyen indirmeler: adres → `{ at, tab, reply }`. */
const early = new Map();
const EARLY_LIMIT = 20_000;
/** Akış'a az önce bağlantı hazırlatılan sunucular. */
const warmed = new Map();

/** Son kararlar panelde görünür; betik kapanınca da kalsın. */
async function logEvent(msg) {
  const { logs = [] } = await api.storage.session.get("logs").catch(() => ({}));
  await api.storage.session.set({ logs: [{ at: Date.now(), msg }, ...logs].slice(0, 30) }).catch(() => {});
}

function badge(text, color) {
  if (color) void api.action.setBadgeBackgroundColor({ color });
  void api.action.setBadgeText({ text });
  if (text) setTimeout(() => void api.action.setBadgeText({ text: "" }), 3000);
}
const badgeOk = () => badge("✓", "#1f9d57");
const badgeBad = () => badge("!", "#d4382c");

/** Yerel Akış'a tek istek, tek yanıt. */
function sendNative(payload) {
  return new Promise((resolve) => {
    try {
      api.runtime.sendNativeMessage(HOST_NAME, payload, (resp) => {
        const err = api.runtime.lastError;
        if (err || !resp) resolve({ ok: false, fallback: true, error: err?.message || "empty response" });
        else resolve(resp);
      });
    } catch (e) {
      resolve({ ok: false, fallback: true, error: String(e) });
    }
  });
}

/* ---------- Uzak Akış (N04) ---------- */

async function getRemote() {
  const { akisRemote } = await api.storage.local.get("akisRemote").catch(() => ({}));
  return normalizeRemoteTarget(akisRemote);
}
async function setRemote(next) {
  const clean = normalizeRemoteTarget(next);
  await api.storage.local.set({ akisRemote: clean });
  return clean;
}
async function callRemote(remote, path, { method = "GET", body = null } = {}) {
  try {
    const headers = { Authorization: `Bearer ${remote.token}` };
    if (body !== null) headers["Content-Type"] = "application/json";
    const resp = await fetch(remote.url + path, { method, headers, body: body === null ? undefined : JSON.stringify(body) });
    const data = await resp.json().catch(() => ({}));
    return resp.ok ? { ok: true, data } : { ok: false, error: data.error || `HTTP ${resp.status}` };
  } catch (e) {
    return { ok: false, error: String(e) };
  }
}

/* ---------- Ayarlar ---------- */

async function storeConfig(config) {
  const clean = { ...DEFAULT_CONFIG, ...config };
  await api.storage.local.set({ akisConfig: clean, akisConfigAt: Date.now() });
  return clean;
}

async function syncConfig() {
  const resp = await sendNative({ op: "get_config", ...HELLO });
  if (!resp.ok || !resp.data?.config) return null;
  const config = await storeConfig(resp.data.config);
  // Akış güncellenince uzantının dosyaları da yenilenir; tarayıcı onları ancak yeniden yükleyince alır.
  const fresh = resp.data.extension_version;
  if (fresh && fresh !== EXT_VERSION && handoffs === 0) {
    const { reloadedFor } = await api.storage.local.get("reloadedFor");
    if (reloadedFor !== fresh) {
      await api.storage.local.set({ reloadedFor: fresh });
      api.runtime.reload();
    }
  }
  return config;
}

/** Kayıtlı ayar; eskidiyse önce Akış'a sorulur ama indirme bunun için uzun bekletilmez. */
async function getConfig() {
  const { akisConfig, akisConfigAt = 0 } = await api.storage.local.get(["akisConfig", "akisConfigAt"]).catch(() => ({}));
  const saved = { ...DEFAULT_CONFIG, ...akisConfig };
  if (Date.now() - akisConfigAt < CONFIG_TTL) return saved;
  return (await Promise.race([syncConfig(), sleep(1200).then(() => null)])) || saved;
}

async function changeConfig(payload) {
  const r = await sendNative(payload);
  if (r.ok && r.data?.config) await storeConfig(r.data.config);
  return r;
}

/* ---------- İndirmeyi Akış'a verme ---------- */

/** İndirilecek adresin çerezleri; yalnızca kullanıcı izin verdiyse (L03, §10). Başka siteninki eklenmez. */
async function cookiesFor(url, incognito) {
  if (!api.cookies || !(await has({ permissions: ["cookies"] }))) return null;
  try {
    // Gizli sekmenin deposu olağan depodan ayrıdır; bulunamazsa olağan çerezler gizliye karışmasın.
    const stores = incognito ? await api.cookies.getAllCookieStores() : [];
    const storeId = stores.find((s) => s.incognito || s.id === "1" || s.id === "firefox-private")?.id;
    if (incognito && !storeId) return null;
    const pairs = new Map();
    const lists = await Promise.all([{}, { partitionKey: {} }].map((extra) =>
      api.cookies.getAll({ url, ...(storeId ? { storeId } : {}), ...extra }).catch(() => [])
    ));
    for (const list of lists) {
      for (const c of list) pairs.set(c.name, c.value);
    }
    return pairs.size ? [...pairs].map(([k, v]) => `${k}=${v}`).join("; ") : null;
  } catch {
    return null;
  }
}

/** Firefox'ta `proxy` izni varsa tarayıcının proxy'si (D02). */
async function browserProxy(cfg) {
  if (!cfg.use_browser_proxy || typeof browser === "undefined" || !browser.proxy?.settings) return null;
  try {
    const v = (await browser.proxy.settings.get({}))?.value;
    if (v?.proxyType !== "manual") return null;
    return v.http ? `http://${v.http}` : v.socks ? `socks5h://${v.socks}` : null;
  } catch {
    return null;
  }
}

// Yakalamada seçilen hedef ve ayarlar onaylanana kadar aynı kalır.
// Bağlantı sayısını ilk gerçek yanıta göre Akış belirler.
async function addDownload({ url, referrer = null, filename = null, incognito = false, trialSize = null, hold = false, adopt = null }, handoff) {
  const remote = handoff?.remote ?? await getRemote();
  if (remote.enabled) return callRemote(remote, "/api/add", { method: "POST", body: { url, name: filename, queue: false } });
  const cfg = handoff?.cfg ?? await getConfig();
  const [cookies, proxy] = await Promise.all([cookiesFor(url, incognito), browserProxy(cfg)]);
  return sendNative({
    op: "add_download",
    url,
    referrer,
    user_agent: navigator.userAgent || null,
    cookies,
    filename,
    proxy,
    incognito,
    trial_size: trialSize,
    ...(hold ? { hold } : {}),
    ...(adopt ? { adopt } : {}),
  });
}

/** Tıklanınca başlatılanı alır (yalnız bir kez); yoksa ya da eskiyse `null`. */
async function takeEarly(url) {
  const e = early.get(url);
  early.delete(url);
  if (!e || Date.now() - e.at > EARLY_LIMIT) return null;
  const r = await e.reply;
  return r?.ok && r.data?.id != null ? r.data : null;
}
/** Tarayıcı onaylamadı: kayıt ve yarım dosya silinir. Kullanıcının önceden eklediğine dokunulmaz. */
const dropEarly = (e) => (e && !e.existing ? sendNative({ op: "settle", id: e.id, approve: false }) : null);

/**
 * Akış'taki kayıt gerçekten iniyor mu? En çok ~6 sn bakılır; hâlâ hazırlanıyorsa Akış'a güvenilir.
 * Sunucu dosyanın yalnızca başını verdiyse ~12 sn beklenir (Chrome 15 sn'de beklemeyi bırakır) ve
 * devamı gelmezse dosya tarayıcıda kalır.
 */
async function reallyStarted(id, expectedSize) {
  const began = Date.now();
  for (;;) {
    const r = await sendNative({ op: "download_state", id, wait_ms: 1000 });
    const v = handoffVerdict(r.ok ? r.data : null, expectedSize);
    if (v !== "wait") return v === "ok";
    const onlyHead = r.data.confirmed === false;
    if (Date.now() - began > (onlyHead ? 12_000 : 6000)) return !onlyHead;
    // Karar çıkana kadar tarayıcı aynı dosyayı aynı hattan çekiyor: ilk anlarda sık bakılır.
    await sleep(Date.now() - began < 1500 ? 60 : 250);
  }
}

/** Sunucuya boş bağlantı hazırlatır; istek gitmez, dosyanın adresi verilmez. */
async function warmOrigin({ origin, protocol }) {
  if (protocol !== "https:" || Date.now() - (warmed.get(origin) || 0) < 8000) return { ok: false };
  remember(warmed, origin, Date.now());
  return sendNative({ op: "warm", url: `${origin}/` });
}

/** Yakalama kararı ve devir (L02, L03, L10, L11, B16). Akış aldıysa `true`. */
async function takeOver(item, keep) {
  const begun = await takeEarly(item.url);
  let used = false;
  try {
    return await decide(item, begun, () => (used = true), keep);
  } finally {
    if (begun && !used) void dropEarly(begun);
  }
}

/**
 * `begun`: tıklanınca başlatılan indirme; kullanılırsa `use()` çağrılır. `keep()`: tarayıcı dosyayı
 * beklemeden kaydetsin.
 */
async function decide(item, begun, use, keep) {
  const url = item.finalUrl || item.url;
  const name = item.filename ? item.filename.split(/[\\/]/).pop() : null;
  const label = name || url;
  const cfg = await getConfig();
  const decision = shouldCaptureDownload({
    config: cfg,
    browserId: BROWSER_ID,
    url: item.url,
    finalUrl: item.finalUrl,
    redirectChain: redirectChains.get(item.url) || [],
    filename: name || "",
    fileSize: item.totalBytes ?? -1,
    altBypass: Date.now() < altBypassUntil,
    danger: item.danger,
    en: isEn(),
  });
  if (!decision.capture) {
    void logEvent(`${label}: ${decision.reason}`);
    return false;
  }
  if (posted.has(item.url)) {
    void logEvent(`${label}: ${t("form ile istenen dosya; tarayıcıda kaldı", "requested by a form; left in the browser")}`);
    return false;
  }
  const incognito = Boolean(item.incognito);
  const remote = await getRemote();
  const size = Math.max(0, item.totalBytes ?? 0);
  if (begun && !remote.enabled && !incognito) {
    const ok = begun.existing || (await sendNative({ op: "settle", id: begun.id, approve: true, filename: name, trial_size: size })).ok;
    if (ok) {
      use();
      if (await reallyStarted(begun.id, item.totalBytes ?? -1)) {
        void logEvent(`${label}: ${t("Akış'a verildi", "handed to Akış")}`);
        badgeOk();
        return true;
      }
      // Tıklama anındaki istek tutmadı (ör. sunucu geldiği sayfayı görmek istiyor): olağan yoldan denenir.
      if (!begun.existing) await sendNative({ op: "action", kind: "discard", id: begun.id });
    }
  }
  if (!begun && keep && !remote.enabled && !incognito && size > 0 && size <= RACE_LIMIT && !(await browserAsks())) {
    keep();
    if (await browserFirst(item, { url, name, size, label }, { cfg, remote })) return false;
  }
  const resp = await addDownload(
    { url, referrer: item.referrer || null, filename: name, incognito, trialSize: size },
    { cfg, remote },
  );
  if (!resp.ok) {
    const why = resp.fallback || !resp.error ? t("Akış'a ulaşılamadı", "Akış not reachable") : resp.error;
    void logEvent(`${label}: ${t("tarayıcıda kaldı", "left in the browser")} (${why})`);
    badgeBad();
    return false;
  }
  const id = resp.data?.id;
  if (!remote.enabled && id != null && !(await reallyStarted(id, item.totalBytes ?? -1))) {
    // Kullanıcının önceden eklediği kayıt silinmez.
    if (!resp.data.existing) await sendNative({ op: "action", kind: "discard", id });
    void logEvent(`${label}: ${t("site dosyayı yalnızca tarayıcıya veriyor; tarayıcıda kaldı", "the site only serves it to the browser; left in the browser")}`);
    return false;
  }
  void logEvent(`${label}: ${t("Akış'a verildi", "handed to Akış")}`);
  badgeOk();
  return true;
}

/** Tarayıcı her indirmede kayıt yerini soruyorsa dosya ona bırakılmaz; Akış sormadan indirir. */
const ASKS_FOR = 30 * 24 * 3600_000;
async function browserAsks() {
  const { akisAsks = 0 } = await api.storage.local.get("akisAsks").catch(() => ({}));
  return Date.now() - akisAsks < ASKS_FOR;
}

/**
 * Küçük dosya. Uzantı haberi aldığında tarayıcı veriyi çekmeye başlamıştır; Akış aynı anda baştan
 * başlarsa iki kopya hattı bölüşür ve ikisi de geç biter. Bu yüzden önce yalnız tarayıcı iner:
 * bitirirse dosya Akış'ın listesine alınır, takılırsa Akış devralır.
 * `true`: iş tarayıcıda kaldı. `false`: Akış olağan yoldan indirsin.
 */
async function browserFirst(item, { url, name, size, label }, handoff) {
  const began = Date.now();
  const track = [[0, item.bytesReceived || 0]];
  let known = false, full = 0;
  // Listede zaten varsa ikinci kez indirilmez.
  void sendNative({ op: "known", url }).then((r) => (known = Boolean(r.ok && r.data?.known)));
  for (;;) {
    const [now] = await api.downloads.search({ id: item.id }).catch(() => []);
    if (!now || (now.state === "interrupted" && /^USER_/.test(now.error || ""))) return true;
    if (now.state === "interrupted" || known) return false;
    if (now.state === "complete") {
      await adopt(now, { url, name, size, label }, handoff);
      return true;
    }
    const age = Date.now() - began, got = now.bytesReceived || 0;
    if (got === size) {
      // Dosya indi ama tarayıcı kaydetmedi: kullanıcıya bir şey soruyor. Seçtiği yer onundur.
      full ||= age;
      if (age - full > 3000) {
        if (!now.danger || now.danger === "safe") await api.storage.local.set({ akisAsks: Date.now() }).catch(() => {});
        void logEvent(`${label}: ${t("tarayıcı kullanıcıya soruyor; tarayıcıda kaldı", "the browser is asking you; left in the browser")}`);
        return true;
      }
    } else if (got > size) {
      // Sunucu sıkıştırıp göndermiş: açılan veri bildirilen boyu aşar, kalan süre bilinemez.
    } else if (got !== track.at(-1)[1] || age - track.at(-1)[0] > 1500) {
      track.push([age, got]);
      if (stalled(track, size)) return false;
    }
    await sleep(40);
  }
}

/** Tarayıcının bitirdiği dosyayı Akış'ın listesine alır. Olmazsa dosya tarayıcıda, yerinde kalır. */
async function adopt(now, { url, name, size: told, label }, handoff) {
  const size = now.fileSize > 0 ? now.fileSize : told;
  const resp = await addDownload(
    { url, referrer: now.referrer || null, filename: name, trialSize: size, adopt: { path: now.filename, size } },
    handoff,
  );
  const id = resp.data?.id;
  for (let i = 0; resp.ok && id != null && i < 100; i++) {
    const r = await sendNative({ op: "download_state", id });
    if (r.ok && r.data.status === "done") {
      await api.downloads.erase({ id: now.id }).catch(() => {});
      void logEvent(`${label}: ${t("tarayıcı hızlıca bitirdi, Akış listesine alındı", "the browser finished it quickly; added to the Akış list")}`);
      badgeOk();
      return;
    }
    if (!r.ok || r.data.status !== "running") {
      await sendNative({ op: "action", kind: "discard", id });
      break;
    }
    await sleep(50);
  }
  void logEvent(`${label}: ${t("tarayıcıda kaldı", "left in the browser")}`);
}

async function dropFromBrowser(id) {
  await api.downloads.cancel(id).catch(() => {});
  // Firefox indirmeyi bekletmez: küçük dosya karar verilene kadar bitmiş olabilir.
  await api.downloads.removeFile(id).catch(() => {});
  await api.downloads.erase({ id }).catch(() => {});
}

/** Firefox boyu ve adı ilk yanıttan sonra bildirir; ikisi de yakalama kararına girer. */
async function settled(item) {
  for (let i = 0; i < 15 && !(item.totalBytes > 0) && item.state === "in_progress"; i++) {
    await sleep(100);
    const [now] = await api.downloads.search({ id: item.id }).catch(() => []);
    if (!now) return null; // Kullanıcı iptal etti.
    item = now;
  }
  return item.state === "interrupted" ? null : item;
}

async function guarded(item, keep = null) {
  handoffs++;
  try {
    return await takeOver(item, keep);
  } catch (e) {
    void logEvent(String(e));
    return false;
  } finally {
    handoffs--;
  }
}

if (api.downloads?.onDeterminingFilename) {
  // Chromium: dosyanın gerçek adı ancak burada bellidir (`/download?id=5` gibi adresler) ve tarayıcı
  // yanıtı beklerken dosyayı kaydetmez.
  api.downloads.onDeterminingFilename.addListener((item, suggest) => {
    let told = false;
    const keep = () => {
      if (told) return;
      told = true;
      try {
        suggest();
      } catch {
        // Tarayıcı beklemeyi bırakmış; indirme zaten sürüyor ya da iptal edildi.
      }
    };
    void guarded(item, keep).then(async (taken) => {
      if (taken) await dropFromBrowser(item.id);
      keep();
    });
    return true;
  });
} else {
  api.downloads?.onCreated?.addListener((created) => {
    void settled(created).then(async (item) => {
      if (item && (await guarded(item))) await dropFromBrowser(item.id);
    });
  });
}

/* ---------- İsteğe bağlı webRequest: yönlendirme, form istekleri, akışlar (L04, L06) ---------- */

function remember(map, key, value) {
  map.delete(key);
  map.set(key, value);
  if (map.size > 200) map.delete(map.keys().next().value);
}

let mediaWrite = Promise.resolve();
/** Sekmenin medya listesi oturum deposunda; yazmalar sıraya girer, birbirini ezmez. */
function changeMedia(tabId, change) {
  const key = `media:${tabId}`;
  mediaWrite = mediaWrite
    .then(async () => {
      const cur = (await api.storage.session.get(key))[key] || [];
      const next = change(cur);
      if (next !== cur) await api.storage.session.set({ [key]: next });
    })
    .catch(() => {});
}
async function tabMedia(tabId) {
  await mediaWrite;
  const key = `media:${tabId}`;
  return (await api.storage.session.get(key).catch(() => ({})))[key] || [];
}

let watching = false;
function watchRequests() {
  if (watching || !api.webRequest) return;
  try {
    const filter = { urls: ALL_SITES };
    api.webRequest.onBeforeRequest.addListener((d) => {
      if (d.method === "POST" && (d.type === "main_frame" || d.type === "sub_frame")) remember(posted, d.url, true);
      else if (d.type === "main_frame") {
        posted.delete(d.url);
        if (d.tabId >= 0) changeMedia(d.tabId, (l) => (l.length ? [] : l));
      }
    }, filter);
    api.webRequest.onBeforeRedirect.addListener((d) => {
      remember(redirectChains, d.redirectUrl, [...(redirectChains.get(d.url) || []), d.url].slice(-12));
      // Basılan bağlantı başka sunucuya yönlendi (ör. sürüm sayfası → CDN): dosya oradan inecek.
      const here = warmed.get(new URL(d.url).origin);
      if (d.type === "main_frame" && here && Date.now() - here < 8000) void warmOrigin(new URL(d.redirectUrl));
    }, filter);
    api.webRequest.onHeadersReceived.addListener(
      (d) => {
        const hdr = (n) => (d.responseHeaders || []).find((h) => h.name.toLowerCase() === n)?.value || "";
        const mime = hdr("content-type");
        const media = d.tabId >= 0 && d.statusCode < 400 && !isSegment(d.url, mime) ? classifyMedia({ url: d.url, mime }) : null;
        if (media) changeMedia(d.tabId, (l) => (l.length >= 40 || l.some((m) => m.url === media.url) ? l : [...l, media]));
        if (d.type === "main_frame" || d.type === "sub_frame") {
          void getConfig().then((config) => {
            const pageUrl = d.initiator || d.originUrl || "";
            if (shouldCaptureInline({ config, url: d.url, pageUrl, contentType: mime, contentDisposition: hdr("content-disposition") })) {
              void addDownload({ url: d.url, referrer: pageUrl || null, incognito: Boolean(d.incognito) });
            }
          });
        }
      },
      filter,
      ["responseHeaders"],
    );
    watching = true;
  } catch {
    // İzin yok.
  }
}
api.tabs?.onRemoved?.addListener((id) => void api.storage.session.remove(`media:${id}`).catch(() => {}));

/* ---------- Video düğmesi: yalnızca izin verilen sitelerde (L09, §10) ---------- */

let buttonSync = Promise.resolve();
/** Aynı anda gelen olaylar (kurulum, izin, uyanma) birbirinin kaydını silmesin diye sırayla. */
function syncVideoButton(alsoOpenTabs = false) {
  buttonSync = buttonSync.then(() => registerVideoButton(alsoOpenTabs)).catch((e) => logEvent(String(e)));
  return buttonSync;
}

async function registerVideoButton(alsoOpenTabs) {
  if (!api.scripting?.registerContentScripts) return;
  const origins = ((await api.permissions.getAll()).origins || []).filter((o) => /^(\*|https?):/.test(o)).sort();
  const [now] = await api.scripting.getRegisteredContentScripts({ ids: ["akis-video"] });
  if (String([...(now?.matches || [])].sort()) !== String(origins)) {
    if (now) await api.scripting.unregisterContentScripts({ ids: ["akis-video"] });
    if (origins.length) {
      await api.scripting.registerContentScripts([
        { id: "akis-video", js: ["content.js"], matches: origins, allFrames: true, runAt: "document_idle", persistAcrossSessions: true },
      ]);
    }
  }
  if (!alsoOpenTabs || !origins.length) return;
  for (const tab of await api.tabs.query({ url: origins }).catch(() => [])) {
    void api.scripting.executeScript({ target: { tabId: tab.id, allFrames: true }, files: ["content.js"] }).catch(() => {});
  }
}
api.permissions.onAdded?.addListener(() => {
  watchRequests();
  void syncVideoButton(true);
});
api.permissions.onRemoved?.addListener(() => void syncVideoButton());

/** Sayfayı bir kez tarar; çerçevelerdekiler birleştirilir. */
async function scanTab(tabId) {
  const run = (allFrames) => api.scripting.executeScript({ target: { tabId, allFrames }, files: ["scan.js"] });
  const frames = (await run(true).catch(() => run(false).catch(() => []))).map((f) => f.result).filter(Boolean);
  if (!frames.length) return null;
  const merge = (k, id = (x) => x.url) => [...new Map(frames.flatMap((f) => f[k]).map((x) => [id(x), x])).values()];
  const same = (x) => x;
  return {
    title: frames[0].title,
    player: frames.map((f) => f.player).find(Boolean) || null,
    media: merge("media"),
    images: merge("images"),
    links: merge("links", same),
    selected: merge("selected", same),
  };
}

async function sendBatch(items) {
  if (!items.length) return { ok: false, error: t("Bağlantı bulunamadı", "No links found") };
  const id = `b-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
  let last = { ok: false };
  for (const frame of chunkBatch(items, id)) {
    last = await sendNative(frame);
    if (!last.ok) break;
  }
  return last;
}

/* ---------- Sağ tık (L08) ---------- */

function installMenus() {
  api.contextMenus.removeAll(() => {
    const add = (id, title, contexts) => api.contextMenus.create({ id, title, contexts });
    add("akis-link", t("Akış ile indir", "Download with Akış"), ["link", "image", "video", "audio"]);
    add("akis-selection", t("Seçili bağlantıları Akış ile indir", "Download selected links with Akış"), ["selection"]);
    add("akis-video", t("Bu sayfadaki videoyu indir…", "Download the video on this page…"), ["page", "video"]);
    add("akis-all", t("Sayfadaki bağlantılardan seç…", "Pick from the links on this page…"), ["page"]);
  });
}

async function onMenu(info, tab) {
  const page = info.pageUrl || tab?.url || null;
  if (info.menuItemId === "akis-video") return sendNative({ op: "open_video", url: info.frameUrl && !videoPage(page).single ? info.frameUrl : page });
  if (info.menuItemId === "akis-link") {
    const url = info.linkUrl || info.srcUrl || "";
    // Oynatıcının `blob:` adresi dosya değildir; sayfadaki video çözülür.
    if (!/^(https?|ftps?|magnet):/i.test(url)) return page ? sendNative({ op: "open_video", url: page }) : { ok: false };
    return addDownload({ url, referrer: page, incognito: Boolean(tab?.incognito) });
  }
  const scan = tab?.id != null ? await scanTab(tab.id) : null;
  let urls = info.menuItemId === "akis-selection" ? scan?.selected : scan?.links;
  if (!urls?.length && info.selectionText) urls = [...info.selectionText.matchAll(/https?:\/\/[^\s"'<>]+/gi)].map((m) => m[0]);
  return sendBatch(urls || []);
}
api.contextMenus?.onClicked.addListener((info, tab) => {
  void onMenu(info, tab).then((r) => {
    if (r.ok) return badgeOk();
    badgeBad();
    void logEvent(r.error || t("Akış'a ulaşılamadı", "Akış not reachable"));
  });
});

/* ---------- Panel ve sayfa betiğinin istekleri ---------- */

const HANDLERS = {
  alt_bypass() {
    altBypassUntil = Date.now() + 4000;
    return { ok: true };
  },
  async get_config({ url }) {
    const config = await getConfig();
    const rules = [...config.video_site_rules];
    return { ok: true, config, button_off: Boolean(url && rules.some((r) => matchesPattern(r, url))), click_capture: !api.downloads };
  },
  /** Akış'a yalnız sunucunun kökü gider; dosyayı indirip indirmeyeceği sonra belli olur. */
  async warm({ url, filename }, sender) {
    const [config, remote] = await Promise.all([getConfig(), getRemote()]);
    if (sender.tab?.incognito || remote.enabled) return { ok: false };
    if (!shouldCaptureDownload({ config, browserId: BROWSER_ID, url, finalUrl: url, filename }).capture) return { ok: false };
    return warmOrigin(new URL(url));
  },
  /** Tıklanan dosya bağlantısı: tarayıcı yanıtı beklerken Akış da inmeye başlar. */
  async early({ url, filename, download, referrer }, sender) {
    if (sender.tab?.incognito || early.has(url) || Date.now() < altBypassUntil || !canStartEarly({ url, filename, download })) return { ok: false };
    const entry = { at: Date.now() };
    entry.reply = (async () => {
      const [cfg, remote] = await Promise.all([getConfig(), getRemote()]);
      if (remote.enabled || !shouldCaptureDownload({ config: cfg, browserId: BROWSER_ID, url, finalUrl: url, filename }).capture) return { ok: false };
      return addDownload({ url, referrer, hold: true, trialSize: 0 }, { cfg, remote });
    })().catch(() => ({ ok: false }));
    remember(early, url, entry);
    // Tarayıcı indirmeyi hiç bildirmezse Akış da süre dolunca siler; burada yalnız kayıt düşer.
    setTimeout(() => early.get(url) === entry && early.delete(url), EARLY_LIMIT);
    return { ok: (await entry.reply).ok };
  },
  /** Safari: sayfada tıklanan dosya bağlantısı. `taken` değilse sayfa bağlantıyı kendisi açar. */
  async click_download({ url, filename }, sender) {
    if (api.downloads) return { ok: true, taken: false };
    const item = { url, finalUrl: url, filename, totalBytes: -1, referrer: sender.tab?.url || null, incognito: Boolean(sender.tab?.incognito) };
    return { ok: true, taken: await guarded(item) };
  },
  async status() {
    const [remote, session] = await Promise.all([getRemote(), api.storage.session.get("logs").catch(() => ({}))]);
    const base = { browserId: BROWSER_ID, logs: session.logs || [], remote: { ...remote, token: undefined, paired: Boolean(remote.token) } };
    if (remote.enabled) {
      const r = await callRemote(remote, "/api/downloads");
      return { ...base, connected: r.ok, error: r.error, config: await getConfig() };
    }
    const ping = await sendNative({ op: "ping", ...HELLO });
    const config = (ping.ok && (await syncConfig())) || (await getConfig());
    // "host not found": Akış bu tarayıcıya hiç bağlanmamış; öbür hatalarda yalnızca kapalıdır.
    return { ...base, connected: ping.ok, unlinked: /not found|forbidden|No such native/i.test(ping.error || ""), error: ping.error, config };
  },
  async list_recent() {
    const remote = await getRemote();
    if (!remote.enabled) return sendNative({ op: "list_recent", limit: 12 });
    const r = await callRemote(remote, "/api/downloads");
    return r.ok ? { ok: true, data: splitRemoteDownloads(r.data) } : r;
  },
  async action({ kind, id }) {
    const remote = await getRemote();
    if (remote.enabled && ["pause", "resume", "remove"].includes(kind)) return callRemote(remote, `/api/downloads/${id}/${kind}`, { method: "POST" });
    return sendNative({ op: "action", kind, id });
  },
  add_url: ({ url, filename, referrer }, sender) =>
    addDownload({ url, filename: filename || null, referrer: referrer || sender.tab?.url || null, incognito: Boolean(sender.tab?.incognito) }),
  add_batch: ({ items }) => sendBatch(items || []),
  async scan({ tabId, url }) {
    const [page, streams] = await Promise.all([scanTab(tabId), tabMedia(tabId)]);
    const seen = new Set((page?.media || []).map((m) => m.url));
    const media = [...(page?.media || []), ...streams.filter((m) => !seen.has(m.url))];
    // Akış listesi varken yanındaki tek tek video parçaları gösterilmez.
    const hasStream = media.some((m) => m.kind === "hls" || m.kind === "dash");
    const { single } = videoPage(url);
    const target = page?.player || single ? videoTarget({ pageUrl: url, src: page?.player?.src, streams }) : null;
    return {
      ok: Boolean(page),
      title: page?.title || "",
      drm: Boolean(page?.player?.drm),
      target,
      media: media.filter((m) => m.url !== target?.url && (!hasStream || m.kind !== "video")),
      images: filterImages(page?.images || [], { minWidth: 100, minHeight: 100 }),
      links: page?.links || [],
    };
  },
  video_page: ({ url }) => ({ ok: true, ...videoPage(url) }),
  async video_target({ pageUrl, src }, sender) {
    return { ok: true, target: videoTarget({ pageUrl, src, streams: sender.tab ? await tabMedia(sender.tab.id) : [] }) };
  },
  video_info: ({ url }) => sendNative({ op: "video_info", url }),
  video_open: ({ url }) => sendNative({ op: "open_video", url }),
  video_get: ({ target, height, audio, title }) =>
    sendNative({ op: "add_video", url: target.url, referrer: target.referrer || null, max_height: height || null, audio: Boolean(audio), title: title || null }),
  exclude_site: ({ host, add }) => changeConfig({ op: "exclude_site", host, add: Boolean(add) }),
  set_paused: ({ paused }) => changeConfig({ op: "set_browser_paused", browser: BROWSER_ID, paused: Boolean(paused) }),
  update_settings: ({ patch }) => changeConfig({ op: "update_settings", ...patch }),
  async remote_pair({ url, code }) {
    const clean = normalizeRemoteTarget({ url, token: "x", enabled: true });
    if (!clean.url) return { ok: false, error: t("Geçersiz sunucu adresi", "Invalid server address") };
    try {
      const resp = await fetch(`${clean.url}/api/pair`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ code: String(code || "").trim(), name: `Tarayıcı (${BROWSER_ID})` }),
      });
      const data = await resp.json().catch(() => ({}));
      if (!resp.ok || !data.token) return { ok: false, error: data.error || `HTTP ${resp.status}` };
      await setRemote({ enabled: true, url: clean.url, token: data.token, name: data.device_name || clean.url });
      return { ok: true };
    } catch (e) {
      return { ok: false, error: String(e) };
    }
  },
  async remote_toggle({ enabled }) {
    await setRemote({ ...(await getRemote()), enabled: Boolean(enabled) });
    return { ok: true };
  },
  async remote_forget() {
    const remote = await getRemote();
    if (remote.enabled) await callRemote(remote, "/api/forget-self", { method: "POST" });
    await setRemote(null);
    return { ok: true };
  },
};
/** Web sayfasına yerleşen betiğin isteyebildikleri; ayar ve silme işleri yalnızca panelden gelir. */
const FROM_PAGE = new Set(["alt_bypass", "warm", "early", "get_config", "click_download", "add_url", "video_page", "video_target", "video_info", "video_open", "video_get"]);

api.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  const run = Object.hasOwn(HANDLERS, msg?.type) ? HANDLERS[msg.type] : null;
  const isPanel = sender.id === api.runtime.id && (sender.url || "").startsWith(api.runtime.getURL(""));
  if (!run || (!isPanel && !FROM_PAGE.has(msg.type))) {
    sendResponse({ ok: false, error: "unknown message" });
    return false;
  }
  Promise.resolve()
    .then(() => run(msg, sender))
    .catch((e) => ({ ok: false, error: String(e) }))
    .then(sendResponse);
  return true;
});

api.runtime.onInstalled.addListener(() => {
  installMenus();
  void syncVideoButton(true);
});
api.runtime.onStartup?.addListener(installMenus);
watchRequests();
// Tarayıcı çökerse ya da zorla kapanırsa kayıt kaybolabilir; betik her uyandığında bakılır.
void syncVideoButton();
void syncConfig();
