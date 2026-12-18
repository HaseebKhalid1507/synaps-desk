#!/usr/bin/env python3
"""The PDF helper's survival corpus (file-viewer p3-pdf-spike.md §3.2, G1):
the spike's 59 hostile files, regenerated, plus a few ordinary documents.
Standard library only, deterministic (seeded).

    python3 scripts/pdf_corpus.py OUT_DIR

Writes OUT_DIR/*.pdf and OUT_DIR/index.tsv (name, class, what, bytes).
`scripts/pdf-survival.py` runs them through the re-executed desk."""
import io, os, random, struct, sys, zlib

OUT = sys.argv[1] if len(sys.argv) > 1 else sys.exit(__doc__)
os.makedirs(OUT, exist_ok=True)
INDEX = []
random.seed(1234)

# A 16 x 16 baseline JPEG (PIL, quality 75), for the SOF that lies.
JPEG16 = bytes.fromhex(
    'ffd8ffe000104a46494600010100000100010000ffdb004300080606070605080707070909080a0c140d0c0b0b0c1912'
    '130f141d1a1f1e1d1a1c1c20242e2720222c231c1c2837292c30313434341f27393d38323c2e333432ffdb0043010909'
    '090c0b0c180d0d1832211c21323232323232323232323232323232323232323232323232323232323232323232323232'
    '3232323232323232323232323232ffc00011080010001003012200021101031101ffc4001f0000010501010101010100'
    '000000000000000102030405060708090a0bffc400b5100002010303020403050504040000017d010203000411051221'
    '31410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a'
    '434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a9293949596979899'
    '9aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1'
    'f2f3f4f5f6f7f8f9faffc4001f0100030101010101010101010000000000000102030405060708090a0bffc400b51100'
    '020102040403040705040400010277000102031104052131061241510761711322328108144291a1b1c109233352f015'
    '6272d10a162434e125f11718191a262728292a35363738393a434445464748494a535455565758595a63646566676869'
    '6a737475767778797a82838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4'
    'c5c6c7c8c9cad2d3d4d5d6d7d8d9dae2e3e4e5e6e7e8e9eaf2f3f4f5f6f7f8f9faffda000c03010002110311003f00e4'
    '28a28af14fd30fffd9'
)


def stream(data, extra=b''):
    return b'<< /Length %d %s >>\nstream\n' % (len(data), extra) + data + b'\nendstream'


def flate(data):
    return zlib.compress(data, 9)


def flate_big(nbytes, byte=b' ', chunk=64 << 20):
    """Deflate nbytes of one byte, streaming (never holds nbytes)."""
    c = zlib.compressobj(9)
    out = []
    blk = byte * chunk
    left = nbytes
    while left:
        n = min(left, chunk)
        out.append(c.compress(blk[:n]))
        left -= n
    out.append(c.flush())
    return b''.join(out)


def build(objs, root=1, trailer=b'', header=b'%PDF-1.7\n%\xe2\xe3\xcf\xd3\n', xref=True, size=None):
    out = bytearray(header)
    offs = {}
    for n in sorted(objs):
        offs[n] = len(out)
        out += b'%d 0 obj\n' % n + objs[n] + b'\nendobj\n'
    if not xref:
        return bytes(out) + b'%%EOF\n'
    x = len(out)
    top = max(objs) + 1
    out += b'xref\n0 %d\n0000000000 65535 f \n' % top
    for i in range(1, top):
        out += (b'%010d 00000 n \n' % offs[i]) if i in offs else b'0000000000 00000 f \n'
    out += b'trailer\n<< /Size %d /Root %d 0 R %s >>\nstartxref\n%d\n%%%%EOF\n' % (size or top, root, trailer, x)
    return bytes(out)


def page_doc(content, resources=b'', mediabox=b'[0 0 612 792]', page_extra=b'', more=None, content_extra=b''):
    objs = {
        1: b'<< /Type /Catalog /Pages 2 0 R >>',
        2: b'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
        3: b'<< /Type /Page /Parent 2 0 R /MediaBox %s /Resources << %s >> /Contents 4 0 R %s >>' % (
            mediabox, resources, page_extra),
        4: stream(content, content_extra),
    }
    objs.update(more or {})
    return objs


