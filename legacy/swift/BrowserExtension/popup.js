"use strict";

const menuStatus = document.getElementById("menu-status");
chrome.runtime.sendMessage("check-link-menu").then(
  ready => { menuStatus.textContent = ready === true
    ? "Sağ tık menüsü hazır."
    : "Sağ tık menüsü hazırlanamadı. Chrome’un uzantılar sayfasından Akış’ı yeniden yükleyin."; },
  () => { menuStatus.textContent = "Sağ tık menüsü kontrol edilemedi. Chrome’un uzantılar sayfasından Akış’ı yeniden yükleyin."; }
);

chrome.action.getBadgeText({}).then((text) => {
  document.getElementById("status").hidden = text !== "!";
});
