import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import vm from "node:vm";

import {
  DEFAULT_CONFIG,
  VIDEO_HOSTS,
  canStartEarly,
  chunkBatch,
  classifyMedia,
  filterImages,
  handoffVerdict,
  isSegment,
  matchesPattern,
  normalizeRemoteTarget,
  pickLargestSrcset,
  shouldCaptureDownload,
  shouldCaptureInline,
  splitRemoteDownloads,
  stalled,
  timeLeft,
  videoPage,
  videoTarget,
} from "./src/shared.js";

const ROOT = import.meta.dirname;
const read = (...p) => fs.readFileSync(path.join(ROOT, ...p), "utf8");
const RUST = (f) => read("../../apps/desktop/src-tauri/src", f);

test("manifestler en az izni ister (§10) ve bütün siteleri baştan istemez", () => {
  for (const target of ["chromium", "firefox", "safari"]) {
    const m = JSON.parse(read("dist", target, "manifest.json"));
    assert.equal(m.manifest_version, 3);
    // Safari `downloads` ve `webRequest` tanımaz; dosya bağlantıları tıklanınca yakalanır.
    const safari = target === "safari";
    assert.deepEqual(
      [...m.permissions].sort(),
      ["activeTab", "contextMenus", ...(safari ? [] : ["downloads"]), "nativeMessaging", "scripting", "storage"],
      target,
    );
    assert.equal(m.host_permissions, undefined);
    assert.equal(m.content_scripts, undefined);
    assert.ok(m.optional_permissions.includes("cookies"));
    assert.equal(m.optional_permissions.includes("webRequest"), !safari);
    assert.ok(m.optional_host_permissions.includes("https://*/*"));
    for (const f of [...Object.values(m.icons), m.action.default_popup]) assert.ok(fs.existsSync(path.join(ROOT, "dist", target, f)), f);
  }
  const ff = JSON.parse(read("manifests/firefox.json"));
  assert.equal(ff.browser_specific_settings.gecko.id, "akis@local.akis.downloads");
  assert.ok(ff.optional_permissions.includes("proxy"));
});

test("sabit anahtarın verdiği kimlik Akış'ın tanıdığı kimliktir", () => {
  const { key } = JSON.parse(read("manifests/chromium.json"));
  const hash = crypto.createHash("sha256").update(Buffer.from(key, "base64")).digest().subarray(0, 16);
  const id = [...hash].map((b) => String.fromCharCode(97 + (b >> 4), 97 + (b & 15))).join("");
  assert.ok(RUST("extension.rs").includes(`CHROMIUM_ID: &str = "${id}"`), id);
});

test("uygulama src klasöründeki her dosyayı taşır", () => {
  const rs = RUST("extension.rs");
  for (const f of fs.readdirSync(path.join(ROOT, "src"))) assert.ok(rs.includes(`src/${f}`), f);
});

test("varsayılan dosya türleri ve video siteleri Rust tarafıyla aynı", () => {
  const list = (src, from) => [...src.slice(src.indexOf(from)).split("]")[0].matchAll(/"([a-z0-9.]+)"/g)].map((m) => m[1]);
  assert.deepEqual([...DEFAULT_CONFIG.extensions].sort(), list(RUST("browsers.rs"), "extensions: [").sort());
  const core = list(read("../../crates/akis-core/src/manager/video.rs"), "let video_hosts = [").filter((h) => h !== "music.youtube.com");
  assert.deepEqual([...VIDEO_HOSTS].sort(), core.sort());
});

test("L02 yakalama koşulları: tür, boyut, duraklatma, alt alan adı, yönlendirme", () => {
  const config = { ...DEFAULT_CONFIG, min_size_kb: 100, excluded_sites: ["banka.example", "*.internal.corp"], paused_browsers: ["opera"] };
  const take = (o) => shouldCaptureDownload({ config, browserId: "chrome", url: "https://cdn.site.org/app.zip", fileSize: 500_000, ...o }).capture;
  assert.equal(take({}), true);
  assert.equal(take({ altBypass: true }), false);
  assert.equal(take({ browserId: "opera" }), false);
  assert.equal(take({ fileSize: 40_000 }), false);
  assert.equal(take({ url: "https://short.link/dl", redirectChain: ["https://sub.banka.example/token"], finalUrl: "https://files.cdn.net/doc.zip" }), false);
  // Adında uzantı olmayan bağlantı, tarayıcının bildirdiği addan tanınır.
  assert.equal(take({ url: "https://site.org/download?id=5", filename: "rapor.docx" }), true);
  assert.equal(take({ url: "https://site.org/download?id=5" }), false);
  assert.equal(matchesPattern("*.internal.corp", "https://files.internal.corp/a.iso"), true);
});

