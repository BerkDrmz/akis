/**
 * Akış MV3 arka plan servis çalışanı (L01–L11, D02, B16, §10).
 * - Zorunlu izinler yalnızca: downloads, nativeMessaging, storage, contextMenus.
 * - cookies / webRequest / scripting / proxy yalnızca kullanıcı onayladığında kullanılır.
 */

import {
  DEFAULT_CONFIG,
  HOST_NAME,
  chunkBatch,
  classifyMedia,
  isEn,
  normalizeRemoteTarget,
  shouldCaptureDownload,
  shouldCaptureInline,
  splitRemoteDownloads,
  tr,
} from "./shared.js";

const api = typeof browser !== "undefined" ? browser : chrome;
const BROWSER_ID = detectBrowserId();

let cachedConfig = { ...DEFAULT_CONFIG };
let remoteTarget = normalizeRemoteTarget(null);
let lastStatus = { connected: false, version: null, error: null, updatedAt: 0 };
let altBypassUntil = 0;
const recentLogs = [];
const tabMedia = new Map();
const redirectChains = new Map();
const postHeaders = new Map();

function detectBrowserId() {
  const ua = (navigator.userAgent || "").toLowerCase();
  if (ua.includes("edg/")) return "edge";
  if (ua.includes("opr/") || ua.includes("opera")) return "opera";
  if (ua.includes("vivaldi")) return "vivaldi";
  if (ua.includes("firefox")) return "firefox";
  if (ua.includes("safari") && !ua.includes("chrome")) return "safari";
  return "chrome";
}

function logEvent(msg) {
  recentLogs.unshift({ at: Date.now(), msg });
  if (recentLogs.length > 40) recentLogs.length = 40;
}

/** Native messaging üzerinden tek istek-yanıt. */
export function sendNative(payload) {
  return new Promise((resolve) => {
    try {
      api.runtime.sendNativeMessage(HOST_NAME, payload, (resp) => {
        const err = api.runtime.lastError;
        if (err) {
          lastStatus = { connected: false, version: null, error: err.message || "native host unreachable", updatedAt: Date.now() };
          resolve({ ok: false, fallback: true, error: err.message });
          return;
        }
        if (resp && resp.ok) {
          lastStatus = {
            connected: true,
            version: resp.data?.version || lastStatus.version,
            error: null,
            updatedAt: Date.now(),
          };
        }
        resolve(resp || { ok: false, fallback: true, error: "empty response" });
      });
    } catch (e) {
      resolve({ ok: false, fallback: true, error: String(e) });
    }
  });
}

async function loadRemoteTarget() {
  const saved = await api.storage.local.get("akisRemote").catch(() => ({}));
  remoteTarget = normalizeRemoteTarget(saved.akisRemote);
  return remoteTarget;
}

async function saveRemoteTarget(next) {
  remoteTarget = normalizeRemoteTarget(next);
  await api.storage.local.set({ akisRemote: remoteTarget }).catch(() => {});
  return remoteTarget;
}

/** N04: Eşleşmiş uzak Akış sunucusuna kimlik doğrulamalı HTTP isteği. */
async function callRemote(path, { method = "GET", body = null } = {}) {
  if (!remoteTarget.enabled || !remoteTarget.url || !remoteTarget.token) {
    return { ok: false, error: "remote not configured" };
  }
  try {
    const headers = { Authorization: `Bearer ${remoteTarget.token}` };
    if (body !== null) headers["Content-Type"] = "application/json";
    const resp = await fetch(`${remoteTarget.url}${path}`, {
      method,
      headers,
      body: body !== null ? JSON.stringify(body) : undefined,
    });
    const data = await resp.json().catch(() => ({}));
    if (!resp.ok) return { ok: false, status: resp.status, error: data.error || `HTTP ${resp.status}` };
    return { ok: true, data };
  } catch (e) {
    return { ok: false, error: String(e) };
  }
}

