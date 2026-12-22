# `sea-oracle serve`

For a server that survives closing your terminal, use
[`serve job`](serve-jobs.md) instead.

## Serving jobs dashboard

Run `sea-oracle serve job` (or `sea-oracle serve job ui`) in an interactive
terminal to view recorded jobs and manage them through launchd or
`systemd --user`. Without an interactive terminal or with `--no-tui`,
it prints the job list instead. Use `↑`/`↓` to select a job, `i` for full
details, and `a` for actions. Stop, restart and remove require explicit
confirmation. If a job is edited or replaced while you're reviewing its
actions, reopen Actions to review the new definition. Login startup is a
separate setting from starting or stopping the current run. To add or edit
a job, use `serve job create` or `serve job update` for the validated review
and approval flow; saving does not start the server. New jobs bind to loopback
by default.

`Tab` moves focus between jobs and recent output. Focused log lines wrap so
you can scroll through long lines. In logs, use `p` to pause or resume,
arrow keys or Page Up/Down to scroll, and End to return to live output.
The dashboard keeps a bounded log tail, not an archive. Press `q`, Esc, or
Ctrl-C to close the view; this does not stop or unregister any job. If the
terminal is smaller than 26 columns or 9 rows, only those exit keys work.

The **OS phase** is the supervisor's report, not HTTP readiness. The
dashboard checks `/health` only for running loopback backends, without
credentials or redirects. It labels configured Wi-Fi and tailnet exposure
but does not probe a Wi-Fi or Tailscale address. For explicit Wi-Fi HTTPS
readiness checks, use `serve job status NAME --health` with `--ca-cert`
when needed. `serve job list --json` remains a noninteractive OS-state
snapshot with no health requests.

To try the empty dashboard without touching your job definitions, run this
in a terminal with `sea-oracle` on `PATH`:

```sh
scratch=$(mktemp -d)
SEA_ORACLE_HOME="$scratch" sea-oracle serve job ui
rmdir "$scratch"
```

Select `q` to return to the shell. You should see the empty state and a
hint to create a job, with no job actions available.

Run one model already on disk. `serve` does not use the catalogue or saved
hardware analysis, fetch weights, or look for other models. For split GGUF,
pass the first shard and keep its siblings beside it. An MLX-LM directory
needs `config.json` and `model*.safetensors` weights; custom model code is
not supported. For a file literally named `local`, use `./local` to avoid the
client-setup subcommand name (the file still needs a supported format).

```sh
sea-oracle serve '/path/to/model.gguf' --dry-run --install
sea-oracle serve '/path/to/model.gguf' --install --alias my-local-model
```

`--install` opts in to installing an engine into `SEA_ORACLE_HOME/engines`
(`~/.sea-oracle/engines` by default), not system-wide. By default it installs
a release whose version and artifact checksums are pinned by Oracle.

To opt into the official upstream latest release for either engine, pass
`--install latest`. A bare `--install` still selects the pinned release,
whether it appears before or after the model path. If a model directory
is literally named `latest` or `pinned`, spell its path as `./latest` or
`./pinned` to distinguish it from a channel:

```sh
sea-oracle serve '/path/to/model.gguf' --install latest
sea-oracle serve '/path/to/mlx-model' --install latest
```

