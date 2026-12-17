// commonshell.com: an Analite event when a visitor clicks a download link, so Analite
// shows how many people start a Mac, Windows or Linux download.
// Every download link carries data-download="mac" | "windows" | "linux"; a click (or a
// middle-click, which opens it in a new tab) sends tracker.js's own custom event:
//   window.analite.trackEvent("download_click", { props: { platform } })
// which is the /collect request with e=download_click&ep={"platform":"mac"}. analite-uid.js
// adds the same anonymous uid it adds to page views. Nothing is sent when the browser
// sends Global Privacy Control or Do Not Track, and no cookies are set. The click itself is
// never delayed or stopped. Load it after tracker.js. Tests: download-events.test.mjs.
(function () {
  var EVENT = "download_click";
  var PLATFORMS = { mac: 1, windows: 1, linux: 1 };

  function optedOut() {
    var n = window.navigator || {};
    return n.globalPrivacyControl === true || n.doNotTrack === "1" || n.doNotTrack === "yes" || window.doNotTrack === "1";
  }

  function onClick(e) {
    if (e.type === "auxclick" && e.button !== 1) return;
    var t = e.target;
    var a = t && t.closest ? t.closest("a[data-download]") : null;
    if (!a) return;
    var platform = a.getAttribute("data-download");
    if (!PLATFORMS.hasOwnProperty(platform) || optedOut()) return;
    var analite = window.analite;
    if (!analite || typeof analite.trackEvent !== "function") return;
    try {
      analite.trackEvent(EVENT, { props: { platform: platform } });
    } catch (err) {
      // Analytics must never break the download.
    }
  }

  document.addEventListener("click", onClick, true);
  document.addEventListener("auxclick", onClick, true);
})();
