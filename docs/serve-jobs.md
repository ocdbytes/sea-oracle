# `sea-oracle serve job`

Run a named model server under the operating system's **user** service
manager: launchd in a macOS GUI login session, or `systemd --user` on Linux.
You can close the terminal after starting a job. Oracle is not a separate
supervisor or daemon. A job does not run before login by default or enable
system services, Linux lingering, or Tailscale for you.

For a model already on disk:

```sh
sea-oracle serve job create lab '/path/to/model.gguf' --install --port 8080 --dry-run
sea-oracle serve job create lab '/path/to/model.gguf' --install --port 8080
sea-oracle serve job start lab
sea-oracle serve job status lab --health
```

Creation reviews the absolute model path, engine, listener, launch arguments,
and files. Remove `--dry-run` to approve it on a terminal. Saving a job does
not start it or enable login startup. Names use 1–64 lowercase ASCII letters,
digits, hyphens or underscores and must start with a letter or digit. For a
model directory named `job`, use `sea-oracle serve ./job` for foreground use.

A job uses the [foreground serving options](serve.md), including
[loopback HTTP](serve.md#loopback-http) by default and explicit
authentication/TLS requirements for supported network setups. For Wi-Fi, follow
the [host and client TLS setup](serve.md#private-wi-fi-with-tls)
and pass the same network and credential flags to `serve job create`.
`--install` or `--install latest` runs only at approved creation or update.
The chosen engine is then fixed to the job. Starting or restarting never
upgrades the engine, fetches a model, or falls back to another binary.
If the saved engine was replaced, reselect it explicitly on update. An API
key stays in its private input file, not in a job definition or service
arguments. Restart after rotating the key.

| Command | Effect |
|---|---|
| `list [--json]` | List known jobs and current OS states. Makes no health requests. |
| `status NAME [--json] [--health]` | Show version, endpoint, current OS state, login policy, and PID or exit status when known. Use `--health` to request HTTP readiness separately. |
| `start NAME`, `stop NAME`, `restart NAME` | Manage the current session without changing the login policy. A start request is not a readiness guarantee. |
| `logs NAME [--lines N] [--follow]` | Read recent job output (default 50 lines). Interrupting the log viewer does not stop the job. |
| `enable NAME`, `disable NAME` | Change login auto-start without starting or stopping the job now. |
| `update NAME [MODEL] [serve options]` | Approve changes to a stopped job. Omitted settings are retained; `--reset-options` resets omitted settings to foreground defaults. The model can be kept or replaced. Use `--install` or `--engine-bin` to reselect an executable. |
| `remove NAME` | Review and confirm stopping and unregistering this job. Its model, managed engine and retained logs are not deleted. |

`status --health` probes only a running job's local backend, not its
Tailscale URL. For Wi-Fi HTTPS use `--health --ca-cert PATH` if the
certificate is not trusted by the client system. It verifies TLS, does
not send credentials or follow redirects, and does not prove inference
works or identify the process that answered. `--json` emits uncolored JSON.

## Files and recovery

The private job definition is under `SEA_ORACLE_HOME/jobs/NAME`. macOS keeps
a manual LaunchAgent there and writes a separate login plist only on
`enable`. Linux uses an Oracle-named unit and a dedicated login link under
the user's systemd configuration. Logs use the Linux user journal or the
macOS `output.log` in the private job directory. On macOS Oracle retains two
segments of up to 1 MiB each (`output.log` and `.1`); `logs` follows the current
segment. Linux log access and retention depend on a readable user journal.
If `journalctl` reports insufficient permissions, Oracle does not change
journal settings or group membership.

Use `status` if an OS command failed. **Unavailable** means the user manager
could not be queried. **Drifted** means Oracle could not verify ownership
or the expected service definition; it will not control that service. Do not
edit generated units or plists in place. If registration fails after saving
an owned job definition, the error names the retained definition so you can
check status and remove/recreate it. Stopping a job and removing its login
policy are separate operations.
