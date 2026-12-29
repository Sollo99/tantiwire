## v0.1 | Foundation

- [x] Initialize Rust project and module structure.
- [x] Build modern egui interface with dark theme.
- [x] Implement dynamic channel strips.
- [x] Create audio backend abstraction.
- [x] Implement gain, mute, peak and RMS meters.
- [x] Implement JSON preset persistence.
- [x] Add initial DSP unit tests.

**Done when:** The application runs without physical audio hardware, with functional controls and real signal processing.

## v0.2 | PipeWire Integration

- [x] Connect to PipeWire natively.
- [x] Enumerate devices, nodes and ports.
- [x] Handle device hotplug and reconnection.
- [x] Capture audio from multiple source nodes.
- [x] Create a virtual multichannel audio source.
- [x] Implement audio routing.
- [x] Restore saved device mappings.
- [x] Validate capture with multiple physical USB devices.

**Done when:** Multiple physical audio devices can be combined into a virtual multichannel audio source.

Linux recordings confirmed capture from multiple physical USB audio devices.

Validated against PipeWire 1.6.8 on Linux with two synthetic source nodes and a separate consumer on the three-channel virtual output. The test also covered input removal and return, restarting the server, and cleanup of the mixer source.

## v0.3 | DSP Engine

- [x] Implement biquad filters.
- [x] Implement high-pass and low-pass filters.
- [x] Implement parametric EQ.
- [x] Implement noise gate.
- [x] Implement compressor.
- [x] Implement lookahead limiter.
- [x] Add independent effect chains per channel.
- [x] Support real-time parameter changes and effect bypass.
- [x] Add interactive frequency response graphs.

**Done when:** Each channel can process its own configurable chain of native effects with live controls and bypass.

Validated filter response, gate and compressor dynamics, limiter delay and ceiling, and preset compatibility with deterministic signals. A separate PipeWire consumer received both a limited channel and a dry channel. The native engine meters also confirmed live limiter updates and bypass.

## v0.4 | Advanced Mixer

- [x] Implement solo and polarity inversion.
- [x] Add buses and monitoring.
- [x] Implement visual audio routing.
- [x] Add real-time FFT spectrum analyzer.
- [x] Implement latency compensation for DSP paths.
- [x] Display sample rate, quantum, DSP and driver delay, and observed XRUN recoveries.
- [x] Bound callback memory and skip inactive sends and spectrum capture.
- [x] Validate synchronization across independent USB devices.
- [x] Validate monitoring latency on physical audio outputs.

**Done when:** Multiple devices and channels operate reliably during long-running capture and routing.

Linux recordings confirmed synchronization across independent USB devices. Monitoring latency was also validated on physical audio outputs.

Validated the stereo monitor bus with synthetic PipeWire sources and a separate sink. The sink received aligned channels with 240 frames of lookahead on only one input. The bus spectrum found the expected tone, and the mixer reported the sink as unavailable when it disconnected.

## v0.5 | Plugin Support

- [x] Implement mono LADSPA plugin hosting.
- [x] Implement mono LV2 plugin hosting.
- [x] Add plugin discovery from standard Linux plugin paths.
- [x] Generate plugin parameter controls, including a model path for Neural Amp Modeler LV2.
- [x] Support effect reordering and save plugin settings in mixer presets.
- [ ] Validate Neural Amp Modeler with a physical guitar input.
- [ ] Measure monitoring latency with a NAM model active.

**Done when:** External audio plugins can be used alongside native DSP effects.

Validated native LADSPA and LV2 gain fixtures, an LV2 strip receiving synthetic audio through PipeWire, and Neural Amp Modeler LV2 processing a WaveNet model at 48 kHz in Linux.

## v0.6 | Stability and Usability

- [x] Improve device recovery and error handling.
- [x] Add keyboard shortcuts.
- [x] Improve accessibility and GUI responsiveness.
- [x] Benchmark real-time performance.
- [x] Test on older hardware.
- [x] Test long-running capture and routing.
- [x] Add integration and regression tests.

**Done when:** The application is reliable enough for regular mixing and routing.

Regression tests cover keyboard focus, channel limits, and retries for stalled PipeWire links. A Linux integration test disconnected a synthetic input and confirmed that the strip fell silent. Audio returned automatically when the source reappeared with either the same node ID or a new one.

## v0.7 | Mixer interface

- [x] Start PipeWire automatically on Linux and restore the selected preset.
- [x] Open in Easy with channel controls and a simplified monitor window.
- [x] Expose all mixer controls, routing, effects, spectrum, and diagnostics in Expert.
- [x] Keep the mix active across view changes and restrict advanced shortcuts to Expert.
- [ ] Verify the new views with physical inputs and a stereo monitor output on Linux.

## v1.0 | Public Release

- [ ] Finalize project license.
- [ ] Complete user and developer documentation.
- [ ] Configure CI/CD.
- [ ] Publish Linux packages.
- [ ] Complete dependency and security review.
- [ ] Publish stable GitHub release.

**Done when:** New users can install, configure and operate the application without developer assistance.

## Future Ideas

- MIDI controller support.
- VST3 and CLAP plugin hosting.
- Automation and parameter mapping.
- Audio session profiles.
- Remote mixer control.
- Headless audio engine.
- Custom themes.
- Advanced metering and true-peak limiting.

## Development Policy

- Complete and validate each milestone before advancing.
- Prioritize stability and real functionality over feature count.
- Keep hardware-independent DSP tests functional throughout development.
- Update this roadmap as implementation progresses.
- Mark tasks complete only after implementation and appropriate testing.
- Hardware-dependent validation must remain pending until tested on real devices.
