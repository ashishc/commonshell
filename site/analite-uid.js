// commonshell.com: an anonymous random ID on Analite page views, so Analite can count
// unique, new, returning and lapsed visitors (its user counts use only hits with a uid).
// No cookies. The ID is 32 random hex characters, made from nothing about the visitor,
// kept in this site's localStorage and replaced after 90 days. It is never made when
// the browser sends Global Privacy Control or Do Not Track, or when storage is blocked;
// the page view is then counted without one, as before.
// tracker.js has no uid option, so this adds &uid= to its /collect request, whether it
// sends that with fetch (keepalive: a click that leaves the page still counts) or, in
// an older tracker.js or browser, with XMLHttpRequest.
// It also gives a click event the referrer and campaign tags of its page view, which
// tracker.js sends with page views only, so downloads can be counted per campaign. Load it
// before tracker.js (scripts/site-seo.py TRACKER does). Tests: analite-uid.test.mjs.
(function () {
  var KEY = "cs.site.uid";
  var MAX_AGE_MS = 90 * 24 * 60 * 60 * 1000;
  var COLLECT = "https://app.analite.dev/collect?";

  function optedOut() {
    var n = window.navigator || {};
    return n.globalPrivacyControl === true || n.doNotTrack === "1" || n.doNotTrack === "yes" || window.doNotTrack === "1";
  }

  function fresh() {
    var b = window.crypto.getRandomValues(new Uint8Array(16));
    var id = "";
    for (var i = 0; i < b.length; i++) id += (b[i] < 16 ? "0" : "") + b[i].toString(16);
    return id;
  }

  // "<id>.<made at, ms>", or undefined when the visitor opted out or storage is off.
  function uid() {
    try {
      if (optedOut()) {
        window.localStorage.removeItem(KEY);
        return undefined;
      }
      var now = Date.now();
      var m = /^([0-9a-f]{32})\.(\d+)$/.exec(window.localStorage.getItem(KEY) || "");
      if (m && now - Number(m[2]) < MAX_AGE_MS && Number(m[2]) <= now) return m[1];
      var id = fresh();
      window.localStorage.setItem(KEY, id + "." + now);
      return id;
    } catch (e) {
      return undefined;
    }
  }

  var SOURCE = ["r", "us", "um", "uc", "ut", "uco"]; // referrer, then utm_source, _medium, _campaign, _term, _content
  var source = {}; // what this page's own page view said

  // A page view's /collect `url` as it is, its source noted; an event's with that source added.
  function withSource(url) {
    try {
      var u = new URL(url);
      var q = u.searchParams;
      var isEvent = !!q.get("e");
      if (!isEvent) source = {};
      var changed = false;
      SOURCE.forEach(function (k) {
        if (!isEvent) source[k] = q.get(k);
        else if (source[k] && !q.get(k)) {
          q.set(k, source[k]);
          changed = true;
        }
      });
      return changed ? u.href : url;
    } catch (e) {
      return url;
    }
  }

  // `url` with the source and uid added, when it is a /collect request without a uid.
  function withUid(url) {
    if (typeof url !== "string" || url.indexOf(COLLECT) !== 0 || /[?&]uid=/.test(url)) return url;
    url = withSource(url);
    var id = uid();
    return id ? url + "&uid=" + id : url;
  }

  var fetch = window.fetch;
  if (typeof fetch === "function") {
    window.fetch = function (url) {
      arguments[0] = withUid(url);
      return fetch.apply(this, arguments);
    };
  }

  var XHR = window.XMLHttpRequest;
  if (!XHR || !XHR.prototype) return;
  var open = XHR.prototype.open;
  XHR.prototype.open = function (method, url) {
    arguments[1] = withUid(url);
    return open.apply(this, arguments);
  };
})();
