# BrainDump — one physical next step, inferred entirely on your own machine

*Submission draft for the Lemonade Developer Challenge. Status: prepared, not yet submitted.*

## The app

Every productivity app shows you the mountain. BrainDump refuses.

You dump a week of chaos into one message. The model reads all of it,
files every distinct task into a hidden reserve, and puts **exactly
one physical next step** on screen — not a title, an action: the
exact thing your hands do in the next two minutes. Press DONE and the
next one appears, in the order the model chose. You never see the
list. For people with ADHD or executive-function overload, the list
is the problem; one step is the product.

## How it works

Hosted model APIs would mean the most unfiltered text a person
produces — a raw brain dump of everything they are stressed about —
leaves their device on every single capture, costs money per call,
and stops working offline. BrainDump instead runs its entire AI
core on **Lemonade by AMD**, locally:

- Lemonade 2026.49.0 serves `Qwen3-4B-Instruct-2507` (GGUF) through
  its OpenAI-compatible API on `localhost`. The dump never leaves
  the machine. No account, no API key, no per-call cost, works on a
  plane.
- The backend core is written in **Rust** (`rust/braindump`):
  the Lemonade client, the extraction/normalisation contract, the
  single-active-task store, and the HTTP API — plus a small built-in
  web surface so the whole loop runs from one binary.
- **Photo intake is local too.** The web surface (file picker,
  paste, or drag-and-drop) posts the photo to
  `POST /api/v1/tasks/image`; a second local Lemonade model,
  `Qwen3-VL-4B-Instruct` (GGUF), transcribes the note **verbatim** —
  it is never asked to extract or summarise — and the transcription
  enters the exact same triage path as a typed dump, guards and all.
  A photo with no readable tasks files nothing and says so.

## Why it matters (community impact)

- **Privacy where it is most sensitive.** A brain dump is closer to a
  diary than to a search query. Local inference turns "trust our
  cloud with your inner monologue" into "your thoughts stay on your
  laptop" — the difference matters most to exactly the overwhelmed
  users the app serves.
- **Zero marginal cost, zero lock-in.** A support tool for executive
  function should not meter its help. On-device inference makes the
  app free to run forever, for anyone, including people who cannot
  pay for API credits or a subscription.
- **Modest hardware is enough.** The verified setup below is a 2021
  laptop running the model on CPU. On Ryzen AI hardware — the machines
  Lemonade is built for — the same stack gets the GPU/NPU backends
  and the latency drops accordingly.

## Technical depth

- **Full implementation, not a demo stub.** The Rust triage module
  enforces its guards exactly: extraction capped at 20
  tasks per dump; titles ≤ 120 chars, steps ≤ 160; a "step" that
  merely restates its title is rejected; estimates normalised
  (minutes default 15, energy low/medium/high); duplicates dropped
  within a dump and against already-live tasks; greetings refused
  ("hi" is not a task); provider failure returns *nothing* rather
  than an invented step — and the capture path then files the user's
  own words verbatim through a deterministic fallback, so an outage
  can never silently eat a week of thoughts.
- **One invariant, everywhere.** Only the head of the model's order
  is ever active. A new dump never yanks the task you are mid-step
  on; completing or skipping promotes the next in order. The reserve
  is only ever exposed as a count.
- **Deployment notes** (`lemonade/`): the official embeddable build
  needs glibc 2.38, so on an older host it runs unmodified inside an
  Ubuntu 24.04 container; `xz-utils` is required because backend
  binaries ship as `.tar.xz`; the llama.cpp backend is pinned to CPU
  inside the container (on AMD hardware `auto` is correct and
  preferred). Model choice: a 4B instruct GGUF is the smallest class
  that follows the strict JSON schema reliably; Q4_K_M keeps it at
  ~2.4 GB.

## Verified end-to-end (2026-12-03)

On the development laptop (Intel i7, CPU-only llama.cpp):

- Lemonade health endpoint: `status: ok`, version 2026.49.0.
- A nine-loose-end dump ("call the dentist about this painful crown…
  send the overdue deposit… order a birthday gift for Mom…") was
  extracted by the local model into **8 ordered tasks** — every item
  found, nothing invented — each with a concrete first micro-step,
  minutes, and energy; the painful crown correctly first. ~15 tok/s
  generation; the full extraction took ~85 s on CPU.
- HTTP flow verified: `POST
  /api/v1/tasks` filed 3 tasks (1 active, 2 hidden in reserve,
  `step_source: engine`); `GET /api/v1/focus` showed the one thing;
  `complete` surfaced the next; `skip` rotated correctly; a greeting
  dump returned a 400.
- With Lemonade stopped, the same dump filed the user's words
  verbatim through the fallback — labelled as fallback, never
  dressed up as model output.
- Photo intake, same day: a rendered note photo (six items, mixed
  fonts, slight rotations, ruled paper) was transcribed by the local
  vision model word-for-word, then filed through the unchanged
  triage path as **6 ordered tasks** — the painful crown first —
  each with a concrete first micro-step, nothing invented
  (`POST /api/v1/tasks/image`, ~110 s for vision + triage on CPU).
  A text-free landscape image returned the explicit "No readable
  tasks in that image" error and filed nothing.

Honest trade-off: a hosted frontier API answers in seconds; a local
4B on CPU takes about a minute for a large dump. For a capture-first
app that files in the background and shows one step, that is the
right trade — and it disappears on hardware with a real Lemonade
backend.

## Not yet built

Voice-note intake (Lemonade's whisper.cpp recipe is the local path)
and the WhatsApp surface. The remaining follow-ups are stated
plainly rather than demoed dishonestly.

## Run it

```sh
# Lemonade (see lemonade/README.md)
docker run -d --name lemonade -p 127.0.0.1:13334:13334 \
  -v lemonade-cache:/root/.cache -v lemonade-config:/root/.config \
  lemonade:2026.49.0
docker exec lemonade /opt/lemonade/lemonade pull Qwen3-4B-Instruct-2507-GGUF

# The Rust core (see rust/README.md)
cd rust/braindump && cargo build --release
./target/release/braindump demo "your messy week, in one paragraph"
./target/release/braindump serve   # http://localhost:8080

# Photo intake uses a second model in the same Lemonade server
docker exec lemonade /opt/lemonade/lemonade pull Qwen3-VL-4B-Instruct-GGUF
```