test("devir tek ayar ve hedef kullanır, bağlantı sayısını motora bırakır", async (t) => {
  // Küçük dosya önce tarayıcıda iner (ayrı test); burada doğrudan devir denenir.
  const BIG = 80_000_000;
  const calls = [], removed = [], reads = [], cookies = [];
  let determine, message, allow = true, stores = 0, known = false, adopted = "done";
  let steps = [], erased = [], saved = {}, small = false;
  const event = { addListener() {} };
  const old = globalThis.chrome;
  t.after(() => { if (old) globalThis.chrome = old; else delete globalThis.chrome; });
  globalThis.chrome = {
    runtime: {
      getManifest: () => ({ version: "test" }), getURL: () => "chrome-extension://test/",
      onInstalled: event, onMessage: { addListener(fn) { message = fn; } },
      sendNativeMessage(_name, msg, reply) {
        if (msg.op === "get_config") return reply({ ok: false });
        if (msg.op === "known") return reply({ ok: true, data: { known } });
        calls.push(msg);
        if (small) return reply({ ok: true, data: msg.op === "add_download" ? { id: 9 } : { status: msg.adopt ? "running" : adopted, downloaded: 8000, size: 8000 } });
        if (msg.op === "add_download") return reply({ ok: true, data: { id: 7 } });
        reply({ ok: true, data: { status: allow ? "done" : "failed", downloaded: BIG, size: BIG } });
      },
    },
    storage: {
      local: { get: async (k) => { reads.push(k); return { akisConfigAt: Date.now(), ...saved }; }, set: async (v) => Object.assign(saved, v) },
      session: { get: async () => ({}), set: async () => {} },
    },
    action: { setBadgeBackgroundColor() {}, setBadgeText() {} },
    permissions: { contains: async () => true },
    cookies: {
      getAllCookieStores: async () => { stores++; return [{ id: "0" }]; },
      getAll: async (q) => { cookies.push(q); return [{ name: "id", value: q.partitionKey ? "two" : "one" }]; },
    },
    downloads: {
      onDeterminingFilename: { addListener(fn) { determine = fn; } },
      cancel: async (id) => removed.push(id), removeFile: async () => {}, erase: async (q) => erased.push(q.id),
      search: async () => { const s = steps.length > 1 ? steps.shift() : steps[0]; return s ? [{ id: 50, filename: "/in/test.zip", danger: "safe", ...s }] : []; },
    },
  };
  await import("./src/background.js");
  const capture = (incognito) => new Promise((resolve) => determine({
    id: 42, url: "https://example.org/test.zip", filename: "test.zip", totalBytes: BIG, incognito,
  }, resolve));
  await capture(false);
  assert.deepEqual(reads, [["akisConfig", "akisConfigAt"], "akisRemote"]);
  assert.equal(stores, 0);
  assert.equal(cookies.length, 2);
  assert.equal(calls[0].cookies, "id=two");
  assert.equal(calls[0].trial_size, BIG);
  assert.ok(!Object.hasOwn(calls[0], "connections"));
  assert.deepEqual(calls.map((c) => c.op), ["add_download", "download_state"]);
  assert.deepEqual(removed, [42]);
  // Gizli depo bulunamazsa normal çerezler gönderilmez. İndirme
  // başarısız olursa tarayıcının dosyası korunur.
  allow = false;
  await capture(true);
  assert.equal(stores, 1);
  assert.equal(cookies.length, 2);
  assert.equal(calls[2].cookies, null);
  assert.deepEqual(removed, [42]);
  assert.equal(calls.at(-1).kind, "discard");

  // Tıklanınca başlayan: tarayıcı onaylayınca aynı kayıt sürer, ikinci kez eklenmez.
  allow = true;
  calls.length = 0;
  const say = (msg, sender = { tab: { id: 1 } }) => new Promise((resolve) => message(msg, sender, resolve));
  const click = { type: "early", url: "https://example.org/test.zip", filename: "test.zip", referrer: null };
  assert.deepEqual(await say(click), { ok: true });
  assert.equal(calls[0].hold, true);
  await capture(false);
  assert.deepEqual(calls.map((c) => c.op), ["add_download", "settle", "download_state"]);
  assert.deepEqual([calls[1].approve, calls[1].filename, calls[1].trial_size], [true, "test.zip", BIG]);
  assert.deepEqual(removed, [42, 42]);
  // Tarayıcı dosyayı tehlikeli bulursa Akış'taki de silinir, tarayıcının uyarısı kalır.
  calls.length = 0;
  await say(click);
  await new Promise((resolve) => determine({ id: 43, url: click.url, filename: "test.zip", totalBytes: BIG, danger: "url" }, resolve));
  assert.deepEqual(calls.map((c) => [c.op, c.approve]), [["add_download", undefined], ["settle", false]]);
  assert.deepEqual(removed, [42, 42]);
  // Gizli sekmede ve sekmede açılabilen türde başlamaz.
  calls.length = 0;
  assert.equal((await say(click, { tab: { id: 1, incognito: true } })).ok, false);
  assert.equal((await say({ ...click, url: "https://example.org/a.pdf", filename: "a.pdf" })).ok, false);
  assert.deepEqual(calls, []);

  // Küçük dosya: tarayıcı beklemeden kaydeder, bitince Akış'ın listesine alınır; dosyası silinmez.
  small = true;
  const run = async (list, until) => {
    calls.length = removed.length = erased.length = 0;
    steps = list;
    await new Promise((resolve) => determine({ id: 50, url: click.url, filename: "test.zip", totalBytes: 8000, bytesReceived: 0 }, resolve));
    const early = calls.length;
    for (let i = 0; i < 1000 && !until(); i++) await new Promise((r) => setTimeout(r, 10));
    assert.ok(until());
    return early;
  };
  const going = { state: "in_progress", bytesReceived: 4000 }, complete = { state: "complete", bytesReceived: 8000 };
  assert.equal(await run([going, complete], () => erased.length), 0);
  assert.deepEqual(calls.map((c) => c.op), ["add_download", "download_state"]);
  assert.deepEqual(calls[0].adopt, { path: "/in/test.zip", size: 8000 });
  assert.deepEqual([removed, erased], [[], [50]]);
  // Sıkıştırılmış gelen dosyada diskteki boy geçerlidir.
  await run([{ ...going, bytesReceived: 9000 }, { ...complete, bytesReceived: 9500, fileSize: 9500 }], () => erased.length);
  assert.deepEqual([calls[0].adopt.size, calls[0].trial_size, saved.akisAsks], [9500, 9500, undefined]);
  // Alınamazsa kayıt atılır, dosya tarayıcıda kalır.
  adopted = "failed";
  await run([complete], () => calls.some((c) => c.kind === "discard"));
  assert.deepEqual([removed, erased], [[], []]);
  // Bağlantı koptuysa, tarayıcı takıldıysa ya da adres listede varsa Akış olağan yoldan alır.
  adopted = "done";
  for (const [list, listed] of [[[{ state: "interrupted", error: "NETWORK_FAILED" }], false], [[{ ...going, bytesReceived: 100 }], false], [[going], true]]) {
    known = listed;
    await run(list, () => erased.length);
    assert.deepEqual([calls[0].op, calls[0].adopt, removed], ["add_download", undefined, [50]]);
  }
  known = false;
  // Kullanıcı iptal ettiyse iş biter.
  await run([{ state: "interrupted", error: "USER_CANCELED" }], () => true);
  await new Promise((r) => setTimeout(r, 60));
  assert.deepEqual([calls, removed], [[], []]);
  // Tarayıcı kayıt yerini soruyor: dosyaya dokunulmaz, sonrakiler yeniden Akış'a gider.
  await run([{ ...going, bytesReceived: 8000 }], () => saved.akisAsks);
  assert.deepEqual([calls, removed], [[], []]);
  await run([going], () => erased.length);
  assert.deepEqual([calls[0].op, calls[0].adopt, removed], ["add_download", undefined, [50]]);
});

