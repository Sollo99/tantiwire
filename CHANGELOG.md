# Changelog

## 0.7.0

- Start Linux sessions directly with PipeWire and restore the selected preset on launch.
- Open in Easy with compact channel strips and stereo monitoring. Switch to Expert for effects, plugins, routing, spectrum, and timing diagnostics.
- Keep the current mix and active processing when switching views.

## 0.6.0

- Added keyboard shortcuts for channels, preset saving, routing, spectrum, and the first nine effects racks.
- Linked controls to their labels for screen readers and reduced meter drawing outside the visible area.
- Moved Linux plugin discovery to a background thread.
- Added retries for stalled PipeWire links and distinct status messages for paused links.
- Added a release-mode benchmark for DSP processing and regression tests for shortcuts and link recovery.

## 0.5.1

- Added named mixer presets with selection, overwrite, rename, and deletion. The library imports the previous single preset when available.
- Replaced the separate load button with the Saved presets menu and restored the last selection on startup.
- Removed the built-in Drum Inputs preset. Saved mixer presets remain available.
- Documented Linux validation of multi-device USB capture, synchronization, and monitoring latency on physical audio outputs.

## 0.5.0

- Added mono LADSPA and LV2 discovery and hosting in Linux PipeWire mode.
- Added ordered external effects with generated controls, per-stage bypass, and a model path for Neural Amp Modeler LV2.
- Added external plugin settings to preset schema 5 with support for reading versions 1 through 4.

## 0.4.1

- Renamed the application and PipeWire virtual source to TantiWire.
- Moved new preset saves to the TantiWire configuration directory and kept read support for the previous location.

## 0.4.0

- Added solo, polarity inversion, and two stereo buses with per-channel sends, pan, and master gain.
- Added a routing matrix, optional stereo PipeWire monitoring, and a live FFT spectrum for strips and buses.
- Added DSP latency alignment and status readouts for quantum, DSP delay, graph driver delay, and XRUN recoveries.
- Added routing and mixer settings to preset schema 4 with support for reading versions 1 through 3.

## 0.3.0

- Added independent effect racks with high-pass and low-pass filters, parametric EQ, noise gate, compressor, and sample-peak lookahead limiter.
- Added live effect controls, bypass, reordering, and an interactive frequency response graph.
- Added the three-channel Drum Inputs preset.
- Added effect settings to preset schema 3 with support for reading presets from versions 1 and 2.

## 0.2.0

- Added native PipeWire discovery for audio devices, source nodes, and capture ports on Linux.
- Added per-channel capture routing and a virtual multichannel source with post-gain, post-mute audio.
- Added automatic reconnection after server or input loss and saved routing by node and port name.
- Added compatibility with version 1 presets.

## 0.1.0

- Added the native mixer interface with editable, reorderable channel strips.
- Added per-channel gain, mute, and post-gain peak and RMS metering.
- Added versioned JSON preset save and restore.
- Added tests for gain, mute smoothing, metering, generated signals, and preset validation.
