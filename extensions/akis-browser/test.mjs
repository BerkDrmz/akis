import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import vm from "node:vm";

import {
  DEFAULT_CONFIG,
  VIDEO_HOSTS,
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
