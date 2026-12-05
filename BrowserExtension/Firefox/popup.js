"use strict";

const menuStatus = document.getElementById("menu-status");
browser.runtime.sendMessage("check-link-menu").then(
  ready => { menuStatus.textContent = ready === true
    ? "Sağ tık menüsü hazır."
    : "Sağ tık menüsü hazırlanamadı. Firefox’ta uzantıyı tekrar yükleyin."; },
  () => { menuStatus.textContent = "Sağ tık menüsü kontrol edilemedi."; }
);

browser.action.getBadgeText({}).then((text) => {
  document.getElementById("status").hidden = text !== "!";
});