def save(name, cls, what, data):
    with open(os.path.join(OUT, name + '.pdf'), 'wb') as f:
        f.write(data)
    INDEX.append((name, cls, what, len(data)))


HELLO = b'BT /F1 24 Tf 72 700 Td (Hello) Tj ET'
F1 = b'/Font << /F1 5 0 R >>'
F1OBJ = {5: b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>'}


# ---------------------------------------------------------------- Ordinary documents (must render)
def multi(sizes, content, resources=F1, extra=b'', more=None):
    n = len(sizes)
    objs = {1: b'<< /Type /Catalog /Pages 2 0 R >>',
            2: b'<< /Type /Pages /Kids [%s] /Count %d >>' % (b' '.join(b'%d 0 R' % (10 + 2 * i) for i in range(n)), n)}
    objs.update(F1OBJ)
    for i, (w, h) in enumerate(sizes):
        objs[10 + 2 * i] = b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 %g %g] /Resources << %s >> /Contents %d 0 R %s >>' % (
            w, h, resources, 11 + 2 * i, extra)
        c = content(i) if callable(content) else content
        objs[11 + 2 * i] = stream(flate(c), b'/Filter /FlateDecode')
    objs.update(more or {})
    return build(objs)


def lines(i):
    out = [b'BT /F1 11 Tf 72 740 Td 14 TL']
    for k in range(48):
        out.append(b'(Page %d, line %d: the quick brown fox jumps over the lazy dog.) \'' % (i + 1, k + 1))
    out.append(b'ET 0 0 1 rg 72 40 120 20 re f')
    return b' '.join(out)


REPORT = multi([(612, 792)] * 40, lines)
save('ok-report-40', 'ordinary', 'a 40-page text report (Flate)', REPORT)
save('ok-mixed-sizes', 'ordinary', 'A4, Letter landscape, A3, a receipt, a business card',
     multi([(595, 842), (792, 612), (842, 1191), (227, 1701), (252, 144)], lines))
save('ok-rotated', 'ordinary', '/Rotate 90 on a Letter page', multi([(612, 792)], lines, extra=b'/Rotate 90'))
img = bytes((x ^ y) & 0xff for y in range(256) for x in range(256) for _ in range(3))
save('ok-image', 'ordinary', 'a 256 x 256 RGB image, Flate',
     multi([(612, 792)], b'q 400 0 0 400 100 200 cm /Im0 Do Q', b'/XObject << /Im0 5 0 R >>',
           more={5: stream(flate(img), b'/Type /XObject /Subtype /Image /Width 256 /Height 256 '
                                       b'/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode')}))
save('ok-cjk-not-embedded', 'ordinary', 'Japanese text in a non-embedded CID font (no font passed: warns)',
     multi([(612, 792)], b'BT /J1 36 Tf 72 700 Td <65E5672C8A9E> Tj ET', b'/Font << /J1 6 0 R >>',
           more={6: b'<< /Type /Font /Subtype /Type0 /BaseFont /KozMinPr6N-Regular /Encoding /UniJIS-UTF16-H '
                    b'/DescendantFonts [7 0 R] >>',
                 7: b'<< /Type /Font /Subtype /CIDFontType0 /BaseFont /KozMinPr6N-Regular '
                    b'/CIDSystemInfo << /Registry (Adobe) /Ordering (Japan1) /Supplement 6 >> /FontDescriptor 8 0 R >>',
                 8: b'<< /Type /FontDescriptor /FontName /KozMinPr6N-Regular /Flags 4 /FontBBox [0 0 1000 1000] '
                    b'/ItalicAngle 0 /Ascent 880 /Descent -120 /CapHeight 700 /StemV 80 >>'}))

# ---------------------------------------------------------------- OOM
gib2 = flate_big(2 << 30)
save('oom-flate-content', 'oom', 'content stream: 2 GiB of spaces, Flate twice (~10 KB on disk)',
     build(page_doc(flate(gib2), content_extra=b'/Filter [/FlateDecode /FlateDecode]')))
