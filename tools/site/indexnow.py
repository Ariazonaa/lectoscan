"""Tells search engines which pages of lectoscan.com are new, changed or gone (indexnow.org: Bing,
which DuckDuckGo uses too, Yandex, Seznam, Naver, Yep; not Google). Used by pages.yml.

    python tools/site/indexnow.py changed _site   before the site goes online: the addresses that
                                                  differ from what is online, one a line
    python tools/site/indexnow.py tell _site FILE afterwards: sends the addresses in FILE

The key is no secret: it stands in site/<key>.txt and only shows that the site itself is asking.
Nothing but the addresses of public pages is sent, and a failure never stops the website.
"""

import json
import re
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from xml.etree import ElementTree

HOST = "lectoscan.com"
BASE = f"https://{HOST}/"
ENDPOINT = "https://api.indexnow.org/indexnow"


def fetch(url):
    """What is online at `url`; None when nothing is."""
    request = urllib.request.Request(url, headers={"Cache-Control": "no-cache"})
    try:
        with urllib.request.urlopen(request, timeout=30) as answer:
            return answer.read()
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        raise


def key_of(site):
    """The key in `site`: the one text file named like what it says."""
    keys = [p.stem for p in Path(site).glob("*.txt") if re.fullmatch(r"[0-9a-f]{32}", p.stem)]
    assert len(keys) == 1, f"one key file expected: {keys}"
    assert (Path(site) / f"{keys[0]}.txt").read_text(encoding="ascii") == keys[0]
    return keys[0]


def pages(sitemap):
    return [loc.text for loc in ElementTree.fromstring(sitemap).iterfind(".//{*}loc")]


def file_of(site, url):
    path = url.removeprefix(BASE)
    return Path(site) / (path + "index.html" if path == "" or path.endswith("/") else path)


def changed(site, get=fetch):
    """The addresses that are not online as they are in `site`; all of them the first time."""
    now = pages((Path(site) / "sitemap.xml").read_bytes())
    if get(f"{BASE}{key_of(site)}.txt") is None:
        return now
    before = get(BASE + "sitemap.xml")
    gone = [u for u in pages(before) if u not in now] if before else []
    return [u for u in now if get(u) != file_of(site, u).read_bytes()] + gone


def tell(site, urls, get=fetch, wait=time.sleep):
    """Sends `urls` once the key is online; returns what became of it."""
    urls = [u for u in urls if u.startswith(BASE)]
    if not urls:
        return "nothing changed"
    key = key_of(site)
    place = f"{BASE}{key}.txt"
    for _ in range(12):
        if get(place) == key.encode():
            break
        wait(10)
    else:
        raise RuntimeError("the key is not online")
    message = {"host": HOST, "key": key, "keyLocation": place, "urlList": urls}
    request = urllib.request.Request(
        ENDPOINT,
        json.dumps(message).encode(),
        {"Content-Type": "application/json; charset=utf-8"},
    )
    with urllib.request.urlopen(request, timeout=30) as answer:
        return f"{len(urls)} addresses sent, answer {answer.status}"


if __name__ == "__main__":
    try:
        if sys.argv[1] == "changed":
            print("\n".join(changed(sys.argv[2])))
        else:
            listed = Path(sys.argv[3]).read_text(encoding="utf-8").split()
            print("\n".join(listed))
            print(tell(sys.argv[2], listed))
    except Exception as e:  # the website matters more
        print(f"::warning::IndexNow: {e}", file=sys.stderr)
