// Keep every release link usable if GitHub is unavailable.
(() => {
  const match = {
    win: /-setup\.exe$/i,
    mac: /_universal\.dmg$/i,
    deb: /\.deb$/i,
    rpm: /\.rpm$/i,
    appimage: /\.AppImage$/i,
    flatpak: /\.flatpak$/i
  };
  const lang = document.documentElement.lang;
  const german = lang === "de";
  const path = "Ariazonaa/lectoscan/releases/";
  const platform = navigator.userAgentData?.platform || navigator.platform;
  const system = /Android|iPhone|iPad/i.test(navigator.userAgent) ||
    (/Mac/.test(platform) && navigator.maxTouchPoints > 1) ? null :
    /^Win/i.test(platform) ? "win" : /^Mac/i.test(platform) ? "mac" :
    /^Linux/i.test(platform) ? "linux" : null;
  const primary = document.getElementById("primary");
  if (system) {
    const names = { win: "Windows", mac: "macOS", linux: "Linux" };
    primary.querySelector("span").textContent = german ?
      "Für " + names[system] + " herunterladen" : "Download for " + names[system];
    primary.href = "#" + system;
    document.getElementById(system).classList.add("preferred");
  }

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
        if (link.id === system) primary.href = link.href;
        if (file.size > 0) link.querySelector("small").append(" · " +
          (file.size / 1000000).toLocaleString(lang, { minimumFractionDigits: 1, maximumFractionDigits: 1 }) + " MB");
      }
      if (release.tag_name) document.getElementById("release").textContent =
        (german ? "Neueste Version · " : "Latest release · ") + release.tag_name;
    })
    .catch(() => { /* Keep the release links on network errors. */ })
    .finally(() => clearTimeout(timer));
})();
