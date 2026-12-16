"use strict";
/* Runs before the page paints: which system's commands and screens to show. The visitor's own
   pick wins, then the browser's platform. "mac" is macOS and Linux: the same curl install. */
(() => {
  let os = null;
  try { os = localStorage.getItem("pureko-os"); } catch { /* storage off: guess every time */ }
  if (os !== "mac" && os !== "win") {
    const platform = navigator.userAgentData?.platform || navigator.platform || navigator.userAgent || "";
    os = /\bwin/i.test(platform) ? "win" : "mac";
  }
  document.documentElement.dataset.system = os;
})();
