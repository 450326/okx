"""Build the bundled UI subset with fonttools 4.61.1 and the two Google Fonts originals.
Usage: python subset.py NotoSansSC[wght].ttf NotoSansKR[wght].ttf
Sources: https://github.com/google/fonts/tree/main/ofl/{notosanssc,notosanskr}
"""
from pathlib import Path
import hashlib
import sys

from fontTools import subset
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

out = Path(__file__).resolve().parent
native = out.parents[1]
sources = [*native.glob('src/**/*.rs'), *native.glob('ui/*.slint'), *native.glob('ui/*.tsv'), native.parent / 'updates/market-views.json', native.parent / 'updates/content.json']
chars = {ord(c) for p in sources for c in p.read_text(encoding='utf-8') if ord(c) >= 128}
# VS16 selects emoji presentation. Only the base symbol needs a standalone glyph.
chars.discard(0xfe0f)
chars.update(range(32, 127))
# Model text is dynamic. Include common simplified Chinese in the regular face.
regular = chars.copy()
for lead in range(0xb0, 0xd8):
    for low in range(0xa1, 0xff):
        regular.update(map(ord,bytes((lead,low)).decode('gb2312',errors='ignore')))
chars.update(map(ord, '←→−—…×★☆«»'))
regular.update(chars)
def load(path, digest, points):
    if hashlib.sha256(Path(path).read_bytes()).hexdigest() != digest:
        raise ValueError(f'Unexpected font version: {path}')
    font = TTFont(path, recalcTimestamp=False)
    cutter = subset.Subsetter()
    cutter.populate(unicodes=points)
    cutter.subset(font)
    return font

sc = load(sys.argv[1], 'a3041811a78c361b1de50f953c805e0244951c21c5bd412f7232ef0d899af0da', regular)
missing = chars - sc.getBestCmap().keys()
kr = load(sys.argv[2], '194018e6b2b293a7964f037b25c0249ce1418bc9ab3c971060a03aa57861e252', missing)
if missing - kr.getBestCmap().keys():
    raise ValueError(f'Missing glyphs: {sorted(map(chr, missing-kr.getBestCmap().keys()))}')
for weight, style in [(400,'Regular'), (700,'Bold')]:
    if weight == 700:
        cutter = subset.Subsetter()
        cutter.populate(unicodes=chars)
        cutter.subset(sc)
    font = instantiateVariableFont(sc, {'wght':weight}, inplace=False)
    alt = instantiateVariableFont(kr, {'wght':weight}, inplace=False)
    assert font['head'].unitsPerEm == alt['head'].unitsPerEm
    for cp, g in alt.getBestCmap().items():
        name = f'ko{cp:04X}'
        pen = TTGlyphPen(None)
        alt.getGlyphSet()[g].draw(pen)
        font['glyf'][name] = pen.glyph()
        for table in ('hmtx','vmtx'):
            if table in font:
                font[table][name] = alt[table][g]
        for table in font['cmap'].tables:
            if table.isUnicode() and table.format in (4,12):
                table.cmap[cp] = name
    for idx in (1,2,3,4,6,16,17,25):
        font['name'].removeNames(nameID=idx)
    for idx, name in [(1,'Trade Sans'),(2,style),(3,'Trade Sans '+style),(4,'Trade Sans '+style),(6,'TradeSans-'+style)]:
        font['name'].setName(name, idx,3,1,0x409)
    font['OS/2'].usWeightClass = weight
    font['OS/2'].fsSelection = 32 if weight==700 else 64
    font['head'].macStyle = 1 if weight==700 else 0
    dest = out / f'TradeSans-{style}.ttf'
    font.save(dest)
    coverage = regular if weight == 400 else chars
    assert coverage <= TTFont(dest).getBestCmap().keys()
    print(dest.name, len(coverage), 'codepoints', dest.stat().st_size, 'bytes')
