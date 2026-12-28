#!/usr/bin/env python3
"""Extract blurscape msgids from .inx frontends into .pot."""

import os
import xml.etree.ElementTree as ET

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
NS = {"i": "http://www.inkscape.org/namespace/inkscape/extension"}


def inx_strings(path):
    tree = ET.parse(path)
    root = tree.getroot()
    out = []

    def text(el):
        return (el.text or "").strip()

    name = root.find("i:name", NS)
    if name is not None and text(name):
        out.append(text(name))
    for el in root.iter():
        tag = el.tag.split("}")[-1]
        if tag in ("param", "page") and el.get("gui-text"):
            out.append(el.get("gui-text"))
        elif tag == "option" and text(el):
            out.append(text(el))
        elif tag == "label" and text(el):
            out.append(text(el))
        elif tag == "menu-tip" and text(el):
            out.append(text(el))
    return out


def main():
    seen = []
    for fn in sorted(os.listdir(os.path.join(HERE, "inx"))):
        if fn.startswith("blurscape-") and fn.endswith(".inx"):
            for s in inx_strings(os.path.join(HERE, "inx", fn)):
                if s and s not in seen:
                    seen.append(s)
    print(f"# {len(seen)} msgids")
    with open(os.path.join(HERE, "locale", "blurscape.pot"), "w",
              encoding="utf-8") as fh:
        fh.write(
            'msgid ""\nmsgstr ""\n'
            '"Project-Id-Version: blurscape 1.0\\n"\n'
            '"Content-Type: text/plain; charset=UTF-8\\n"\n\n'
        )
        for s in seen:
            esc = s.replace("\\", "\\\\").replace('"', '\\"')
            fh.write(f'msgid "{esc}"\nmsgstr ""\n\n')
    for s in seen:
        print(" -", s[:70])


if __name__ == "__main__":
    main()
