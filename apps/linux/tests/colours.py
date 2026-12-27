# Makes colours.ttf and letters.ttf, the fonts of tests/colour_glyphs.rs, with fontTools:
#   python3 tests/colours.py
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.colorLib.builder import buildCOLR, buildCPAL
from fontTools.ttLib.tables import otTables as ot
F=ot.PaintFormat
names=[".notdef","square","half","solid","linear","radial","sweep","within","negative","moved"]
def box(a,b,c,d):
    p=TTGlyphPen(None); p.moveTo((a,b)); p.lineTo((a,d)); p.lineTo((c,d)); p.lineTo((c,b)); p.closePath(); return p.glyph()
fb=FontBuilder(1000,isTTF=True); fb.setupGlyphOrder(names)
chars={"solid":0x1F600,"linear":0x1F601,"radial":0x1F602,"sweep":0x1F603,"within":0x1F604,"negative":0x1F605,"moved":0x1F606}
fb.setupCharacterMap({c:n for n,c in chars.items()}|{0x2764:"solid"})
empty=TTGlyphPen(None).glyph()
fb.setupGlyf({n:box(0,0,1000,1000) if n=="square" else box(0,0,500,1000) if n=="half" else empty for n in names})
fb.setupHorizontalMetrics({n:(1000,0) for n in names}); fb.setupHorizontalHeader(ascent=1000,descent=0)
fb.setupNameTable({"familyName":"Quire Test Emoji","styleName":"Regular","psName":"QuireTestEmoji-Regular"}); fb.setupOS2(); fb.setupPost()
red,green,blue=0,1,2
solid=lambda c:{"Format":F.PaintSolid,"PaletteIndex":c,"Alpha":1}
on=lambda g,p:{"Format":F.PaintGlyph,"Glyph":g,"Paint":p}
line=lambda *s:{"ColorStop":[{"StopOffset":o,"PaletteIndex":c,"Alpha":1} for o,c in s],"Extend":"pad"}
colr={
 "solid":on("square",solid(red)),
 # Left to right.
 "linear":on("square",{"Format":F.PaintLinearGradient,"ColorLine":line((0,red),(1,blue)),"x0":0,"y0":0,"x1":1000,"y1":0,"x2":0,"y2":1000}),
 "radial":on("square",{"Format":F.PaintRadialGradient,"ColorLine":line((0,red),(1,blue)),"x0":500,"y0":500,"r0":0,"x1":500,"y1":500,"r1":500}),
 # Once around, against the clock from the right: red above, green to the left, blue below.
 "sweep":on("square",{"Format":F.PaintSweepGradient,"ColorLine":line((0,red),(.4,red),(.45,green),(.55,green),(.6,blue),(1,blue)),"centerX":500,"centerY":500,"startAngle":0,"endAngle":360}),
 # Blue only where the half is.
 "within":{"Format":F.PaintComposite,"CompositeMode":"src_in","SourcePaint":on("square",solid(blue)),"BackdropPaint":on("half",solid(red))},
 # Begins before there is a circle, so that it is halfway in the middle.
 "negative":on("square",{"Format":F.PaintRadialGradient,"ColorLine":line((-1,red),(1,blue)),"x0":500,"y0":500,"r0":0,"x1":500,"y1":500,"r1":500}),
 # The half, on the right, clipped by what is around it.
 "moved":on("square",{"Format":F.PaintTranslate,"dx":500,"dy":0,"Paint":on("half",solid(green))}),
}
font=fb.font
font["COLR"]=buildCOLR(colr,version=1,glyphMap=font.getReverseGlyphMap(),clipBoxes={n:(0,0,1000,1000) for n in colr if n!="solid"})
font["CPAL"]=buildCPAL([[(1,0,0,1),(0,1,0,1),(0,0,1,1)]])
font["head"].xMin=font["head"].yMin=0
font.save("tests/colours.ttf")

# One for text, that has a face and a heart without colours.
names=[".notdef","m","face","heart"]
fb=FontBuilder(1000,isTTF=True); fb.setupGlyphOrder(names)
fb.setupCharacterMap({ord("m"):"m",0x1F600:"face",0x2764:"heart"})
fb.setupGlyf({n:box(0,0,500,500) for n in names})
fb.setupHorizontalMetrics({n:(600,0) for n in names}); fb.setupHorizontalHeader(ascent=1000,descent=0)
fb.setupNameTable({"familyName":"Quire Test Letters","styleName":"Regular","psName":"QuireTestLetters-Regular"}); fb.setupOS2(); fb.setupPost()
fb.font.save("tests/letters.ttf")