/** N04: Uzak sunucu etkinse oraya, değilse yerel native host'a indirme yollar. */
async function dispatchAddDownload(payload) {
  await loadRemoteTarget();
  if (remoteTarget.enabled) {
    return await callRemote("/api/add", {
      method: "POST",
      body: {
        url: payload.url,
        name: payload.filename || null,
        queue: Boolean(payload.queue),
      },
    });
  }
  return await sendNative({ op: "add_download", ...payload });
}

/** Akış ayarlarını 45 sn içinde güncel tut (L02). */
async function syncConfig() {
  await loadRemoteTarget();
  const resp = await sendNative({ op: "get_config" });
  if (resp.ok && resp.data?.config) {
    cachedConfig = { ...DEFAULT_CONFIG, ...resp.data.config };
    await api.storage.local.set({ akisConfig: cachedConfig }).catch(() => {});
  } else {
    const saved = await api.storage.local.get("akisConfig").catch(() => ({}));
    if (saved.akisConfig) cachedConfig = { ...DEFAULT_CONFIG, ...saved.akisConfig };
  }
  return cachedConfig;
}

/** İsteğe bağlı çerez izni verilmişse tüm yönlendirme zinciri ve bölümlenmiş çerezleri toplar (L03, §10). */
async function collectCookiesForChain(urls, storeId) {
  if (!api.cookies) return { header: null, missingPermission: true };
  const hasPerm = await new Promise((res) =>
    api.permissions.contains({ permissions: ["cookies"] }, (ok) => res(Boolean(ok))),
  );
  if (!hasPerm) return { header: null, missingPermission: true };

  const pairs = new Map();
  for (const u of urls) {
    try {
      const parsed = new URL(u);
      const list = await new Promise((res) =>
        api.cookies.getAll({ url: parsed.href, storeId }, (c) => res(c || [])),
      );
      for (const c of list) pairs.set(c.name, c.value);
      // Bölümlenmiş (CHIPS) çerezler destekleniyorsa onları da ekle (L03).
      try {
        const part = await new Promise((res) =>
          api.cookies.getAll({ url: parsed.href, storeId, partitionKey: {} }, (c) => res(c || [])),
        );
        for (const c of part) pairs.set(c.name, c.value);
      } catch {
        // Tarayıcı partitionKey desteklemiyorsa sessizce atla.
      }
    } catch {
      // geçersiz URL
    }
  }
  if (pairs.size === 0) return { header: null, missingPermission: false };
  return {
    header: [...pairs.entries()].map(([k, v]) => `${k}=${v}`).join("; "),
    missingPermission: false,
  };
}

/** Firefox'ta `proxy` izni varsa isteğin proxy'sini okur (D02). */
async function resolveProxyForUrl(url) {
  if (!cachedConfig.use_browser_proxy) return null;
  if (typeof browser !== "undefined" && browser.proxy?.settings) {
    try {
      const s = await browser.proxy.settings.get({});
      const val = s?.value;
      if (val?.proxyType === "manual" && val.http) return `http://${val.http}`;
      if (val?.proxyType === "manual" && val.socks) return `socks5h://${val.socks}`;
    } catch {
      // izin yoksa yok say
    }
  }
  return null;
}

