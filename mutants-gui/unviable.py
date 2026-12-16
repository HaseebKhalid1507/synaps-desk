#!/usr/bin/env python3
# Map compile errors (cargo --message-format short) in the instrumented tree to the mutants whose arms
# hold them. Usage: unviable.py <log>  -> the mutant indices, comma-separated
import os, re, sys
W = os.path.expanduser(os.environ.get('MUTW', '.'))
ks = set(); bad = []
for l in open(sys.argv[1]):
    m = re.match(r'(crates/[^:]+\.rs):(\d+):\d+: error', l)
    if not m: continue
    lines = open(os.path.join(W, m.group(1))).read().split('\n')
    i = int(m.group(2)) - 1
    while i >= 0 and not re.match(r'\s*Some\((\d+)\) => \{$', lines[i]):
        if re.match(r'\s*match crate::mutant::active\(\) \{$', lines[i]): i = -1; break
        i -= 1
    if i < 0: bad.append(l.strip()); continue
    ks.add(int(re.match(r'\s*Some\((\d+)\)', lines[i]).group(1)))
for b in bad: print('UNMAPPED', b, file=sys.stderr)
print(','.join(map(str, sorted(ks))))
