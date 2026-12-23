#!/usr/bin/env python3
"""Make the fonts the tests use (needs fonttools and brotli).

boxes.ttf   A, B and the picture U+E001 are filled boxes, 1000 units to the em:
            A is 600 wide and 700 tall, B 400 wide and 500 tall. B follows A
            100 units closer (GPOS). Also as .woff and .woff2.
weights.ttf The same letters with a weight axis from 100 to 900: advances grow
            from 600 to 1000 for A.
"""
import os

from fontTools.feaLib.builder import addOpenTypeFeaturesFromString
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.ttLib.tables.TupleVariation import TupleVariation

HERE = os.path.dirname(os.path.abspath(__file__))


def box(x0, y0, x1, y1):
    pen = TTGlyphPen(None)
    if x1 > x0:
        pen.moveTo((x0, y0))
        pen.lineTo((x0, y1))
        pen.lineTo((x1, y1))
        pen.lineTo((x1, y0))
        pen.closePath()
    return pen.glyph()


def build(name):
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder([".notdef", "space", "A", "B", "icon"])
    fb.setupCharacterMap({0x20: "space", 0x41: "A", 0x42: "B", 0xE001: "icon"})
    fb.setupGlyf(
        {
            ".notdef": box(0, 0, 0, 0),
            "space": box(0, 0, 0, 0),
            "A": box(0, 0, 600, 700),
            "B": box(100, 0, 300, 500),
            "icon": box(0, 0, 1000, 1000),
        }
    )
    widths = {".notdef": 500, "space": 250, "A": 600, "B": 400, "icon": 1000}
    fb.setupHorizontalMetrics({g: (w, 100 if g == "B" else 0) for g, w in widths.items()})
    fb.setupHorizontalHeader(ascent=900, descent=-300, lineGap=100)
    fb.setupNameTable({"familyName": name, "styleName": "Regular"})
    fb.setupOS2(sTypoAscender=900, sTypoDescender=-300, sTypoLineGap=100)
    fb.setupPost()
    return fb


fb = build("Boxes")
addOpenTypeFeaturesFromString(fb.font, "feature kern { pos A B -100; } kern;")
fb.save(f"{HERE}/boxes.ttf")
for flavor in ("woff", "woff2"):
    f = TTFont(f"{HERE}/boxes.ttf")
    f.flavor = flavor
    f.save(f"{HERE}/boxes.{flavor}")

fb = build("Weights")
fb.setupFvar([("wght", 100, 100, 900, "Weight")], [])
# The four corners, then the four phantom points (the second is the advance).
grow = [(0, 0), (0, 0), (400, 0), (400, 0), (0, 0), (400, 0), (0, 0), (0, 0)]
fb.setupGvar({"A": [TupleVariation({"wght": (0, 1, 1)}, grow)]})
fb.save(f"{HERE}/weights.ttf")