/** L02 / L03 / B16 / D02 / L10 / L11: Tarayıcı indirmesini yakala ve Akış'a devret. */
api.downloads.onCreated.addListener(async (item) => {
  const en = isEn();
  const altBypass = Date.now() < altBypassUntil;
  const chain = redirectChains.get(item.url) || [];
  const decision = shouldCaptureDownload({
    config: cachedConfig,
    browserId: BROWSER_ID,
    url: item.url,
    finalUrl: item.finalUrl,
    redirectChain: chain,
    filename: item.filename || "",
    fileSize: item.totalBytes ?? item.fileSize ?? -1,
    altBypass,
    en,
  });

  if (!decision.capture) {
    logEvent(`${item.filename || item.url}: ${decision.reason}`);
    api.action.setBadgeText({ text: "" }).catch(() => {});
    return;
  }

  const allUrls = [item.url, item.finalUrl, ...chain].filter(Boolean);
  const { header: cookies } = await collectCookiesForChain(allUrls, item.incognito ? undefined : "0");
  const proxy = await resolveProxyForUrl(item.finalUrl || item.url);
  const extraHeaders = postHeaders.get(item.url) || [];

  const resp = await dispatchAddDownload({
    url: item.finalUrl || item.url,
    referrer: item.referrer || null,
    user_agent: navigator.userAgent || null,
    cookies,
    headers: extraHeaders,
    filename: item.filename ? item.filename.split(/[\\/]/).pop() : null,
    proxy,
    incognito: Boolean(item.incognito),
    queue: false,
  });

  if (resp.ok) {
    // L03: Tarayıcının kendi kopyasını iptal edip listesinden kaldır.
    try {
      await api.downloads.cancel(item.id);
      await api.downloads.erase({ id: item.id });
    } catch {
      // yok say
    }
    logEvent(`${item.filename || item.url}: ${tr(en, "Akış'a devredildi", "Handed off to Akış")}`);
    api.action.setBadgeText({ text: "✓" }).catch(() => {});
    setTimeout(() => api.action.setBadgeText({ text: "" }).catch(() => {}), 2500);
  } else {
    // L11: Ulaşılamazsa indirme tarayıcıda kalır.
    logEvent(`${item.filename || item.url}: ${resp.error || tr(en, "Akış yanıt vermedi; tarayıcıda kaldı", "Akış unreachable; left in browser")}`);
    api.action.setBadgeText({ text: "!" }).catch(() => {});
  }
});

/** İsteğe bağlı `webRequest` izni verilmişse yönlendirme zincirini, medya akışlarını (L06) ve satır içi PDF/medyayı (L04) izle. */
function attachOptionalWebRequest() {
  if (!api.webRequest) return;
  try {
    api.webRequest.onBeforeRedirect.addListener(
      (d) => {
        const list = redirectChains.get(d.redirectUrl) || redirectChains.get(d.url) || [];
        list.push(d.url);
        redirectChains.set(d.redirectUrl, list.slice(-12));
      },
      { urls: ["http://*/*", "https://*/*"] },
    );
    api.webRequest.onHeadersReceived.addListener(
      (d) => {
        const hdr = (name) => (d.responseHeaders || []).find((h) => h.name.toLowerCase() === name)?.value || "";
        const ct = hdr("content-type");
        const cd = hdr("content-disposition");
        const media = classifyMedia({ url: d.url, mime: ct });
        if (media && d.tabId >= 0) {
          const set = tabMedia.get(d.tabId) || new Map();
          set.set(media.url, media);
          tabMedia.set(d.tabId, set);
        }
        if (
          d.type === "main_frame" ||
          d.type === "sub_frame"
        ) {
          if (shouldCaptureInline({ config: cachedConfig, url: d.url, pageUrl: d.initiator || d.originUrl || "", contentType: ct, contentDisposition: cd })) {
            void sendNative({ op: "add_download", url: d.url, user_agent: navigator.userAgent || null });
          }
        }
      },
      { urls: ["http://*/*", "https://*/*"] },
      ["responseHeaders"],
    );
  } catch {
    // İzin henüz verilmemişse sessizce geç (§10).
  }
}

/** L08: Sağ tık menüleri (bağlantı / seçili bağlantılar / tüm bağlantılar — 1 MB parçalarla). */
function installContextMenus() {
  const en = isEn();
  api.contextMenus.removeAll(() => {
    api.contextMenus.create({
      id: "akis-link",
      title: tr(en, "Akış ile indir", "Download with Akış"),
      contexts: ["link", "image", "video", "audio"],
    });
    api.contextMenus.create({
      id: "akis-selection",
      title: tr(en, "Seçili bağlantıları Akış ile indir", "Download selected links with Akış"),
      contexts: ["selection"],
    });
    api.contextMenus.create({
      id: "akis-all",
      title: tr(en, "Sayfadaki tüm bağlantıları Akış ile indir", "Download all links on page with Akış"),
      contexts: ["page"],
    });
  });
}

