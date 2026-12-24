import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { copyExtension } from "../build.mjs";

/**
 * Akış.app'in içine giren Safari uzantısı: `target/safari/AkisSafari.appex`. `tauri build` paketlemeden
 * önce çalıştırır (`beforeBundleCommand`); Akış imzalanmadan önce kendi yetkileriyle imzalanmış olmalı.
 */
if (process.platform !== "darwin") process.exit(0);

const HERE = import.meta.dirname;
const OUT = path.join(HERE, "../../../target/safari/AkisSafari.appex");
const run = (cmd, args) => execFileSync(cmd, args, { stdio: ["ignore", "inherit", "inherit"] });
const { version } = JSON.parse(fs.readFileSync(path.join(HERE, "../manifests/safari.json"), "utf8"));

fs.rmSync(OUT, { recursive: true, force: true });
fs.mkdirSync(path.join(OUT, "Contents/MacOS"), { recursive: true });
fs.writeFileSync(path.join(OUT, "Contents/Info.plist"), fs.readFileSync(path.join(HERE, "Info.plist"), "utf8").replaceAll("__SURUM__", version));
copyExtension("safari", path.join(OUT, "Contents/Resources"));

const env = process.env.TAURI_ENV_ARCH;
const universal = env === "universal" || process.env.TAURI_ENV_TARGET_TRIPLE?.startsWith("universal");
const native = env === "x86_64" || (!env && process.arch === "x64") ? "x86_64" : "arm64";
const bin = path.join(OUT, "Contents/MacOS/AkisSafari");
const parts = (universal ? ["arm64", "x86_64"] : [native]).map((arch) => {
  const out = universal ? path.join(OUT, `../AkisSafari-${arch}`) : bin;
  run("xcrun", [
    "--sdk", "macosx", "swiftc", "-O", "-parse-as-library", "-application-extension", "-module-name", "AkisSafari",
    "-target", `${arch}-apple-macos13.0`, "-Xlinker", "-e", "-Xlinker", "_NSExtensionMain",
    "-o", out, path.join(HERE, "SafariWebExtensionHandler.swift"),
  ]);
  return out;
});
if (universal) {
  run("lipo", ["-create", ...parts, "-output", bin]);
  parts.forEach((p) => fs.rmSync(p));
}
run("codesign", ["--force", "--options", "runtime", "--sign", process.env.APPLE_SIGNING_IDENTITY || "-", "--entitlements", path.join(HERE, "Akis.entitlements"), OUT]);
console.log("target/safari/AkisSafari.appex hazır");
