"""python -m unittest tools/site/indexnow_test.py"""

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import indexnow  # noqa: E402

BASE = indexnow.BASE
KEY = "0123456789abcdef" * 2


def sitemap(*names):
    locs = "".join(f"<url><loc>{BASE}{n}</loc></url>" for n in names)
    return f'<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">{locs}</urlset>'.encode()


class IndexNow(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.site = Path(folder.name)
        (self.site / "de").mkdir()
        for name, text in {
            f"{KEY}.txt": KEY,
            "index.html": "start",
            "de/index.html": "Start",
            "guide.html": "guide 2",
            "new.html": "new",
            "robots.txt": "",
        }.items():
            (self.site / name).write_text(text, encoding="utf-8")
        (self.site / "sitemap.xml").write_bytes(sitemap("", "de/", "guide.html", "new.html"))
        self.online = {
            BASE + f"{KEY}.txt": KEY.encode(),
            BASE + "sitemap.xml": sitemap("", "de/", "guide.html", "old.html"),
            BASE: b"start",
            BASE + "de/": b"Start",
            BASE + "guide.html": b"guide 1",
        }

    def test_only_what_differs_is_told(self):
        want = [BASE + "guide.html", BASE + "new.html", BASE + "old.html"]
        self.assertEqual(indexnow.changed(self.site, self.online.get), want)

    def test_the_first_time_all_pages_are_told(self):
        del self.online[BASE + f"{KEY}.txt"]
        self.assertEqual(len(indexnow.changed(self.site, self.online.get)), 4)

    def test_nothing_is_sent_without_a_change_or_without_the_key_online(self):
        self.assertEqual(indexnow.tell(self.site, []), "nothing changed")
        self.assertEqual(indexnow.tell(self.site, ["https://elsewhere.example/"]), "nothing changed")
        waited = []
        with self.assertRaises(RuntimeError):
            indexnow.tell(self.site, [BASE], lambda _: None, waited.append)
        self.assertEqual(len(waited), 12)

    def test_the_real_key_file_is_right(self):
        indexnow.key_of(Path(__file__).parents[2] / "site")


if __name__ == "__main__":
    unittest.main()
