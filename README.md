# Linux Studio Mixer

Linux Studio Mixer is a native desktop mixer for Linux. It combines selected PipeWire capture ports into a virtual multichannel source. The offline demo generates and processes audio in memory and runs without an audio server or physical devices.

## Build and run

Install Rust stable 1.92 or newer. A Linux build needs a C toolchain, pkg-config, libclang, and the PipeWire and SPA development headers. Use a Wayland or X11 desktop with working OpenGL drivers. A PipeWire session with a session manager such as WirePlumber makes the system capture devices available. On Windows, use the Rust MSVC toolchain and the Visual Studio C++ build tools to build the demo.

```sh
cargo run --locked
```

## PipeWire mode

1. Select **PipeWire** in the mixer toolbar on Linux.
2. Select a capture port for each channel. The entries include the source name and individual port, so the left and right inputs of a stereo interface can feed separate mixer channels.
3. Select **Linux Studio Mixer** as the input in a PipeWire-compatible application. The mixer channel order defines the virtual source channel order. Use a multichannel client to access all the outputs.
4. Use **Save preset** to keep the input assignments. A missing input produces silence and reconnects when its saved node and port names return.

The virtual source uses mono, stereo, and left/right/center layouts for one, two, and three strips respectively. Larger configurations use numbered AUX channels. Adding, removing, or reordering strips recreates the virtual node and briefly interrupts external clients. Changing an input assignment replaces its route on the existing node. Switching to **Demo** or closing the mixer removes its virtual source and links.

The native backend follows PipeWire's graph rate and quantum. PipeWire manages hardware resampling and graph scheduling. Long-duration alignment across different USB clocks still needs physical testing.

## Demo mode

The demo opens with a 440 Hz reference tone, a 110 Hz low tone, and white noise. The signal selector also offers a synthetic kick. Add, rename, move, or remove channels from the mixer. Each channel has a vertical gain fader from -60 to +18 dB and a mute button. The demo supports up to 32 channels.

The peak and RMS meters display levels after gain and mute in dBFS. A peak at or above 0 dBFS is shown in red. The meters use samples generated at 48 kHz, and gain and mute transitions ramp over 5 ms.

## Channel effects

Open **Effects** on a channel to enable its high-pass or low-pass filter (12 or 24 dB/octave), parametric EQ band, gate, compressor, or lookahead limiter. Select an effect to edit its settings. Use the arrows to reorder the filters and dynamics, or **Bypass rack** to audition the unprocessed channel at its current fader level. Enabled filter points are draggable in the frequency response graph. Drag the parametric point vertically to adjust its gain and use the parameter controls to adjust its Q.

The channel fader feeds the final sample-peak limiter. The limiter reports its added delay in the rack. Bypassing it removes that delay after the transition. Cross-channel latency compensation is planned for v0.4.

**Factory presets → Drum Inputs (3 channels)** replaces the mixer with two dry M-Track inputs and a processed Snowball kick input. In Demo mode it uses two tones and a synthetic kick. In PipeWire mode select substitute ports if your system uses different node or port names.

## Presets

**Save preset** stores one versioned JSON preset with the channel order, names, demo signals, gain, mute state, PipeWire mappings, and each effect rack. **Load preset** reloads the last saved preset. The mixer loads that file on startup when present and opens in Demo mode. Version 1 and 2 presets open with effects disabled. Version 1 presets also start with unassigned PipeWire inputs. Hover over either button to see the full path.

| Platform | Preset path |
| --- | --- |
| Linux | `${XDG_CONFIG_HOME:-$HOME/.config}/linuxstudiomixer/mixer.json` |
| Windows | `%APPDATA%\LinuxStudioMixer\config\mixer.json` |

## Development

The demo backend fills a preallocated block on a worker thread. The Linux backend uses a PipeWire control thread for registry events and link management. Both backends share the channel processor. It takes a bounded atomic snapshot of effect settings at each block boundary and owns its filter state, envelopes, and preallocated limiter buffers. GUI rendering and preset I/O run independently of audio processing.

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See the [project specification](PROJECT_SPEC.md) for the long-term design and the [roadmap](ROADMAP.md) for the PipeWire, DSP, and routing milestones.
