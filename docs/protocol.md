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
| GET /m/v1/pair/code | | `{code, expires}`: the code that is open now, or a new one (`basalt-manager code`) |
| GET /m/v1/machine | | hardware: `{os, arch, glibc, cpu, cores, ram_mib, disks[], gpus[{index,name,sm,vram_mib,used_mib}], driver, cuda, problems, blockers}`: `blockers` are the checks that stop the engine here, each with its fix |
| GET /m/v1/engine | | `{installed[{tag, path, python}], active, previous, running, keep, switching, uv, repo, cuda}`: `cuda` is true once the Manager has fetched cuBLAS from NVIDIA |
| GET /m/v1/engine/releases | | `[{tag, date, assets[{name,os,arch,size,sha256,url}], pick}]`: `pick` is this machine's asset |
| POST /m/v1/engine/install | `{tag}` | starts a job; progress on the stream (`job`) |
| POST /m/v1/engine/switch | `{tag, config?: "ask"\|"copy"}` | a `switch-{tag}` job: install if needed, check the config against the target, stop, swap, start, wait for health; a failed start rolls back and the job's error says why. 409 with `{keys}` when the installed target cannot read the config and `config` is not `copy` |
| POST /m/v1/engine/previous | | the same switch, to the previous version |
| GET /m/v1/engine/fit?tag= | | `{kind: reads\|migrate\|unreadable\|unknown, keys?, from?, to?}`: what the current config means to an installed version |
| PATCH /m/v1/settings | `{engine_keep?, model_dir?}` | `engine_keep`: versions kept besides the current one (the previous and the running one are always kept). `model_dir`: a folder on the machine that holds packs, added read-only |
| GET /m/v1/engine/doctor | | `{ok, lines[{level,what,fix,text}], raw}` |
| GET /m/v1/models | | `{dirs[{path,writable}], local[{file,dir,size,model}], catalog[...]}` |
| GET /m/v1/models/catalog/{id}/files | | the pack repo's `.basalt` files with size and sha256 |
| POST /m/v1/models/download | `{repo, file}` | `{id}`; progress on the stream (`download`) |
| DELETE /m/v1/models/download/{id} | | pauses (the partial file is kept and resumes) |
| DELETE /m/v1/models/file | `{file}` | deletes a pack, only inside the writable models dir |
| GET /m/v1/storage | | `drives[{mount,total_mib,free_mib,holds}]` for the models folders, the data dir and the conversation folders; `conversations[{path,bytes,files}]` (each model's `~/.cache/basalt/<model>/conversations` and any `conversation-cache-dir` in the config); `hardware{gpus[{index,name,vram_mib,used_mib,util_pct,temp_c}],ram_mib,ram_free_mib,cpu,cores,cpu_pct}` |
| GET /m/v1/setup | | the one-click setup: `{state: idle\|running\|done\|failed, step: plan\|fetch\|config\|start\|load\|ready, model, alias, error, lanes: [{id, label, detail, done, total, state, step}]}`; each change also comes as a `setup` stream event |
| POST /m/v1/setup | `{setup}` | runs recommended setup `setup` (an index into `/m/v1/recommend`): engine, cuBLAS and the pack fetched at once, then the config written, the engine started and the model loaded. 400 with the reason when it cannot (no engine for this machine, not enough disk); 409 while one runs |
| POST /m/v1/storage/clear | | deletes the conversation files; 409 unless the engine is stopped. `{freed_bytes, files}` |
| GET /m/v1/config | | `{path, text, valid, problems[]}` |
| POST /m/v1/config/check | `{text}` | `{valid, problems[], diff}` against the current file |
| PUT /m/v1/config | `{text}` | validates, keeps the previous file in history, writes; `{version}` |
| GET /m/v1/config/history | | `[{id, time, size}]` |
| GET /m/v1/config/history/{id} | | `{id, text, diff}` (diff to the current file) |
| POST /m/v1/config/rollback | `{id}` | restores that version (itself kept in history) |
| GET /m/v1/recommend | | `{setups[{title, measured, where, entry}]}` for this machine |
| GET /m/v1/server | | `{state: stopped|starting|running|failed, port, pid, model, health, error}` |
| POST /m/v1/server/start, /stop | | |
| POST /m/v1/server/load, /unload, /sleep, /wake | `{model?}` | the engine's own answer |
| GET /m/v1/docs/search?q= | | Basalt's docs search (`results[{path,heading,snippet}]`), run in the Manager over the installed engine's `docs/`; before any install, over the newest release's `docs/*.md`, fetched once as data at the tag's commit into `docs/<sha>` |
| GET /m/v1/docs/read?path=&section= | | one docs page or section |
| GET /m/v1/stream | | WebSocket, see below |
| GET /m/v1/folders, POST /m/v1/folders, DELETE /m/v1/folders/{id} | `{path}` (absolute) | the workspace folders on this machine `[{id, path, name}]` |
| PATCH /m/v1/folders/{id} | `{auto_edit?, allow?}` | the folder's rules: edits that apply without asking, commands (exact lines) that run without asking |
| GET /m/v1/folders/{id}/tree?path=&depth= | | `{entries[{path, dir}]}`, folders first, without .git, node_modules and build output |
| POST /m/v1/folders/{id}/tools/{read,search,list,edit,run} | the tool's arguments | `{result}` now, or `{pending: {id, kind, ...}}` for edit (with its diff) and run |
| POST /m/v1/folders/{id}/actions/{action} | `{approve, always?}` | approves (does it, `{result}`) or denies a pending action, once; `always` adds an approved command to `allow` |
| GET /m/v1/folders/{id}/git, /git/diff?path= | | `{branch, upstream, ahead, behind, remote, changes[{path, code, added, removed}]}`; `{diff}` |
| POST /m/v1/folders/{id}/git/commit | `{message, paths?}` | stages (all, or `paths`) and commits as the user's git identity; `{commit}` |
| POST /m/v1/folders/{id}/git/push | | pushes the branch with the user's own keys (sets `origin` as upstream when there is none); never prompts, gives up after 120 s; `{report}` |
| any /v1/*, GET /api/salty/config, /health, /status | | proxied to `basalt serve` on 127.0.0.1 with its key |

## Stream

`GET /m/v1/stream` upgrades to a WebSocket. Each message is a JSON object with a `type`:

- `state`: `{type, data}` where `data` is one frame of the engine's `/api/state/stream` (the console's state object).
- `log`: `{type, lines[{id, text}]}` from the engine's `/api/logs/stream`, and the Manager's own lines.
- `server`: `{type, state, error}` when the engine process changes state.
- `download`: `{type, id, file, done, total, rate, state: running|paused|verifying|done|failed, error}`.
- `job`: `{type, id, kind, step, done, total, state, error}` for engine installs and `uv sync`.
- `config`: `{type, version}` after a write or rollback.
