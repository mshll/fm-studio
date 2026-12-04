# FM Studio: lightweight audio editor

For one user: 20+ years on Adobe Audition. Voice/podcast/radio, restoration, music. Windows, ASIO interface. English UI. Audition shortcuts.

## Architecture

- `crates/engine` (`fm-studio-engine`): no UI dependency. Decode (symphonia), peak pyramid, session model (tracks, clips), mixer, cpal player. Tested by offline render.
- `crates/app` (`fm-studio`): Rune UI. `editor.rs` viewport/selection math (tested), `app.rs` state and actions, `view.rs` layout, `wave.rs` waveform shape, `theme.rs` tokens.
- `crates/app/src/update.rs`: Velopack startup hooks (install, update, uninstall), background update check and download.
- `crates/app/src/assoc.rs`: HKCU "Open with" registration for the audio file types; removed on uninstall.
- One non-destructive edit model (clips over immutable sources) serves both the waveform and multitrack views.
- Audio thread: no allocation, locks or file I/O. Snapshots go in over an `rtrb` queue; old snapshots come back to the UI thread to drop.

## Milestones

- [x] 0. Spike: Rune draws a 1-hour waveform with zoom/scroll; WASAPI output plays (input and duplex not spiked)
- [x] 1a. Open (dialog, drop, CLI arg), play/stop, draw, select, zoom, scroll
- [ ] 1b. Memory: samples on disk (memory-mapped f32 cache) instead of RAM
- [x] 2. Edits on selection: cut, copy, paste, delete, silence, undo/redo, save WAV
- [ ] 3. Record (stream to disk while recording), input meter, device picker
- [ ] 4. Multitrack view: tracks, clips, move/trim, volume/pan/mute/solo, mixdown
- [ ] 5. Built-in effects: EQ, compressor, normalize, fades, amplify
- [ ] 6. Export MP3/FLAC/OGG; M4A needs an AAC encoder (check first)
- [ ] 7. Noise reduction (Audition-style noise print)
- [ ] 8. `.sesx` import
- [ ] 9. VST3 hosting behind the effect trait
- [x] Release: installer (Velopack, per-user), background updates, Open with registration, icon, static CRT
- [ ] ASIO: the `asio` feature only enables cpal's ASIO backend; `Player` still opens the default (WASAPI) host. Needs host selection, LLVM (`LIBCLANG_PATH`) to build, and the interface to test

## Shortcuts (Audition defaults, done so far)

Space play/stop · Home/End cursor to start/end · Ctrl+A select all · Esc deselect · `=` / `-` zoom in/out · Ctrl+O open · mouse wheel zooms at pointer, Shift+wheel scrolls · Ctrl+X cut · Ctrl+C copy · Ctrl+V paste (inserts at cursor, replaces selection) · Del delete · Ctrl+Z undo · Ctrl+Shift+Z redo · Ctrl+S save · Ctrl+Shift+S save as. Silence: toolbar only

## Measured (this PC: RTX 4070 Ti, 16 threads, 32 GB)

| What | Value |
|---|---|
| Window shown, release, empty | 357 ms |
| Private memory, release, empty | 168 MB |
| Decode + peaks, 10 min stereo 48 kHz WAV | 141 ms |
| Decode + peaks, 1 h stereo 48 kHz WAV | 963 ms |
| Private memory with 1 h file open | 1,546 MB (1,382 MB is f32 samples) |
| Peak columns for one 2560 px view | 19 µs |
| Frame CPU during playback, release + `tooling`, 2x scale | p50 0.24 ms, p99 0.78 ms (was 37 ms before the live playhead) |
| Frame CPU while wheel-zooming a 1 h file, release, 2x | p50 0.26 ms, p95 1.2 ms, max 33 ms |
| Decode + peaks, 1 min FLAC | 33 ms |
| Delete + history commit on a 1 h stereo session (mean of 500) | 5.6 µs |
| Undo (mean of 500) | 0.01 µs |
| Waveform columns, 2560 px, 1 h stereo, unedited (was 18 µs before edits) | 35 µs |
| Waveform columns, 2560 px, whole-file zoom, after 500 deletes | 77 µs |
| Save 10 min stereo 48 kHz WAV: 16-bit / 24-bit / float | 504 / 564 / 350 ms |
| Save 1 h stereo 48 kHz 24-bit WAV (background thread) | 3.3 s |
| Frame CPU during playback after an edit, release + `tooling`, 2x | p50 0.25 ms, p99 1.29 ms |

Measure frame cost: `cargo build --release -p fm-studio --features tooling`, then `fm-studio.exe FILE --realtime --snap out.png --at 4`. Close FM Studio first: a running copy takes over the launch.

Measure waveform columns: `cargo run --release -p fm-studio-engine --example columns_bench`.
