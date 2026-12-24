import fs from "node:fs";
import path from "node:path";

/**
 * Uzantıyı elle denemek için `dist/<hedef>` klasörlerini hazırlar. Uygulama bu klasörlere bakmaz:
 * aynı dosyaları `src-tauri/src/extension.rs` ikiliye gömer, Safari'ninkini `safari/build.mjs`
 * paketler. Dosya listesi oradakiyle aynı kalmalı (`test.mjs` denetler).
 */
const ROOT = import.meta.dirname;
export const FILES = ["shared.js", "background.js", "content.js", "scan.js", "popup.html", "popup.css", "popup.js"];
export const ICONS = ["icon-32.png", "icon-128.png"];

export function copyExtension(target, out) {
  fs.rmSync(out, { recursive: true, force: true });
  fs.mkdirSync(path.join(out, "icons"), { recursive: true });
  fs.copyFileSync(path.join(ROOT, "manifests", `${target}.json`), path.join(out, "manifest.json"));
  for (const f of FILES) fs.copyFileSync(path.join(ROOT, "src", f), path.join(out, f));
  for (const f of ICONS) fs.copyFileSync(path.join(ROOT, "icons", f), path.join(out, "icons", f));
}

if (import.meta.main) {
  for (const target of ["chromium", "firefox", "safari"]) copyExtension(target, path.join(ROOT, "dist", target));
  console.log("dist/chromium, dist/firefox, dist/safari hazır");
}
