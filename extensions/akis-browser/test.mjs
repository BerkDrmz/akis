import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

import {
  DEFAULT_CONFIG,
  chunkBatch,
  classifyMedia,
  filterImages,
  matchesPattern,
  normalizeRemoteTarget,
  pickLargestSrcset,
  shouldCaptureDownload,
  shouldCaptureInline,
  splitRemoteDownloads,
} from "./src/shared.js";

const ROOT = import.meta.dirname;

test("manifests enforce §10 least-privilege permissions across Chromium, Firefox, Safari", () => {
  const expectedRequired = ["contextMenus", "downloads", "nativeMessaging", "storage"];
  for (const target of ["chromium", "firefox", "safari"]) {
    const manifestPath = path.join(ROOT, "dist", target, "manifest.json");
    const m = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
    assert.equal(m.manifest_version, 3, `${target} must be MV3`);
    assert.deepEqual([...m.permissions].sort(), expectedRequired, `${target} required permissions must stay minimal`);
    assert.equal(m.host_permissions, undefined, `${target} must NOT request static host_permissions`);
    assert.equal(m.content_scripts, undefined, `${target} must NOT inject static content_scripts`);
    assert.ok(m.optional_permissions.includes("cookies"));
    assert.ok(m.optional_host_permissions.includes("https://*/*"));
  }
  const ff = JSON.parse(fs.readFileSync(path.join(ROOT, "dist", "firefox", "manifest.json"), "utf8"));
  assert.equal(ff.browser_specific_settings.gecko.id, "akis@local.akis.downloads");
  assert.ok(ff.optional_permissions.includes("proxy"));
});

test("L02 capture conditions check extensions, size, paused browser, subdomains, and redirect chains", () => {
  const cfg = {
    ...DEFAULT_CONFIG,
    min_size_kb: 100,
    excluded_sites: ["banka.example", "*.internal.corp"],
    paused_browsers: ["opera"],
  };

  // Normal archive passes
  assert.equal(
    shouldCaptureDownload({ config: cfg, browserId: "chrome", url: "https://cdn.site.org/app.zip", fileSize: 500_000 }).capture,
    true,
  );
  // Alt+click bypass (L10)
  assert.equal(
    shouldCaptureDownload({ config: cfg, browserId: "chrome", url: "https://cdn.site.org/app.zip", fileSize: 500_000, altBypass: true }).capture,
    false,
  );
  // Paused browser
  assert.equal(
    shouldCaptureDownload({ config: cfg, browserId: "opera", url: "https://cdn.site.org/app.zip", fileSize: 500_000 }).capture,
    false,
  );
  // Below min size
  assert.equal(
    shouldCaptureDownload({ config: cfg, browserId: "chrome", url: "https://cdn.site.org/small.zip", fileSize: 40_000 }).capture,
    false,
  );
  // Excluded subdomain via redirect chain
  assert.equal(
    shouldCaptureDownload({
      config: cfg,
      browserId: "chrome",
      url: "https://short.link/dl",
      redirectChain: ["https://sub.banka.example/token"],
      finalUrl: "https://files.cdn.net/doc.zip",
      fileSize: 500_000,
    }).capture,
    false,
  );
  // Wildcard host exclusion
  assert.equal(matchesPattern("*.internal.corp", "https://files.internal.corp/a.iso"), true);
});

test("L04 inline capture handles PDF/audio/video and skips Google Drive print & built-in PDF viewers", () => {
  const cfg = { ...DEFAULT_CONFIG, capture_inline: true };
  assert.equal(shouldCaptureInline({ config: cfg, url: "https://example.org/book.pdf", contentType: "application/pdf" }), true);
  assert.equal(shouldCaptureInline({ config: cfg, url: "https://drive.google.com/file/d/123/preview", contentType: "application/pdf" }), false);
  assert.equal(shouldCaptureInline({ config: cfg, url: "https://docs.google.com/document/d/123/export?format=pdf", contentType: "application/pdf" }), false);
  assert.equal(shouldCaptureInline({ config: cfg, url: "https://site.org/pdfjs/viewer.html", contentType: "application/pdf" }), false);
});

test("L06 media classifier detects extensionless HLS/DASH by header bytes, DRM, and page title fallback", () => {
  const hls = classifyMedia({ url: "https://stream.example/master", headBytes: "#EXTM3U\n#EXT-X-VERSION:3", title: "Belgesel 1080p" });
  assert.equal(hls.kind, "hls");
  assert.equal(hls.name, "Belgesel 1080p.mp4");
  const dash = classifyMedia({ url: "https://stream.example/live", headBytes: "<MPD xmlns='urn:mpeg:dash:schema:mpd:2011'>", drm: true });
  assert.equal(dash.kind, "dash");
  assert.equal(dash.drm, true);
});

test("L07 image extractor picks largest srcset candidate and filters by dimension/type", () => {
  const best = pickLargestSrcset("img-400.jpg 400w, img-1600.jpg 1600w, img-800.jpg 800w", "https://photos.example/p/");
  assert.equal(best, "https://photos.example/p/img-1600.jpg");
  const kept = filterImages(
    [
      { url: "https://a/tiny.png", width: 32, height: 32 },
      { url: "https://a/big.webp", width: 1200, height: 800 },
      { url: "https://a/big.jpg", width: 1200, height: 800 },
    ],
    { minWidth: 200, types: ["webp"] },
  );
  assert.deepEqual(kept.map((x) => x.url), ["https://a/big.webp"]);
});

test("L08 chunkBatch splits large link lists into <= 1 MB native messaging chunks", () => {
  const urls = Array.from({ length: 120 }, (_, i) => `https://files.example.org/pack/${"x".repeat(80)}/${i}.bin`);
  const chunks = chunkBatch(urls, "batch-1", 4096);
  assert.ok(chunks.length > 2);
  let total = 0;
  chunks.forEach((c, idx) => {
    assert.equal(c.op, "add_batch");
    assert.equal(c.batch_id, "batch-1");
    assert.equal(c.chunk_index, idx);
    assert.equal(c.chunk_total, chunks.length);
    assert.ok(Buffer.byteLength(JSON.stringify(c)) <= 4500);
    total += c.items.length;
  });
  assert.equal(total, 120);
});

test("N04 remote server target normalization and download list splitting", () => {
  const ok = normalizeRemoteTarget({ enabled: true, url: "http://192.168.1.20:8463/", token: "abc123", name: "NAS" });
  assert.equal(ok.enabled, true);
  assert.equal(ok.url, "http://192.168.1.20:8463");
  const badScheme = normalizeRemoteTarget({ enabled: true, url: "javascript:alert(1)", token: "abc" });
  assert.equal(badScheme.enabled, false);
  const split = splitRemoteDownloads({
    items: [
      { id: 1, name: "iso.bin", url: "https://a/iso.bin", status: "running", downloaded: 50, size: 100 },
      { id: 2, name: "doc.pdf", url: "https://a/doc.pdf", status: "done", downloaded: 20, size: 20 },
    ],
  });
  assert.equal(split.active.length, 1);
  assert.equal(split.recent.length, 1);
});
