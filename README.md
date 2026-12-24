# TantiWire

A native Linux desktop mixer that combines audio from multiple PipeWire capture devices into one virtual multichannel source. Each input has its own effects chain and can feed two stereo buses.

**v0.6.0** · Linux with PipeWire · Offline demo on Linux and Windows

## Contents

- [Quick start](#quick-start)
- [Features](#features)
- [PipeWire setup](#pipewire-setup)
- [External plugins](#external-plugins)
- [Presets](#presets)
- [Development](#development)
- [Documentation](#documentation)

## Quick start

Install Rust stable **1.92 or newer** and the build dependencies for your platform.

| Platform | Requirements |
| --- | --- |
| Linux | C toolchain, `pkg-config`, `libclang`, and PipeWire and SPA development headers. Use a Wayland or X11 desktop with OpenGL. For native capture, run a PipeWire session with a session manager such as WirePlumber. |
| Windows | Rust MSVC toolchain and Visual Studio C++ Build Tools. Supports Demo mode. |

Run from the repository root.

```sh
cargo run --locked
```

The app opens in **Demo** mode. Select a 440 Hz tone, 110 Hz tone, white noise, or a synthetic kick on any strip. The demo processes signals at 48 kHz and updates the meters and spectrum without playing audio or requiring an audio server or devices.

## Features

| Area | What you can do |
| --- | --- |
| Channel strips | Add, rename, reorder, and remove up to 32 strips. Adjust gain, mute, solo, and polarity. Check peak and RMS levels in dBFS. |
| Effects | Open **Effects** to configure high-pass and low-pass filters at 12 or 24 dB/octave, parametric EQ, gate, compressor, and a post-fader lookahead limiter. Drag filter points in the response graph or bypass the rack. |
| Routing and monitoring | Use **Routing** to set sends and pan for buses A and B, adjust bus gains, or monitor a bus through a stereo PipeWire output. |
| Spectrum and latency | Open **Spectrum** for a 2048-point FFT of a strip or bus. **Align channel latency** compensates for differences in DSP delay. In PipeWire mode, the status bar shows sample rate, quantum, DSP delay, driver delay, and observed XRUN recoveries. |

## PipeWire setup

1. On Linux, select **PipeWire** in the toolbar.
2. Choose a capture port on each strip. The two ports of a stereo interface can feed separate strips.
3. In a PipeWire-compatible app, select **TantiWire** as the input. Use a multichannel client to access all published channels.
4. To monitor a bus, open **Routing** and select the bus and a stereo output with FL and FR ports. Monitoring applies to the current mixer session.

The virtual source publishes direct outputs in strip order, followed by enabled stereo bus pairs. Reordering strips or changing the number of strips or published buses briefly interrupts external clients while the source is rebuilt. Saved input assignments reconnect when their node and port names return.

Linux recordings confirmed capture and synchronization across multiple physical USB devices. Monitoring latency was also validated on physical audio outputs. See the [roadmap](ROADMAP.md) for test coverage and pending checks.

## External plugins

In Linux **PipeWire** mode, open **Effects → External plugins** on a channel, then select **Scan installed plugins**. Add a mono LADSPA or LV2 effect, set its controls, and select **Apply plugin changes**. External effects run in the order shown, after the native rack stages and before the fader and limiter. Applying changes briefly interrupts apps linked to TantiWire's virtual source.

LV2 discovery uses Lilv's standard bundle locations and requires the `liblilv-0.so.0` runtime library. LADSPA discovery uses `LADSPA_PATH` when set and common system plugin directories otherwise. The host supports plugins that declare real-time-safe processing and expose one mono audio input and output. TantiWire provides its own parameter controls. Install plugins from sources you trust, since they run in the mixer process.

To use [Neural Amp Modeler LV2](https://github.com/mikeoliphant/neural-amp-modeler-lv2), install its LV2 bundle, add it to the external rack, and enter the absolute path to your `.nam` model. Use the sample rate the model expects. An amp-only capture may also need a cabinet impulse response stage.

Mixer presets keep plugin order, bypass flags, parameter values, and model paths. If a plugin or model is unavailable, the affected stage is skipped and the mixer reports the error. Demo mode preserves these settings. Latency alignment covers the native effects.

## Presets

Use **Save preset** to name a setup. With a preset selected, choose **Overwrite** or **Create new** before entering the name. Open **Saved presets** to load a setup by name, rename it, or delete it. The app restores the selected preset in Demo mode at startup.

| Platform | Preset file |
| --- | --- |
| Linux | `${XDG_CONFIG_HOME:-$HOME/.config}/tantiwire/presets.json` |
| Windows | `%APPDATA%\TantiWire\config\presets.json` |

When the library is missing, TantiWire reads the previous `mixer.json` as **Imported preset**. The first change to the library writes `presets.json`. See the [preset guide](guide.md#save-and-restore-a-setup) for details.

## Development

The mixer uses Rust 2024, egui and eframe for the desktop UI, pipewire-rs for native routing, RustFFT for spectrum analysis, and Serde for presets. Demo and PipeWire share the DSP processors. The callback uses preallocated buffers and leaves FFT transforms, UI rendering, and preset I/O to other threads.

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Run the [Demo benchmark](ROADMAP.md#v06--stability-and-usability) in release mode to measure processing time for 1, 8, and 32 strips with the native effects and both buses enabled.

```sh
cargo test --locked --release benchmark_demo_blocks -- --ignored --nocapture
```

## Documentation

| Document | Contents |
| --- | --- |
| [User guide](guide.md) | Step-by-step instructions for Demo, live inputs, effects, monitoring, plugins, and presets. |
| [Project specification](PROJECT_SPEC.md) | Requirements, architecture, and real-time audio constraints. |
| [Roadmap](ROADMAP.md) | Implementation milestones and validation status. |
| [Changelog](CHANGELOG.md) | Changes by version. |
