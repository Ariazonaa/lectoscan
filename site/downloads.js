// Every link starts at GitHub Releases. Replace it only for a matching asset.
(() => {
  const match = {
    win: /-setup\.exe$/i,
    deb: /\.deb$/i,
    rpm: /\.rpm$/i,
    appimage: /\.AppImage$/i,
    mac: /_universal\.dmg$/i,
    "cli-mac": /^lectoscan-cli-.*macos-universal$/i,
    "cli-win": /^lectoscan-cli-.*windows.*\.exe$/i,
    "cli-linux": /^lectoscan-cli-.*linux[^.]*$/i
  };
  const path = "Ariazonaa/lectoscan/releases/";
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 8000);
  fetch("https://api.github.com/repos/" + path + "latest", {
    signal: controller.signal, credentials: "omit"
  }).then(response => response.ok ? response.json() : null)
    .then(release => {
      if (!Array.isArray(release?.assets)) return;
      const assets = release.assets.filter(file =>
        typeof file?.name === "string" &&
        !/arm|aarch64|i[3-6]86|ia32/i.test(file.name) &&
        file.browser_download_url?.startsWith("https://github.com/" + path + "download/"));
      for (const link of document.querySelectorAll("[data-package]")) {
        const file = assets.find(asset => match[link.dataset.package].test(asset.name));
        if (!file) continue;
        link.href = file.browser_download_url;
        link.title = file.name;
        if (file.size > 0) link.querySelector("small").append(" · " + (file.size / 1000000).toFixed(1) + " MB");
        const action = link.querySelector(".action");
        action.replaceChildren("Download", document.querySelector(".primary svg").cloneNode(true));
      }
      if (release.tag_name) document.getElementById("release").textContent = "Latest release · " + release.tag_name;
    })
    .catch(() => { /* Keep the release links on network errors. */ })
    .finally(() => clearTimeout(timer));
})();
