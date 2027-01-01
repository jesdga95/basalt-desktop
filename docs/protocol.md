# Manager protocol

Basalt Desktop talks to one Basalt Manager per machine. Local mode is the same protocol on 127.0.0.1.

## Updates

Desktop updates any Manager with an older version, also one with an older `protocol`, and refuses only a newer
protocol. Four routes keep their shape across protocols. Desktop reads `GET /m/v1/hello` (`product`, `version`,
`protocol`, `os`, `arch`) and `GET /m/v1/server` (`state`, `pid`). Only after the user confirms stopping the
running engine may Desktop send `POST /m/v1/server/stop`. The staged binary calls `POST /m/v1/upgrade/reserve`
and exits 75 when the Manager is in use.

For an older protocol, the startup reads and stream wait until negotiation succeeds. Desktop rejects other
requests while blocked. A failed update keeps the machine blocked.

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
| POST /m/v1/upgrade/reserve | Owner token only | `{version}` reserves an idle Manager for replacement. Conflicting work returns 409. New mutations wait for restart or fail with 409 until the 60-second reservation expires. |
| POST /m/v1/shutdown | Any paired device, from this computer only | `{stopped}`: stops the engine, then the Manager exits. The desktop app sends it when it closes. |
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
| GET /m/v1/engine/doctor | | `{ok, source, lines[{level,optional,what,fix,text,label,value,detail}], raw}`: `label`, `value` and `detail` (a path) lay a check out as a row; `optional` marks a warning about something the engine does without |
| GET /m/v1/engine/docs | | the installed `docs/` Markdown pages of the running engine, else the active one: `{tag, stamp, pages[{path, size}]}`; `stamp` changes when any page does. 404 `no engine installed` without one. Plain `.md` names only (no `community`, `img` or `assets` folders, no links followed); a page over 1 MiB, more than 600 pages or over 32 MiB in all fails the listing with 500. The agent keeps a copy per `tag` and `stamp` for Salty |
| GET /m/v1/engine/docs/{path} | | one page, `{path, content}`; 404 for anything that is not a listed kind of page |
| GET /m/v1/models | | `{dirs[{path,writable}], local[{file,path,dir,size,model,name?}], configured?, catalog[...]}`: `configured` maps config paths to the inventory paths resolved by the Manager. `local` includes packs found recursively in each models folder (up to 500 folders per root, nearest first, skipping dot folders and directory symlinks). Packs in subfolders are read-only. Packs named elsewhere by the config include `name` from the pack header |
| POST /m/v1/models/fit | `{model, pack?, entry?, background?}` | The installed engine's `--gpu-plan` returns `{memory, reason, cards, error, kv, max_context, entry, from, setup, restart?}`. The Manager checks `pack` against the model's inventory paths. An omitted entry uses the recommended setup when available. An older engine can return `{update}` instead. See [Memory estimates](#memory-estimates). |
| GET /m/v1/models/files | `repo`, optional `model` | Pack files with sizes and SHA256 hashes. With `model`, list the model's versions from their declared repositories in catalog order |
| POST /m/v1/models/download | `{repo, file}` | `{id}`; progress on the stream (`download`) |
| DELETE /m/v1/models/download/{id} | | pauses (the partial file is kept and resumes) |
| DELETE /m/v1/models/file | `{file}` | deletes a pack, only inside the writable models dir |
| DELETE /m/v1/models/partial | `{file}` | cancels a paused download: its partial files go (only inside the writable models dir), so Get starts over |
| GET /m/v1/hardware | | the box's hardware now, from the Manager's own sampler (every 2 s, engine running or not): `{gpus[{index, name, vram_mib, used_mib, util, power_w, temp_c, engine_mib, engine_usage_unknown}], cpu, cores, cpu_load, ram_total_mib, ram_used_mib, engine_ram_mib, disk{path, total_mib, free_mib}, problems[]}`; `engine_mib` is the VRAM the engine's processes hold on that card (null means no detected use unless `engine_usage_unknown` is true) |
| GET /m/v1/state | | the engine's latest state frame (what the stream carries), or null while it is not running; the agent reads it for Salty |
| GET /m/v1/storage | | `drives[{mount,total_mib,free_mib,holds}]` for the models folders, the data dir and the conversation folders; `conversations[{path,bytes,files}]` (the Manager's own `<data>/cache/conversations`, which the engine it starts is given as `--conversation-cache-dir`, excluding custom cache directories and the home cache); `hardware{gpus[{index,name,vram_mib,used_mib,util_pct,temp_c}],ram_mib,ram_free_mib,cpu,cores,cpu_pct}` |
| GET /m/v1/setup | | the one-click setup: `{state: idle\|running\|done\|failed, step: plan\|fetch\|config\|start\|load\|ready, model, alias, error, lanes: [{id, label, detail, done, total, state, step}]}`; each change also comes as a `setup` stream event |
| POST /m/v1/setup | `{setup}` | runs recommended setup `setup` (an index into `/m/v1/recommend`): engine, cuBLAS and the pack fetched at once, then the config written, the engine started and the model loaded. 400 with the reason when it cannot (no engine for this machine, not enough disk); 409 while one runs |
| GET /m/v1/fs/list?path= | | the file picker: one folder, one level, read only when asked. `{path, parent, crumbs[{name,path}], writable, free_bytes, entries[{name, kind: dir\|file, size?, model?}]}`: links resolved, folders first then files by name, dot folders after the others, dotfiles left out, `model` the name in a `.basalt` pack's header. 403, 404 or 400 with the reason |
| GET /m/v1/fs/places | | `{home, downloads, models, disks[{label, mount, free_bytes, total_bytes}]}`: the picker's shortcuts; `models` is the writable models folder; real disks only (no tmpfs, overlay, snaps or other pseudo file systems) |
| POST /m/v1/storage/clear | | deletes only the managed conversation cache, preserving custom directories. 409 unless the engine is stopped. `{freed_bytes, files}` |
| GET /m/v1/config | | `{path, text, revision, valid, problems[]}` for the active version’s saved copy or, when absent, the shared config. Writes and history use the same file. Pruning engine builds preserves saved configurations. See [Config revisions](#config-revisions). |
| POST /m/v1/config/check | `{text}` | `{valid, problems[], diff, revision}` against the current file; `revision` is that file's |
| PUT /m/v1/config | `{text, revision?}` | validates, keeps the previous file in history, writes; `{kept, revision}`. 409 `{error, revision}` when `revision` is not the file's any more |
| GET /m/v1/config/history | | `[{id, time, size}]` |
| GET /m/v1/config/history/{id} | | `{id, text, diff, revision}` (diff to the current file, whose revision it is) |
| POST /m/v1/config/rollback | `{id, revision?}` | restores that version (itself kept in history); `{restored, kept, revision}`. 409 like PUT |
| GET /m/v1/recommend | | `{setups[{title, measured, where, entry, fit, in_use_gib?}]}` for this machine; `in_use_gib` is what other programs hold on the card of a setup that would start without them |
| GET /m/v1/server | | `{state: stopped|starting|running|failed, port, pid, launched_packs?, engine, health, error, command}`; `command` is the running engine's command line |
| POST /m/v1/server/start, /stop | `{lazy?}` | a start with `lazy` loads no model by itself: the app loads one that is not the config's first right after |
| POST /m/v1/server/load, /unload, /sleep, /wake | `{model?}` | the engine's own answer |
| GET /m/v1/remove/plan | | what removing Basalt frees here, in actual disk use: `{os, root, parts{engine, caches, models, manager}, model_dirs[{path, own, others}], foreign}`. `engine` is `engines`, `cuda` and `tools`; `caches` is `cache` and `community-runs`; `models` is the Manager's own models folder plus the packs it downloaded into other folders (`downloads.json`); `manager` is the rest of the data folder. `others` is what a picked models folder holds that Basalt did not download: it always stays. `foreign` is how many packs in the Manager's own models folder Basalt did not download: removing the models deletes them too |
| POST /m/v1/remove | `{models}` | starts removing Basalt here: pauses downloads, stops the engine, deletes the parts in order (`models` only when asked; a picked models folder and anything Basalt did not download in it always stay), then the data folder, and nothing outside it (links are removed, never followed). The service's autostart (the systemd user unit or the "Basalt Manager" scheduled task) goes after a clean removal. Any paired device may do it. 409 while one runs or during an engine switch. Again after a removal that left files, it tries those |
| GET /m/v1/remove | | `{state: idle\|running\|done, part: stop\|engine\|caches\|models\|manager, freed, total, left[{part, path, bytes, error, in_use, programs[[name, pid]]}]}`; `freed` only grows. Once a device has read a clean `done` the Manager exits (after 15 s at the latest); with files left it keeps running so the app can try again. From the start of a removal every other route but `hello` answers 409 |
| GET /m/v1/stream | | WebSocket, see below |
| any /v1/*, GET /api/salty/config, /health, /status | | proxied to `basalt serve` on 127.0.0.1 with its key |

## Config revisions

The revision is the SHA-256 (lowercase hex) of the config file's exact bytes, so an edit by hand, by another paired
device or by the Manager itself, a space included, gives another one. A file that does not exist reads as the starting
config and has that text's revision. A write or rollback that names a `revision` is refused with 409 and the error
`The config file changed since it was read.` when the file is no longer that revision, and writes nothing; the caller
reads the file again and makes its change on that. Every writer in the Manager (setup, an engine switch's config copy
and migration) does the same against what it read.

`revision` stays optional in a request because a protocol keeps its changes additive (see [Updates](#updates)): a
Desktop of the same protocol that predates revisions sends none, and its write goes over the file as it always did.
Making it required would turn those Desktops away from every Manager that carries it. Desktop sends the revision it
read with every write, and sends none to a Manager whose read has none, which that older Manager would ignore.

## Memory estimates

- `from` is `here` for an installed pack or `stub` for a remote pack. The Manager keeps the repository listing for ten minutes and the sparse file in `cache/fit/<sha256>.basalt` by content hash. It fetches the header, then up to three independent ranges at once from the address that served it, for up to four packs at a time. A section another stub already holds is copied from it. After a 429 it asks that host nothing more until the pause is over. It checks the hashes of complete sections and reads only the tensor headers of embedded GGUF files.
- A supplied entry uses the specified cards and context (8K, the engine default, when unset). An unconfigured catalog row with no recommended setup is planned at the longest context that keeps the whole model on the cards with the plan's KV format, at most the model's limit. When that is under 32K, it is planned at the longest context that starts, at most the model's limit and 256K. Both round down to a power of two. The desktop writes a new entry with that context. For an unconfigured catalog row, if the one-card plan fails, the Manager tries split and peer layouts on compatible GPUs. It returns an alternative only when the engine confirms a fit using multiple cards. The response's `entry` gives the settings for that plan.
- The Manager runs one planner at a time. Editor previews take priority over `background` catalog checks, and those over `/m/v1/recommend`. A check waits for its own model's versions only; the recommendation is made of the same plans. The desktop checks the visible rows first, top to bottom, skips completed checks on return, and cancels obsolete work.
- The running engine's measured VRAM counts as free on restart through `--plan-reclaim-mib`. The original verdict stays in `memory`. `restart.unknown_vram` lists GPU indices without reliable accounting. `restart.ram_reclaimed` is false because the planner sees currently available RAM. Live usage comes from the engine's state stream.
- A running Manager shares plans across desktop launches for up to ten minutes. Reuse requires the same engine build, process, pack, flags and GPUs. An editor preview also requires the same memory measurements. Background checks and the recommendation keep a plan while free RAM stays on the same side of what it needs, and free VRAM too, within the margin a recommended setup keeps free. The desktop invalidates estimates on configuration, inventory, engine, session or material memory changes.

## Stream

`GET /m/v1/stream` upgrades to a WebSocket. Each message is a JSON object with a `type`:

- `state`: `{type, data}` where `data` is one frame of the engine's `/api/state/stream` (the console's state object).
- `hardware`: `{type, data}`, each sample of GET /m/v1/hardware.
- `log`: `{type, lines[{id, text}]}` from the engine's `/api/logs/stream`, and the Manager's own lines.
- `server`: `{type, state, pid, launched_packs?, error}` when the engine process changes state. `launched_packs` maps lowercased aliases to the paths at launch, independent of later configuration edits.
- `download`: `{type, id, file, done, total, rate, state: running|paused|verifying|done|failed, error}`.
- `job`: `{type, id, kind, step, done, total, state, error}` for engine installs and `uv sync`.
- `config`: `{type, version}` after a write or rollback.

## The agent (`basalt-agent`, on the app's computer)

Not a Manager protocol: the app's own process, on 127.0.0.1 at a port the OS picks. It prints one line on stdout,
`{"agent_port": N, "token_file": "..."}`, and the app reads the bearer token from that owner-only file. Every request
carries `Authorization: Bearer <token>`.

| Route | Body | Answer |
|---|---|---|
| GET /a/v1/events | | server-sent events: `{type:"turns", chat, seq, from, len, turns[], streaming, waiting}` (replace the chat's turns from `from`, cut to `len`), `{type:"status", chat, seq, streaming, waiting, stopped}`, `{type:"writing", chat, seq, streaming, waiting, turn, calls[{i, tool, path?, old?, text?}]}` (a file a `write` or `edit` call of that turn is still writing: each string goes after what call `i` holds; `path` comes once and whole; a call that arrives in one piece sends none), `{type:"queue", chat, seq, streaming, waiting, queue[{id, text, files[{name, size, image}], model, held}], paused, due}` (the messages that wait in the chat, whole after each change), `{type:"title", chat, title}`, `{type:"jobs", chat, seq, jobs[]}` (every command that runs in the chat's background, as in the chat; sent when one starts, prints or ends), `{type:"folders"}`, `{type:"resync"}` (this reader fell behind and lost events: read what it shows again). A chat's `turns`, `status`, `queue` and `writing` events are numbered one after another by `seq`, and each says whether a reply runs (`streaming`) and whether it waits for the user (`waiting`: an approval while a reply runs, or a question of the model when none does). While files are being written, every numbered event also names the turns that write (`writing: [turn]`): the files of a turn no longer named are gone. A reader that holds the chat as of `seq` n applies the events numbered above n, drops the others, and reads the chat again when one is missing. The Agent is subscribed when the response starts, so a reader that reads after that point sees every later event. |
| GET /a/v1/chats, GET /a/v1/chats?q= | | `{chats[{id, title, folder, updated, named}]}`, newest first (a chat the Agent holds in memory also has `streaming`, `waiting`, `due` and `seq`, as in its events; `folder` is the project the chat belongs to, as `/folders` lists it, or null); with `q`, the chats holding every word, each with a `snippet` |
| POST /a/v1/chats | `{title?, folder?, turns?, mode?, ephemeral?}` | a new conversation (`ephemeral`: not saved, Salty's); answers it |
| GET /a/v1/chats/{id}, DELETE | | (DELETE stops its reply and deletes it) the conversation: `{id, title, named, folder, mode, turns[], writing[{turn, calls[]}], streaming, queue[], paused, due, seq}`; `seq` is the number of the last event the state includes. `jobs` lists the commands in the background: `{id, command, started, tail, url, bytes, limit, stopping}` (`started` in milliseconds since the epoch, `limit` in seconds or null, `url` the address on this computer it printed first) |
| GET /a/v1/chats/{id}/draft, PUT | `{text?, files?}` | what is typed and attached in the chat and not sent (`new`: the chat that has not begun); PUT keeps the parts it gives, an empty one is gone. Opening a chat answers it as `draft` |
| PATCH /a/v1/chats/{id} | `{folder?, title?, mode?}` | moves a chat to a folder, renames it, or changes its mode: `ask` (edits and commands wait for the user), `auto` (they run) or `plan` (files stay as they are and every command asks). A reply that runs follows at its next tool call, and an edit that waits is denied when the chat goes to `plan` |
| POST /a/v1/chats/{id}/send | `{text, files?, agent: work/salty/none, think?, from?, resume?, model, max_context, tz_min, mode, endpoint}` | Starts the reply. While one runs, or with an empty `model`, the message waits in the chat's queue instead. A running reply takes what waits before its next round, each message as a turn of its own, never while a tool runs; one asked of another model waits for the end. When something waits, no reply runs and no question is open, the chat is `due`: the model it was asked of (empty for none), else null. The app answers a due chat with `resume` and the model to use, without a text; the reply runs in the chat's own mode. After Stop or an error, and when a saved queue is read back, the queue is `paused` until something is sent. `from`, which needs an empty queue, drops that turn and all subsequent turns first. In chat, the desktop sends `think` as `{"effort": value}` from the model row's `reasoning.supported_efforts`, initially selecting `default_effort`. A null default hides the picker and omits `think`. With no default field, the switch sends `"off"` when disabled and omits `think` when enabled. Salty omits `think` to use the model default. `endpoint` is the machine that runs the model `{host, port, fingerprint, token}`, for Salty too. A tool turn with `ask: {question, options[], multiple}` and no `ask.answer` is a question of the model: the reply has ended, and a send with `answer: {id, picked[]}` in place of `text` (the tool call and the places of the picked options) fills it in and goes on once no question is open. A send with `text` closes the question and answers it in words. A reply that is a plan (asked for in `plan`) has `plan: true` |
| PATCH /a/v1/chats/{id}/queue/{message}, DELETE | `{text?, held?, at?, now?}` | changes a message that waits: its text, its place, `held` while it is being edited (it does not go out), or `now` (it goes before the others and alone; a reply being written is cut short, a tool is not). 409 when it was already sent |
| POST /a/v1/salty/suggest | `{endpoint}` | `{suggestions: [two]}`: Salty's greeting suggestions, picked by code from the live state his answers read (a failed model or check, the engine stopped, a pack not in the config, unused cards, a short context, then two that always fit) |
| GET /a/v1/fs/list?path=, GET /a/v1/fs/places | | the file picker on this computer: the Manager's `/m/v1/fs` answers, with `name` (this computer's) in places and `models` null |
| POST /a/v1/chats/{id}/stop | | stops every stream and the command the reply waits for, and denies every held action. Commands in the background go on |
| POST /a/v1/chats/{id}/jobs | `{id or call, action: stop/background}` | stops a command, or lets the reply go on without the one it waits for. `id` names a command in the background, `call` the tool call that started one |
| GET /a/v1/chats/{id}/output/{name}?last= | | what a command printed, from its file: `{text, size, path}`; with `last`, only that many bytes of the end, from a whole line on |
| POST /a/v1/chats/{id}/answer_now | | ends the running reply's thinking (the engine's `POST /v1/answer_now`, by the request id the agent sent) |
| POST /a/v1/chats/{id}/decide | `{id, approve, prefix?, reason?}` | answers a held edit or command; `prefix` allows commands that start with it in the folder from now on, `reason` goes to the model with a denial |
| POST /a/v1/chats/{id}/title | `{endpoint, model}` | names an old chat |
| GET /a/v1/folders, POST | `{path}` | the projects: folders on this computer, each `{id, path, name, allow[]}`, the newest first; using one does not move it. Every saved chat's folder is among them. POST opens a folder: a new one goes on top, a known one is answered as it is |
| DELETE /a/v1/folders/{id} | | removes a project: stops its replies, denies what they hold, deletes its chats and its allowed commands, and answers `{chats: [ids]}`. The files in the folder stay. If some chats cannot be deleted the answer is an error, and the project stays with those; the same request finishes it |
| POST /a/v1/folders/{id}/named | `{paths[]}` | `{files{written: path}}`: which of the paths a reply writes are files of the folder, each with its path in it. A path may have backslashes, or be whole from the root of the disk |
| GET /a/v1/folders/{id}/files?q= | | `{files[]}`: up to 50 paths that match `q`, the best first, without what `.gitignore` leaves out |
| /a/v1/folders/{id}/... | | the folder's rules, tree, files and git |
