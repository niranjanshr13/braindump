# Running Lemonade for BrainDump

Lemonade by AMD serves the extraction model on the same machine the
app runs on. Verified live on 2026-12-03 with Lemonade 2026.49.0 and
`Qwen3-4B-Instruct-2507-GGUF` (Q4_K_M GGUF, llama.cpp backend).

## Why a container here

The development host runs Pop!_OS 22.04 (glibc 2.35); the official
embeddable Linux build of Lemonade needs glibc 2.38. The Dockerfile in
this folder wraps the unmodified official embeddable tarball in an
Ubuntu 24.04 image — no Lemonade code is changed. On a host with a
newer glibc (or native Ryzen AI / Radeon hardware) the same server
runs bare-metal and can use the GPU/NPU backends instead of CPU.

Two container-specific settings matter:

- `xz-utils` must be in the image: Lemonade distributes its llama.cpp
  backend binaries as `.tar.xz` archives and extracts them at first
  model load.
- The llama.cpp backend is forced to CPU
  (`lemonade config set llamacpp.backend=cpu`). Left on `auto`, the
  server detects the host NVIDIA GPU through the container and tries
  the CUDA backend, which cannot work without a GPU runtime inside
  the container. On AMD hardware this step is unnecessary — `auto`
  picks ROCm/Vulkan as intended.

## Steps

```sh
# 1. Get the official embeddable build (GitHub releases, lemonade-sdk/lemonade)
curl -LO https://github.com/lemonade-sdk/lemonade/releases/download/v2026.49.0/lemonade-embeddable-2026.49.0-ubuntu-x64.tar.gz
tar xzf lemonade-embeddable-2026.49.0-ubuntu-x64.tar.gz

# 2. Build and run (port is published on host loopback only)
docker build -t lemonade:2026.49.0 -f Dockerfile .
docker run -d --name lemonade --restart unless-stopped \
  -p 127.0.0.1:13334:13334 \
  -v lemonade-cache:/root/.cache -v lemonade-config:/root/.config \
  lemonade:2026.49.0

# 3. CPU backend + a small, JSON-strong model
docker exec lemonade /opt/lemonade/lemonade config set llamacpp.backend=cpu
docker exec lemonade /opt/lemonade/lemonade pull Qwen3-4B-Instruct-2507-GGUF

# 3b. Vision model for photo intake (same server; Lemonade loads
# whichever model a request names, so text and vision take turns)
docker exec lemonade /opt/lemonade/lemonade pull Qwen3-VL-4B-Instruct-GGUF

# 4. Verify the OpenAI-compatible API answers
curl http://127.0.0.1:13334/api/v1/health
curl -X POST http://127.0.0.1:13334/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"Qwen3-4B-Instruct-2507-GGUF","messages":[{"role":"user","content":"Say hi"}]}'
```

The app expects Lemonade at `http://localhost:13334/v1` by default
(override with `LEMONADE_BASE_URL`). Note the server also has a
built-in default port of 13305; this setup deliberately runs it on
13334, the port the app defaults to.
