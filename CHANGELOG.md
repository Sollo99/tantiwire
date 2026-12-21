# Changelog

## 0.3.0

- Added independent effect racks with high-pass and low-pass filters, parametric EQ, noise gate, compressor, and sample-peak lookahead limiter.
- Added live effect controls, bypass, reordering, and an interactive frequency response graph.
- Added the three-channel Drum Inputs preset and a synthetic kick source for Demo mode.
- Added effect settings to preset schema 3 with support for reading presets from versions 1 and 2.

## 0.2.0

- Added native PipeWire discovery for audio devices, source nodes, and capture ports on Linux.
- Added per-channel capture routing and a virtual multichannel source with post-gain, post-mute audio.
- Added automatic reconnection after server or input loss and saved routing by node and port name.
- Kept Demo mode as the startup mode and added compatibility with version 1 presets.

## 0.1.0

- Added the native mixer interface with editable, reorderable channel strips.
- Added the offline demo backend with two sine tones and deterministic white noise.
- Added per-channel gain, mute, and post-gain peak and RMS metering.
- Added versioned JSON preset save and restore.
- Added tests for gain, mute smoothing, metering, generated signals, and preset validation.
