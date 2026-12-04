# Design

- **Scene**: one person at a desk, long sessions, studio monitors and an audio interface. Dark, as in Audition, so the waveform carries the screen.
- **Colour**: restrained. Grey neutrals; green waveform; red marks the playhead and the running time. Danger text only for errors.
- **Type**: Inter. Tabular figures for every time and number.
- **Density**: compact. Toolbar 44, ruler 24, status 26; the waveform takes the rest.
- **Layout**: toolbar (open, transport, time, zoom) / ruler / waveform lanes / status bar (file, selection start/end/duration, format, device). Audition's arrangement, fewer panels.
- **Signature**: the waveform against the time ruler, with the selection band and playhead on the same axis.
- **Not like**: Audition's crowded panel dock.

## Tokens

`crates/app/src/theme.rs`. Colours are written as sRGB bytes and converted to Rune's linear colour.

## Decisions

- Audition shortcuts and mouse behaviour, so 20 years of habit carry over (user's choice).