api.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === "akis-link") {
    const u = info.linkUrl || info.srcUrl;
    if (!u) return;
    await sendNative({
      op: "add_download",
      url: u,
      referrer: info.pageUrl || tab?.url || null,
      user_agent: navigator.userAgent || null,
      incognito: Boolean(tab?.incognito),
    });
    return;
  }
  if ((info.menuItemId === "akis-selection" || info.menuItemId === "akis-all") && tab?.id != null) {
    let urls = [];
    if (api.scripting) {
      try {
        const [{ result }] = await api.scripting.executeScript({
          target: { tabId: tab.id },
          func: (onlySelection) => {
            const set = new Set();
            const sel = window.getSelection();
            if (onlySelection && sel && !sel.isCollapsed) {
              const range = sel.getRangeAt(0);
              const frag = range.cloneContents();
              frag.querySelectorAll("a[href]").forEach((a) => set.add(a.href));
              for (const m of sel.toString().matchAll(/https?:\/\/[^\s"'<>]+/gi)) set.add(m[0]);
            } else {
              document.querySelectorAll("a[href]").forEach((a) => {
                if (/^https?:\/\//i.test(a.href)) set.add(a.href);
              });
            }
            return [...set];
          },
          args: [info.menuItemId === "akis-selection"],
        });
        urls = result || [];
      } catch {
        // İzin yoksa metinden ayıkla
      }
    }
    if (urls.length === 0 && info.selectionText) {
      urls = [...info.selectionText.matchAll(/https?:\/\/[^\s"'<>]+/gi)].map((m) => m[0]);
    }
    if (urls.length > 0) {
      const batchId = `b-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
      for (const frame of chunkBatch(urls, batchId)) {
        await sendNative(frame);
      }
    }
  }
});

/** İzin verilen sitelere `content.js` enjekte et (§10: yalnız kullanıcının izin verdiği sitelerde). */
async function ensureContentOnTab(tabId, tabUrl) {
  if (!api.scripting || !tabUrl || !/^https?:\/\//i.test(tabUrl)) return false;
  const origin = new URL(tabUrl).origin + "/*";
  const ok = await new Promise((res) =>
    api.permissions.contains({ permissions: ["scripting"], origins: [origin] }, (v) => res(Boolean(v))),
  );
  if (!ok) return false;
  try {
    await api.scripting.executeScript({ target: { tabId }, files: ["content.js"] });
    return true;
  } catch {
    return false;
  }
}

api.tabs?.onUpdated?.addListener((tabId, changeInfo, tab) => {
  if (changeInfo.status === "complete" && tab?.url) {
    void ensureContentOnTab(tabId, tab.url);
  }
});

api.tabs?.onRemoved?.addListener((tabId) => {
  tabMedia.delete(tabId);
});

/** Popup ve content.js ile mesajlaşma. */
api.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  (async () => {
    switch (msg?.type) {
      case "alt_bypass":
        altBypassUntil = Date.now() + 4000;
        return { ok: true };
      case "status": {
        await syncConfig();
        if (remoteTarget.enabled) {
          const r = await callRemote("/api/downloads");
          return {
            connected: Boolean(r.ok),
            version: remoteTarget.name || "Uzak Akış",
            remote: { enabled: true, url: remoteTarget.url, name: remoteTarget.name },
            error: r.ok ? null : r.error,
            config: cachedConfig,
            browserId: BROWSER_ID,
            logs: recentLogs.slice(0, 15),
          };
        }
        const ping = await sendNative({ op: "ping", browser: BROWSER_ID, ext_version: "0.8.0" });
        return {
          connected: Boolean(ping.ok),
          version: ping.data?.version || null,
          remote: { enabled: false, url: remoteTarget.url, name: remoteTarget.name, hasToken: Boolean(remoteTarget.token) },
          error: ping.ok ? null : ping.error || lastStatus.error,
          config: cachedConfig,
          browserId: BROWSER_ID,
          logs: recentLogs.slice(0, 15),
        };
      }
      case "list_recent":
        await loadRemoteTarget();
        if (remoteTarget.enabled) {
          const r = await callRemote("/api/downloads");
          if (!r.ok) return r;
          return { ok: true, data: splitRemoteDownloads(r.data) };
        }
        return await sendNative({ op: "list_recent", limit: 25 });
      case "action":
        await loadRemoteTarget();
        if (remoteTarget.enabled && ["pause", "resume", "remove"].includes(msg.kind) && msg.id != null) {
          return await callRemote(`/api/downloads/${msg.id}/${msg.kind}`, { method: "POST" });
        }
        return await sendNative({ op: "action", kind: msg.kind, id: msg.id });
      case "add_url":
        return await dispatchAddDownload({
          url: msg.url,
          filename: msg.filename || null,
          referrer: msg.referrer || sender?.tab?.url || null,
          user_agent: navigator.userAgent || null,
          incognito: Boolean(sender?.tab?.incognito),
        });
      case "remote_pair": {
        const clean = normalizeRemoteTarget({ url: msg.url, token: "x", enabled: true });
        if (!clean.url) return { ok: false, error: "Geçersiz sunucu adresi" };
        try {
          const resp = await fetch(`${clean.url}/api/pair`, {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({ code: String(msg.code || "").trim(), name: `Tarayıcı (${BROWSER_ID})` }),
          });
          const data = await resp.json().catch(() => ({}));
          if (!resp.ok || !data.token) return { ok: false, error: data.error || `HTTP ${resp.status}` };
          const saved = await saveRemoteTarget({
            enabled: true,
            url: clean.url,
            token: data.token,
            name: data.device_name || clean.url,
          });
          return { ok: true, remote: { enabled: saved.enabled, url: saved.url, name: saved.name } };
        } catch (e) {
          return { ok: false, error: String(e) };
        }
      }
      case "remote_toggle": {
        await loadRemoteTarget();
        const saved = await saveRemoteTarget({ ...remoteTarget, enabled: Boolean(msg.enabled) });
        return { ok: true, remote: { enabled: saved.enabled, url: saved.url, name: saved.name } };
      }
      case "remote_forget": {
        await loadRemoteTarget();
        if (remoteTarget.enabled) {
          await callRemote("/api/forget-self", { method: "POST" }).catch(() => {});
        }
        await saveRemoteTarget(null);
        return { ok: true };
      }
      case "add_batch": {
        const batchId = `p-${Date.now()}`;
        let last = { ok: false };
        for (const frame of chunkBatch(msg.items || [], batchId)) {
          last = await sendNative(frame);
        }
        return last;
      }
      case "exclude_site": {
        const r = await sendNative({ op: "exclude_site", host: msg.host, add: Boolean(msg.add) });
        if (r.ok && r.data?.config) cachedConfig = { ...DEFAULT_CONFIG, ...r.data.config };
        return r;
      }
      case "set_paused": {
        const r = await sendNative({ op: "set_browser_paused", browser: BROWSER_ID, paused: Boolean(msg.paused) });
        if (r.ok && r.data?.config) cachedConfig = { ...DEFAULT_CONFIG, ...r.data.config };
        return r;
      }
      case "update_settings": {
        const r = await sendNative({ op: "update_settings", ...msg.patch });
        if (r.ok && r.data?.config) cachedConfig = { ...DEFAULT_CONFIG, ...r.data.config };
        return r;
      }
      case "get_tab_media": {
        const list = [...(tabMedia.get(msg.tabId)?.values() || [])];
        return { ok: true, items: list };
      }
      case "inject_tab": {
        const injected = await ensureContentOnTab(msg.tabId, msg.url);
        return { ok: injected };
      }
      case "get_config":
        return { ok: true, config: cachedConfig };
      default:
        return { ok: false, error: "unknown message" };
    }
  })().then(sendResponse);
  return true;
});

api.runtime.onInstalled.addListener(() => {
  installContextMenus();
  attachOptionalWebRequest();
  void syncConfig();
});

api.runtime.onStartup?.addListener(() => {
  installContextMenus();
  attachOptionalWebRequest();
  void syncConfig();
});

// 45 saniyede bir Akış ayarlarını tazele (L02: ≤ 1 dk).
setInterval(() => void syncConfig(), 45_000);
attachOptionalWebRequest();
void syncConfig();
