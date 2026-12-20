// Fills the download list from GitHub's newest release, so the page needs no change per release.
// Without JavaScript, or when the API cannot be reached, the static link to the releases page in
// the HTML stays as it is.
(function () {
  "use strict";

  var API = "https://api.github.com/repos/Ariazonaa/lectoscan/releases/latest";
  var box = document.getElementById("downloads");
  if (!box || !window.fetch) return;

  // Release files, in the order shown. `test` picks the asset by its name.
  var KINDS = [
    { id: "win", title: "Windows 10/11", what: "Installer", os: "windows",
      test: function (n) { return /-setup\.exe$/i.test(n); } },
    { id: "deb", title: "Debian, Ubuntu", what: ".deb package", os: "linux",
      test: function (n) { return /\.deb$/i.test(n); } },
    { id: "rpm", title: "Fedora, openSUSE", what: ".rpm package", os: "linux",
      test: function (n) { return /\.rpm$/i.test(n); } },
    { id: "appimage", title: "Any Linux", what: "AppImage", os: "linux",
      test: function (n) { return /\.AppImage$/i.test(n); } },
    { id: "cli-win", title: "Command line, Windows", what: "lectoscan command", os: "",
      test: function (n) { return /^lectoscan-cli-.*windows.*\.exe$/i.test(n); } },
    { id: "cli-linux", title: "Command line, Linux", what: "lectoscan command", os: "",
      test: function (n) { return /^lectoscan-cli-.*linux[^.]*$/i.test(n); } }
  ];

  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text) e.textContent = text;
    return e;
  }

  function size(bytes) {
    return (bytes / 1000000).toFixed(bytes < 10000000 ? 1 : 0) + " MB";
  }

  function day(iso) {
    var d = new Date(iso);
    if (isNaN(d.getTime())) return "";
    return d.toLocaleDateString("en-GB", { year: "numeric", month: "long", day: "numeric" });
  }

  function userOs() {
    var ua = navigator.userAgent || "";
    if (/Windows/i.test(ua)) return "windows";
    if (/Linux/i.test(ua) && !/Android/i.test(ua)) return "linux";
    return "";
  }

  function show(release) {
    var assets = (release.assets || []).filter(function (a) {
      return a && typeof a.name === "string" && typeof a.browser_download_url === "string" &&
        /^https:\/\/github\.com\//.test(a.browser_download_url) && !/\.sig$/i.test(a.name);
    });
    var os = userOs();
    var list = el("ul", "dl");
    var found = 0;
    KINDS.forEach(function (kind) {
      var asset = assets.filter(function (a) { return kind.test(a.name); })[0];
      if (!asset) return;
      found++;
      // the files for the visitor's system get a blue frame
      var li = el("li", os && kind.os === os ? "rec" : "");
      var what = el("div", "what");
      what.appendChild(el("strong", "", kind.title));
      what.appendChild(el("span", "", kind.what + " · " + size(asset.size || 0) + " · " + asset.name));
      var link = el("a", "get", "Download");
      link.href = asset.browser_download_url;
      link.setAttribute("aria-label", "Download " + asset.name);
      li.appendChild(what);
      li.appendChild(link);
      list.appendChild(li);
    });
    if (!found) return;

    var version = String(release.tag_name || "").replace(/^v/, "");
    var head = el("p", "dl-head");
    head.appendChild(document.createTextNode("Newest version: "));
    head.appendChild(el("strong", "", "Lectoscan " + version));
    var date = day(release.published_at);
    if (date) head.appendChild(document.createTextNode(", released " + date));
    head.appendChild(document.createTextNode("."));

    var foot = el("p", "dl-foot");
    var notes = el("a", "", "Release notes and older versions");
    notes.href = typeof release.html_url === "string" && /^https:\/\/github\.com\//.test(release.html_url)
      ? release.html_url : "https://github.com/Ariazonaa/lectoscan/releases";
    foot.appendChild(notes);
    foot.appendChild(document.createTextNode(" · Signature files (.sig) and the software bill of materials are on the release page."));

    box.textContent = "";
    box.appendChild(head);
    box.appendChild(list);
    box.appendChild(foot);
  }

  var ctrl = window.AbortController ? new AbortController() : null;
  var timer = ctrl ? setTimeout(function () { ctrl.abort(); }, 8000) : 0;
  fetch(API, { headers: { Accept: "application/vnd.github+json" }, signal: ctrl ? ctrl.signal : undefined })
    .then(function (r) { return r.ok ? r.json() : null; })
    .then(function (release) { if (release) show(release); })
    .catch(function () { /* keep the link to the releases page */ })
    .then(function () { clearTimeout(timer); });
})();