test("takılan tarayıcı indirmesi son bir saniyeye bakılarak anlaşılır", () => {
  assert.equal(timeLeft([[0, 0], [500, 500], [1500, 1500]], 2000), 500);
  assert.equal(timeLeft([[0, 0], [500, 2000]], 2000), 0);
  // İlk iki saniyede yalnız açıkça takılan bırakılır; hızlanan indirme beklenir, duran beklenmez.
  assert.equal(stalled([[0, 0], [600, 10]], 1e6), false);
  assert.equal(stalled([[0, 0], [1100, 1.5e5]], 1e6), false);
  assert.equal(stalled([[0, 0], [1100, 1e4]], 1e6), true);
  assert.equal(stalled([[0, 0], [1000, 1e5], [2100, 9e5]], 1e6), false);
  assert.equal(stalled([[0, 0], [600, 5e5], [2200, 5e5]], 1e6), true);
});

test("tıklanınca yalnız indirme olduğu belli bağlantı başlatılır", () => {
  assert.equal(canStartEarly({ url: "https://a.org/x.zip", filename: "x.zip" }), true);
  assert.equal(canStartEarly({ url: "https://a.org/x.pdf", filename: "x.pdf" }), false);
  assert.equal(canStartEarly({ url: "https://a.org/x.pdf", filename: "x.pdf", download: true }), true);
  assert.equal(canStartEarly({ url: "ftp://a.org/x.zip", filename: "x.zip" }), false);
});