img = flate_big(16384 * 16384 * 3, b'\x80')
save('oom-flate-image', 'oom', 'image XObject 16384x16384 RGB (768 MiB decoded), Flate twice',
     build(page_doc(b'q 612 0 0 792 0 0 cm /Im0 Do Q', b'/XObject << /Im0 5 0 R >>',
                    more={5: stream(flate(img), b'/Type /XObject /Subtype /Image /Width 16384 /Height 16384 '
                                                b'/ColorSpace /DeviceRGB /BitsPerComponent 8 '
                                                b'/Filter [/FlateDecode /FlateDecode]')})))
del img, gib2
save('oom-image-dims-lie', 'oom', 'image declares 1,000,000 x 1,000,000 RGB with 16 bytes of data',
     build(page_doc(b'q 612 0 0 792 0 0 cm /Im0 Do Q', b'/XObject << /Im0 5 0 R >>',
                    more={5: stream(b'\x00' * 16, b'/Type /XObject /Subtype /Image /Width 1000000 /Height 1000000 '
                                                  b'/ColorSpace /DeviceRGB /BitsPerComponent 8')})))
j = bytearray(JPEG16)
k = j.find(b'\xff\xc0')
struct.pack_into('>HH', j, k + 5, 65500, 65500)   # SOF0 height, width
save('oom-jpeg-dims', 'oom', 'DCT image whose SOF claims 65500 x 65500 (12 GiB RGB), 16x16 of data',
     build(page_doc(b'q 612 0 0 792 0 0 cm /Im0 Do Q', b'/XObject << /Im0 5 0 R >>',
                    more={5: stream(bytes(j), b'/Type /XObject /Subtype /Image /Width 65500 /Height 65500 '
                                              b'/ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode')})))
d = bytearray(build(page_doc(HELLO, F1, more=F1OBJ)))
i = d.rfind(b'xref\n0 ')
e = d.find(b'\n', i + 5)
d[i:e] = b'xref\n0 2147483647'
d = bytes(d).replace(b'/Size 6', b'/Size 2147483647')
save('oom-xref-size', 'oom', 'xref subsection and trailer claim 2^31-1 objects', d)
save('oom-predictor', 'oom', 'Flate content with PNG predictor, Colors and Columns 2^24 each',
     build(page_doc(flate(b'\x00' * 4096), content_extra=b'/Filter /FlateDecode /DecodeParms << /Predictor 15 '
                                                         b'/Colors 16777216 /Columns 16777216 /BitsPerComponent 16 >>')))
# Nested transparency groups: each level may need a page-sized layer.
depth = 300
objs = page_doc(b'/GS0 gs /X5 Do', b'/ExtGState << /GS0 4000 0 R >> /XObject << /X5 5 0 R >>',
                more={4000: b'<< /Type /ExtGState /ca 0.9 /CA 0.9 >>'})
for k in range(depth):
    n = 5 + k
    inner = b'/GS0 gs /X%d Do' % (n + 1) if k + 1 < depth else b'0 0 1 rg 0 0 612 792 re f'
    objs[n] = stream(inner, b'/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Group << /S /Transparency /I true >> '
                            b'/Resources << /ExtGState << /GS0 4000 0 R >> /XObject << /X%d %d 0 R >> >>' % (n + 1, n + 1))
save('oom-group-stack', 'oom', f'{depth} nested isolated transparency groups at 0.9 alpha: a page-sized layer each',
     build(objs))

# ---------------------------------------------------------------- Open hangs
# A page tree DAG: 9 levels of 10 shared kids = 10^9 leaves.
objs = {1: b'<< /Type /Catalog /Pages 2 0 R >>'}
levels = 9
for lv in range(levels):
    n = 2 + lv
    kid = 3 + lv
    objs[n] = b'<< /Type /Pages /Kids [%s] /Count %d >>' % (b' '.join([b'%d 0 R' % kid] * 10), 10 ** (levels - lv))
