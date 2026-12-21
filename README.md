# Linux Studio Mixer

Linux Studio Mixer is a native desktop mixer for Linux. Version 0.1 is an offline demo that generates and processes audio in memory. It runs without a PipeWire server or physical audio devices. Its output is shown on the meters.

## Run the demo

Install Rust stable 1.92 or newer. On Linux, use a Wayland or X11 desktop with working OpenGL drivers. On Windows, use the Rust MSVC toolchain and the Visual Studio C++ build tools.

```sh
cargo run --locked
```

The demo opens with a 440 Hz reference tone, a 110 Hz low tone, and white noise. Add, rename, move, or remove channels from the mixer. Each channel has a signal selector, a vertical gain fader from -60 to +18 dB, and a mute button. The demo supports up to 32 channels.

The peak and RMS meters display levels after gain and mute in dBFS. A peak at or above 0 dBFS is shown in red. The meters use samples generated at 48 kHz, and gain and mute transitions ramp over 5 ms.

## Presets

**Save preset** stores one versioned JSON preset with the channel order, names, signals, gain, and mute state. **Load preset** reloads the last saved preset. The demo loads that file on startup when present. Hover over either button to see the full path.

| Platform | Preset path |
| --- | --- |
| Linux | `${XDG_CONFIG_HOME:-$HOME/.config}/linuxstudiomixer/mixer.json` |
| Windows | `%APPDATA%\LinuxStudioMixer\config\mixer.json` |

## Development

The demo backend fills a preallocated block on a worker thread. The DSP applies gain and calculates peak and RMS from the processed block. Each channel publishes its two measurements together through an atomic snapshot. The interface redraws independently of the worker, and preset I/O runs outside sample processing.

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See the [project specification](PROJECT_SPEC.md) for the long-term design and the [roadmap](ROADMAP.md) for the PipeWire, DSP, and routing milestones.
