"use strict";

const menuID = "send-to-akis";
const nativeHost = "local.akis.browser_bridge";

const menu = {
  title: "Akış’a gönder",
  contexts: ["link"],
  targetUrlPatterns: ["https://*/*"],
};
let registration;

function ensureLinkMenu() {
  if (!registration) {
    registration = new Promise((resolve, reject) => {
      chrome.contextMenus.update(menuID, menu, () => {
        if (!chrome.runtime.lastError) {
          resolve();
          return;
        }
        chrome.contextMenus.create({ id: menuID, ...menu }, () => {
          const error = chrome.runtime.lastError;
          if (error) reject(new Error(error.message));
          else resolve();
        });
      });
    }).finally(() => { registration = undefined; });
  }
  return registration;
}

function repairLinkMenu() {
  return ensureLinkMenu().then(() => true, () => false);
}

chrome.runtime.onInstalled.addListener(repairLinkMenu);
chrome.runtime.onStartup.addListener(repairLinkMenu);
self.addEventListener("activate", event => event.waitUntil(repairLinkMenu()));

chrome.runtime.onMessage.addListener((message, sender, respond) => {
  if (message !== "check-link-menu" || sender.url !== chrome.runtime.getURL("popup.html")) return false;
  repairLinkMenu().then(respond);
  return true;
});

chrome.contextMenus.onClicked.addListener(async ({ menuItemId, linkUrl }) => {
  if (menuItemId !== menuID || typeof linkUrl !== "string" || new TextEncoder().encode(linkUrl).length > 8192) {
    return;
  }
  try {
    const link = new URL(linkUrl);
    if (link.protocol !== "https:" || link.username || link.password) return;
    link.hash = "";
    const reply = await chrome.runtime.sendNativeMessage(nativeHost, { version: 1, url: link.href });
    if (reply?.ok !== true) throw new Error("Akış could not receive the link");
    await setStatus("");
  } catch {
    await setStatus("!");
  }
});

async function setStatus(text) {
  await chrome.action.setBadgeText({ text });
  await chrome.action.setTitle({
    title: text ? "Akış’a ulaşılamadı · Kurulum için açın" : "Akış’a Gönder",
  });
}
