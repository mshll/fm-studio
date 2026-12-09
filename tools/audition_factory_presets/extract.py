"""Extract Adobe Audition 13.0 factory presets for FM Studio's built-in effects.

Reads dvaaudiofilters.dll and AuAudioComponents.dll from the Audition install and writes
each preset as a .sesx <component> (the form Audition stores in a session), so FM Studio
converts it with the same code as an imported session.

Table presets (Studio Reverb, Hard Limiter, Amplify, Parametric Equalizer, Dynamics
Processing, Delay) are rows of an 8-byte name pointer and the plugin's parameter values.
The other effects build their presets in a static initialiser; it is emulated with unicorn
and the struct fields are mapped to parameters as each SetFactoryPreset function does.

usage: uv run --with unicorn --with capstone python extract.py <Audition dir> <out.xml>
"""
import base64, re, struct, subprocess, sys, json, os
from xml.sax.saxutils import quoteattr
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pe import PE

AU = sys.argv[1]; OUT = sys.argv[2]
FILTERS = os.path.join(AU, 'dvaaudiofilters.dll'); COMPONENTS = os.path.join(AU, 'AuAudioComponents.dll')
f32 = lambda v: '%.9g' % v

def table(path, group, size):
    p = PE(path); d = p.d; names = {}
    for m in re.finditer(rb'\$\$\$/[A-Za-z]+/' + group.encode() + rb'Presets/([^=\0]*)=([^\0]*)', d):
        names[p.off2va(m.start())] = m.group(2).decode('latin1')
    first = min(d.find(struct.pack('<Q', va)) for va in names)
    rows, o = [], first
    while True:
        va = struct.unpack_from('<Q', d, o)[0]
        if va not in names: break
        rows.append((names[va], list(struct.unpack_from('<%df' % ((size - 8) // 4), d, o + 8)), hex(p.off2va(o))))
        o += size
    return rows

def emulated(path, xref):
    out = subprocess.run([sys.executable, '-I', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'emu.py'), path, xref], capture_output=True, text=True, check=True).stdout
    ev = json.loads(out)['events']; mem = {}
    for e in ev:
        if e[0] == 'w':
            _, a, sz, v = e
            for k in range(sz): mem[a + k] = (v >> (8 * k)) & 0xff
    names = [(e[1], e[2]) for e in ev if e[0] == 'name']
    stride = names[1][0] - names[0][0]
    recs = []
    for a, n in names:
        raw = bytes(mem.get(a + k, 0) for k in range(stride))
        recs.append((n, raw, hex(a)))
    return recs

F = lambda raw, off: struct.unpack_from('<f', raw, off)[0]
I = lambda raw, off: struct.unpack_from('<i', raw, off)[0]
B = lambda raw, off: raw[off]

def component(effect, name, source, params=None, chunk=None, cid=None):
    if name == '(Default)': return ''
    attrs = (f' componentID="{cid}"' if cid else f' effect="{effect}"') + f' name={quoteattr(effect)} presetName={quoteattr(name)} source="{source}"'
    body = ''.join(f'<parameter index="{i}" parameterValue="{f32(v)}"/>' for i, v in enumerate(params or []))
    if chunk is not None: body += f'<presetChunkData>{base64.b64encode(chunk).decode()}</presetChunkData>'
    return f'  <component{attrs}>{body}</component>\n'

def header(tag): return bytes([tag, 0x20]) + b'nafetS'

out = []
dll = 'dvaaudiofilters.dll'
for name, row, at in table(FILTERS, 'StudioReverb', 64):
    out.append(component('Studio Reverb', name, f'{dll} {at}', row[:13], cid='7ea99d31-ca8f-454f-acd7-81a258efb336'))
for name, row, at in table(FILTERS, 'HardLimiter', 40):
    out.append(component('Hard Limiter', name, f'{dll} {at}', row[:5], cid='57c2006b-d675-40bc-a1aa-f7764ef79959'))
for name, row, at in table(FILTERS, 'Amplify', 152):
    out.append(component('amplify', name, f'{dll} {at}', [row[2] * 144 - 96]))
for name, row, at in table(FILTERS, 'ParametricEQ', 192):
    row = [v / 10 if i in (39, 42) and v >= 1 else v for i, v in enumerate(row[:45])]
    out.append(component('Parametric Equalizer', name, f'{dll} {at}', row, cid='8edcd326-33de-4a4d-985b-f1bf48ed1427'))
for name, row, at in table(FILTERS, 'Dynamics', 136):
    out.append(component('Dynamics Processing', name, f'{dll} {at}', row[:32], cid='f76dad9c-77da-477a-9939-eefefc5c23bd'))
for name, row, at in table(COMPONENTS, 'Delay', 40):
    out.append(component('Delay', name, f'AuAudioComponents.dll {at}', row[:8], cid='5e85f068-b39d-4c63-9912-2030f6f0041e'))

for n, r, at in emulated(FILTERS, '0x180013966'):
    out.append(component('compressor', n, f'{dll} {at}', [F(r, 0x28), F(r, 0x2c), F(r, 0x30), F(r, 0x34), F(r, 0x24)]))
for n, r, at in emulated(FILTERS, '0x1800120ff'):
    ch = struct.pack('<I', 18)
    for on, first, count in ((0x20, 0x24, 4), (0x34, 0x38, 5), (0x4c, 0x50, 2), (0x58, 0x5c, 2)):
        ch += bytes([B(r, on)]) + struct.pack('<%df' % count, *(F(r, first + 4 * k) for k in range(count)))
    out.append(component('Dynamics', n, f'{dll} {at}', chunk=ch, cid='1eee85a7-3087-439e-906d-dc6204330e25'))
for n, r, at in emulated(FILTERS, '0x180004ea5'):
    ch = header(0x07) + struct.pack('<I7f', 7, F(r, 0x24), 100, 100, F(r, 0x28), F(r, 0x2c), float(B(r, 0x30)), float(I(r, 0x20)))
    out.append(component('DeEsser', n, f'{dll} {at}', chunk=ch, cid='ffbe710f-cd69-4139-ad26-65603616d9d4'))
for n, r, at in emulated(FILTERS, '0x180010fb0'):
    p = [0.0] * 58
    for k in range(4): p[24 + k] = float(B(r, 0x20 + k) != 0); p[28 + k] = float(B(r, 0x24 + k) != 0)
    p[52] = float(B(r, 0x28) != 0); p[0] = F(r, 0x2c)
    p[33], p[34], p[35] = F(r, 0x30), F(r, 0x34), F(r, 0x38)
    for k in range(20): p[1 + k] = F(r, 0x3c + 4 * k)
    p[47], p[48], p[50], p[51] = F(r, 0x8c), F(r, 0x90), F(r, 0x94), F(r, 0x98)
    p[57] = float(I(r, 0x9c))
    ch = bytes([0x02, 0x20]) + b'nafetS' + struct.pack('<I58f', 58, *p)
    out.append(component('Multiband Compressor', n, f'{dll} {at}', chunk=ch, cid='3981e750-c8ae-40a2-889f-41a01c7efa03'))
for n, r, at in emulated(FILTERS, '0x18000c7f3'):
    ch = header(0x07) + struct.pack('<I', 18) + bytes([1, 0, 0, 0])
    for b in range(3):
        ch += struct.pack('<3f', F(r, 0x24 + 4 * b), F(r, 0x30 + 4 * b), F(r, 0x3c + 4 * b)) + bytes([B(r, 0x20 + b)])
    ch += struct.pack('<5f', *(F(r, 0x48 + 4 * k) for k in range(5))) + bytes([I(r, 0x5c)]) + bytes(3)
    out.append(component('Mastering', n, f'{dll} {at}', chunk=ch, cid='094e8ed0-1fcc-4bec-ac4a-b358c4ce1f27'))
p = PE(FILTERS)
for n, va in (('(Default)', 0x1800f60a0), ('Heavy Reverb Reduction', 0x1800f60b0), ('Light Reverb Reduction', 0x1800f6090)):
    v = struct.unpack_from('<4f', p.d, p.va2off(va))
    ch = header(0x02) + struct.pack('<I7f', 7, *v, 0, 0, 0)
    out.append(component('DeReverb', n, f'{dll} {hex(va)}', chunk=ch, cid='aeb0b5ea-5024-4f02-8097-81f8fd7aba92'))

with open(OUT, 'w', encoding='utf8', newline='\n') as f:
    f.write('<factoryPresets source="Adobe Audition 13.0.0.519">\n' + ''.join(out) + '</factoryPresets>\n')
print(sum(1 for c in out if c), 'presets')
