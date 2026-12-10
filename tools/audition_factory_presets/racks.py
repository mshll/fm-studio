import sys
import xml.etree.ElementTree as ET
from xml.sax.saxutils import quoteattr

PRESETS = sys.argv[1]; OUT = sys.argv[2]
EQ = '8edcd326-33de-4a4d-985b-f1bf48ed1427'
IMPORTED = {
    EQ,
    '1eee85a7-3087-439e-906d-dc6204330e25',  # Dynamics
    '57c2006b-d675-40bc-a1aa-f7764ef79959',  # Hard Limiter
    'e0b23f05-f1a7-4ef7-9b50-7ec3e3002058',  # Hard Limiter (Audition 13)
    '5e85f068-b39d-4c63-9912-2030f6f0041e',  # Delay
    '3981e750-c8ae-40a2-889f-41a01c7efa03',  # Multiband Compressor
    'ffbe710f-cd69-4139-ad26-65603616d9d4',  # DeEsser
    '7ea99d31-ca8f-454f-acd7-81a258efb336',  # Studio Reverb
    '094e8ed0-1fcc-4bec-ac4a-b358c4ce1f27',  # Mastering
    'f76dad9c-77da-477a-9939-eefefc5c23bd',  # Dynamics Processing
    'aeb0b5ea-5024-4f02-8097-81f8fd7aba92',  # DeReverb
    'f14fee7d-fe5f-4202-b790-f53209e56411',  # Amplify
}
f32 = lambda v: '%.9g' % v


def pairs(node):
    return {p.find('key').text: next(c for c in p if c.tag != 'key') for p in node.findall('prop.pair')}


def saved_rate(values):
    def miss(rate):
        span = rate / 2 - 20
        return sum(abs(x - round(x)) for x in (20 + values[i] * span for i in (0, 2, 4, 8, 12, 16, 20)))
    return min((44100, 48000), key=miss)


def eq_rate(slots):
    eqs = [[float(v.text) for v in pairs(s['EffectSettings'])['ParamList'].findall('float')] for s in slots if s['EffectID'].text == EQ]
    return saved_rate(eqs[0]) if eqs else 44100


def slot(s):
    effect_id = s['EffectID'].text or ''
    settings = pairs(s['EffectSettings'])
    name = s['DisplayName'].text
    power = 'true' if s['EffectPower'].tag == 'true' else 'false'
    body = ''
    if 'ParamList' in settings:
        values = [float(v.text) for v in settings['ParamList'].findall('float')]
        if effect_id == EQ:
            values = [v / 10 if i in (39, 42) and v >= 1 else v for i, v in enumerate(values)]
        body = ''.join(f'<parameter index="{i}" parameterValue="{f32(v)}"/>' for i, v in enumerate(values))
    if 'ChunkData' in settings:
        body += f'<presetChunkData>{settings["ChunkData"].text}</presetChunkData>'
    return f'    <component componentID="{effect_id}" name={quoteattr(name)} powered="{power}">{body}</component>\n'


root = pairs(ET.parse(PRESETS).getroot().find('prop.list'))
racks = pairs(pairs(root['EffectsRackPresetID'])['Presets'])
out = []
for name, preset in racks.items():
    data = pairs(pairs(preset)['CustomData'])
    effects = pairs(data['EffectsList'])
    slots = [pairs(effects[k]) for k in sorted(effects, key=lambda k: int(k.split('_')[1]))]
    slots = [s for s in slots if s['EffectID'].text]
    if any(s['EffectID'].text not in IMPORTED for s in slots):
        continue
    gains = f'inputGain="{data["RackInputGain"].text}" outputGain="{data["RackOutputGain"].text}" eqRate="{eq_rate(slots)}"'
    body = ''.join(slot(s) for s in slots)
    out.append(f'  <rack name={quoteattr(name)} {gains}>\n{body}  </rack>\n')

with open(OUT, 'w', encoding='utf8', newline='\n') as f:
    f.write('<factoryRackPresets source="Adobe Audition 13.0.0.519 EffectPresets.xml">\n' + ''.join(out) + '</factoryRackPresets>\n')
print(len(out), 'of', len(racks), 'rack presets')
