# Audition factory presets

`extract.py` writes `crates/engine/src/factory_presets.xml` from an Adobe Audition 13.0 install:

```
uv run --with unicorn --with capstone python extract.py "C:/Program Files/Adobe/Adobe Audition 2020" ../../crates/engine/src/factory_presets.xml
```

- Studio Reverb, Hard Limiter, Amplify, Parametric Equalizer, Dynamics Processing (dvaaudiofilters.dll) and Delay (AuAudioComponents.dll) keep their presets in `.data` tables: an 8-byte pointer to the preset's name string, then the plugin's parameter values. The EQ applies its row with `setParameter(i, row[i])` for 45 parameters; slopes stored as counts (>= 1) are written as count / 10, the form a session stores. EQ frequencies in the table are normalized at 44.1 kHz; Audition converts them to the session rate when a preset is chosen. Dynamics Processing cutoffs go in unconverted.
- Single-band Compressor, Dynamics, DeEsser, Multiband Compressor and Mastering build their presets in a static initialiser. `emu.py` runs it in unicorn and logs its writes; the struct fields map to parameters as each effect's `SetFactoryPreset` does (read from its disassembly).
- Amplify rows hold 35 parameters in the order of the DLL's Amplify parameter names: Channel Count (channels / 32), Link Sliders, 32 channel gains (dB = 144 v - 96), Link Keyframes.
- Hard Limiter rows hold 7 parameters in the order Audition 13 saves them under component `e0b23f05-...`: Maximum Amplitude, Input Boost, Look-Ahead Time, Release Time, Link Channels, Decay to Ceiling, Limit True Peak. Only True Peak sets the last one.
- DeReverb's two presets are 4-float vectors in `.rdata`.
- Each preset is written as a `.sesx` `<component>`, so FM Studio converts it with the session import code. `source` names the DLL and the address of the row or struct.

`racks.py` writes `crates/engine/src/factory_rack_presets.xml` from Audition's `EffectPresets.xml` (the Effects Rack presets under `EffectsRackPresetID`):

```
python3 racks.py EffectPresets.xml ../../crates/engine/src/factory_rack_presets.xml
```

- Only racks whose every slot is an effect the session import maps (`IMPORTED`) are written. Each slot becomes a `.sesx`-shaped `<component>` (`ParamList` as parameters, `ChunkData` as `presetChunkData`, `EffectPower` as `powered`), and the rack keeps its input and output gain. FM Studio ships a rack only when every slot converts and the input gain is 1; the output gain becomes the rack output gain (linear, converted to dB, within -60..+15 dB).
- EQ slopes stored as counts are written as count / 10, as for the effect presets.
- Rack EQ frequencies are normalized at the rate of the session the rack was saved from, which the file does not record. `eqRate` is the rate (44.1 or 48 kHz) at which the band frequencies come out as whole hertz: the "(flat)" racks give Full Reset's 40 / 50 / 200 / 800 / 3200 / 12800 Hz at 44.1 kHz, and Radio Announcer Voice gives 120 / 50 / 200 / 800 / 3200 / 12800 Hz at 48 kHz.
