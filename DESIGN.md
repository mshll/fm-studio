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
- Edits are non-destructive: each edit builds a new Session (clip ranges over the immutable decoded sources) and undo/redo swap whole snapshots. Silence is a clip with no source, so it costs no sample memory. No undo limit beyond memory.
- Undo restores the selection that was active before the edit; redo restores the one active when undo was pressed.
- After Delete or Cut the cursor sits at the start of the removed range with nothing selected. After Paste the pasted audio is selected. Silence keeps the selection.
- The clipboard is internal and outlives the open file, so audio copied from one file pastes into the next. Paste refuses a clipboard at another sample rate (no resampling yet); differing channel counts map by channel index modulo the source count.
- Ctrl+S overwrites the opened WAV, as Audition does: a temp file in the same folder, flushed to disk, then renamed over the original. A non-WAV source makes Ctrl+S act as Save As, defaulting to `<name>.wav` beside it. Saves run on a background thread; the snapshot written is the one marked saved, so edits made during a save stay unsaved.
- Save keeps the source WAV's bit depth; new and non-WAV saves default to 24-bit. 16-bit saves get TPDF dither, except samples already on the 16-bit grid, so an unedited 16-bit file saves sample-identical instead of gaining noise on every save. Float saves are not clipped.
- Unsaved state: the window title gains `*` after the file name, and the Save button dims when there is nothing to save. Closing the window or opening another file with unsaved changes asks Save / Don't Save / Cancel.
- Narrow windows hide the zoom group below 880 pt and the time readout below 760 pt so the edit buttons stay reachable at the 640 pt minimum.
- The update line sits on the right of the status bar: "FM Studio x.y.z is ready" and a "Restart to update" button.
- Narrow windows shorten the update line. With no selection: note and button at 760 pt or more, button only below 760 pt. With a selection shown: note and button at 1100 pt or more, button only from 960 to 1100 pt, hidden below 960 pt.
- One window, one process (Rune `single_instance`): a later launch or "Open with" hands its file to the running window through the usual Save prompt. Velopack stops every process in the install folder when it applies an update, so a second process could lose unsaved edits.
- Updates never apply at startup. They apply only when the user clicks "Restart to update", after the usual Save prompt for unsaved edits.
- Icon: green waveform bars and a red playhead on the dark ground. Sizes 16, 20, 24 and 32 are hand-drawn variants. Sources and the render command are in `docs/icon`.
