// commonshell.com: an Analite event when someone clicks a Mac, Windows or Linux download link.
// Event `download_click` with props {platform: "mac" | "windows" | "linux", place: "hero" | "install" | "final"}.
// Linux has no binary download: its download links are the Linux install guide (build from source).
// It goes through tracker.js's own window.analite.trackEvent, the same /collect request as
// page views, so analite-uid.js adds the anonymous uid to it in the same way (none under Global
// Privacy Control or Do Not Track; the click is then counted without one, like page views).
// No cookies, nothing about the visitor. Load it after analite-uid.js. Tests: analite-downloads.test.mjs.
(function () {
  var DL = "https://dl.commonshell.com/";
  var LINUX = "https://github.com/ashishc/commonshell/blob/main/docs/reference.md#install-linux";
  var PLACES = { main: "hero", install: "install", download: "final" };

  // {platform, place} for a download link, or undefined for any other element.
  function downloadOf(el) {
    var a = el && el.closest ? el.closest("a[href]") : null;
    if (!a) return undefined;
    var platform = a.href === LINUX ? "linux" : undefined;
    if (!platform && a.href.indexOf(DL) === 0) {
      var m = /^\/(mac|windows)\//.exec(a.href.slice(DL.length - 1));
      platform = m && m[1];
    }
    if (!platform) return undefined;
    var box = a.closest("section[id], main[id]");
    return { platform: platform, place: (box && PLACES[box.id]) || "other" };
  }

  function onClick(e) {
    if (e.type === "auxclick" && e.button !== 1) return; // only a middle click opens the link
    var d = downloadOf(e.target);
    var a = window.analite;
    if (!d || !a || typeof a.trackEvent !== "function") return;
    try {
      a.trackEvent("download_click", { props: d });
    } catch (err) {
      // tracker not initialised yet: the download still goes ahead
    }
  }

  document.addEventListener("click", onClick);
  document.addEventListener("auxclick", onClick);
})();
