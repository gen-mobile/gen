# The model on the device

gen can run its own language model, on its own cores, with no computer and
no network behind it. It is one more backend behind the
[Generator](concepts.md#generator)'s model interface; the bridge to a
larger model on a computer stays, and still writes what this one cannot.

```
user's Intent
  -> Generator (generator.rs)
       -> system prompt for sketches (sketch.rs), conversation
            -> Local (local_model.rs) -> gen-llm (llm/), on every core
       <- "# Shopping\n- [ ] milk" or "@clock#now {}"
       <- expanded to A2UI / callFunction (sketch.rs)
  -> the same checks, permissions and renderer as for any model
```

## The model

**Gemma 4 E2B**, the version trained for 4-bit weights (`Q4_0`), 2.6 GB.
Of the small models tried it wrote gen's screens best, and it suits a phone:

- half of the weights are a table that is only looked up, so each token
  costs about as much as in a model half the size;
- only the first 15 of its 35 layers remember anything, so reading a prompt
  stops there;
- most layers look back 512 tokens, so the memory it needs beside the
  weights is a few hundred MB.

It can also hear: `tools/ears.py` adds its audio encoder, and then gen takes
speech ([voice.md](voice.md)).

`tools/fetch_model.py` downloads it and checks its SHA-256. The weights are
Google's, under their own terms; gen's repository does not contain them.

## Sketches

A2UI is JSON with ids that refer to each other. A model of this size does
not write it reliably, and a screen takes hundreds of tokens. So it writes a
**sketch**, a few lines of Markdown, and gen makes the A2UI:

```
# Push-ups
3
[+1](add count=3)
```

A Function call is one line, `@package#name {"key": value}`. Everything
behind `sketch.rs` sees ordinary A2UI and `callFunction`, so catalogs,
permissions and tests do not depend on which model wrote the screen. The
screen is drawn while it is being written, line by line.

![A shopping list the local model wrote](images/local-model-shopping.png)

*"買い物リストを作って", written by gen's own model in QEMU.*

What the sketch cannot say, the small model cannot draw: images, text
fields, and layouts beyond rows of buttons.

### How well it does

Three sets of short requests in five languages, answered through llama.cpp
with gen's prompt and graded by a pattern (and by eye where the pattern was
too kind):

| Set | First prompt that was tried on it | Now |
| --- | --- | --- |
| 16 cases the prompt was written with | 11 | 15 |
| 14 more | 8 | 12 |
| 14 more | 9 | 11 |

The prompt was changed after looking at each set, so "now" flatters it;
expect something like the 8 and 9 of 14 on requests it has not met, and
better on taps, which were most of the failures. It does not try a Function
it was not told about (taking a photo).

Asked to calculate something, it used to answer from memory, often wrongly
(a BMI, the weekday of a date): it called a Function for 8 of 16 such
requests. Since 2027-01-01 the prompt says that its own numbers are not to be
trusted and shows more such calls, and it calls one for all 16, and for 24 of
28 it had not met. What it then writes is the next section.

## Formulas: Functions the small model makes

A model of this size cannot write a Cell: no assembly that runs, no Lean
proof. It can write a few lines of Python. So that is what gen asks for when
a Function is missing, and gen does the rest on the device, without a
computer:

```
"身長172cm、体重65kgのBMIは？"
  -> @bmi#calculate {"height_cm": 172, "weight_kg": 65}      no such Function
  -> def calculate(height_cm, weight_kg):                    the model writes
         bmi = weight_kg / (height_cm / 100)**2
         return {"bmi": bmi}
  -> a program in the language of proof-carrying Cells       gen (formula.rs)
  -> AArch64 code, 1.2 KB                                    gen (cell_program.rs)
  -> run as a Cell: {"bmi": 21.9713}
  -> gen's own screen: is this the right calculation?        the user
  -> registered, and kept in the Store
```

