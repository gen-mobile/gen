# Moving a body

A human body is a machine with very many joints. gen treats it as a device
it can move, with two device Functions: `motion#move` and `motion#pose`.
The body is on the other end of a link, like the camera's frame source, and
lives in [gen-motion](https://github.com/gen-mobile/gen-motion). So
far it is a **simulated person** in a physics engine: no hardware, and
nobody is moved. What is settled first is what has to hold before anything
real is ever connected: who allows it, how far, how fast and how strongly
gen may ask a joint to go, and how it stops.

![gen asks; the body waves; gen has let go](images/motion.png)

[The wave as a moving picture](https://github.com/gen-mobile/gen-motion/blob/main/docs/images/wave.gif)

## Trying it

```sh
pip install mujoco                       # and Lean on the PATH (proofs/README.md)
cargo build --manifest-path kernel/Cargo.toml
../gen-motion/source/gen_motion_body.py --listen /tmp/body.sock &
tools/qemu.py --model fake --body /tmp/body.sock --interactive
```

The fake model knows 手を振って (wave), 両腕を上げて (stretch), お辞儀をして
(bow), 肘を曲げて (elbow) and 姿勢を見せて (posture); any other model writes
its own poses. `gen_motion_body.py --hold rightElbowFlexion` holds that joint, as a hand on the arm would. `--body stub` is a body for tests that
needs nothing installed.

## What the model sees

```
- motion#pose(): How the user's body stands now. ...
- motion#move(poses: [{joint: degrees}] (1 to 8; ...), seconds?: number (...)):
    Move the user's body, only as they asked. It takes the poses one after the other,
    holds the last for a moment and is then let go. Joints, in degrees from standing ...
```

A wave is four poses:

```json
{"poses": [{"rightShoulderAbduction": 85, "rightShoulderRotation": -80, "rightElbowFlexion": 110},
           {"rightElbowFlexion": 50}, {"rightElbowFlexion": 110}, {"rightElbowFlexion": 50}]}
```

There are 26 joints: neck and back (2 each), and on each side shoulder (3),
elbow, forearm, wrist, hand, hip (2), knee and ankle. Joints of one pose
arrive together. The result says whether the movement finished or why it
stopped, where the joints ended, and, for the pose furthest from where it
began, where the hands, face and so on were (`where`, in cm) and the URL of a
drawing (`gen-photo:`, as for the camera).

## What a real model makes of words

Tried 2027-01-01 with Claude, in sessions that saw nothing but gen's
requests, moving the MuJoCo body:

| Words | What it did |
| --- | --- |
| 伸びをしたい | 7 poses: arms up, back and neck bent back, down again |
| うなずいて | 4 poses: the neck forward and back, twice |
| 右手で鼻をさわって | Knowing only angles, it ended 9.5 cm from the nose. Told where the hand and nose are (`where`), 3 cm, then 1 to 2 cm on its own second try |
| 両手を頭の上にのせて | The body leaned forward under the raised arms. Told that unnamed joints are loose, and where the top of the head is, both hands were on it at the first try |

It also wrote `motion#step` with its proof, accepted by Lean at the first
attempt. These are single runs, not a rate of success, and the small model
on the device has not been tried.

![Three movements the model made from words](https://raw.githubusercontent.com/gen-mobile/gen-motion/main/docs/images/words.gif)

## Rules

1. **The user holds it.** `motion` is a package of its own, of kind
   `Actuator` (`permission::ACTUATORS`): reading the body
   ([anticipation.md](anticipation.md)) never implies moving it. gen's own
   prompt says what would move; a revocation counts from the next call.
2. **A touch stops it.** While a body moves, the screen shows it and
   nothing else, and a touch anywhere ends the movement. gen looks for one
   before every command.
3. **Limits are gen's, not the body's or the model's.** Each joint's range,
   speed and force are in one table (`motion::JOINTS`), meant to be well
   inside what a healthy adult does. They were picked by hand for the
   simulation and are **not medical advice**.
4. **Every command comes from a proved Cell** (below). Without one, nothing
   moves.
5. **It gives way.** A joint more than 15 degrees from where gen asked it to
   be is held by something or someone. gen lets go of the whole body, and
   does not take hold again in that movement.
6. **It is borrowed.** Each movement ends with gen letting go, finished or
   not, and a body lets go by itself when no command comes for 300 ms.

## `motion#step`: the proved part

One Cell decides every command: for one joint and the next 50 ms, where it
should be and the strongest force to use. Its spec is
[`proofs/Gen/Specs/MotionStep.lean`](../proofs/Gen/Specs/MotionStep.lean);
the model writes the Cell with a proof when it is first needed, like any
Function with a spec. [`proofs/Gen/Motion.lean`](../proofs/Gen/Motion.lean)
then proves, for **any** Cell that meets the spec, whatever the model asks
for and whatever the body does at every step:

| Theorem | For a whole movement |
| --- | --- |
| `stays_in_range` | No command is outside the joint's range (commands start inside it). |
| `never_fast` | No command is further from the one before than the joint's pace. |
| `never_strong` | The force is the joint's limit, or 0. |
| `lets_go_for_good` | From the step at which a joint was held back, its force is 0 to the end. |
| `arrives` | A joint that nothing holds back gets to the nearest angle in its range, in the steps the distance takes. |

What the proof does not cover: that the body does what it is told (the
physics, or a stimulator's hardware), the table's numbers, the compiler, and
the kernel's loop around the Cell, which the theorems describe as `drive`
by reading only. For the last two, `motion.rs` checks each answer against the limits
again before it is sent. Joints are limited one by one: nothing here knows
that two safe angles together can be an awkward pose. A hand that meets the
body is a joint held back.

## The link and `gen-motion/1`

On QEMU, a virtio-console on a bus with exactly four ports (`tools/qemu.py
--body stub|SOCKET`). Without it gen has no motion Functions. One JSON line
each way, each with the request's `id`:

```
gen:  {"type": "hello", "protocol": "gen-motion/1"}
body: {"type": "hello", "protocol": "gen-motion/1", "source": "name"}
gen:  {"type": "drive", "ms": 50, "joints": {"rightElbowFlexion": [450, 150]}}
body: {"type": "body", "angles": {"rightElbowFlexion": 431, ...},
       "parts": [[x1, y1, x2, y2, radius, light], ...],
       "points": {"nose": [208, 0, 1587], "rightFingertips": [25, -201, 690], ...}}
body: {"type": "error", "error": "text"}
```

Angles are tenths of a degree, forces tenths of a newton metre. `drive` says
where joints should be `ms` from now; joints it leaves out are let go, and
`ms` 0 with no joints lets go of all and asks where they are. `parts` is the
body as seen, in a picture of 1600 x 2000 units: thick lines, the farthest
first, `light` 0 to 100. gen draws them itself. `points` (optional) is where
parts of the body are, in millimetres forward, left and up from the floor
between the feet; the model gets them in centimetres, so that it can see
whether a hand got where it should.

The simulated body is in
[gen-motion](https://github.com/gen-mobile/gen-motion): 1.7 m and 70 kg, in
[MuJoCo](https://mujoco.org). Its limbs fall when let go; its back and neck
hold themselves up. Its pelvis is fixed in space, so it cannot fall over,
walk or squat: balance is the person's own, and gen does not attempt it.

## Checks

| What | How |
| --- | --- |
| The theorems above | `cd proofs && lake build` |
| The example Cell meets the spec | `tools/pcc.py check motion#step proofs/examples/motion_step/program.lean proofs/examples/motion_step/proof.lean ARGS` |
| Asks first; commands on the wire stay within the limits; stops at a touch; gives way when held; lets go at the end; nothing moves after a no or without Lean | `tools/motion_check.py`, with the stub, and with `--gen-motion DIR` |
| An answer outside the limits is never sent; joints arrive together; drawing stays on the screen | `cargo test` in `verify/` |
| The `motion` package asks first | Kani: `the_camera_asks_first`, `defaults`, `apps_run_only_with_the_users_yes` |
| Permission, arguments, no body, no proof | Conformance suite `motion` |

## With what gen reads from the body

After a short night, gen can propose a stretch beside its other proposal
([anticipation.md](anticipation.md)) when there is a body to move. As with
every proposal, nothing runs until the user taps it, and the movement then
asks for its own permission.

## Next

- **Where the movement goes**: poses that are safe together (nothing stops a
  hand from hitting the face), and targets in space instead of angles.
- **Reading a real pose** from the camera, still moving only the simulation.
- **Real actuators** (electrical muscle stimulation, haptic cues, an
  exoskeleton) are a separate decision. They need limits and a stop in
  hardware that do not depend on gen, and numbers from people qualified to
  set them.
- **Without a host**: on the on-device model alone nothing moves, since the
  proof checker is on the host; a registry could hand over a proved
  `motion#step`.
