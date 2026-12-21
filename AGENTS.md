## Project

Linux Studio Mixer is an open-source, native Linux audio mixer with real-time DSP, multi-device capture, and virtual audio routing.

Read `PROJECT_SPEC.md` for requirements and `ROADMAP.md` for development priorities.

## Stack

- Rust Stable, Edition 2024.
- egui + eframe for GUI.
- Native PipeWire integration via pipewire-rs.
- Rust-native DSP.
- Cargo, Serde, RustFFT, and tracing as needed.

## Development rules

- Write idiomatic, modular, maintainable Rust.
- Prefer simplicity over premature abstractions.
- Avoid unnecessary dependencies.
- Verify library APIs against official documentation.
- Keep GUI, audio backend, DSP, and persistence separated.
- Minimize `unsafe` and document its safety invariants.
- Never fake functionality, test results, or audio measurements.
- Never modify global system configurations or use sudo without permission.
- Keep documentation and roadmap synchronized with implementation.

## Real-time audio

- No allocations, blocking locks, disk I/O, or synchronous logging in audio callbacks.
- Use preallocated buffers, atomics, and non-blocking queues.
- Use f32 for internal audio processing.
- Smooth parameter changes to avoid audible artifacts.
- Account for latency, clock drift, and independent USB audio devices.
- Never persist temporary PipeWire IDs.
- Clean up only resources owned by the application.

## Testing

- Support a functional demo mode without physical audio hardware.
- Test DSP using deterministic synthetic signals.
- Clearly distinguish simulated and physical audio.
- Run the following before completing changes:

```bash
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Report failures and untested functionality explicitly.

## Collaboration

- Explain important architectural decisions and Rust concepts.
- Keep source code, identifiers, comments, and documentation in English.
- Work incrementally according to the roadmap.
- Ask before making major architectural changes.
- Prioritize working software over feature quantity.