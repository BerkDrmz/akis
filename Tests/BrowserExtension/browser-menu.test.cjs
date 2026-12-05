"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const extension = path.resolve(__dirname, "../../BrowserExtension");
const worker = fs.readFileSync(path.join(extension, "background.js"), "utf8");
const firefoxWorker = fs.readFileSync(path.join(extension, "Firefox", "background.js"), "utf8");
const expectedHost = "local.akis.browser_bridge";

function startWorker(firefox = false) {
  const listeners = {};
  const menus = new Map();
  const sent = [];
  const baseURL = firefox ? "moz-extension://test/" : "chrome-extension://test/";
  const popupURL = baseURL + "popup.html";
  const event = name => ({ addListener: handler => { listeners[name] = handler; } });
  const runtime = {
    getURL: resource => baseURL + resource,
    onInstalled: event("install"),
    onStartup: event("startup"),
    onMessage: event("message"),
    sendNativeMessage: async (host, payload) => {
      sent.push({ host, payload: JSON.parse(JSON.stringify(payload)) });
      return { ok: true };
    },
  };
  function respond(callback, message) {
    runtime.lastError = message ? { message } : undefined;
    callback();
    runtime.lastError = undefined;
  }
  const chrome = {
    runtime,
    contextMenus: {
      onClicked: event("click"),
      update: (id, options, callback) => {
        if (menus.has(id)) {
          menus.set(id, options);
          respond(callback);
        } else respond(callback, "Cannot find menu item");
      },
      create: ({ id, ...options }, callback) => {
        if (menus.has(id)) respond(callback, "Duplicate ID");
        else {
          menus.set(id, options);
          respond(callback);
        }
      },
    },
    action: { setBadgeText: async () => {}, setTitle: async () => {} },
  };
  const self = { addEventListener: (name, handler) => { listeners[name] = handler; } };
  if (firefox) {
    const update = chrome.contextMenus.update;
    chrome.contextMenus.update = (id, options) => new Promise((resolve, reject) => {
      update(id, options, () => runtime.lastError ? reject(new Error(runtime.lastError.message)) : resolve());
    });
    vm.runInNewContext(firefoxWorker, { browser: chrome, URL, TextEncoder });
  } else {
    vm.runInNewContext(worker, { chrome, self, URL, TextEncoder });
  }
  return { listeners, menus, sent, popupURL };
}

test("installation, startup, activation and the popup can restore a missing link menu", async () => {
  const { listeners, menus, sent, popupURL } = startWorker();
  await listeners.install();
  const installed = menus.get("send-to-akis");
  assert.equal(installed.title, "Akış’a gönder");
  assert.equal(installed.contexts.join(","), "link");
  assert.equal(installed.targetUrlPatterns.join(","), "https://*/*");

  menus.clear();
  await Promise.all([listeners.startup(), listeners.startup()]);
  assert.equal(menus.size, 1);

  menus.clear();
  let activation;
  listeners.activate({ waitUntil: promise => { activation = promise; } });
  assert.equal(await activation, true);
  assert.equal(menus.size, 1);

  menus.clear();
  assert.equal(listeners.message("check-link-menu", { url: "https://test.invalid" }, () => {}), false);
  assert.equal(menus.size, 0);
  assert.equal(await new Promise(resolve => {
    assert.equal(listeners.message("check-link-menu", { url: popupURL }, resolve), true);
  }), true);
  assert.equal(menus.size, 1);
  assert.deepEqual(sent, []);
});

test("only the clicked HTTPS link is handed to the native review", async () => {
  const { listeners, sent } = startWorker();
  await listeners.click({
    menuItemId: "send-to-akis",
    linkUrl: "https://test.invalid/file?sig=a%2Bb#drop",
    pageUrl: "https://private.invalid/",
    selectionText: "private",
  });
  for (const linkUrl of ["http://test.invalid", "https://user:pass@test.invalid", "file:///test"]) {
    await listeners.click({ menuItemId: "send-to-akis", linkUrl });
  }
  assert.deepEqual(sent, [{ host: expectedHost, payload: { version: 1, url: "https://test.invalid/file?sig=a%2Bb" } }]);
});

test("the manifest grants neither site nor browser data access", () => {
  for (const filename of ["manifest.json", "Firefox/manifest.json"]) {
    const manifest = JSON.parse(fs.readFileSync(path.join(extension, filename), "utf8"));
    assert.deepEqual(manifest.permissions, ["contextMenus", "nativeMessaging"]);
    assert.equal(manifest.incognito, "not_allowed");
    for (const forbidden of ["host_permissions", "optional_host_permissions", "optional_permissions",
      "content_scripts", "externally_connectable"]) {
      assert.equal(Object.hasOwn(manifest, forbidden), false);
    }
  }
});

test("Firefox repairs the menu and hands off just the selected HTTPS link", async () => {
  const { listeners, menus, sent, popupURL } = startWorker(true);
  await listeners.install();
  assert.equal(menus.get("send-to-akis").contexts.join(","), "link");
  menus.clear();
  assert.equal(await listeners.message("check-link-menu", { url: "https://test.invalid" }), undefined);
  assert.equal(menus.size, 0);
  assert.equal(await listeners.message("check-link-menu", { url: popupURL }), true);
  await listeners.click({ menuItemId: "send-to-akis", linkUrl: "http://test.invalid" });
  await listeners.click({ menuItemId: "send-to-akis", linkUrl: "https://test.invalid/a#skip", pageUrl: "https://private.invalid/" });
  assert.deepEqual(sent, [{ host: expectedHost, payload: { version: 1, url: "https://test.invalid/a" } }]);
});
