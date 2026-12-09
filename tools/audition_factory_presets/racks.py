import sys
import xml.etree.ElementTree as ET
from xml.sax.saxutils import quoteattr

PRESETS = sys.argv[1]; OUT = sys.argv[2]
EQ = '8edcd326-33de-4a4d-985b-f1bf48ed1427'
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
    gains = f'inputGain="{data["RackInputGain"].text}" outputGain="{data["RackOutputGain"].text}" eqRate="{eq_rate(slots)}"'
    body = ''.join(slot(s) for s in slots if s['EffectID'].text)
    out.append(f'  <rack name={quoteattr(name)} {gains}>\n{body}  </rack>\n')

with open(OUT, 'w', encoding='utf8', newline='\n') as f:
    f.write('<factoryRackPresets source="Adobe Audition 13.0.0.519 EffectPresets.xml">\n' + ''.join(out) + '</factoryRackPresets>\n')
print(len(out), 'rack presets')