leaf = 2 + levels
objs[leaf] = b'<< /Type /Page /MediaBox [0 0 612 792] /Contents %d 0 R >>' % (leaf + 1)
objs[leaf + 1] = stream(b'0 0 1 rg 72 72 100 100 re f')
save('hang-open-pages-dag', 'open-hang', 'page tree: 9 levels of 10 shared kids, 10^9 leaf pages', build(objs))
objs = {1: b'<< /Type /Catalog /Pages 2 0 R >>',
        2: b'<< /Type /Pages /Kids [3 0 R 2 0 R] /Count 2 >>',
        3: b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>',
        4: stream(b'0 0 1 rg 72 72 100 100 re f')}
save('hang-open-pagetree-cycle', 'open-hang', 'the root Pages node lists itself as a kid', build(objs))
d = build(page_doc(HELLO, F1, more=F1OBJ))
x = int(d.rsplit(b'startxref\n', 1)[1].split(b'\n')[0])
d = d.replace(b'/Root 1 0 R', b'/Root 1 0 R /Prev %d' % x)
save('hang-open-prev-cycle', 'open-hang', "the trailer's /Prev points at its own xref", d)
# 100,000 objects with a broken startxref: the parser has to reconstruct.
objs = {1: b'<< /Type /Catalog /Pages 2 0 R >>', 2: b'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
        3: b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>',
        4: stream(b'0 0 1 rg 72 72 100 100 re f')}
for n in range(5, 200005):
    objs[n] = b'[%d 0 R %d 0 R]' % (n + 1, n - 1)
d = build(objs)
d = d[:d.rfind(b'startxref')] + b'startxref\n123\n%%EOF\n'
save('hang-open-reconstruct', 'open-hang', '200,000 chained objects, startxref wrong: reconstruction', d)
objs = {1: b'<< /Type /Catalog /Pages 2 0 R >>'}
kids = b' '.join(b'%d 0 R' % (10 + i) for i in range(10001))
objs[2] = b'<< /Type /Pages /Kids [%s] /Count 10001 >>' % kids
objs[3] = stream(b'0 0 1 rg 72 72 100 100 re f')
for i in range(10001):
    objs[10 + i] = b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 3 0 R >>'
save('size-pages-10001', 'bad-sizes', '10,001 pages: one over PDF_PAGES_MAX', build(objs))

# ---------------------------------------------------------------- Render hangs
objs = page_doc(b'/X0 Do', b'/XObject << /X0 5 0 R >>')
for lv in range(9):
    objs[5 + lv] = stream(b' '.join([b'/X Do'] * 10), b'/Type /XObject /Subtype /Form /BBox [0 0 612 792] '
                                                     b'/Resources << /XObject << /X %d 0 R >> >>' % (6 + lv))
objs[14] = stream(b'0 0 1 rg 72 72 100 100 re f', b'/Type /XObject /Subtype /Form /BBox [0 0 612 792]')
save('hang-render-xobject-laughs', 'render-hang', 'form XObjects 9 deep, 10 calls each: 10^9 fills', build(objs))
save('hang-render-xobject-self', 'render-hang', 'a form XObject that draws itself',
     build(page_doc(b'/X0 Do', b'/XObject << /X0 5 0 R >>',
                    more={5: stream(b'0 0 1 rg 1 1 10 10 re f /X0 Do', b'/Type /XObject /Subtype /Form '
                                    b'/BBox [0 0 612 792] /Resources << /XObject << /X0 5 0 R >> >>')})))
save('hang-render-tiling-tiny', 'render-hang', 'tiling pattern with a 0.01 pt step over the page (4.8e9 cells)',
     build(page_doc(b'/Pattern cs /P0 scn 0 0 612 792 re f', b'/Pattern << /P0 5 0 R >>',
                    more={5: stream(b'0 0 1 rg 0 0 0.005 0.005 re f', b'/PatternType 1 /PaintType 1 /TilingType 1 '
                                    b'/BBox [0 0 0.01 0.01] /XStep 0.01 /YStep 0.01 /Resources << >>')})))
c = b'[0.001 0.001] 0 d 0.5 w ' + b''.join(b'0 %d m 612 %d l S ' % (y, y) for y in range(0, 792, 2))
save('hang-render-dash', 'render-hang', '396 page-wide lines dashed every 0.001 pt (~240M dashes)', build(page_doc(c)))
c = b''.join(b'%d %d 1 1 re f\n' % (random.randrange(612), random.randrange(792)) for _ in range(3_000_000))
save('hang-render-ops', 'render-hang', '3,000,000 filled rects in one content stream (Flate)',
     build(page_doc(flate(c), content_extra=b'/Filter /FlateDecode')))
