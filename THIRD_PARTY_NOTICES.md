# Third-party notices

## Howl

Parts of the waveform view (transport glyphs, the deep-zoom sample line, the overview strip, ruler, dB scale and selection edge layout) are adapted from Howl, an example app in rune.recipes (https://github.com/R44VC0RP/rune.recipes, apps/howl).

```
MIT License

Copyright (c) 2026 Ryan Vogel

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.```

## VST 3

VST 3 plugin hosting uses the `vst3` crate (https://github.com/coupler-rs/vst3-rs, MIT OR Apache-2.0), whose bindings are generated from the Steinberg VST 3 SDK 3.8.0. VST is a registered trademark of Steinberg Media Technologies GmbH.

```
MIT License

Copyright (c) 2025, Steinberg Media Technologies GmbH

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

The test plugin in `crates/test-plugin` (built for tests only, never shipped) is adapted from `examples/gain.rs` of the `vst3` crate 0.3.0, by Micah Johnston, MIT OR Apache-2.0.

## Rust crates

Crates added for plugin hosting, crash reports and the audio system choice:

| Crate | Version | License | Used for |
| --- | --- | --- | --- |
| vst3 | 0.3.0 | MIT OR Apache-2.0 | VST 3 bindings |
| com-scrape-types | 0.1.1 | MIT OR Apache-2.0 | COM support for `vst3` |
| libloading | 0.8.9 | ISC | loading plugin libraries |
| core-foundation-sys | 0.8.7 | MIT OR Apache-2.0 | plugin bundles on macOS |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 | plugin windows and crash handler on Windows |
| libc | 0.2.191 | MIT OR Apache-2.0 | crash handler on macOS and Linux |
| base64 | 0.22.1 | MIT OR Apache-2.0 | plugin state in session files |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | crash report links |
| url | 2.5.9 | MIT OR Apache-2.0 | tests only |

## ASIO

Windows release builds include ASIO® support (the `asio` cargo feature), built from the Steinberg ASIO SDK 2.3.4 through the `cpal` crate. The SDK is licensed under the Steinberg ASIO License or, alternatively, the GNU General Public License version 3. FM Studio uses it under the GPLv3; FM Studio itself is licensed GPL-3.0-or-later (see `LICENSE`).

ASIO is a registered trademark of Steinberg Media Technologies GmbH.

```
(c) 2025, Steinberg Media Technologies GmbH, All Rights Reserved

This Software Development Kit is licensed under the terms of the Steinberg ASIO License,
or alternatively under the terms of the General Public License (GPL) Version 3.
You may use the Software Development Kit according to either of these licenses as it is
most appropriate for your project on a case-by-case basis (commercial or not).
```

The host helpers the build compiles from the SDK (`host/asiodrivers.cpp`, `host/pc/asiolist.cpp`, `host/ASIOConvertSamples.cpp`) carry this license:

```
(c) 2025, Steinberg Media Technologies GmbH, All Rights Reserved
Redistribution and use in source and binary forms, with or without modification,
are permitted provided that the following conditions are met:

  * Redistributions of source code must retain the above copyright notice,
    this list of conditions and the following disclaimer.
  * Redistributions in binary form must reproduce the above copyright notice,
    this list of conditions and the following disclaimer in the documentation
    and/or other materials provided with the distribution.
  * Neither the name of the Steinberg Media Technologies nor the names of its
    contributors may be used to endorse or promote products derived from this
    software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED.
IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT,
INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING,
BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE
OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE  OF THIS SOFTWARE, EVEN IF ADVISED
OF THE POSSIBILITY OF SUCH DAMAGE.
```
