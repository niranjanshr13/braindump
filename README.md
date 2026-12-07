# BrainDump

A local-first executive-function app, written in Rust. You paste a messy
brain dump — or photograph a handwritten note — and BrainDump turns it
into an ordered list of tasks, then shows you exactly **one** next step.
Everything runs on your own machine: the language models are served
locally by [Lemonade](https://lemonade-server.ai/) by AMD, and no data
ever leaves the host.

## What it does

- **Text dumps** — paste a wall of text; a local chat model extracts the
  actionable items, orders them, and writes a concrete first micro-step
  for the top task.
- **Photo intake** — photograph a note (file picker, paste, or
  drag-and-drop in the web UI); a local vision model transcribes it
  verbatim and the transcription goes through the same triage path as
  typed text.
- **One step at a time** — the store keeps a single active task.
  Completing or skipping it promotes the next one automatically.
- **A fallback that never invents** — if the model is unreachable, the
  dump is filed deterministically, sentence by sentence, in your own
  words. BrainDump degrades to a plain list rather than hallucinating
  tasks.
- **Guards on model output** — extracted tasks are normalised before
  they are filed: length caps, restated-step rejection, energy-level
  normalisation, de-duplication against your live tasks, and greetings
  ("hi", "hello") are refused instead of being filed as tasks.

## How it works

```
dump (text or photo)
      │
      ▼
transcription (vision model, verbatim only — photos only)
      │
      ▼
triage (chat model) ──► normalisation guards ──► task store
      │                                               │
      └── model down? ──► verbatim fallback ──────────┘
                                                      │
                                            one active task + queue
                                                      │
                                          web UI / JSON API
```

The vision model is only ever asked to transcribe, never to extract or
summarise — extraction lives in exactly one place, so a photo gets the
same guards as typed text. A note with no tasks in it is recognised by a
sentinel reply and rejected with a 400 instead of filing empty tasks.

## Quick start

### 1. Start the model engine (Lemonade)

BrainDump talks to a Lemonade server on `http://localhost:13334/v1`.
The `lemonade/` folder contains a Dockerfile and the full runbook for
running Lemonade 2026.49.0 in an Ubuntu 24.04 container (needed on
hosts whose glibc predates the official embeddable build), including
pulling the two models:

- Text: `Qwen3-4B-Instruct-2507-GGUF`
- Vision: `Qwen3-VL-4B-Instruct-GGUF`

See [`lemonade/README.md`](lemonade/README.md). On a host with a newer
glibc — or native Ryzen AI / Radeon hardware — Lemonade also runs
bare-metal and can use the GPU/NPU backends.

Check the engine is up:

```sh
curl http://localhost:13334/api/v1/health
```

### 2. Build and run BrainDump

```sh
cd rust/braindump
cargo build --release
PORT=18080 ./target/release/braindump serve
```

Open <http://localhost:18080/> for the web surface (dump box, photo
intake, and the one-step card), or use the CLI:

```sh
./target/release/braindump demo "email the landlord about the leak, buy stamps, call the dentist"
./target/release/braindump demo-image path/to/note.png
```

### 3. First API calls

```sh
# file a dump
curl -X POST http://localhost:18080/api/v1/tasks \
  -H 'Content-Type: application/json' \
  -d '{"dump":"email landlord about the leak, buy stamps, call the dentist tomorrow"}'

# see your one next step
curl http://localhost:18080/api/v1/focus
```

## API

| Method | Endpoint | Description |
| ------ | -------- | ----------- |
| GET | `/` | Web surface |
| GET | `/api/v1/health` | App + engine status, configured models |
| GET | `/api/v1/focus` | The active task and queue counts |
| POST | `/api/v1/tasks` | File a dump (`{"dump": "…"}`) or a single task (`{"title": "…"}`); a photo goes in as `{"image": "<data URI>"}` |
| POST | `/api/v1/tasks/{id}/derive` | Derive (or re-derive) a task's first micro-step |
| POST | `/api/v1/tasks/{id}/complete` | Complete a task; the next one activates |
| POST | `/api/v1/tasks/{id}/skip` | Skip a task; the next one activates |

## Configuration

All configuration is through environment variables:

| Variable | Default | Purpose |
| -------- | ------- | ------- |
| `PORT` | `18080` | Port the server binds on `0.0.0.0` |
| `BRAINDUMP_MODEL` | `Qwen3-4B-Instruct-2507-GGUF` | Lemonade chat model for triage |
| `BRAINDUMP_VISION_MODEL` | `Qwen3-VL-4B-Instruct-GGUF` | Lemonade vision model for transcription |
| `BRAINDUMP_STATE_FILE` | unset | Optional path for a JSON snapshot of the task store, so tasks survive restarts |

## Project layout

```
.
├── CHALLENGE.md          # design notes and verification record
├── lemonade/             # Dockerfile + runbook for the local model engine
├── rust/
│   ├── README.md         # build and CLI notes
│   └── braindump/
│       ├── Cargo.toml
│       └── src/
│           ├── main.rs   # HTTP API, web surface, CLI
│           ├── llm.rs    # Lemonade client: triage + transcription calls
│           ├── triage.rs # normalisation guards and the verbatim fallback
│           └── store.rs  # task store: single-active invariant, snapshots
└── tests/                # sample note images and vision test scripts
```

## Development

```sh
cd rust/braindump
cargo build --release
cargo test --release     # 16 unit tests across llm, triage, and store
```

The `tests/` folder holds the sample images (a handwritten-style note
and a landscape photo with no tasks in it) plus the scripts used to
verify the vision path end to end.

## Design notes

- **Single active task.** The store enforces one active task at a time;
  everything else waits in the reserve queue. The interface never shows
  a wall of tasks.
- **Verbatim fallback.** Model downtime must never lose or invent
  content, so the fallback path is deterministic and uses only the
  user's own sentences.
- **Transcription is not triage.** The vision model transcribes; the
  text pipeline decides what is a task. One contract, two input forms.
- **Local only.** The app binds a plain HTTP port on your machine and
  talks to a localhost model server. There are no accounts, no cloud
  calls, and no telemetry.