del c
save('hang-render-type3-self', 'render-hang', 'a Type3 glyph that shows itself',
     build(page_doc(b'BT /T3 12 Tf 72 700 Td (a) Tj ET', b'/Font << /T3 5 0 R >>',
                    more={5: b'<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] '
                             b'/CharProcs << /a 6 0 R >> /Encoding << /Differences [97 /a] >> /FirstChar 97 /LastChar 97 '
                             b'/Widths [1000] /Resources << /Font << /T3 5 0 R >> >> >>',
                          6: stream(b'1000 0 d0 0 0 1000 1000 re f BT /T3 1 Tf (a) Tj ET')})))

# ---------------------------------------------------------------- Crashes (stack, decoders, fonts)
save('crash-nested-arrays-content', 'crash', 'content operand nested 1,000,000 arrays deep',
     build(page_doc(b'[' * 1_000_000 + b']' * 1_000_000 + b' TJ')))
save('crash-nested-dicts-object', 'crash', 'page /Resources nested 500,000 dicts deep (parsed at Open)',
     build(page_doc(HELLO, F1 + b' /Deep ' + b'<< /A ' * 500_000 + b'1' + b' >>' * 500_000, more=F1OBJ)))
save('crash-q-depth', 'crash', '2,000,000 q without Q', build(page_doc(b'q ' * 2_000_000 + b'0 g 0 0 9 9 re f')))
for name, filt, data, what in [
    ('crash-jbig2-garbage', b'/JBIG2Decode', bytes(random.randrange(256) for _ in range(4096)), 'JBIG2 image of random bytes'),
    ('crash-jpx-garbage', b'/JPXDecode', b'\xff\x4f\xff\x51' + bytes(random.randrange(256) for _ in range(4096)),
     'JPX image: SOC/SIZ markers then random bytes'),
    ('crash-ccitt-garbage', b'/CCITTFaxDecode /DecodeParms << /K -1 /Columns 1073741824 /Rows 4 >>',
     bytes(random.randrange(256) for _ in range(4096)), 'CCITT G4 image, 2^30 columns, random bytes'),
    ('crash-lzw-garbage', b'/LZWDecode', bytes(random.randrange(256) for _ in range(4096)), 'LZW image of random bytes'),
]:
    save(name, 'crash', what,
         build(page_doc(b'q 612 0 0 792 0 0 cm /Im0 Do Q', b'/XObject << /Im0 5 0 R >>',
                        more={5: stream(data, b'/Type /XObject /Subtype /Image /Width 512 /Height 512 '
                                              b'/ColorSpace /DeviceGray /BitsPerComponent 1 /Filter ' + filt)})))
for name, key, sub in [('crash-font-ttf-garbage', b'FontFile2', b'TrueType'), ('crash-font-cff-garbage', b'FontFile3', b'Type1')]:
    extra = b'/Subtype /Type1C' if key == b'FontFile3' else b''
    save(name, 'crash', f'embedded {key.decode()} of random bytes, text shown with it',
         build(page_doc(b'BT /F1 24 Tf 72 700 Td (Hello garbage font) Tj ET', b'/Font << /F1 5 0 R >>',
                        more={5: b'<< /Type /Font /Subtype /%s /BaseFont /Junk /FirstChar 32 /LastChar 126 /Widths [%s] '
                                 b'/FontDescriptor 6 0 R >>' % (sub, b' '.join([b'500'] * 95)),
                              6: b'<< /Type /FontDescriptor /FontName /Junk /Flags 32 /FontBBox [0 0 1000 1000] '
                                 b'/ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 /%s 7 0 R >>' % key,
                              7: stream(bytes(random.randrange(256) for _ in range(20000)), extra)})))
save('crash-image-overflow', 'crash', 'image Width 2^31-1, Height 2, 16 bits per component',
     build(page_doc(b'q 612 0 0 792 0 0 cm /Im0 Do Q', b'/XObject << /Im0 5 0 R >>',
                    more={5: stream(b'\x00' * 64, b'/Type /XObject /Subtype /Image /Width 2147483647 /Height 2 '
                                                  b'/ColorSpace /DeviceRGB /BitsPerComponent 16')})))

