# BrainDump core, in Rust, on Lemonade

The AI-backed core of BrainDump: the part that turns a raw thought
dump into an ordered set of tasks and puts exactly one physical
next step on the surface.

The dump goes to a **local Lemonade server**, over the
OpenAI-compatible chat-completions contract — it never leaves the
machine, and there is no API key or per-call cost.

## What's inside

- `src/llm.rs` — Lemonade chat-completions client (system prompt,
  user message shape, temperature 0.2, JSON response format), plus
  the vision transcription call used by photo intake: a second
  model (`Qwen3-VL-4B-Instruct-GGUF`) reads a photo of a note and
  returns its task text **verbatim** — extraction and ordering stay
  with the text path, so a photo gets the identical contract.
- `src/triage.rs` — the extraction contract:
  every distinct task extracted and ordered by the model; titles
  capped at 120 chars, steps at 160; a step that restates its title
  is rejected; minutes/energy normalised (defaults 15 / medium);
  duplicates dropped; at most 20 tasks per dump; greetings refused;
  cross-message dedupe against live titles; and the deterministic
  verbatim fallback that files the user's own words when the model
  is unreachable.
- `src/store.rs` — the single-active-task invariant: only the head
  of the order is ever active, a new dump never yanks the task you
  are mid-step on, completing or skipping promotes the next in the
  model's order. In-memory, with an optional JSON snapshot file.
- `src/main.rs` — the HTTP API plus a small built-in web surface.

Photo intake: the web surface takes a file, a paste, or
a drag-and-drop and posts it to `POST /api/v1/tasks/image`; the
vision model transcribes it, and the transcription is filed through
the same dump path as typed text. A photo with no readable tasks
returns a clear error and files nothing. Not built yet:
voice-note intake and the WhatsApp surface. Lemonade ships a
whisper.cpp recipe, so local voice intake is the natural next step.

## Build and run

```sh
cargo build --release

# one-shot: a dump in, the ordered list and your one thing out
./target/release/braindump demo "call the dentist about the crown, send the venue deposit, order Mom a gift"

# server: http://localhost:8080 (page at /, API under /api/v1)
./target/release/braindump serve
```

Configuration (environment):

| Variable | Default | Meaning |
| --- | --- | --- |
| `LEMONADE_BASE_URL` | `http://localhost:13334/v1` | Lemonade OpenAI-compatible base URL |
| `BRAINDUMP_MODEL` | `Qwen3-4B-Instruct-2507-GGUF` | Model Lemonade should run |
| `BRAINDUMP_VISION_MODEL` | `Qwen3-VL-4B-Instruct-GGUF` | Vision model for photo intake (same Lemonade server; loaded per request, text triage keeps using `BRAINDUMP_MODEL`) |
| `MODEL_TIMEOUT_SECONDS` | `300` | Per-call timeout (local inference is slower than hosted) |
| `PORT` | `8080` | HTTP listen port |
| `BRAINDUMP_STATE_FILE` | unset | Optional JSON snapshot path for the task store |

Caller context, the fields sent to the model:
`available_minutes` and `energy` come from the `X-Available-Minutes`
/ `X-Energy` headers (defaults 30 / medium); `time_of_day` is derived
from the local clock. Identity seam: the `X-Phone-Number` header, defaulting to `demo`.

## API

| Route | Purpose |
| --- | --- |
| `GET /api/v1/health` | Engine, model, base URL |
| `GET /api/v1/focus` | The one active task + hidden reserve count |
| `POST /api/v1/tasks` | File a `title` or a whole `dump` (201) |
| `POST /api/v1/tasks/image` | File a photo of a note: `{image}` as a data URI or bare base64 (or `{image_base64, media_type?}`); vision-transcribed, then filed like a dump (201, plus `transcription`, `source: "image"`, `vision_model`); 400 when the photo holds no readable tasks |
| `POST /api/v1/tasks/{id}/derive` | Re-derive a first step for a task that has none |
| `POST /api/v1/tasks/{id}/complete` | Mark done, surface the next |
| `POST /api/v1/tasks/{id}/skip?mode=reserve\|archive` | Move out of rotation |

TODO: final proofread before submission.
