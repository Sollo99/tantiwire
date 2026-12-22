# TantiWire Project Specification

## 1. Overview

TantiWire is an open-source, native Linux audio mixer designed for multi-device audio capture, real-time digital signal processing, flexible audio routing, and virtual audio devices.

The long-term goal is to provide a modern alternative to VoiceMeeter on Linux, built around PipeWire.

The project originated from a real-world requirement: combining a two-channel M-Audio M-Track Solo interface with a Blue Snowball iCE USB microphone into a single virtual three-channel source for drum audio.

The application must remain hardware-independent and support arbitrary compatible audio devices.

## 2. Core Requirements

- Native Linux application.
- Open-source software.
- Modern and responsive graphical interface.
- Real-time audio processing.
- Native PipeWire integration.
- Multiple simultaneous audio devices.
- Dynamic channel count.
- Independent DSP chains per channel.
- Virtual audio inputs and outputs.
- Flexible audio routing.
- Offline operation.
- No telemetry.
- No root privileges required during normal operation.
- Low CPU and memory usage.
- Compatibility with older hardware.
- No Electron or browser-based GUI.

## 3. Technology Stack

| Component | Technology |
|---|---|
| Language | Rust Stable, Edition 2024 |
| GUI | egui + eframe |
| Audio backend | PipeWire |
| Native bindings | pipewire-rs |
| DSP | Native Rust implementation |
| Frequency analysis | RustFFT |
| Serialization | Serde + serde_json |
| Logging | tracing |
| Error handling | thiserror / anyhow |
| Build system | Cargo |
| Testing | Cargo Test |
| Formatting | rustfmt |
| Static analysis | Clippy |

Dependencies should be introduced only when necessary.

External LADSPA and LV2 plugins are optional. The core mixer works without installed plugins.

## 4. Target Environment

Original development and testing environment:

- Fedora Linux 44.
- KDE Plasma.
- Wayland.
- PipeWire 1.6.12.
- WirePlumber.
- ALSA.
- PipeWire JACK compatibility layer.

Reference computer:

- Intel Ivy Bridge processor.
- Intel HD Graphics 4000.
- AMD Radeon HD 7650M.
- Limited computing and graphics resources compared to modern systems.

The application should prioritize efficient rendering and low resource consumption.

Software rendering should be considered where practical.

Development without physical audio hardware must be possible through a platform-independent demo backend.

Linux is the primary production target. Windows compatibility for development and demo mode is desirable but does not require a native Windows audio backend.

## 5. Reference Audio Hardware

### M-Audio M-Track Solo

| Property | Value |
|---|---|
| USB VID | 08bb |
| USB PID | 29c0 |
| Chipset | Texas Instruments PCM2900C |
| Linux driver | snd_usb_audio |
| USB speed | Full Speed |
| Capture channels | 2 |
| Native format | S16_LE |
| Maximum observed sample rate | 48000 Hz |
| USB capture synchronization | Asynchronous |
| USB playback synchronization | Adaptive |

PipeWire node:

```text
alsa_input.usb-BurrBrown_from_Texas_Instruments_USB_AUDIO_CODEC-00.analog-stereo
```

Capture ports:

```text
capture_FL
capture_FR
```

Both channels must be usable as independent mono inputs.

### Blue Snowball iCE

| Property | Value |
|---|---|
| Capture channels | 1 |
| Native format | S16_LE |
| USB speed | Full Speed |
| USB capture synchronization | Asynchronous |
| Operating sample rate | 48000 Hz |
| Minimum observed hardware gain | -8 dB |
| Previously used PipeWire volume | 0.35 |

Supported sample rates observed:

```text
8000, 11025, 16000, 22050, 32000, 44100, 48000 Hz
```

PipeWire node:

```text
alsa_input.usb-BLUE_MICROPHONE_Blue_Snowball_SUGA_2021_01_30_42142-00.mono-fallback
```

Capture port:

```text
capture_MONO
```

The microphone was used to capture a kick drum.

Device names above are reference values, not hardcoded application requirements.

## 6. Existing Proof of Concept

A working three-channel virtual audio route was previously created using PipeWire and its PulseAudio compatibility layer.

### Virtual device creation

```bash
pactl load-module module-null-sink \
    sink_name=Studio_3CH \
    channels=3 \
    channel_map=front-left,front-right,front-center \
    rate=48000 \
    sink_properties=device.description=Studio_3CH
```

### Device routing

```bash
MTRACK="alsa_input.usb-BurrBrown_from_Texas_Instruments_USB_AUDIO_CODEC-00.analog-stereo"

SNOWBALL="alsa_input.usb-BLUE_MICROPHONE_Blue_Snowball_SUGA_2021_01_30_42142-00.mono-fallback"

pw-link "$MTRACK:capture_FL" "Studio_3CH:playback_FL"
pw-link "$MTRACK:capture_FR" "Studio_3CH:playback_FR"
pw-link "$SNOWBALL:capture_MONO" "Studio_3CH:playback_FC"
```

