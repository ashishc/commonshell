// Before first paint, so the app never flashes the wrong theme (pwa.html).
(function () {
  var t = null;
  try { t = localStorage.getItem("cs.theme") || localStorage.getItem("pf.theme"); } catch (e) {} // rename:keep (the name before the rename)
  if (t !== "light" && t !== "dark") t = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  document.documentElement.dataset.theme = t;
})();
