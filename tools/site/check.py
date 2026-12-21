"""Check the assembled static site with python tools/site/check.py _site."""

import json
import re
import sys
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
        self.ids = set()
        self.urls = []
        self.feed(path.read_text(encoding="utf-8"))

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if "id" in a:
            assert a["id"] not in self.ids, a["id"]
            self.ids.add(a["id"])
        if tag == "meta":
            self.meta[a.get("property", a.get("name"))] = a.get("content")
        if tag == "img":
            assert "alt" in a, a
        for key in ("href", "src", "poster"):
            if key in a:
                self.urls.append(a[key])


pages = {path.name: Page(path) for path in root.glob("*.html")}
assert {"help.html", "changelog.html", "index.html", "404.html"} <= pages.keys()
models = json.loads((root / "models.json").read_text(encoding="utf-8"))
images = set()
for name, page in pages.items():
    meta = page.meta
    assert meta["theme-color"] == "#2f6bff" and meta["og:locale"] == "en_US", name
    image = meta["og:image"]
    assert image.startswith(base + "og/") and image.endswith(".png") and image not in images
    images.add(image)
    assert meta["twitter:image"] == image and meta["twitter:image:alt"] == meta["og:image:alt"]
    svg = ET.parse((root / image.removeprefix(base)).with_suffix(".svg")).getroot()
    assert (svg.get("width"), svg.get("height")) == ("1200", "630")
    for href in page.urls:
        url = urlsplit(urljoin(base + name, href))
        if url.hostname != "lectoscan.com":
            continue
        target = url.path.lstrip("/") or "index.html"
        assert (root / target).is_file(), (name, href)
        if url.fragment:
            assert url.fragment in pages[target].ids, (name, href)
    source = (root / name).read_text(encoding="utf-8")
    assert not re.search(r"[\u2013\u2014]", source), name
    if name in ("models.html", "index.html"):
        for model in models:
            if name == "models.html" or model["status"] == "supported":
                label = {"planned": "Planned", "later": "Not supported"}.get(
                    model["status"], "Tested" if model.get("tested", True) else "Not tested yet"
                )
                cell = "td" if name == "models.html" else "span"
                pattern = rf'{model["model"]}(?:</th>)?<{cell}[^>]*>{label}</{cell}>'
                assert re.search(pattern, source), (name, model["model"], label)
    if name == "changelog.html":
        log = Path(__file__).resolve().parents[2] / "CHANGELOG.md"
        for version in re.findall(r"^## (\S+)", log.read_text(encoding="utf-8"), re.M):
            assert f'id="v{version}"' in source, version
print(f"Checked {len(pages)} pages and preview sources.")