# ---------------------------------------------------------------- Oversized frames
save('oversize-14400', 'oversize', 'MediaBox 14400 x 14400 pt (PDF max): 28800^2 x 4 B = 3.1 GiB at 2x unclamped',
     build(page_doc(HELLO, F1, b'[0 0 14400 14400]', more=F1OBJ)))
save('oversize-userunit', 'oversize', 'MediaBox 14400 pt with /UserUnit 75000',
     build(page_doc(HELLO, F1, b'[0 0 14400 14400]', b'/UserUnit 75000', more=F1OBJ)))
save('oversize-mediabox-1e7', 'oversize', 'MediaBox 10,000,000 pt a side (beyond PDF\'s limit)',
     build(page_doc(HELLO, F1, b'[0 0 10000000 10000000]', more=F1OBJ)))
save('oversize-thin', 'oversize', 'MediaBox 14400 x 1 pt: a sliver',
     build(page_doc(HELLO, F1, b'[0 0 14400 1]', more=F1OBJ)))

# ---------------------------------------------------------------- Bad sizes
for name, mb, extra, what in [
    ('size-zero', b'[0 0 0 0]', b'', 'MediaBox [0 0 0 0]'),
    ('size-negative', b'[0 0 -612 -792]', b'', 'MediaBox [0 0 -612 -792]'),
    ('size-inf', b'[0 0 ' + b'9' * 400 + b' 792]', b'', 'MediaBox width: a 400-digit number (inf as f32/f64)'),
    ('size-not-number', b'[0 0 /Wide (tall)]', b'', 'MediaBox of a name and a string'),
    ('size-short', b'[612]', b'', 'MediaBox with one number'),
    ('size-tiny', b'[0 0 0.001 0.001]', b'', 'MediaBox 0.001 pt a side: a 0x0 raster'),
    ('size-rotate-odd', b'[0 0 612 792]', b'/Rotate 45', '/Rotate 45'),
    ('size-rotate-huge', b'[0 0 612 792]', b'/Rotate 900000000090', '/Rotate 900000000090'),
    ('size-cropbox-outside', b'[0 0 612 792]', b'/CropBox [5000 5000 6000 6000]', 'CropBox outside the MediaBox'),
    ('size-userunit-zero', b'[0 0 612 792]', b'/UserUnit 0', '/UserUnit 0'),
]:
    save(name, 'bad-sizes', what, build(page_doc(HELLO, F1, mb, extra, more=F1OBJ)))
objs = page_doc(HELLO, F1, more=F1OBJ)
objs[3] = objs[3].replace(b'/MediaBox [0 0 612 792] ', b'')
save('size-missing', 'bad-sizes', 'no MediaBox anywhere', build(objs))

