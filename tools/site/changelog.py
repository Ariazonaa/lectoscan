"""Render the headings, lists and inline markup used by CHANGELOG.md."""

import re
import sys
import tomllib
from html import escape
from pathlib import Path


def inline(text):
    text = escape(text, quote=False)
    return re.sub(r"`([^`]+)`|\*\*(.+?)\*\*", lambda m:
                  f"<code>{m[1]}</code>" if m[1] else f"<strong>{m[2]}</strong>", text)


def render(markdown, current):
    releases = re.split(r"^## (.+)$", markdown, flags=re.M)
    if len(releases) < 3:
        raise ValueError("No version headings found")
    for title, body in zip(releases[1::2], releases[2::2]):
        version, *date = title.split(maxsplit=2)
        # not released yet: a newer version, or a heading such as "Unreleased"
        if not re.fullmatch(r"\d+(\.\d+)+", version) or tuple(map(int, version.split("."))) > current:
            continue
        yield f'<section class="split" id="v{escape(version)}">'
        yield f"<h2>{escape(version)}"
        if date:
            yield f"<small>{escape(date[-1])}</small>"
        yield "</h2><div>"
        in_list = False
        for line in re.split(r"\n(?=### |- |\n)", body.strip()):
            line = " ".join(line.split())
            if not line:
                continue
            if line.startswith("- "):
                if not in_list:
                    yield "<ul>"
                    in_list = True
                yield f"<li>{inline(line[2:])}</li>"
                continue
            if in_list:
                yield "</ul>"
                in_list = False
            if line.startswith("### "):
                yield f"<h3>{inline(line[4:])}</h3>"
            else:
                yield f"<p>{inline(line)}</p>"
        if in_list:
            yield "</ul>"
        yield "</div></section>"


repo = Path(__file__).resolve().parents[2]
log = repo / "CHANGELOG.md"
manifest = tomllib.loads((repo / "Cargo.toml").read_text(encoding="utf-8"))
current = tuple(map(int, manifest["workspace"]["package"]["version"].split(".")))
page = Path(sys.argv[1])
before, rest = page.read_text(encoding="utf-8").split("<!-- releases -->")
_, after = rest.split("<!-- /releases -->")
content = "\n      ".join(render(log.read_text(encoding="utf-8"), current))
page.write_text(before + content + after, encoding="utf-8")
