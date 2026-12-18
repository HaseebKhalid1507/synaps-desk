#!/usr/bin/env python3
"""Seeds for fuzz_targets/reply.rs: well-formed replies to well-formed
requests, so the fuzzer starts past the header checks. The input's layout:
byte 0, the number of requests less one (mod 8); byte 1, the read step;
19 bytes per request (kind mod 4: Hello, Open, Render, Close; req, doc,
gen, page as u32 mod 4; the box's w and h, 1 + byte mod 16); then the
helper's stream."""
import os, struct

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, 'corpus')


def ask(kind, req=0, doc=0, gen=0, page=0, w=1, h=1):
    return bytes([kind]) + struct.pack('<IIII', req, doc, gen, page) + bytes([w - 1, h - 1])


def frame(kind, payload):
    return struct.pack('<I', len(payload)) + kind.encode() + payload


def hello():
    return frame('h', struct.pack('<HBBIB3sQQ', 1, 1, 0, 0x38, 0, b'\0\0\0', 0, 0))


def doc(req, d, g, sizes, flags=0):
    return frame('d', struct.pack('<IIIII', req, d, g, len(sizes), flags) + b''.join(struct.pack('<ff', *s) for s in sizes))


def pixels(req, d, g, page, w, h, flags=0):
    return frame('p', struct.pack('<IIIIHHI', req, d, g, page, w, h, flags) + bytes(range(256)) * (w * h * 4 // 256) + bytes(w * h * 4 % 256))


def error(req, d, g, op, code):
    return frame('e', struct.pack('<IIIBH', req, d, g, op, code))


def closed(req):
    return frame('x', struct.pack('<I', req))


def seed(name, asks, stream, step=0):
    with open(os.path.join(OUT, name), 'wb') as f:
        f.write(bytes([len(asks) - 1, step]) + b''.join(asks) + stream)


os.makedirs(OUT, exist_ok=True)
nan = struct.unpack('<f', b'\0\0\xc0\x7f')[0]
seed('hello', [ask(0)], hello())
seed('open', [ask(1, 1, 0, 1)], doc(1, 0, 1, [(612.0, 792.0), (842.0, 595.0)], 0b101))
seed('open-nan', [ask(1, 1, 0, 1)], doc(1, 0, 1, [(612.0, 792.0), (nan, 792.0)]))
seed('open-error', [ask(1, 2, 1, 3)], error(2, 1, 3, 1, 2))
seed('render', [ask(2, 3, 1, 2, 3, 4, 4)], pixels(3, 1, 2, 3, 4, 4, 0x81), 7)
seed('render-error', [ask(2, 3, 1, 2, 3, 4, 4)], error(3, 1, 2, 2, 8))
seed('close', [ask(3, 1)], closed(1))
seed('session', [ask(0), ask(1, 1, 0, 1), ask(2, 2, 0, 1, 0, 16, 16), ask(3, 3)],
     hello() + doc(1, 0, 1, [(612.0, 792.0)]) + pixels(2, 0, 1, 0, 16, 16) + closed(3), 13)
print(len(os.listdir(OUT)), 'seeds')