![The formula the model wrote, on gen's screen](images/formula.png)

**The language** is the part of Python a formula needs: assignments, `if`,
arithmetic, comparisons, `round`, `min`, `max`, `sum`, lists, dicts,
`[... for i in range(n)]`. gen adds `random`, `choice`, `days` and `today`.
Python never runs. gen works out each result as an exact fraction of whole
numbers over the arguments, so 0.1 + 0.2 is 0.3, and a division by zero or
a number too large gives no answer instead of a wrong one. When an argument
later comes with more decimals than the Cell was made for, gen makes it again
from the source.

Roots, logarithms and powers with a variable exponent are not in it. gen does
not ask the model to try another way: asked again for compound interest, it
wrote simple interest, which runs and is wrong. gen says that it could not
make the Function, and remembers it: `tools/registry.py wishes --store DISK`
lists what a larger model or a developer should write.

**The user checks the formula.** gen can show that the Cell calculates what
the formula says. Nobody but the user knows if the formula is what they
meant, and the model is no help: asked to check its own work, it approved
every mistake we showed it. So gen shows the formula, the values and the
result on its own screen, says which arguments were not used, and lets the
user keep it, drop it, or say what is wrong, which the model then corrects.
A Function that takes no values, such as a coin, is kept without asking.

**How well it does**, with each request new to it: of 14, it gave the right
result for 12. One it worked out in its head, rightly, without a Function;
one (the sum of two dice) was refused by a check that has since been
corrected. One of the 12 is right only for most values: its leap year
forgets that 2000 was one. That is the kind of mistake the user has to
see.

**What checks the compiler.** With a computer connected, Lean proves each
formula's Cell before it is kept, and compiles it again: the bytes have to be
the same. Without one, the device is on its own, so
`tools/formula_check.py` compares it beforehand with the compiler in
`tools/pcc.py` and clang (the same bytes for random programs), with Python
(the same results, in an emulator) and with Lean.

**Where it came from** stays with it. The Store keeps, for every Function
made on the device by any model, which model wrote it and which words of the
user it was for; `functions#origin` tells the user. It can be published like
any other ([registry.md](registry.md)).

The model writes formulas in a conversation of its own. Behind the
instructions for screens it went on writing screens. gen-llm keeps a second
cache for that (`Session::aside`), so the long instructions for screens are
not read again afterwards.

## The runtime

`llm/` (the crate `gen-llm`) reads GGUF and runs this one architecture. It
is `no_std`, allocates nothing while computing, and takes the cores as a
trait, so the same code runs in the kernel and on a computer:

```sh
cd llm
cargo run --release --target aarch64-apple-darwin --example run -- MODEL.gguf 4 SYSTEM.txt "日本の首都は？"
```

- Matrix products use `SDOT`, or `SMMLA` where the core has it, which reads
  prompts about 1.4 times as fast. Both are chosen at run time, and a test
  compares every path with plain arithmetic.
- It agrees with llama.cpp as well as llama.cpp agrees with itself. On two
  prompts the token ids are identical, and the log probabilities of the
  likeliest tokens differ by up to 0.2 and 0.5, as they do between
  llama.cpp's own settings (`-ub 32`, `--no-repack`): activations are rounded
  to 8 bits on the way. Against the same arithmetic without that rounding,
  gen's error on the shorter prompt lies inside the range of llama.cpp's.
  Small differences can still tip a close choice: 5 of 8 replies were the
  same to the letter. `GEN_TOP=1` prints the numbers.
- gen always takes the likeliest token: the same request gives the same
  screen.
- The part of a prompt that was already read is not read again. gen reads
  the system prompt at boot, and a conversation only grows at its end.

On the other cores the kernel runs only this arithmetic (`smp.rs`); they
have no heap and touch nothing but the weights and the model's memory.

| | Reads | Writes |
| --- | --- | --- |
| Apple M4, 4 cores | 207–225 tokens/s | 29 tokens/s |
| Apple M4, 1 core | 78 tokens/s | 13 tokens/s |
| Pixel 8, 5 cores (Cortex-X3 at 2.0 GHz, four A715 at 1.8 GHz) | 77 tokens/s | 9.5 tokens/s |
| Pixel 8, at the bootloader's clocks | 51 tokens/s | 2.2 tokens/s |

On the Pixel 8 a shopping list takes 4.6 s, its first word 0.2 s. From
`fastboot boot` to a model that has read its instructions it takes 45 s: 2 s
to read the weights, 3 s to check them, 20 s for the instructions.

## Where the weights are

The weights live in high RAM (`isolation::GUEST_HIGH_START`): all of it, or
beside an Android guest the GiBs after the guest's share (`gen.guest_gib=N`,
`isolation::model_ram`). On the Pixel 8 gen uses four such GiBs and a guest
gets them all, so there it is still one or the other.

Beside a guest the two take turns: the guest's vCPUs leave the worker cores
when the model starts to compute and come back when gen next runs the guest
(`vm::pause`). The guest's clock goes on meanwhile. On an M4 the model wrote
57 tokens in 1.5 s with Android up, 38 tokens/s.

At boot gen copies them from storage. `tools/model_image.py` writes a header
with the SHA-256 of each 64 MiB of the file, and gen knows the SHA-256 of the
header (`local_model.rs`, `DIGESTS`): it runs these weights and no others, and
says so if a byte differs. On the Pixel 8 they are in the last 4 GiB of
`userdata`, far behind the Android guest's disk at its start.

```sh
tools/fetch_model.py model.gguf

# QEMU, from a disk as on the phone (slow: every instruction is emulated)
tools/model_image.py model.gguf --out model.disk
tools/qemu.py --model-disk model.disk --control tmp/ctl

# QEMU, straight into RAM
tools/qemu.py --local-model model.gguf --control tmp/ctl

# Pixel 8: the last 4 GiB of userdata, nothing else (the size in blocks is
# this phone's; `adb shell ufs gpt` or `fastboot getvar partition-size:userdata`)
tools/model_image.py model.gguf --partition-blocks 28746261 --out model.simg
fastboot flash userdata model.simg
```

Reading, checking and warming up happen in steps of about 200 ms while the
shell is idle, so the screen and the debug bridge work from the start; a
request that comes earlier waits for the rest.

| Boot argument | |
| --- | --- |
| `gen.model=host` | leave the model off |
| `gen.model=later` | load it only on `adb shell model load` |
| `gen.clocks=boot` | on the Pixel 8, compute at the clocks the bootloader left |
| `gen.utc_offset=540` | minutes from UTC, for `clock#now` |

On the Pixel 8 gen raises the clocks of memory and cores while the model
computes and puts them back afterwards (`zuma::Fast`): the bootloader leaves
memory at its lowest rate, and each token reads more than a gigabyte.

## What goes where

| | Local model | Model on the host |
| --- | --- | --- |
| Screens, Function calls | yes | when there is no local model |
| Speech to text ([voice.md](voice.md)) | yes, if it has its ears; the sound stays on the device | when there is no local model |
| Proposals from notifications, mail and the calendar ([anticipation.md](anticipation.md)) | yes, they stay on the device | when there is no local model |
| Functions that calculate (formulas) | yes | when there is no local model, as proved Cells |
| Other Cells, and proofs | no | if one is connected |

Without a host, a Function that is more than a calculation cannot be built,
and gen says so.
