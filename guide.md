# TantiWire User Guide

Use TantiWire **v0.7.0** to combine live inputs on Linux, send them to other applications, and monitor a stereo mix.

## Contents

- [Install and launch](#install-and-launch)
- [Choose a mixer view](#choose-a-mixer-view)
- [Set up live inputs with PipeWire](#set-up-live-inputs-with-pipewire)
- [Work with channel strips](#work-with-channel-strips)
- [Keyboard shortcuts](#keyboard-shortcuts)
- [Shape a signal with native effects](#shape-a-signal-with-native-effects)
- [Mix to buses and monitor](#mix-to-buses-and-monitor)
- [Read the spectrum and timing](#read-the-spectrum-and-timing)
- [Add LADSPA, LV2, or NAM](#add-ladspa-lv2-or-nam)
- [Save and restore a setup](#save-and-restore-a-setup)
- [Troubleshoot common problems](#troubleshoot-common-problems)

## Install and launch

Use Rust stable **1.92 or newer**. Check the [platform requirements](README.md#quick-start) for build dependencies. Start a PipeWire desktop session with a session manager such as WirePlumber.

```sh
git clone https://github.com/Sollo99/tantiwire.git
cd tantiwire
cargo run --locked
```

TantiWire connects to PipeWire automatically and restores the last selected preset. The status bar shows the connection state. If the server is unavailable, the mixer keeps trying to connect.

## Choose a mixer view

- **Easy** opens by default. Use it to add and name channels, select inputs, set gain, check levels, mute or solo strips, manage presets, and monitor a stereo mix.
- **Expert** adds strip ordering, removal, polarity, effects, external plugins, full routing, spectrum, and latency diagnostics.

Use the toolbar to switch views during a session. The mixer keeps the same inputs, gains, sends, and processing. Effects and polarity changes remain active in Easy. Apply pending plugin edits before leaving the effects window.

## Set up live inputs with PipeWire

1. Connect the interfaces or microphones you want to use. Launch TantiWire and wait for **PipeWire connected** in the status bar.
2. Add one strip per mono capture port. To use both inputs of a stereo interface, assign its left and right capture ports to two separate strips.
3. On each strip, open the input menu below the channel name and select the corresponding device and port. Send audio into the device and check the meters.
4. Name the strips. To change their order, switch to **Expert** and use **<** and **>**. In **Routing**, the **Direct** column shows each strip's output number.
5. In your receiving application, choose **TantiWire** as the input. Use a multichannel-capable client or a PipeWire patchbay when you need access to each port independently.

Direct outputs follow the strip order and use port names such as `output_1` and `output_2`. A published stereo bus adds its left and right ports after the direct outputs. The **Routing** window displays the total output count.

An assigned input that disappears shows **Input unavailable**. TantiWire keeps its mapping and reconnects when the same PipeWire node and port return. Changing strip order, strip count, or the published bus pairs rebuilds the virtual source and can interrupt connected clients. Re-select or reconnect the source in the receiving app if necessary.

## Work with channel strips

| Control | How to use it |
| --- | --- |
| **+ Add channel** | Add a strip. The mixer supports up to 32 strips. |
| Name field | Click the name above the input menu to rename the strip. Use names that identify the instrument or device port. |
| **<** and **>** (Expert) | Move the strip left or right. On PipeWire, this changes its direct output position. |
| Input menu | Choose a capture port. **No input** clears the assignment. |
| **GAIN** | Set strip gain from –60 to +18 dB. Start at 0 dB and adjust while watching the processed level. |
| **PK** and **RMS** | Read the peak and root-mean-square levels in dBFS. A peak at or above 0 dBFS is highlighted. Check the input level on the interface as well when the sound is distorted. |
| **Mute** | Silence the strip on its direct output and all bus sends. |
| **Solo** | Hear the soloed strips on direct and bus outputs. Multiple strips can be soloed. A muted strip stays silent even when soloed. |
| **Invert** (Expert) | Reverse input polarity before effects. Use this to compare how two microphones on the same source combine. |
| **Effects** (Expert) | Open the strip's rack. The count on the button reflects enabled native effects. **FX bypassed** appears while the rack is bypassed. |
| **Remove** (Expert) | Remove the entire strip and its settings from the current setup. |

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+N | Add a channel, up to the 32-channel limit. |
| Ctrl+S | Open the save dialog for the current mixer setup. |
| Ctrl+R | Show or hide **Monitor** in Easy or **Routing** in Expert. |
| Ctrl+P | Show or hide **Spectrum** in Expert. |
| Ctrl+1 through Ctrl+9 | In Expert, open **Effects** for the corresponding channel in the current strip order. |

Shortcuts pause while a text field, popup menu, or preset dialog has focus. Hover over the toolbar buttons to see their shortcuts.

## Shape a signal with native effects

1. Switch to **Expert** and open **Effects** on a strip. Check the box next to an effect to enable it, then click its name to show its controls.
2. Use **Up** and **Down** to reorder the filters and dynamics. The lookahead limiter runs after the channel fader.
3. Drag an enabled filter point horizontally to change its frequency. Drag the parametric EQ point vertically to change gain and use **Q** to adjust bandwidth.
4. Use **Reset** to restore the selected native effect's parameter defaults. Check **Bypass rack** to compare the signal with the rack disengaged. The strip fader, mute, and solo still apply.

| Effect | What to adjust |
| --- | --- |
| **High-pass** | Raise **Cutoff** to reduce frequencies below it. Choose **12 dB/oct** or **24 dB/oct** for the roll-off. |
| **Low-pass** | Lower **Cutoff** to reduce frequencies above it. Use either slope to change the roll-off. |
| **Parametric EQ** | Set **Frequency**, cut or boost with **Gain**, and increase **Q** for a narrower band. |
| **Noise gate** | Set **Threshold** so intended hits or notes open the gate. **Reduction** controls how far quiet signals are lowered. **Attack**, **Hold**, **Release**, and **Detection** shape its response. |
| **Compressor** | Lower **Threshold** to compress more of the signal. Set **Ratio**, adjust the timing, and use **Makeup** gain to restore level if needed. |
| **Lookahead limiter** | Set the sample-peak **Ceiling** and adjust **Lookahead**, **Attack**, and **Release**. Lookahead adds delay to the strip. |

The strip follows this signal path.

```text
Input → Polarity → Native filters and dynamics → External plugins
      → Strip gain → Lookahead limiter → Latency alignment and mute/solo
      → Direct output and enabled bus sends
```

## Mix to buses and monitor

Each strip has a direct mono output. **Bus A** and **Bus B** are stereo mixes that receive the strips you assign to them.

In **Easy**, open **Monitor** and choose a bus. Tick the channels to include, adjust the bus gain, and select a stereo output with FL and FR ports. Wait for **Monitoring** to appear. Select **Monitoring off** to disconnect the output. Changing the selected bus leaves the other bus's sends intact.

In **Expert**, use the full routing matrix.

1. Open **Routing**. Tick **Bus A**, **Bus B**, or both on the strips you want to include.
2. Adjust **Bus pan** on each strip. **C** is center. Values such as `50L` and `100R` pan the strip on both bus sends. Direct outputs remain mono.
3. Set each bus master gain at the top of the window and check its peak readout. Strip gain, mute, and solo affect the signal going to both buses.
4. Use the monitor controls in **Routing** to select a bus and a stereo output with FL and FR ports. Wait for **Monitoring** to appear. Choose **Monitoring off** to disconnect that route.

A bus is published on the virtual source when it has a send or is selected for monitoring. Its port pair is named `bus_a_left` and `bus_a_right`, or `bus_b_left` and `bus_b_right`. Only one bus and one stereo destination can be monitored through TantiWire at a time. The monitor destination applies to the current PipeWire session.

For example, send a microphone and guitar to **Bus A** for monitoring and give each its own direct output in your receiving app. Pan the two strips independently in **Routing** and adjust **Bus A** master gain separately from their direct-output levels.

## Read the spectrum and timing

Switch to **Expert** for these controls and diagnostics.

- Open **Spectrum** and choose a strip or bus. The 2048-point FFT shows the processed signal. A bus is folded to mono for analysis, so phase cancellation can affect what the plot shows.
- The status bar shows the active sample rate and **Quantum**, the number of frames in an audio processing cycle.
- **DSP** shows the longest configured native processing delay. In **Routing**, enable **Align channel latency** to delay shorter strip paths to match it. External plugin latency is outside that calculation.
- **Graph** shows the driver's reported delay. **XRUN recoveries** counts recovery transitions observed while the mixer node runs. Treat these as graph diagnostics. End-to-end monitoring latency requires a separate measurement.

### Measure monitoring latency

Use a short test pulse and capture two signals on the same recorder clock. Feed one copy of the pulse directly to a reference input and the other through TantiWire's capture input, bus, and physical monitor output. Record the monitor return on a second input. Keep both measurement inputs out of the monitored bus to avoid feedback.

Compare the pulse onsets in the two tracks. Divide the sample offset by the recorder's sample rate and multiply by 1,000 to get milliseconds. For example, 480 samples at 48 kHz correspond to 10 ms. Repeat with the same devices and quantum, first with effects bypassed and then with the intended effects active. Record the settings alongside each result.

## Add LADSPA, LV2, or NAM

### Add and edit an external effect

1. Install a compatible plugin on Linux. TantiWire hosts real-time-capable plugins with one mono audio input and one mono output. LV2 scanning requires the `liblilv-0.so.0` runtime and uses the standard Lilv bundle locations. LADSPA scanning uses `LADSPA_PATH` when set and common system plugin locations otherwise.
2. In **Expert**, open a strip's **Effects** window and scroll to **External plugins**.
3. Click **Scan installed plugins**, then **Add plugin**. A strip can hold up to eight external effects.
4. Select a plugin in the list to open its generated controls. Use the checkbox to enable or disable it, **Up** and **Down** to reorder it within the external chain, or **Remove** to drop it.
5. Click **Apply plugin changes** to activate the edited chain. Applying changes rebuilds the virtual source and can interrupt connected clients. Use **Discard changes** to restore the currently applied settings before leaving the editor.

Plugin order and settings are stored when you save the mixer preset. Use trusted plugin bundles because their native code runs inside TantiWire.

### Play guitar through Neural Amp Modeler

1. Install **Neural Amp Modeler LV2**, connect the guitar to your audio interface, and assign the interface's capture port to a strip. [Neural Amp Modeler LV2](https://github.com/mikeoliphant/neural-amp-modeler-lv2)
2. Switch to **Expert**. In **Effects → External plugins**, scan for plugins and add **Neural Amp Modeler**.
3. Select it and enter the absolute path to the capture, such as `/home/alex/models/amp.nam`, in **NAM model file**. Confirm that the session sample rate matches the model's expected rate. [NAM sample rate guidance](https://github.com/mikeoliphant/neural-amp-modeler-lv2#neural-amp-modeler-lv2)
4. Click **Apply plugin changes**. Use the plugin input and output levels to adjust the signal before and after the model.
5. For an amp-only capture, add a compatible mono cabinet impulse response plugin after NAM if you have one installed. Send the strip to a bus and select a stereo monitor output under **Routing** to hear it. [NAM cabinet guidance](https://github.com/mikeoliphant/neural-amp-modeler-lv2#neural-amp-modeler-lv2)
6. Click **Save preset** after applying changes. Keep the capture file at the saved location.

## Save and restore a setup

1. Click **Save preset**. If a preset is selected, choose **Overwrite** to update it or **Create new** to keep it and save a separate setup.
2. Enter a name of up to 48 characters. **Overwrite** starts with the selected name and lets you change it. Names must be unique regardless of capitalization.
3. Confirm with **Save** or **Overwrite**. The saved name appears next to **Saved presets**. Use **Cancel** to leave the library unchanged.

Open **Saved presets** and click a name to load that setup. This replaces the current mixer settings, including unsaved edits. Click the selected name again to restore its saved settings.

Use **Rename** beside an entry to change its name without loading it. Use **Delete** and confirm to remove an entry. Deleting the selected preset clears the selection and leaves the current mixer settings in place.

The saved preset includes strip order, names, device mappings, gains, mute, solo, polarity, effects, bus sends, pan, bus gains, and latency alignment. It stores external plugin settings and model paths. Keep copies of the plugin bundles and model files separately when moving your setup to another machine.

Hover over **Save preset** or **Saved presets** to see the library path.

| Platform | Default file |
| --- | --- |
| Linux | `${XDG_CONFIG_HOME:-$HOME/.config}/tantiwire/presets.json` |

Back up `presets.json` to keep the entire library and its selection. To restore a backup, close the app, replace the file, and relaunch. Choose your monitor destination when needed.

If `presets.json` is missing, TantiWire looks for the previous `mixer.json` in the TantiWire configuration directory and then in the older Linux Studio Mixer directory. Versions 1 through 5 appear as **Imported preset**. The first library change writes `presets.json` and preserves the original file.

## Troubleshoot common problems

| What you see | What to check |
| --- | --- |
| TantiWire cannot connect to PipeWire | Check that the desktop PipeWire session is running. With WirePlumber, `wpctl status` shows the active graph and discovered devices. [WirePlumber command reference](https://pipewire.pages.freedesktop.org/wireplumber/tools/wpctl.html) |
| **Input unavailable** or **Waiting for route** | Check the hardware connection and input selector. Choose the present device and port if their names changed. TantiWire retries a stalled connection after three seconds. Hover over **Route failed · retrying** for the detailed error. |
| **Route paused** or **Monitor paused** | PipeWire has paused the link. TantiWire keeps the connection and waits for it to become active. |
| Input is linked and the meter is silent | Verify signal and gain at the source, then check strip **Mute**, **Solo** on other strips, and the gate threshold. |
| The receiving app has no signal or shows fewer inputs | Check the strip meter and select **TantiWire** again. Use a client that exposes the full multichannel source and map its inputs by strip order. |
| The bus meter moves and the output is silent | Check the selected monitor bus and destination, confirm **Monitoring**, and verify the output device volume. A missing destination appears as **Output unavailable**. |
| A plugin disappears from the scan | Verify the installation and runtime library. Check that the plugin exposes a supported mono input and output and declares real-time-capable processing. |
| NAM loads with an error or the sound is unexpected | Hover over the status message for the full error. Verify the absolute model path, readability, and session sample rate. Check rack bypass, plugin enable state, and whether the capture needs a cabinet stage. |
| A preset seems to miss recent plugin edits | Click **Apply plugin changes** before **Save preset**. Verify the file location by hovering over either preset button. |