After adding DSP, the routing became:

```text
M-Track Input L ──────────────────> Virtual Channel 1
M-Track Input R ──────────────────> Virtual Channel 2
Snowball ───────> DSP Chain ──────> Virtual Channel 3
```

These commands document the existing proof of concept. The production application should reproduce this functionality through native PipeWire APIs rather than permanent shell-command wrappers.

## 7. Application Architecture

The application should separate the following responsibilities:

- GUI and user interaction.
- Application state.
- Audio engine.
- PipeWire backend.
- DSP processing.
- Audio routing.
- Preset persistence.
- Device discovery.
- Inter-thread communication.

Conceptual architecture:

```text
                  GUI
                   |
          Application State
                   |
        Commands / Parameters
                   |
            Audio Engine
                   |
       +-----------+
       |           |
      DSP       Routing
       |           |
       +-----------+
                   |
           PipeWire Backend
                   |
        Physical / Virtual Audio
```

The audio engine must operate independently of the GUI refresh rate.

The GUI sends commands and parameter changes to the engine. The engine exposes audio measurements and status information without blocking real-time processing.

A Cargo workspace may be introduced when justified by project complexity.

Suggested module organization:

```text
src/
├── main.rs
├── app/
├── audio/
├── backend/
│   ├── demo/
│   └── pipewire/
├── dsp/
├── mixer/
├── routing/
├── presets/
└── ui/
```

## 8. Audio Engine

### Internal audio representation

- 32-bit floating-point samples.
- Configurable sample rate.
- Default target sample rate of 48000 Hz.
- Configurable processing block size.
- Dynamic channel configuration.
- Preallocated processing buffers.

### Channel capabilities

Each channel should support:

- Independent input selection.
- Input gain.
- Output fader.
- Mute.
- Solo.
- Polarity inversion.
- Independent DSP chain.
- Peak metering.
- RMS metering.
- Clipping detection.
- Latency compensation.
- Output routing.

### Real-time requirements

The engine must avoid blocking operations and unpredictable execution times in audio callbacks.

Audio parameter changes should be smoothed to prevent clicks and zipper noise.

The engine should handle:

- Invalid floating-point values.
- Denormal numbers.
- Buffer underruns and overruns.
- Device disconnection.
- Sample rate changes.
- Processing latency.
- XRUNs.

## 9. PipeWire Backend

The native backend should support:

- Connection to an existing PipeWire server.
- Device enumeration.
- Node and port discovery.
- Audio graph monitoring.
- Device hotplug.
- Device reconnection.
- Native audio capture and playback.
- Virtual audio node creation.
- Multichannel virtual audio sources.
- Link creation and removal.
- Audio format negotiation.
- Routing persistence.
- Sample rate and quantum information.
- Latency information where available.
- Cleanup of application-owned resources.

Temporary numeric PipeWire IDs must not be used as persistent identifiers.

Device identification should consider stable properties such as:

- Node names.
- USB vendor and product IDs.
- Serial numbers.
- Device properties.
- Port names and channel positions.

The application must not interfere with unrelated audio connections or change global PipeWire configuration without explicit authorization.

## 10. Multi-Device Synchronization

Independent USB audio devices may operate using separate hardware clocks.

The application must account for:

- Clock drift.
- Adaptive resampling.
- Different hardware sample rates.
- Different buffer sizes.
- Device-specific latency.
- DSP processing latency.
- Long-duration synchronization.
- Channel alignment.

Existing PipeWire synchronization and resampling mechanisms should be investigated before implementing custom resampling algorithms.

Channels should stay aligned during long-running capture and routing.

Lookahead effects introduce additional processing latency and must be included in latency compensation.

## 11. DSP Engine

Native DSP effects should be implemented progressively.

### Required effects

- Digital gain.
- Polarity inversion.
- High-pass filter.
- Low-pass filter.
- Parametric equalizer.
- Noise gate.
- Compressor.
- Limiter.
- Lookahead limiter.
- Delay.
- FFT spectrum analyzer.

### Effect chain

Each channel should have an independent, configurable effect chain.

Effects should support:

- Enable and disable.
- Parameter changes during processing.
- Bypass.
- Reordering.
- Preset persistence.
- Parameter smoothing where appropriate.
- Latency reporting where applicable.

Gain conversion:

```rust
fn db_to_gain(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}
```

A sample-peak limiter must not be described as a true-peak limiter unless true-peak functionality has been implemented and validated.

## 12. Reference Kick Drum DSP Preset

The original kick drum processing chain was implemented using PipeWire filter-chain and LSP LADSPA plugins.