For llama.cpp, Oracle asks [the official GitHub release](https://github.com/ggml-org/llama.cpp/releases/latest)
for the platform archive. When that release points to a tagged build, Oracle
follows the digest-verified pointer. For MLX-LM, Oracle uses
[the official PyPI project](https://pypi.org/project/mlx-lm/) and resolves
compatible binary wheels on PyPI, without building from source. In this mode
the checksums come from upstream metadata at install time, not from Oracle's
pins. The exact version is shown before installing; Oracle refuses missing
artifacts, checksum mismatches, and incompatible runtimes rather than silently
using another release.

`--install latest` checks upstream on each run and reuses an existing
installation of the resolved release. Latest installations are kept separately
from the pinned ones. Use plain `--install` to return to the tested release.
A missing or incomplete installation is not reused. If an older installation
lacks the completion record, move the indicated version directory aside and
reinstall; Oracle does not replace it automatically.
`--dry-run` never runs the engine, makes an HTTP request, or creates files.
With `latest`, it shows the metadata source and cache location and defers
version resolution. A missing engine without `--install` is an error,
including on a dry run.

| Model | Pinned engine and managed platforms | Other requirements |
|---|---|---|
| GGUF | llama.cpp `b13368`: arm64 Metal on macOS; x86-64 and arm64 CPU on Linux | Upstream Linux binaries need compatible glibc and libstdc++; a static Oracle binary does not make the engine run on musl-only hosts. |
| MLX-LM directory | MLX-LM `0.32.2`: Apple Silicon, macOS 15 or later | Native CPython 3.12 with venv and pip (for example, Python.org or Homebrew). No Intel or CPU fallback. |

For a different llama.cpp build, such as CUDA or Vulkan, specify a trusted
`--engine-bin PATH` instead of `--install`. Without either option, `serve`
checks the managed location first, then looks for `llama-server` on absolute
`PATH` entries. The external executable must advertise the required flags
in `--help`. MLX-LM uses only the managed runtime.

The default origin is `http://127.0.0.1:8080`, with alias
`sea-oracle-local`. Use `--port` to change the port and `--alias` to change
that identifier. `--engine llama-cpp|mlx-lm` checks your intended format;
it does not convert it. `--max-tokens N` sets the default generation limit.
The engine runs in the foreground; Ctrl-C stops it. “Starting” is not ready:
check `curl --fail http://127.0.0.1:8080/health` after launch.

### llama.cpp settings

`--ctx-size` defaults to 4096 total tokens and `--parallel` to one slot.
With several slots the per-slot context is approximately the total divided
by slots. The engine may adjust settings for available memory; a successful
launch is not a capacity or performance guarantee.

| Options | Effect |
|---|---|
| `--threads`, `--batch-size`, `--ubatch-size` | Pass explicit CPU thread and batch limits to the engine. The physical batch cannot exceed the logical batch when both are supplied. |
| `--gpu-layers N|auto|all`, `--fit on|off` | Control placement and automatic fitting. Use `0` GPU layers for CPU only. |
| `--flash-attn auto|on|off` | Select Flash Attention behavior; hardware and model support are up to the engine. |
| `--cache-type-k`, `--cache-type-v` | Choose `f32`, `f16`, `bf16`, `q8_0`, `q4_0`, `q4_1`, `iq4_nl`, `q5_0` or `q5_1` independently. |
| `--chat-template-file PATH` | Use an explicit Jinja template. Use one intended for the model and client. |

The server runs offline, without the web UI, slots endpoint, server-side
tools or model routing. Oracle does not use your llama.cpp user configuration
and refuses a system-wide llama.cpp configuration that could override this
policy. An optional `--api-key-file` enables authentication for inference.
Store one ASCII graphic key per line (LF line endings); empty lines and
lines starting with `#` are ignored. Restrict this file to your account
(for example, `chmod 600`). Oracle uses the keys it validated for the
entire launch; restart the server to pick up a rotation. `/health` is public.

### MLX-LM settings

MLX-LM serves OpenAI-style text chat only, on `127.0.0.1`. It rejects other
models, adapters, drafts, cross-origin browser requests and non-text content.
Request headers and bodies have a deadline, and concurrent connections are
bounded. The request deadline does not cut off inference streaming.
`--max-tokens` and `--prefill-step-size` both default to 512; `--kv-bits 4|8`
opts in to KV quantization. These settings do not specify a context window.
Do not pass llama.cpp options, including `--ctx-size`, `--api-key-file`, or
`--lan`.

## Loopback HTTP

Plain HTTP is supported only on `127.0.0.1`. No TLS certificate or CA is
needed. To connect from another machine, use the SSH forwarding example
below or one of the [HTTPS setups](#reaching-llamacpp-from-another-machine).
Oracle does not support binding plain HTTP directly to a LAN address.

### Start the host

This llama.cpp example creates an inference API key without replacing an
existing key file. If you already have a private API key file, use it instead.

```sh
API_KEY_FILE="$HOME/.sea-oracle-loopback.key"
(umask 077; set -C; openssl rand -hex 32 > "$API_KEY_FILE")

sea-oracle serve '/path/to/model.gguf' --install --alias my-local-model \
  --host 127.0.0.1 --port 8080 --api-key-file "$API_KEY_FILE"
```

### Connect the client

On the same machine, use `http://127.0.0.1:8080` directly. On another
machine with SSH access to the host, run this **on the client** and leave
the SSH session open:

```sh
ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:8080:127.0.0.1:8080 user@model-host
```

Replace `user@model-host` with your SSH login. The model server stays on
the host's loopback address; SSH encrypts traffic between the machines.
The remote client uses the same HTTP URL, pointing to its own end of the
tunnel. Copy the API key file over a trusted, encrypted channel and keep
the client copy readable only by your account.

On the client, check readiness and review the harness setup. Keep only
the `--client` options you need and adjust `--context-window` if you
changed the server's per-slot context. If you copied the key to a different
path, use that path in the first line:

```sh
API_KEY_FILE="$HOME/.sea-oracle-loopback.key"
chmod 600 "$API_KEY_FILE"
SEA_ORACLE_LOCAL_API_KEY=$(cat "$API_KEY_FILE")
export SEA_ORACLE_LOCAL_API_KEY
curl --fail http://127.0.0.1:8080/health

sea-oracle serve local setup --transport loopback \
  --url http://127.0.0.1:8080 --alias my-local-model \
  --client claude-code --client pi --client omp \
  --context-window 4096 --dry-run
```

For unauthenticated Pi or OMP on a trusted single-user machine, omit the
host's `--api-key-file` and the client key commands, and add
`--unauthenticated` to client setup. Do not select Claude Code in that mode.
MLX-LM uses the unauthenticated form with `--engine mlx-lm` on the client
and does not take `--api-key-file` on the host. See
[client setup](#configure-claude-code-pi-or-omp-on-the-client) for review
and launch instructions.

## Reaching llama.cpp from another machine

For direct network access, use one of these HTTPS setups. Do not expose
the service publicly, and keep model-server tool execution disabled. The
client sends prompts, project context and tool results to the selected
endpoint; model-generated tool calls are handled by the client.

### Private Wi-Fi with TLS

#### On the host: generate credentials and start the server

Use the host's actual private IPv4 address (RFC1918), not `0.0.0.0`. Clients
must connect to the same IP: it goes into the server certificate's Subject
Alternative Name (SAN). If you already have a certificate for that IP,
its private key, and a public CA PEM clients can use, skip certificate
generation.

The following commands use `openssl` to create a dedicated local CA, a
server certificate, and a random inference API key. Choose a new directory
for the files. OpenSSL asks for a passphrase to protect the CA key, then
asks for it again to sign the server certificate. The server's own key is
unencrypted so it can start without prompting.

```sh
PRIVATE_IP=192.168.1.50  # Replace with the host's private IP.
TLS_DIR="$HOME/.sea-oracle-wifi"
CA_CERT="$TLS_DIR/ca.pem"
SERVER_CERT="$TLS_DIR/server.pem"
SERVER_KEY="$TLS_DIR/server.key"
API_KEY_FILE="$TLS_DIR/api-key.txt"

(
  set -eu
  umask 077
  mkdir "$TLS_DIR"

  cat > "$TLS_DIR/openssl.cnf" <<EOF
[req]
distinguished_name = dn
[dn]
[ca_cert]
basicConstraints = critical,CA:TRUE,pathlen:0
keyUsage = critical,keyCertSign,cRLSign
subjectKeyIdentifier = hash
[server_cert]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature,keyEncipherment
extendedKeyUsage = serverAuth
subjectAltName = IP:$PRIVATE_IP
EOF

  openssl req -x509 -newkey rsa:3072 -sha256 -days 3650 \
    -subj '/CN=sea-oracle Wi-Fi CA' -config "$TLS_DIR/openssl.cnf" \
    -extensions ca_cert -keyout "$TLS_DIR/ca.key" -out "$CA_CERT"

  openssl req -new -newkey rsa:3072 -nodes \
    -subj "/CN=$PRIVATE_IP" -config "$TLS_DIR/openssl.cnf" \
    -keyout "$SERVER_KEY" -out "$TLS_DIR/server.csr"

  openssl x509 -req -in "$TLS_DIR/server.csr" -sha256 -days 365 \
    -CA "$CA_CERT" -CAkey "$TLS_DIR/ca.key" -CAcreateserial \
    -extfile "$TLS_DIR/openssl.cnf" -extensions server_cert \
    -out "$SERVER_CERT"

  openssl rand -hex -out "$API_KEY_FILE" 32
)
```

```sh
sea-oracle serve '/path/to/model.gguf' --install --alias my-local-model \
  --lan --host "$PRIVATE_IP" --port 8080 \
  --tls-cert-file "$SERVER_CERT" --tls-key-file "$SERVER_KEY" \
  --api-key-file "$API_KEY_FILE"
```

Keep both private keys and the API key file restricted to your account.
The server does not need `ca.key` to run; keep it in secure storage for
signing replacements. If the host IP changes or the server certificate
expires, issue a new server certificate and restart. Clients can keep
using the same `ca.pem` if you sign the replacement with the same CA.

#### On the client: trust the CA and load the API key

Set the host IP and create a private directory on the client:

```sh
PRIVATE_IP=192.168.1.50  # Use the same IP as on the host.
TLS_DIR="$HOME/.sea-oracle-wifi"
CA_CERT="$TLS_DIR/ca.pem"
API_KEY_FILE="$TLS_DIR/api-key.txt"
mkdir -m 700 "$TLS_DIR"
```

Copy `ca.pem` and `api-key.txt` from the host into that directory over a
trusted, encrypted channel. Do not copy `ca.key` or `server.key`. The API
key is the shared inference credential; no client TLS certificate or key
is needed. Then run:

```sh
chmod 600 "$API_KEY_FILE"
SEA_ORACLE_LOCAL_API_KEY=$(cat "$API_KEY_FILE")
export SEA_ORACLE_LOCAL_API_KEY
curl --fail --cacert "$CA_CERT" "https://$PRIVATE_IP:8080/health"
```

Do not bypass TLS verification. Continue with [client setup](#configure-claude-code-pi-or-omp-on-the-client)
in the same shell; the key is needed when you launch the harness, not for
the health check.

### Tailscale HTTPS

On the host, use [Tailscale Serve](https://tailscale.com/kb/1242/tailscale-serve)
for authenticated tailnet access, not Funnel.

```sh
tailscale serve --bg 8080
tailscale serve status
```

Set `TAILNET_URL` to the exact HTTPS origin shown in `tailscale serve status`.
Serve forwards the incoming Host header; `--tailscale-url` lets llama.cpp
accept that one tailnet origin while remaining on loopback HTTP. It requires
an API key file. Tailscale handles the HTTPS certificate, so there is no
local CA to generate or copy. Leave `--lan` and the TLS flags unset.

```sh
sea-oracle serve "$GGUF" --install --alias my-local-model \
  --port 8080 --api-key-file "$API_KEY_FILE" \
  --tailscale-url "$TAILNET_URL"
```

Use the same origin on the client. To turn off the default HTTPS listener,
run `tailscale serve --https=443 off` on the host. Oracle does not run these
commands or change tailnet policy.

## Configure Claude Code, Pi or OMP on the client

Run `serve local setup` **on the machine where the harness runs**, after the
server endpoint is known. Supply the origin, not a URL ending in `/v1`.
Set `--context-window` to the usable **per-slot** window, and optionally
`--max-output-tokens` (default 1024, must be less than the context). Use the
same alias as on the server.

This Wi-Fi example uses the default llama.cpp context and one slot. Keep
only the `--client` options you need:

```sh
sea-oracle serve local setup --transport wifi \
  --url "https://$PRIVATE_IP:8080" --ca-cert "$CA_CERT" \
  --alias my-local-model --client claude-code --client pi --client omp \
  --context-window 4096 --dry-run
```

For Tailscale, use `--transport tailscale --url 'https://host.example.ts.net'`
with the origin from the host. For HTTP on one machine or through SSH,
use the [loopback setup](#loopback-http). Omit `--ca-cert` for both.
By default launches reference the environment variable
`SEA_ORACLE_LOCAL_API_KEY`; choose a different name with `--token-env NAME`.
Setup does not read or store its value. `--unauthenticated` is allowed only
on loopback for Pi and OMP. For MLX-LM, use `--engine mlx-lm` and
`--unauthenticated` on loopback, not Claude Code.

Remove `--dry-run` to approve the review in an interactive terminal. Only
selected harness files are changed; default models, login, permissions,
project files and system trust are left alone. A differing provider with
the same ID blocks the entire batch: choose a separate `--provider-id` that
starts with `sea-oracle-` instead. The review names the actual paths.

Publication and rollback retain displaced edits rather than silently
discarding them. Existing destination access controls are preserved, or
the edit is refused when the filesystem cannot support a safe replacement.
If an interruption or an independent editor prevents a complete rollback,
Oracle reports any recovery files. Do not delete those files until you
have reconciled them with the active settings.

- **Claude Code:** creates a separate settings file named for the provider,
  used only with `claude --settings FILE --model ALIAS`. llama.cpp exposes
  an Anthropic-compatible API; not every Claude Code workflow necessarily
  works with every model and chat template.
- **Pi:** adds a provider to the agent directory's `models.json`, selected
  with `pi --provider ID --model ALIAS`.
- **OMP:** adds a provider to `models.yml` or the existing `models.yaml`.
  If only `models.json` exists, let OMP migrate it first. Specify an existing
  profile with `--omp-profile NAME`; otherwise setup uses the configured
  profile or `default`. The launch uses `omp --offline --profile PROFILE
  --model ID/ALIAS`. Offline mode is not a network firewall.

Copy the launch lines after approval. They reference the key environment
variable without showing its value and apply the Wi-Fi CA only to the
launched process. `/health` checks reachability, not authentication or
chat/tool compatibility. Setup makes no requests to the endpoint and
changes no services, firewall, shell or trust settings.
