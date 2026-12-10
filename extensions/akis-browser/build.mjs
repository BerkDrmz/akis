import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const ROOT = import.meta.dirname;
const SRC = path.join(ROOT, "src");
const MANIFESTS = path.join(ROOT, "manifests");
const DIST = path.join(ROOT, "dist");

/** Saf Node.js ile hafif PNG ikon üretir (dış araç/bağımlılık yok). */
function makePng(size) {
  const raw = Buffer.alloc(size * (1 + size * 4));
  const cx = size / 2;
  const cy = size / 2;
  const rad = size * 0.44;
  for (let y = 0; y < size; y++) {
    const row = y * (1 + size * 4);
    raw[row] = 0;
    for (let x = 0; x < size; x++) {
      const idx = row + 1 + x * 4;
      const dx = x + 0.5 - cx;
      const dy = y + 0.5 - cy;
      const inside = dx * dx + dy * dy <= rad * rad;
      if (!inside) continue;
      // Akış mavisi zemin + beyaz aşağı ok
      const nx = (x + 0.5) / size;
      const ny = (y + 0.5) / size;
      const stem = Math.abs(nx - 0.5) <= 0.08 && ny >= 0.27 && ny <= 0.64;
      const head = ny >= 0.52 && ny <= 0.75 && Math.abs(nx - 0.5) <= (0.75 - ny) * 1.05;
      const bar = ny >= 0.76 && ny <= 0.82 && Math.abs(nx - 0.5) <= 0.24;
      if (stem || head || bar) {
        raw[idx] = 252;
        raw[idx + 1] = 252;
        raw[idx + 2] = 252;
        raw[idx + 3] = 255;
      } else {
        raw[idx] = 37;
        raw[idx + 1] = 99;
        raw[idx + 2] = 235;
        raw[idx + 3] = 255;
      }
    }
  }
  const crcTable = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    crcTable[n] = c >>> 0;
  }
  const crc32 = (buf) => {
    let c = 0xffffffff;
    for (let i = 0; i < buf.length; i++) c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
  };
  const chunk = (type, data) => {
    const t = Buffer.from(type, "ascii");
    const len = Buffer.alloc(4);
    len.writeUInt32BE(data.length, 0);
    const crcBuf = Buffer.alloc(4);
    crcBuf.writeUInt32BE(crc32(Buffer.concat([t, data])), 0);
    return Buffer.concat([len, t, data, crcBuf]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(size, 0);
  ihdr.writeUInt32BE(size, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  const idat = zlib.deflateSync(raw);
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk("IHDR", ihdr),
    chunk("IDAT", idat),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const files = ["shared.js", "background.js", "content.js", "popup.html", "popup.css", "popup.js"];
const icons = [16, 32, 48, 128].map((s) => [s, makePng(s)]);

for (const target of ["chromium", "firefox", "safari"]) {
  const out = path.join(DIST, target);
  fs.mkdirSync(path.join(out, "icons"), { recursive: true });
  fs.copyFileSync(path.join(MANIFESTS, `${target}.json`), path.join(out, "manifest.json"));
  for (const f of files) {
    fs.copyFileSync(path.join(SRC, f), path.join(out, f));
  }
  for (const [size, png] of icons) {
    fs.writeFileSync(path.join(out, "icons", `icon-${size}.png`), png);
  }
}

console.log("Built extensions: dist/chromium, dist/firefox, dist/safari");