```text
Input
  |
High-pass
  |
Low-pass
  |
Noise Gate
  |
Compressor
  |
Makeup Gain
  |
Limiter
  |
Output
```

### High-pass filter

- Cutoff: 35 Hz.
- Type: fourth-order Butterworth.
- Nominal slope: 24 dB/octave.
- Two cascaded biquad stages.
- Stage Q values: 0.541196 and 1.306563.

### Low-pass filter

- Cutoff: 250 Hz.
- Type: fourth-order Butterworth.
- Nominal slope: 24 dB/octave.
- Two cascaded biquad stages.
- Stage Q values: 0.541196 and 1.306563.

### Noise gate

| Parameter | Value |
|---|---|
| Threshold | -40 dB |
| Attack | 1 ms |
| Hold | 50 ms |
| Release | 150 ms |
| Reduction | -20 dB |
| Makeup gain | 0 dB |
| Sidechain reactivity | 5 ms |

### Compressor

| Parameter | Value |
|---|---|
| Threshold | -18 dB |
| Ratio | 3:1 |
| Attack | 15 ms |
| Release | 100 ms |
| Initial makeup gain | Approximately +6 dB |
| Proposed makeup gain | +14 dB |
| Sidechain reactivity | 5 ms |

### Limiter

| Parameter | Value |
|---|---|
| Ceiling | -1 dBFS |
| Lookahead | 5 ms |
| Attack | 2 ms |
| Release | 10 ms |
| Input gain | 0 dB |
| Output gain | 0 dB |
| Automatic gain | Disabled |

Makeup gain must be applied before the limiter.

Additional gain after the limiter may invalidate its configured output ceiling.

These values are starting points for a specific kick drum processing setup, not universal instrument-processing defaults.

Native Rust effects are not expected to reproduce proprietary or external plugin behavior exactly unless explicitly designed and tested to do so.

## 13. Original LADSPA Reference

The original Fedora environment used:

```bash
sudo dnf install \
    lsp-plugins-ladspa \
    ladspa \
    ladspa-swh-plugins
```

Observed LSP version: 1.2.29.

Library path:

```text
/usr/lib64/ladspa/lsp-plugins-ladspa.so
```

Plugin identifiers:

```text
http://lsp-plug.in/plugins/ladspa/gate_mono
http://lsp-plug.in/plugins/ladspa/compressor_mono
http://lsp-plug.in/plugins/ladspa/limiter_mono
```

Audio ports:

```text
Input
Output
```

### Gate reference controls

```text
"Bypass" = 0
"Curve threshold (G)" = 0.01
"Curve zone size (G)" = 0.5
"Attack (ms)" = 1
"Hold time (ms)" = 50
"Release (ms)" = 150
"Reduction (G)" = 0.1
"Makeup gain (G)" = 1.0
"Sidechain reactivity (ms)" = 5
"Dry gain (G)" = 0
"Wet gain (G)" = 1
"Dry/Wet balance (%)" = 100
```

### Compressor reference controls

```text
"Bypass" = 0
"Attack threshold (G)" = 0.125893
"Attack time (ms)" = 15
"Release time (ms)" = 100
"Ratio" = 3.0
"Knee (G)" = 0.501187
"Makeup gain (G)" = 2.0
"Sidechain reactivity (ms)" = 5
"Dry gain (G)" = 0
"Wet gain (G)" = 1
"Dry/Wet balance (%)" = 100
```

The proposed +14 dB makeup gain corresponds to approximately 5.0238 linear amplitude.

### Limiter reference controls

```text
"Bypass" = 0
"Threshold (G)" = 0.891251
"Gain boost" = 0
"Automatic level regulation" = 0
"Lookahead (ms)" = 5
"Attack time (ms)" = 2
"Release time (ms)" = 10
"Input gain (G)" = 1.0
"Output gain (G)" = 1.0
```

These controls are retained for historical reference and future plugin integration.

## 14. Graphical User Interface

### Visual direction

The interface should resemble a modern professional digital mixer or DAW.

- Dark graphite background.
- Turquoise accent colors.
- Clear typography.
- Compact channel strips.
- Green, yellow, and red audio meters.
- Subtle animations.
- Responsive and resizable layout.
- Efficient rendering.
- Consistent visual hierarchy.

Avoid unnecessary decorative elements that reduce usability or performance.

### Main mixer

Each channel strip should provide:

- Editable channel name.
- Input device selector.
- Input port selector.
- Connection status.
- Peak meter.
- RMS meter.
- Clipping indicator.
- Vertical fader.
- Gain display in dB.
- Mute button.
- Solo button.
- Polarity inversion.
- Effect rack access.
- Output destination selector.

Users should be able to add, remove, and reorder channels.

### Effect rack

