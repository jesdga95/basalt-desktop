# Manager protocol

Basalt Desktop talks to one Basalt Manager per machine. Local mode is the same protocol on 127.0.0.1.

## Transport

- HTTPS on port 7443 with the Manager's self-signed certificate. The app pins the certificate by the SHA-256 of its DER
  encoding (`fingerprint`, lowercase hex) and refuses any other certificate; there is no certificate authority.
- Every route except `GET /m/v1/hello` and the two pairing routes needs `Authorization: Bearer <device token>`.
- The Manager listens on 127.0.0.1 unless `lan` is on in `manager.json`; then it also listens on its private addresses
  (RFC 1918, link-local, IPv6 ULA, 100.64.0.0/10) and refuses connections from any other source address.
- Errors are `{"error": "<what went wrong and the fix>"}` with a 4xx or 5xx status.

## Routes

| Method and path | Body | Answer |
|---|---|---|
| GET /m/v1/hello | | `{product, version, protocol, name, fingerprint, os, arch}` |
| POST /m/v1/pair/start | `{X, name}` | `{session, Y, confirm}` (see [pairing](pairing.md)) |
| POST /m/v1/pair/finish | `{session, confirm}` | `{token, device}` |
| GET /m/v1/devices, DELETE /m/v1/devices/{id} | | paired devices; revoke one |
| POST /m/v1/pair/code | | `{code, expires}`: a new pairing code |
| GET /m/v1/pair/code | | `{code, expires}`: the code that is open now, or a new one (`basalt-manager pair`) |
| GET /m/v1/machine | | hardware: `{os, arch, glibc, cpu, cores, ram_mib, disks[], gpus[{index,name,sm,vram_mib,used_mib}], driver, cuda, problems, blockers}`: `blockers` are the checks that stop the engine here, each with its fix |
| GET /m/v1/engine | | `{installed[{tag, path, python, verified}], active, previous, running, keep, switching, uv, repo, cuda}`: `cuda` is true once the Manager has fetched cuBLAS from NVIDIA |
| GET /m/v1/engine/releases | Optional `?refresh=true` checks GitHub now. Other reads reuse a successful response for ten minutes. | `[{tag, date, unverified, assets[{name,os,arch,size,sha256,url}], pick}]`: `pick` is this machine's asset |
| POST /m/v1/engine/install | `{tag}` | starts a job with progress on the stream (`job`). Since v0.8.0 the Manager verifies the signed schema 1 manifest, tag and driver requirement before fetching the archive, then checks its size and SHA-256 before extraction. Older releases have `unverified: true`. Installed builds have `verified: true` only after a signed install |
| POST /m/v1/engine/switch | `{tag, config?: "ask"\|"copy"}` | a `switch-{tag}` job: install if needed, check the config against the target, stop, swap, start, wait for health; a failed start rolls back and the job's error says why. 409 with `{keys}` when the installed target cannot read the config and `config` is not `copy` |
| POST /m/v1/engine/previous | | the same switch, to the previous version |
| GET /m/v1/engine/fit?tag= | | `{kind: reads\|migrate\|unreadable\|unknown, keys?, from?, to?}` for the target version’s saved config when present, otherwise the shared config |
| PATCH /m/v1/settings | `{engine_keep?, model_dir?}` | `engine_keep`: versions kept besides the current one (the previous and the running one are always kept). `model_dir`: a folder on the machine that holds packs, added read-only |
| GET /m/v1/share | | `{share_api, share_port, share_key, addresses[{address, kind: "lan"\|"tailscale", interface}], models[alias], key}`: sharing the engine's API on the network. `addresses` are this machine's private IPv4 addresses, the primary LAN one first, Tailscale last; container bridges, VM networks, loopback and link-local are left out. `models` are the config's aliases. `key` is the engine's API key, sent to every paired device |
| PATCH /m/v1/share | `{share_api?, share_port?, share_key?}` | the same as GET. Off, the engine listens on 127.0.0.1 on `engine_port` and always needs its key. On, it listens on 0.0.0.0 on `share_port` (1024 to 65535, not the Manager's port), and `share_key: false` starts it without `--api-key-file`. The Manager always reaches the engine on 127.0.0.1. A change restarts the engine when it runs; if the new settings do not start, they are put back and the answer is 400 with the reason |
| POST /m/v1/share/key | | the same as GET, with a new engine key; the engine restarts with it when it runs. Any paired device may do it. The key is made once and kept in `engine.key` across Manager restarts |
| GET /m/v1/engine/doctor | | `{ok, source, lines[{level,what,fix,text,label,value,detail}], raw}`: `label`, `value` and `detail` (a path) lay a check out as a row |
| GET /m/v1/engine/docs | | the installed `docs/` Markdown pages of the running engine, else the active one: `{tag, stamp, pages[{path, size}]}`; `stamp` changes when any page does. 404 `no engine installed` without one. Plain `.md` names only (no `community`, `img` or `assets` folders, no links followed); a page over 1 MiB, more than 600 pages or over 32 MiB in all fails the listing with 500. The agent keeps a copy per `tag` and `stamp` for Salty |
| GET /m/v1/engine/docs/{path} | | one page, `{path, content}`; 404 for anything that is not a listed kind of page |
| GET /m/v1/models | | `{dirs[{path,writable}], local[{file,path,dir,size,model,name?}], configured?, catalog[...]}`: `configured` maps configured file names to inventory paths resolved on the server. `local` also holds the packs the config names outside the models folders, with `name` from the pack header |
| GET /m/v1/models/catalog/{id}/files | | the pack repo's `.basalt` files with size and sha256 |
| POST /m/v1/models/fit | `{model, pack?, entry?, background?}` | optional `pack` selects an exact local inventory path belonging to this id. Returns the installed engine's `--gpu-plan` of catalog model `model` with `entry`'s keys as its flags (the recommended setup's entry when absent), on this machine's cards: `{memory, reason, cards, error, kv, max_context, entry, from}`, `from` being `here` for a pack on this machine and `stub` for one not downloaded, planned from its header, metadata and small sections fetched by HTTP Range into a sparse file under `cache/fit/<sha256>.basalt` in the data folder (each section checked against the header's hash; never in a models folder). `{update: "Update the engine to see the fit"}` from an engine whose plan has no memory section, or one without `--plan-reclaim-mib` while the engine runs. Desktop catalog checks are explicit. Opening Models, refreshing telemetry or closing settings never starts a catalog sweep. A selection is checked in sequence and can be cancelled. The list timestamps the last result for reference. Plans run one at a time; a plan with `background: true` (the Models list's rows) waits behind every plan asked without it. While the engine runs, the memory its processes hold on each card is passed as `--plan-reclaim-mib` and counted as free (a start replaces it): each card's `reclaimed`. While replacing a running engine, `restart.unknown_vram` lists GPU indices without a reliable usage figure and `restart.ram_reclaimed` is false because the planner sees currently available host RAM. A startup estimate is separate from live model status. Plans are reused for up to 30 seconds for the same build, pack, flags, engine process, available RAM and per-card memory measurements in MiB |
| POST /m/v1/models/download | `{repo, file}` | `{id}`; progress on the stream (`download`) |
| DELETE /m/v1/models/download/{id} | | pauses (the partial file is kept and resumes) |
| DELETE /m/v1/models/file | `{file}` | deletes a pack, only inside the writable models dir |
| DELETE /m/v1/models/partial | `{file}` | cancels a paused download: its partial files go (only inside the writable models dir), so Get starts over |
| GET /m/v1/hardware | | the box's hardware now, from the Manager's own sampler (every 2 s, engine running or not): `{gpus[{index, name, vram_mib, used_mib, util, power_w, temp_c, engine_mib, engine_usage_unknown}], cpu, cores, cpu_load, ram_total_mib, ram_used_mib, engine_ram_mib, disk{path, total_mib, free_mib}, problems[]}`; `engine_mib` is the VRAM the engine's processes hold on that card (null with `engine_usage_unknown` true means unmeasured, otherwise no engine process was seen) |
| GET /m/v1/state | | the engine's latest state frame (what the stream carries), or null while it is not running; the agent reads it for Salty |
| GET /m/v1/storage | | `drives[{mount,total_mib,free_mib,holds}]` for the models folders, the data dir and the conversation folders; `conversations[{path,bytes,files}]` (the Manager's own `<data>/cache/conversations`, which the engine it starts is given as `--conversation-cache-dir`, excluding custom cache directories and the home cache); `hardware{gpus[{index,name,vram_mib,used_mib,util_pct,temp_c}],ram_mib,ram_free_mib,cpu,cores,cpu_pct}` |
| GET /m/v1/setup | | the one-click setup: `{state: idle\|running\|done\|failed, step: plan\|fetch\|config\|start\|load\|ready, model, alias, error, lanes: [{id, label, detail, done, total, state, step}]}`; each change also comes as a `setup` stream event |
| POST /m/v1/setup | `{setup}` | runs recommended setup `setup` (an index into `/m/v1/recommend`): engine, cuBLAS and the pack fetched at once, then the config written, the engine started and the model loaded. 400 with the reason when it cannot (no engine for this machine, not enough disk); 409 while one runs |
| GET /m/v1/fs/list?path= | | the file picker: one folder, one level, read only when asked. `{path, parent, crumbs[{name,path}], writable, free_bytes, entries[{name, kind: dir\|file, size?, model?}]}`: links resolved, folders first then files by name, dotfiles left out, `model` the name in a `.basalt` pack's header. 403, 404 or 400 with the reason |
| GET /m/v1/fs/places | | `{home, downloads, models, disks[{label, mount, free_bytes, total_bytes}]}`: the picker's shortcuts; `models` is the writable models folder; real disks only (no tmpfs, overlay, snaps or other pseudo file systems) |
| POST /m/v1/storage/clear | | deletes only the managed conversation cache, preserving custom directories. 409 unless the engine is stopped. `{freed_bytes, files}` |
| GET /m/v1/config | | `{path, text, valid, problems[]}` for the active version’s saved copy or, when absent, the shared config. Writes and history use the same file. Pruning engine builds preserves saved configurations. |
| POST /m/v1/config/check | `{text}` | `{valid, problems[], diff}` against the current file |
| PUT /m/v1/config | `{text}` | validates, keeps the previous file in history, writes; `{version}` |
| GET /m/v1/config/history | | `[{id, time, size}]` |
| GET /m/v1/config/history/{id} | | `{id, text, diff}` (diff to the current file) |
| POST /m/v1/config/rollback | `{id}` | restores that version (itself kept in history) |
| GET /m/v1/recommend | | `{setups[{title, measured, where, entry}]}` for this machine |
| GET /m/v1/server | | `{state: stopped|starting|running|failed, port, pid, launched_packs?, engine, health, error, command}`; `command` is the running engine's command line |
| POST /m/v1/server/start, /stop | | Optional `?expected_pid=N` on stop rejects a replacement process |
| POST /m/v1/server/load, /unload, /sleep, /wake | `{model?}` | the engine's own answer |
| GET /m/v1/stream | | WebSocket, see below |
| any /v1/*, GET /api/salty/config, /health, /status | | proxied to `basalt serve` on 127.0.0.1 with its key |

## Stream

`GET /m/v1/stream` upgrades to a WebSocket. Each message is a JSON object with a `type`:

- `state`: `{type, data}` where `data` is one frame of the engine's `/api/state/stream` (the console's state object).
- `hardware`: `{type, data}`, each sample of GET /m/v1/hardware.
- `log`: `{type, lines[{id, text}]}` from the engine's `/api/logs/stream`, and the Manager's own lines.
- `server`: `{type, state, pid, launched_packs?, error}` when the engine process changes state. `launched_packs` maps lowercased aliases to server paths at startup.
- `download`: `{type, id, file, done, total, rate, state: running|paused|verifying|done|failed, error}`.
- `job`: `{type, id, kind, step, done, total, state, error}` for engine installs and `uv sync`.
- `config`: `{type, version}` after a write or rollback.

## The agent (`basalt-agent`, on the app's computer)

Not a Manager protocol: the app's own process, on 127.0.0.1 at a port the OS picks. It prints one line on stdout,
`{"agent_port": N, "token_file": "..."}`, and the app reads the bearer token from that owner-only file. Every request
carries `Authorization: Bearer <token>`.

| Route | Body | Answer |
|---|---|---|
| GET /a/v1/events | | server-sent events: `{type:"turns", chat, from, len, turns[]}` (replace the chat's turns from `from`, cut to `len`), `{type:"status", chat, streaming, stopped}`, `{type:"title", chat, title}`, `{type:"folders"}` |
| GET /a/v1/chats, GET /a/v1/chats?q= | | `{chats[{id, title, folder, updated, named}]}`, newest first; with `q`, the chats holding every word, each with a `snippet` |
| POST /a/v1/chats | `{title?, folder?, turns?, ephemeral?}` | a new conversation (`ephemeral`: not saved, Salty's); answers it |
| GET /a/v1/chats/{id}, DELETE | | the conversation: `{id, title, named, folder, turns[], streaming}` |
| PATCH /a/v1/chats/{id} | `{folder?, title?}` | moves a chat to a folder, or renames it |
| POST /a/v1/chats/{id}/send | `{text, files?, agent: work/salty/none, think?, from?, model, max_context, tz_min, mode, endpoint}` | Starts the reply. `from` drops that turn and all subsequent turns first. In chat, the desktop sends `think` as `{"effort": value}` from the model row's `reasoning.supported_efforts`, initially selecting `default_effort`. A null default hides the picker and omits `think`. With no default field, the switch sends `"off"` when disabled and omits `think` when enabled. Salty omits `think` to use the model default. `endpoint` is the machine that runs the model `{host, port, fingerprint, token}`, for Salty too |
| POST /a/v1/salty/suggest | `{endpoint}` | `{suggestions: [two]}`: Salty's greeting suggestions, picked by code from the live state his answers read (a failed model or check, the engine stopped, a pack not in the config, unused cards, a short context, then two that always fit) |
| GET /a/v1/fs/list?path=, GET /a/v1/fs/places | | the file picker on this computer: the Manager's `/m/v1/fs` answers, with `name` (this computer's) in places and `models` null |
| POST /a/v1/chats/{id}/stop | | stops every stream and denies every held action |
| POST /a/v1/chats/{id}/answer_now | | ends the running reply's thinking (the engine's `POST /v1/answer_now`, by the request id the agent sent) |
| POST /a/v1/chats/{id}/decide | `{id, approve, prefix?, reason?}` | answers a held edit or command; `prefix` allows commands that start with it in the folder from now on, `reason` goes to the model with a denial |
| POST /a/v1/chats/{id}/title | `{endpoint, model}` | names an old chat |
| /a/v1/folders... | | the workspace folders on this computer, their rules, tree and git, as the Manager's folder routes were |
