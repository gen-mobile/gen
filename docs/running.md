# Running gen

gen runs on QEMU's AArch64 `virt` machine, on a Pixel 8
([hardware.md](hardware.md)) and, in part, in a browser (the
[demo](https://gen-mobile.github.io/gen/), built from `site/`). This page
is about QEMU.

Requirements: Rust (stable) with the `aarch64-unknown-none` target, and
`qemu-system-aarch64`.

```sh
cd kernel
cargo run
```

`cargo run` boots without a model; quit QEMU with `Ctrl-A X`. To use the
Generator, run through `tools/qemu.py`, which also starts the host side of
the model backend (`tools/model_bridge.py`):

```sh
cargo build --manifest-path kernel/Cargo.toml

# A deterministic fake model, no network: tap "Count my taps", then "Tap" twice.
tools/qemu.py --model fake --tap 180,204 --tap 180,136 --tap 180,136 --screenshot s.png

# Claude (needs `pip install anthropic` and `ant auth login` or ANTHROPIC_API_KEY).
# Type intents on the serial console and press Enter.
tools/qemu.py --model anthropic --interactive

# Be the model yourself: each request lands in tmp/manual/request-NNN.json and
# waits for tmp/manual/response-NNN.txt. Drive the device by appending
# commands (type, tap X,Y, screenshot PATH, sleep S, quit) to tmp/ctl.
tools/qemu.py --model manual --control tmp/ctl --disk tmp/gen.img

# The model that runs inside gen itself (docs/llm.md; very slow in QEMU).
tools/fetch_model.py model.gguf
tools/qemu.py --local-model model.gguf --control tmp/ctl

# The same model outside QEMU, in llama.cpp, with the same prompts: fast enough
# to try requests. `small` is a fake that answers like it (tip, bmi, coin).
llama-server -m model.gguf -c 4096 -np 1 --port 8089 --jinja --reasoning-budget 0 &
GEN_LLAMA=http://127.0.0.1:8089 tools/qemu.py --model llama --interactive
```

| Home (static) | After "Count my taps" and two taps | After typing "roll a die" |
| --- | --- | --- |
| ![Home](images/home-surface.png) | ![Counter](images/counter.png) | ![Dice](images/dice.png) |
| **After tapping "買い物リストを作って"** | **After typing "漢字"** | |
| ![Shopping list](images/shopping.png) | ![Han unification](images/han-unification.png) | |

Text is UTF-8 throughout, and CJK text is drawn with the glyphs of its
language (Japanese, Simplified or Traditional Chinese, Korean); see
[text.md](text.md).

Typing "roll a die" shows a function fault. `dice#roll` does not exist, so
the Generator asks the model for a Cell, assembles it on the host, and test
runs it. The fake model's first Cell reads kernel memory on purpose; the
fault goes back to the model, and the second Cell passes and is registered:

```
gen: model calls dice#roll {}
gen: function fault: dice#roll does not exist, generating a Cell
gen: Cell attempt 1 for dice#roll failed: test run faulted: exception class 0x24 at 0x47e00040 (offset 0x40 into the Cell), address 0x40080000
gen: Cell for dice#roll passed its test run: {"value":1} (150 bytes of code)
```

With `--disk`, what was generated survives a reboot. Run "roll a die" once,
then boot again with the same disk: the dice screen comes back, and "Roll
again" uses the stored Cell with no function fault:

```sh
tools/qemu.py --model fake --disk tmp/gen.img --type "roll a die"
tools/qemu.py --model fake --disk tmp/gen.img --tap 180,173
```

```
gen: store: loaded 1 generated Cells
gen: store: restored the last screen
gen: model calls dice#roll {}
```

The Store keeps at most 32 generated Cells. On each save the least recently
used ones beyond that are evicted; a later call brings them back through a
function fault.

## On a Mac's own cores

On an Apple silicon Mac, `--accel hvf` runs gen on the Mac's own cores
through macOS's hypervisor instead of emulating every instruction. It needs
no special build:

```sh
tools/qemu.py --accel hvf --model fake --interactive
tools/qemu.py --accel hvf --local-model model.gguf --control tmp/ctl
tools/qemu.py --accel hvf --model-disk model.disk --control tmp/ctl
```

Measured on an Apple M4 (macOS 26.3, QEMU 11.1.4), debug build:

| | M4, `--accel hvf` | Pixel 8 |
| --- | --- | --- |
| Start to the home screen, fake model | 0.7–0.8 s | |
| Start to a model that is ready, `--model-disk` | 9.4–9.9 s | 45 s |
| of that: reading, checking, instructions | 3 s, 1 s, 4 s | 2 s, 3 s, 20 s |
| "買い物リストを作って" | 2.2–2.5 s (95 tokens) | 4.6 s (a shorter answer) |
| Writes, after the first word | 41–45 tokens/s | 9.5 tokens/s |

Without a model the emulated machine is as quick to start: that time is
mostly the self-tests waiting for the timer.

What differs from the emulated machine:

- The interrupt controller is a GICv3; there is no GICv2. gen's own choice
  of timer works.
- `--el2` works on the M4, and with it gen's hypervisor self-test, the
  worker cores and the model. Older chips were not tried.
- There is no semihosting, so a panic does not end QEMU: gen prints the
  reason on the serial console, then an undefined instruction (the exit
  call), and stops.
- The cores are stricter than QEMU's. With the MMU off they fault on atomic
  read-modify-write instructions, so code that runs before `mmu::init` must
  not use them.

### A device in a window

`tools/virtual_phone.py` puts that together: a window on the Mac's screen,
the model with its ears ([voice.md](voice.md)), a disk that keeps what gen
made, the network, the debug bridge on a free port, and the Mac's
microphone and camera through checkouts of gen-mic and gen-camera beside
gen's or in `~/gen-pixel8/`. What is missing is left out, and it says so.

```sh
tools/virtual_phone.py --install-model talk.gguf   # the first time
tools/virtual_phone.py                             # from then on
```

- A click is a tap. gen has no driver for a keyboard: type a request in the
  terminal and press Enter, Japanese included.
- It listens to the input chosen in the Mac's System Settings and prints its
  name; `--sound mac:MacBook`, part of a name, takes another. "No sound from the microphone" on
  screen means that only zeros came: the input is muted or an app's virtual
  one, or the terminal is not allowed to use it (System Settings > Privacy &
  Security > Microphone, then open the terminal again).
- "写真を撮って" takes a picture with the Mac's camera once gen's own screen
  has asked; macOS asks too, for the terminal. `--picture testcard` takes a
  test picture instead.
- `--android` boots an Android guest as well ([hypervisor.md](hypervisor.md)),
  from `cf.bundle` and the newest `.simg` in `~/gen-pixel8/cf` or the
  directory given. The virtual machine then has 6 GiB of RAM. The model is
  ready after 17 s, and the notes app in the guest can be asked after about a
  minute (56 and 67 s). "メモを追加して、牛乳を買う" then leads to gen's permission screen,
  and the app saves the note, which is there again the next time.
- Ctrl-C in the terminal shuts Android down first, which takes about five
  seconds. Closing the window ends QEMU at once (its macOS window has no way
  to wait): to Android, a loss of power. It then mends its disk as it starts
  ([hypervisor.md](hypervisor.md)). `--android-reset` starts it as new.
- Either way the helpers stop too.
- Its disks are in `tmp/phone/`; delete `store.img` for a gen that has
  forgotten everything.
- The window alone is `tools/qemu.py --window`. gen draws each of its pixels
  as four there, since QEMU counts a Retina screen's small ones.

On the same M4 the model with its ears is ready 14 s after the start. A
synthetic voice said "買い物リストに牛乳と卵を追加して" (3.2 s of sound); the finished
list was on screen 5.0–5.2 s after the tap, 1.6–1.8 s after the sound
ended. gen heard "買い物リストに牛乳と卵を追加", without the "して", three times of
three. Real voices were not measured.

## More

- Drive gen from the host with `adb` (screenshots, taps, typing, memory):
  add `--bridge 5555`; see [debug-bridge.md](debug-bridge.md).
- Call the AppFunctions of a fake notes app: `--provider stub`; of real
  apps in an Android guest: [providers.md](providers.md) and
  [hypervisor.md](hypervisor.md).
- Open a web page: `--network user`, then type
  "https://example.com/ を読んで" (fake model) and allow the server:
  [network.md](network.md).
- Take a photo: `--camera stub` gives gen a test-card camera; type
  "写真を撮って" (fake model), allow the camera, and the photo is on screen.
  Real pictures come from a gen-camera frame source: [camera.md](camera.md).
- Talk to it: `--mic SOCKET` with a gen-mic sound source puts a button to
  talk at the bottom of the screen: [voice.md](voice.md).
- Let gen propose an Intent from a notification: with `--bridge 5555`,
  `adb shell notify 冷蔵庫 牛乳が残りわずかです`, allow, and tap the proposal;
  see [anticipation.md](anticipation.md).
- Check compatibility: `tools/conformance.py`
  ([compatibility.md](compatibility.md)).
- Run the proofs: `tools/kani_check.py` and the Lean checks
  ([verification.md](verification.md)).

## Assembling Cells

Assembling needs `clang` (or `aarch64-linux-gnu-as`) on the host. The
assembler sits behind its own kernel interface (`Toolchain`) so it can move
on-device later.

## Boot log

Expected serial output at the start of a boot:

```
gen: hello from the kernel
gen: running at EL1
gen: MMU on, user window 0x47e00000 (2048 KiB)
gen:   0x009000000 -> 0x009000000
gen:   0x040080000 -> 0x040080000
gen:   0x047e00000 -> 0x047e00000
gen:   0x080000000 -> unmapped
gen: breakpoint #42 at 0x..., resuming
gen: timer ticked 3 times at 10 Hz
gen: heap works: ["clock#now"] (112 bytes used)
gen: running Cell 'hello'
cell: hello from EL0
gen: -> exited with 7
gen: running Cell 'snoop'
cell: the kernel refused a buffer outside this Cell
gen: -> faulted: exception class 0x24 at 0x47e00028, address 0x40080000
gen: function clock#now (0 params, returns Object): Returns the time since boot. ...
gen: running Cell 'clock' with grants [clock#now, weather#today]
cell: {"uptimeMs":300}
cell: contacts#list: not granted to this Cell
cell: weather#today: granted but does not exist yet
gen: -> exited with 0
gen: display ready, touch ready
gen: nothing is installed; everything will be generated on demand
gen: model backend: host bridge
action: {"action":{"context":{"text":"Count my taps"},"name":"suggestion",...},"version":"1.0"}
action: {"action":{"context":{"count":0},"name":"increment",...},"version":"1.0"}
```