test("tarayıcı kendi kopyasını ancak Akış gerçekten indirirken bırakır", () => {
  assert.equal(handoffVerdict({ status: "running", downloaded: 0, size: null }), "wait");
  assert.equal(handoffVerdict({ status: "running", downloaded: 10, size: 100 }, 100), "ok");
  // Tek kullanımlık adres: baş geldi ama ikinci istek henüz kabul edilmedi.
  const head = { status: "running", downloaded: 10, size: 100 };
  assert.equal(handoffVerdict({ ...head, confirmed: false }, 100), "wait");
  assert.equal(handoffVerdict({ ...head, confirmed: true }, 100), "ok");
  assert.equal(handoffVerdict({ status: "done", downloaded: 100, size: 100, confirmed: false }, 100), "ok");
  assert.equal(handoffVerdict({ status: "paused", downloaded: 10, size: 100, error: "süresi dolmuş" }, 100), "bad");
  assert.equal(handoffVerdict({ status: "paused", downloaded: 10, size: 100, error: null }, 100), "wait");
  // Boy bilinmiyorken ilk baytlar bir şey kanıtlamaz.
  assert.equal(handoffVerdict({ status: "running", downloaded: 10, size: null }), "wait");
  assert.equal(handoffVerdict({ status: "running", downloaded: 300_000, size: null }), "ok");
  assert.equal(handoffVerdict({ status: "failed", downloaded: 0, size: null }, 100), "bad");
  // Oturum sayfası dosyanın yerine geldi: boy tutmuyor.
  assert.equal(handoffVerdict({ status: "done", downloaded: 7, size: 7 }, 100), "bad");
  assert.equal(handoffVerdict({ status: "done", downloaded: 7, size: 7 }, -1), "ok");
  // Boy bilinmiyor ama dosya yerine web sayfası inmiş.
  assert.equal(handoffVerdict({ status: "done", downloaded: 7, size: 7, page: true }, -1), "bad");
  assert.equal(handoffVerdict(null), "bad");
});

test("tarayıcının tehlikeli bulduğu dosya tarayıcıda kalır", () => {
  const ask = (danger) => shouldCaptureDownload({ config: DEFAULT_CONFIG, url: "https://a.org/x.zip", filename: "x.zip", danger });
  assert.equal(ask("content").capture, false);
  assert.equal(ask("safe").capture, true);
  assert.equal(ask(undefined).capture, true);
});

test("L04 PDF/ses/video yakalama; Drive yazdırma ve gömülü görüntüleyici hariç", () => {
  const config = { ...DEFAULT_CONFIG, capture_inline: true };
  const pdf = (url) => shouldCaptureInline({ config, url, contentType: "application/pdf" });
  assert.equal(pdf("https://example.org/book.pdf"), true);
  assert.equal(pdf("https://drive.google.com/file/d/123/preview"), false);
  assert.equal(pdf("https://site.org/pdfjs/viewer.html"), false);
});