- Independent effect chain per channel.
- Effect enable and bypass controls.
- Adjustable parameters.
- Effect reordering.
- Preset selection.
- Parameter reset.
- Optional A/B comparison in future versions.

Linux PipeWire strips can host real-time-capable mono LADSPA and LV2 effects. The external stage runs after the native filters and dynamics and before the strip fader and limiter. Plugin discovery, instantiation, and model loading run on control threads.

### Equalizer interface

- Interactive frequency response graph.
- Logarithmic frequency axis.
- Gain axis in dB.
- Adjustable frequency, gain, and Q.
- Draggable filter control points.
- Optional real-time FFT overlay.
- Accurate visualization of the implemented filter response.

### Routing interface

Display:

- Physical audio devices.
- Capture ports.
- Playback ports.
- Internal mixer channels.
- Audio buses.
- Virtual outputs.
- Active connections.

A node-based routing editor may be introduced in later versions.

### Status bar

Display available information about:

- PipeWire connection.
- Sample rate.
- Quantum.
- Buffer size.
- Estimated latency.
- Active channels.
- XRUNs.
- Relevant errors.

Unavailable measurements must be clearly identified rather than fabricated.

## 15. Audio Metering

The application should support:

- Sample-peak measurements.
- RMS measurements.
- Peak hold.
- Clipping indicators.
- Configurable meter decay.
- Real-time frequency spectrum.

Meter calculations must use actual processed or captured audio samples.

GUI refresh rates should remain independent of audio processing rates.

## 16. Presets and Persistence

Use versioned JSON schemas.

Persist:

- Channel configuration.
- Device mappings.
- Routing.
- Input gain.
- Output faders.
- Mute and solo states.
- Effect chains.
- DSP parameters.
- External plugin IDs, order, enable state, control values, and model paths.
- Output configuration.
- GUI preferences.

Presets should remain usable when referenced hardware is temporarily unavailable.

### Reference preset

Name: Drum Inputs (3 Channels).

| Channel | Input | Processing |
|---|---|---|
| 1 | M-Track Input L | Unprocessed |
| 2 | M-Track Input R | Unprocessed |
| 3 | Blue Snowball | Kick drum DSP chain |

The preset must not prevent application startup when the reference devices are disconnected.

## 17. Demo Backend

A functional demo backend is required because the original physical audio hardware is currently unavailable.

Supported test signals should eventually include:

- Sine wave.
- White noise.
- Pink noise.
- Impulse.
- Frequency sweep.
- Synthetic kick drum.
- WAV file playback.

Demo signals must pass through the actual DSP engine.

All displayed measurements must be calculated from real generated samples.

Demo mode must be clearly distinguishable from physical audio capture.

The application should remain functional without a running PipeWire server when using demo mode.

## 18. Validation Requirements

DSP validation should include:

- Gain accuracy.
- Decibel conversion.
- Peak measurement.
- RMS measurement.
- Filter frequency response.
- Filter stability.
- Gate behavior.
- Compressor ratio.
- Attack and release behavior.
- Limiter ceiling.
- Lookahead latency.
- Parameter smoothing.
- Block processing consistency.
- Invalid floating-point handling.
- Preset serialization and deserialization.

Integration validation should include:

- PipeWire connection.
- Virtual node creation.
- Device discovery.
- Routing.
- Device reconnection.
- Multichannel capture.
- Resource cleanup.
- Long-running capture and routing.
- Independent USB device synchronization.
- CPU and memory usage.

Physical hardware validation must remain pending until the required devices are available.

## 19. Future Extensions

Potential features beyond the initial scope:

- VST3 hosting.
- CLAP hosting.
- MIDI controller integration.
- Parameter automation.
- Audio session profiles.
- Remote mixer control.
- Headless audio engine.
- Custom themes.
- True-peak limiting.
- Advanced loudness metering.

These features must not delay the initial functional mixer.

## 20. Project Success Criteria

The project should ultimately allow a Linux user to:

1. Connect multiple audio devices.
2. Assign physical inputs to independent mixer channels.
3. Apply real-time DSP effects.
4. Adjust gain and routing through the GUI.
5. Monitor audio levels accurately.
6. Create virtual multichannel audio devices.
7. Route processed audio to external applications.
8. Save and restore complete mixer configurations.

The original three-channel drum input and routing setup must be reproducible entirely through the application without manual PipeWire configuration.

The application should be reliable, efficient, extensible, and suitable for regular use.

## 21. Project Documentation

- `AGENTS.md`: development rules and agent instructions.
- `PROJECT_SPEC.md`: technical and functional requirements.
- `ROADMAP.md`: implementation milestones.
- `README.md`: installation, usage, and project overview.
- `CHANGELOG.md`: release history.

The project specification describes the intended product, not the current implementation status.

Consult `ROADMAP.md` for implementation priorities and completed milestones.