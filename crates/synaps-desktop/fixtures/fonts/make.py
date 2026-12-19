#!/usr/bin/env python3
"""The PDF parent's test faces (src/pdf_fonts_tests.rs), from an installed
Noto Sans CJK (OFL 1.1, no Reserved Font Name: OFL-NotoSansCJK.txt) and the
desk's own Hybrid Sans (assets/fonts, OFL; already renamed from IBM Plex).

  cjk-sans.ttc           face 0 "Noto Sans CJK JP" Regular: あア漢日本
                         face 1 "Noto Sans CJK KR" Regular: 한국어汉语漢語
  cjk-sans-jp-light.otf  "Noto Sans CJK JP" Light: あア漢日本
  latin-named-sc.ttf     Hybrid Sans' "Latin", renamed "Noto Sans CJK SC"

usage: make.py [NotoSansCJK-Regular.ttc NotoSansCJK-Light.ttc]   (needs fonttools)
"""
import os, sys
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.ttLib.ttCollection import TTCollection

here = os.path.dirname(os.path.abspath(__file__))
noto = "/usr/share/fonts/noto-cjk"
regular, light = sys.argv[1:3] if len(sys.argv) > 2 else (f"{noto}/NotoSansCJK-Regular.ttc", f"{noto}/NotoSansCJK-Light.ttc")


def sub(src, number, text):
    o = subset.Options()
    o.name_IDs, o.name_languages, o.font_number = ["*"], ["*"], number
    o.layout_features, o.hinting, o.notdef_outline = [], False, True
    f = subset.load_font(src, o, dontLoadGlyphNames=True)
    s = subset.Subsetter(options=o)
    s.populate(text=text)
    s.subset(f)
    return f


ttc = TTCollection()
ttc.fonts = [sub(regular, 0, "あア漢日本"), sub(regular, 1, "한국어汉语漢語")]
ttc.save(f"{here}/cjk-sans.ttc")
sub(light, 0, "あア漢日本").save(f"{here}/cjk-sans-jp-light.otf")
latin = sub(f"{here}/../../assets/fonts/HybridSans-Regular.ttf", 0, "Latin")
for r in latin["name"].names:
    r.string = {1: "Noto Sans CJK SC", 16: "Noto Sans CJK SC", 4: "Noto Sans CJK SC Regular", 6: "NotoSansCJKsc-Regular"}.get(r.nameID, r.string)
latin.save(f"{here}/latin-named-sc.ttf")