test("L06 medya tanıma: uzantısız akışlar, parçalar elenir", () => {
  assert.equal(classifyMedia({ url: "https://s.example/master", headBytes: "#EXTM3U\n#EXT-X-VERSION:3", title: "Belgesel" }).name, "Belgesel.mp4");
  assert.equal(classifyMedia({ url: "https://s.example/live", mime: "application/dash+xml" }).kind, "dash");
  assert.equal(isSegment("https://s.example/seg-14.ts"), true);
  assert.equal(isSegment("https://rr3.googlevideo.com/videoplayback?x=1", "video/mp4"), true);
  assert.equal(isSegment("https://s.example/film.mp4", "video/mp4"), false);
});

test("L09 video nereden indirilir", () => {
  const yt = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
  // YouTube oynatıcıya `blob:` verir: sayfa adresi gider.
  assert.deepEqual(videoTarget({ pageUrl: yt, src: "blob:https://www.youtube.com/1" }), { kind: "video", url: yt });
  assert.equal(videoTarget({ pageUrl: "https://www.youtube.com/", src: "blob:x" }), null);
  assert.deepEqual(videoPage("https://x.com/home"), { site: true, single: false });
  assert.equal(videoPage("https://x.com/a/status/123").single, true);
  const page = "https://haber.example/yazi";
  assert.equal(videoTarget({ pageUrl: page, src: "https://cdn.example/a.mp4" }).kind, "file");
  const s = videoTarget({ pageUrl: page, src: "blob:x", streams: [{ kind: "hls", url: "https://cdn.example/m.m3u8" }] });
  assert.deepEqual(s, { kind: "video", url: "https://cdn.example/m.m3u8", referrer: page });
  assert.deepEqual(videoTarget({ pageUrl: page, src: "blob:x" }), { kind: "video", url: page });
});

test("L07 resimler: en büyük aday ve boy süzgeci", () => {
  assert.equal(pickLargestSrcset("img-400.jpg 400w, img-1600.jpg 1600w", "https://p.example/p/"), "https://p.example/p/img-1600.jpg");
  const kept = filterImages([{ url: "https://a/tiny.png", width: 32, height: 32 }, { url: "https://a/big.webp", width: 1200, height: 800 }], { minWidth: 200 });
  assert.deepEqual(kept.map((x) => x.url), ["https://a/big.webp"]);
});

test("L08 toplu gönderme tarayıcıda çalışır: Node'a özgü hiçbir şey kullanılmaz", () => {
  // Tarayıcıda `Buffer`/`process` yoktur; modül yalnızca web genelleriyle yürütülür.
  const code = read("src/shared.js").replaceAll("export ", "") + "\nchunkBatch";
  const chunk = vm.runInNewContext(code, { TextEncoder, URL });
  const urls = Array.from({ length: 120 }, (_, i) => `https://f.example/${"ş".repeat(40)}/${i}.bin`);
  for (const run of [chunk, chunkBatch]) {
    const parts = run(urls, "b1", 4096);
    assert.ok(parts.length > 2);
    parts.forEach((c, i) => {
      assert.deepEqual([c.op, c.batch_id, c.chunk_index, c.chunk_total], ["add_batch", "b1", i, parts.length]);
      assert.ok(Buffer.byteLength(JSON.stringify(c)) <= 4500);
    });
    assert.equal(parts.reduce((n, c) => n + c.items.length, 0), 120);
  }
});

test("N04 uzak sunucu adresi ve liste", () => {
  const ok = normalizeRemoteTarget({ enabled: true, url: "http://192.168.1.20:8463/", token: "abc123", name: "NAS" });
  assert.deepEqual([ok.enabled, ok.url], [true, "http://192.168.1.20:8463"]);
  assert.equal(normalizeRemoteTarget({ enabled: true, url: "javascript:alert(1)", token: "abc" }).enabled, false);
  const split = splitRemoteDownloads({ items: [{ id: 1, url: "https://a/i", status: "running" }, { id: 2, url: "https://a/d", status: "done" }] });
  assert.deepEqual([split.active.length, split.recent.length], [1, 1]);
});
