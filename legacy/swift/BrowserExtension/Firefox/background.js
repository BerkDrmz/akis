"use strict";

const menuID = "send-to-akis";
const nativeHost = "local.akis.browser_bridge";
const menu = {
  title: "Akış’a gönder",
  contexts: ["link"],
  targetUrlPatterns: ["https://*/*"]
};
let registration;

function repairLinkMenu() {
  registration ??= browser.contextMenus.update(menuID, menu)
    .catch(() => new Promise((resolve, reject) => {
      browser.contextMenus.create({ id: menuID, ...menu }, () => {
        const error = browser.runtime.lastError;
        if (error) reject(new Error(error.message));
        else resolve();
      });
    }))
    .then(() => true, () => false)
    .finally(() => { registration = undefined; });
  return registration;
}

browser.runtime.onInstalled.addListener(repairLinkMenu);
browser.runtime.onStartup.addListener(repairLinkMenu);
browser.runtime.onMessage.addListener((message, sender) => {
  if (message === "check-link-menu" && sender.url === browser.runtime.getURL("popup.html")) {
    return repairLinkMenu();
  }
});

browser.contextMenus.onClicked.addListener(async ({ menuItemId, linkUrl }) => {
  if (menuItemId !== menuID || typeof linkUrl !== "string" || new TextEncoder().encode(linkUrl).length > 8192) return;
  let failed = false;
  try {
    const link = new URL(linkUrl);
    if (link.protocol !== "https:" || link.username || link.password) return;
    link.hash = "";
    const reply = await browser.runtime.sendNativeMessage(nativeHost, { version: 1, url: link.href });
    failed = reply?.ok !== true;
  } catch {
    failed = true;
  }
  await browser.action.setBadgeText({ text: failed ? "!" : "" });
});