# ---------------------------------------------------------------- Malformed xref / streams
base = build(page_doc(HELLO, F1, more=F1OBJ))
real = REPORT
save('mal-truncated-60', 'malformed', 'a 40-page report cut at 60%', real[:len(real) * 6 // 10])
save('mal-truncated-head', 'malformed', 'a 40-page report cut at 4 KiB', real[:4096])
d = bytearray(base)
i = d.rfind(b'xref\n')
xr = d[i:].split(b'trailer')[0]
fixed = b'\n'.join(l if not l.endswith(b' n ') else b'%010d 00000 n ' % (int(l[:10]) + 7) for l in xr.split(b'\n'))
save('mal-xref-offsets', 'malformed', 'every xref offset 7 bytes off', bytes(d[:i]) + fixed + bytes(d[i + len(xr):]))
save('mal-no-xref', 'malformed', 'no xref, no trailer', build(page_doc(HELLO, F1, more=F1OBJ), xref=False))
for name, cextra, what in [
    ('mal-length-huge', b'/Length 999999999', 'content /Length 999,999,999'),
    ('mal-length-negative', b'/Length -5', 'content /Length -5'),
]:
    objs = page_doc(HELLO, F1, more=F1OBJ)
    objs[4] = b'<< %s >>\nstream\n%s\nendstream' % (cextra, HELLO)
    save(name, 'malformed', what, build(objs))
d = build(page_doc(HELLO, F1, more=F1OBJ))
d = d.replace(b'endstream', b'')
save('mal-no-endstream', 'malformed', 'a stream without endstream', d)
# An xref stream with absurd /W and /Index.
for name, w, idx, what in [('mal-xrefstm-w', b'[8 8 8]', b'[0 6]', 'xref stream /W [8 8 8]'),
                           ('mal-xrefstm-index', b'[1 4 2]', b'[0 2000000000]', 'xref stream /Index [0 2e9]')]:
    objs = page_doc(HELLO, F1, more=F1OBJ)
    body = bytearray(b'%PDF-1.7\n')
    offs = {}
    for n in sorted(objs):
        offs[n] = len(body)
        body += b'%d 0 obj\n' % n + objs[n] + b'\nendobj\n'
    rows = b''.join(b'\x01' + struct.pack('>I', offs.get(n, 0)) + b'\x00\x00' for n in range(6))
    x = len(body)
    body += b'6 0 obj\n' + stream(rows, b'/Type /XRef /Size 7 /W %s /Index %s /Root 1 0 R' % (w, idx)) + b'\nendobj\n'
    body += b'startxref\n%d\n%%%%EOF\n' % x
    save(name, 'malformed', what, bytes(body))
# The page lives in an object stream that claims 1,000,000 objects and a /First past its end.
objs = page_doc(HELLO, F1, more=F1OBJ)
page = objs.pop(3)
hdr = b'3 0 '
objs[6] = stream(hdr + page, b'/Type /ObjStm /N 1000000 /First 99999')
body = bytearray(b'%PDF-1.7\n')
offs = {}
for n in sorted(objs):
    offs[n] = len(body)
    body += b'%d 0 obj\n' % n + objs[n] + b'\nendobj\n'
offs[7] = len(body)
rows = b''
for n in range(8):
    if n == 0:
        rows += b'\x00' + struct.pack('>I', 0) + b'\xff\xff'
    elif n == 3:
        rows += b'\x02' + struct.pack('>I', 6) + b'\x00\x00'
    else:
        rows += b'\x01' + struct.pack('>I', offs[n]) + b'\x00\x00'
body += b'7 0 obj\n' + stream(rows, b'/Type /XRef /Size 8 /W [1 4 2] /Root 1 0 R') + b'\nendobj\n'
body += b'startxref\n%d\n%%%%EOF\n' % offs[7]
save('mal-objstm', 'malformed', 'the page in an object stream claiming /N 1,000,000 with /First past its end', bytes(body))
save('mal-garbage-header', 'malformed', '1 KiB of junk before %PDF', bytes(random.randrange(256) for _ in range(1024)) + base)
save('mal-random', 'malformed', '%PDF-1.7 then 1 MiB of random bytes', b'%PDF-1.7\n' + random.randbytes(1 << 20))
save('mal-empty', 'malformed', 'zero bytes', b'')
save('mal-header-only', 'malformed', '%PDF-1.4 and %%EOF only', b'%PDF-1.4\n%%EOF\n')
save('mal-encrypt-unknown', 'malformed', '/Encrypt with /Filter /Bogus /V 99',
     build(page_doc(HELLO, F1, more={**F1OBJ, 6: b'<< /Filter /Bogus /V 99 /R 99 /O (x) /U (y) /P -4 >>'}),
           trailer=b'/Encrypt 6 0 R /ID [<00> <00>]'))
z = bytearray(flate(HELLO * 200))
z[len(z) // 2:len(z) // 2 + 16] = b'\xff' * 16
save('mal-flate-corrupt', 'malformed', 'Flate content corrupted halfway', build(page_doc(bytes(z), F1, more=F1OBJ,
                                                                                   content_extra=b'/Filter /FlateDecode')))

with open(os.path.join(OUT, 'index.tsv'), 'w') as f:
    for r in INDEX:
        f.write('%s\t%s\t%s\t%d\n' % r)
print(len(INDEX), 'files in', OUT)
