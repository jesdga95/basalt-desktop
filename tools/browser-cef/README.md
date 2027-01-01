# Browser rendering experiments

Desktop uses the Rust CDP controller. These opt-in Linux experiments stay out of the shipped app.

## Local comparison

Run each installed browser on the same machine and desktop session. Use a dedicated test account and
a clean profile. The fixture binds to a random loopback port and runs 120 DOM button clicks per launch.

```sh
python3 tools/browser-bench.py chrome /usr/bin/google-chrome
python3 tools/browser-bench.py cef /path/to/cefsimple
python3 tools/browser-bench.py servo /path/to/servoshell
```

Each command prints three samples. Ready time ends at the first animation-frame callback reaching the
fixture server. Interaction time measures a scripted DOM click through the next animation frame. It excludes
model latency, approval time and the GPUI preview. RSS sums the process group and double-counts shared
pages. CPU is process-group CPU time over wall time in units of one core, excluding processes that already
exited. NVIDIA framebuffer usage is sampled by PID with nvidia-smi pmon when available. Null means unobserved.
Chrome runs headless. The CEF and Servo clients may require a display. Record compositor and GPU differences
before drawing conclusions.

## Off-screen CEF to GPUI

Use a Linux x86-64 CEF minimal SDK with a working Chromium sandbox. The probe targets CEF 150.
Set CEF_ROOT to the absolute path of the extracted SDK. Keep the SDK and runtime files outside the source tree.

```sh
cmake -S tools/browser-cef -B target/cef -DCEF_ROOT="$CEF_ROOT" -DCMAKE_BUILD_TYPE=Release
cmake --build target/cef --parallel 4
cp -r "$CEF_ROOT"/Resources/. target/cef/
cp -r "$CEF_ROOT"/Release/. target/cef/
cargo build --locked -p basalt-desktop --example cef_preview
target/cef/browser_probe | target/debug/examples/cef_preview
```

The C++ adapter renders a fixed animated page with CEF windowless rendering. It writes 960 × 540 BGRA
frames to a pipe. Rust bounds the frame queue and uploads each buffer to GPUI. This exercises off-screen
compositing with a CPU copy. GPUI 0.3 exposes its native surface drawing API on Apple platforms only.
A Linux zero-copy path would need GPU buffer import and lifetime synchronization in the renderer.
The probe has no model tools, browsing, credential access or interactive control.
