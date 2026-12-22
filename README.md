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

The direct outputs use mono, stereo, and left/right/center layouts for one, two, and three strips respectively. Larger configurations use numbered AUX channels. Buses add stereo AUX port pairs after the direct outputs. Changing the strip order, channel count, or set of published buses recreates the virtual node and briefly interrupts external clients. Changing an input assignment replaces its route on the existing node. Switching to **Demo** or closing the mixer removes its virtual source and links.

The status bar displays the rate, quantum, longest configured DSP delay, PipeWire driver delay, and XRUN recovery transitions observed by the mixer. The driver delay is separate from the end-to-end monitoring delay. PipeWire manages hardware resampling and graph scheduling. Long-duration alignment across different USB clocks still needs physical testing.

## Demo mode

The demo opens with a 440 Hz reference tone, a 110 Hz low tone, and white noise. The signal selector also offers a synthetic kick. Add, rename, move, or remove channels from the mixer. Each channel has a vertical gain fader from -60 to +18 dB and a mute button. The demo supports up to 32 channels.

The peak and RMS meters display levels after gain and mute in dBFS. A peak at or above 0 dBFS is shown in red. The meters use samples generated at 48 kHz, and gain and mute transitions ramp over 5 ms.

## Channel effects

Open **Effects** on a channel to enable its high-pass or low-pass filter (12 or 24 dB/octave), parametric EQ band, gate, compressor, or lookahead limiter. Select an effect to edit its settings. Use the arrows to reorder the filters and dynamics, or **Bypass rack** to audition the unprocessed channel at its current fader level. Enabled filter points are draggable in the frequency response graph. Drag the parametric point vertically to adjust its gain and use the parameter controls to adjust its Q.

The channel fader feeds the final sample-peak limiter. The limiter reports its added delay in the rack. **Align channel latency** in **Routing** delays the shorter paths to match the longest configured DSP path. Turn it off to keep each path at its own DSP delay.

**Factory presets → Drum Inputs (3 channels)** replaces the mixer with two dry M-Track inputs and a processed Snowball kick input. In Demo mode it uses two tones and a synthetic kick. In PipeWire mode select substitute ports if your system uses different node or port names.

## Routing, monitoring, and spectrum

- **Solo** keeps the selected strips audible on both direct outputs and buses. **Mute** also applies to soloed strips. **Invert** reverses the polarity before the rack.
- In **Routing**, enable one or both bus sends per strip. Pan sets the stereo balance of those sends. Each bus has a master gain and a peak meter. PipeWire publishes the pairs as `bus_a_left` and `bus_a_right`, or `bus_b_left` and `bus_b_right`.
- In PipeWire mode, pick a bus and a stereo sink with FL and FR ports to monitor the bus. The mixer links only that pair and leaves the system default device alone. Monitoring starts off and is scoped to the current PipeWire session in the application.
- **Spectrum** opens a 2048-point Hann-windowed FFT of a processed strip or a bus folded to mono. The display uses the active sample rate. Demo mode provides meters and spectrum without playing audio through a device.

## Presets

**Save preset** stores a versioned JSON preset with the channel settings, PipeWire mappings, effect racks, bus sends, pan, bus gains, and latency alignment. **Load preset** reloads the last saved preset. The mixer loads that file on startup when present and opens in Demo mode. Versions 1 through 3 are supported. Older presets start with sends off, centered pan, and neutral solo and polarity settings. Version 1 and 2 presets also start with effects disabled. Hover over either button to see the full path.

| Platform | Preset path |
| --- | --- |
| Linux | `${XDG_CONFIG_HOME:-$HOME/.config}/linuxstudiomixer/mixer.json` |
| Windows | `%APPDATA%\LinuxStudioMixer\config\mixer.json` |

## Development

Both backends share the channel and bus processors. They read effect settings at a block boundary and use preallocated delay lines and buffers. Send processing is skipped for strips with no sends or send transitions. The audio path publishes FFT input only when the analyzer is selected. FFT planning, transforms, GUI rendering, and preset I/O run outside the audio callback.

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See the [project specification](PROJECT_SPEC.md) for the long-term design and the [roadmap](ROADMAP.md) for the PipeWire, DSP, and routing milestones.
