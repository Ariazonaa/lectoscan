"""Check the assembled static site with python tools/site/check.py _site."""

import json
import re
import sys
import tomllib
import xml.etree.ElementTree as ET
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urljoin, urlsplit

root = Path(sys.argv[1]).resolve()
base = "https://lectoscan.com/"


class Page(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.meta = {}
        self.h1_count = 0
        self.canonicals = []
        self.alternates = {}
        self.lang = None
        self.ids = set()
        self.urls = []
        self.links = []
        self.feed(path.read_text(encoding="utf-8"))

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "h1":
            self.h1_count += 1
        if tag == "html":
            self.lang = a.get("lang")
        if tag == "link" and a.get("rel") == "canonical":
            self.canonicals.append(a["href"])
        if tag == "link" and a.get("rel") == "alternate":
            assert a["hreflang"] not in self.alternates, a
            self.alternates[a["hreflang"]] = a["href"]
        if "id" in a:
            assert a["id"] not in self.ids, a["id"]
            self.ids.add(a["id"])
        if tag == "meta":
            self.meta[a.get("property", a.get("name"))] = a.get("content")
        if tag == "a" and "href" in a:
            self.links.append(a["href"])
        if tag == "img":
            assert "alt" in a, a
        for key in ("href", "src", "poster"):
            if key in a:
                self.urls.append(a[key])


def address(name):
    """The public address of a page; index.html is the folder's own address."""
    return base + name.removesuffix("index.html")


pages = {path.relative_to(root).as_posix(): Page(path) for path in root.rglob("*.html")}
assert {
    "help.html", "changelog.html", "index.html", "404.html",
    "scansnap-paperless-ngx.html", "scansnap-raspberry-pi.html",
    "scansnap-mac.html", "scansnap-ix1300-wifi.html",
    "de/index.html", "de/guide.html", "de/help.html",
} <= pages.keys()
sitemap = ET.parse(root / "sitemap.xml").findall(".//{*}loc")
urls = [loc.text for loc in sitemap]
assert len(urls) == len(pages) - 1
models = json.loads((root / "models.json").read_text(encoding="utf-8"))
images = set()
for name, page in pages.items():
    assert page.h1_count == 1, name
    if name != "404.html":
        canonical = address(name)
        assert page.canonicals == [canonical] and canonical in urls, name
    english = name.removeprefix("de/")
    german = "de/" + english
    lang = "en" if name == english else "de"
    assert page.lang == lang, name
    # a page in both languages names both, and links to the other one
    pair = {}
    if german in pages:
        pair = {"en": address(english), "de": address(german), "x-default": address(english)}
        other = pair["de" if lang == "en" else "en"]
        assert other in [urljoin(address(name), href) for href in page.links], name
    assert page.alternates == pair, name
    meta = page.meta
    locale = {"en": "en_US", "de": "de_DE"}[lang]
    assert meta["theme-color"] == "#2f6bff" and meta["og:locale"] == locale, name
    assert meta.get("og:url", address(name)) == address(name), name
    image = meta["og:image"]
    assert image.startswith(base + "og/") and image.endswith(".png") and image not in images
    images.add(image)
    assert meta["twitter:image"] == image and meta["twitter:image:alt"] == meta["og:image:alt"]
    svg = ET.parse((root / image.removeprefix(base)).with_suffix(".svg")).getroot()
    assert (svg.get("width"), svg.get("height")) == ("1200", "630")
    for href in page.urls:
        assert "index.html#" not in href, (name, href)
        url = urlsplit(urljoin(address(name), href))
        if url.hostname != "lectoscan.com":
            continue
        target = url.path.lstrip("/")
        if not target or target.endswith("/"):
            target += "index.html"
        assert (root / target).is_file(), (name, href)
        if url.fragment:
            assert url.fragment in pages[target].ids, (name, href)
    source = (root / name).read_text(encoding="utf-8")
    assert not re.search(r"[\u2013\u2014]", source), name
    if name in ("models.html", "index.html", "de/index.html"):
        labels = {"en": ("Tested", "Not tested yet"), "de": ("Getestet", "Noch nicht getestet")}[lang]
        for model in models:
            if name == "models.html" or model["status"] == "supported":
                label = {"planned": "Planned", "later": "Not supported"}.get(
                    model["status"], labels[0] if model.get("tested", True) else labels[1]
                )
                cell = "td" if name == "models.html" else "span"
                pattern = rf'{model["model"]}(?:</th>)?<{cell}[^>]*>{label}</{cell}>'
                assert re.search(pattern, source), (name, model["model"], label)
    if name == "changelog.html":
        repo = Path(__file__).resolve().parents[2]
        log = repo / "CHANGELOG.md"
        manifest = tomllib.loads((repo / "Cargo.toml").read_text(encoding="utf-8"))
        current = tuple(map(int, manifest["workspace"]["package"]["version"].split(".")))
        for version in re.findall(r"^## (\S+)", log.read_text(encoding="utf-8"), re.M):
            number = re.fullmatch(r"\d+(\.\d+)+", version)
            released = bool(number) and tuple(map(int, version.split("."))) <= current
            assert (f"v{version}" in page.ids) == released, version

icon = (root / "favicon.ico").read_bytes()
assert icon.startswith(b"\x00\x00\x01\x00\x01\x00")
assert icon[22:] == (root / "favicon-32.png").read_bytes()
print(f"Checked {len(pages)} pages and preview sources.")
