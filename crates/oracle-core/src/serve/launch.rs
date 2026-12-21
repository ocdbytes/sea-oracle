//! Local model and server option validation, followed by argv assembly.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, Write};
use std::net::Ipv4Addr;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use rustix::fs::{Mode, OFlags, open};
use serde::{Deserialize, Serialize};

use super::{
    Cancellation, Engine, Error, Result, clean_command, clean_path, install, private_wifi,
    valid_alias,
};

/// Offload zero or more layers, or use llama.cpp's automatic/full placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum GpuLayers {
    /// Let the engine place layers.
    Auto,
    /// Offload all layers.
    All,
    /// Offload this many layers; zero disables offload.
    Count(u32),
}

impl std::str::FromStr for GpuLayers {
    type Err = &'static str;
    fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
        match value {
            "auto" => Ok(Self::Auto),
            "all" => Ok(Self::All),
            value if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => value
                .parse::<i32>()
                .map(|n| Self::Count(n as u32))
                .map_err(|_| "expected 0..=2147483647, auto or all"),
            _ => Err("expected 0..=2147483647, auto or all"),
        }
    }
}

macro_rules! words {
    ($(#[$meta:meta])* $name:ident { $($(#[$variant:meta])* $key:ident => $value:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
        pub enum $name { $($(#[$variant])* $key),+ }

        impl $name {
            /// Accepted command-line values.
            pub const VALUES: &'static [&'static str] = &[$($value),+];

            fn word(self) -> &'static str {
                match self { $(Self::$key => $value),+ }
            }
        }

        impl std::str::FromStr for $name {
            type Err = &'static str;
            fn from_str(value: &str) -> std::result::Result<Self, Self::Err> {
                match value { $($value => Ok(Self::$key),)+ _ => Err("unsupported value") }
            }
        }
    };
}

words! {
    /// An explicit two-state engine setting.
    Switch {
        /// Enable the setting.
        On => "on",
        /// Disable the setting.
        Off => "off",
    }
}
words! {
    /// The llama.cpp Flash Attention setting.
    FlashAttention {
        /// Let the engine decide.
        Auto => "auto",
        /// Require Flash Attention.
        On => "on",
        /// Disable Flash Attention.
        Off => "off",
    }
}
words! {
    /// Supported llama.cpp KV cache types.
    CacheType {
        /// 32-bit float.
        F32 => "f32",
        /// 16-bit float.
        F16 => "f16",
        /// 16-bit bfloat.
        Bf16 => "bf16",
        /// 8-bit quantized.
        Q8_0 => "q8_0",
        /// 4-bit quantized, type 0.
        Q4_0 => "q4_0",
        /// 4-bit quantized, type 1.
        Q4_1 => "q4_1",
        /// Nonlinear importance-quantized 4-bit.
        Iq4Nl => "iq4_nl",
        /// 5-bit quantized, type 0.
        Q5_0 => "q5_0",
        /// 5-bit quantized, type 1.
        Q5_1 => "q5_1",
    }
}
words! {
    /// Supported MLX-LM KV quantization widths.
    KvBits {
        /// 4-bit.
        Four => "4",
        /// 8-bit.
        Eight => "8",
    }
}

/// Explicit llama.cpp-only options, before applying that engine's defaults.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Llama {
    /// Use a trusted engine binary rather than resolving a managed install.
    pub engine_bin: Option<PathBuf>,
    /// Total context budget, shared by the slots.
    pub ctx_size: Option<u32>,
    /// Number of slots.
    pub parallel: Option<u32>,
    /// CPU generation threads.
    pub threads: Option<u32>,
    /// Logical batch limit.
    pub batch_size: Option<u32>,
    /// Physical batch limit.
    pub ubatch_size: Option<u32>,
    /// Layers to offload to the GPU.
    pub gpu_layers: Option<GpuLayers>,
    /// Automatic engine fitting setting.
    pub fit: Option<Switch>,
    /// Flash Attention setting.
    pub flash_attn: Option<FlashAttention>,
    /// KV cache key type.
    pub cache_type_k: Option<CacheType>,
    /// KV cache value type.
    pub cache_type_v: Option<CacheType>,
    /// Explicit Jinja chat template path.
    pub chat_template_file: Option<PathBuf>,
    /// Opt in to a private IPv4 Wi-Fi address with TLS and authentication.
    pub lan: bool,
    /// Explicit Tailscale HTTPS origin allowed by the loopback backend.
    pub tailscale_url: Option<String>,
    /// API key file (not the keys themselves).
    pub api_key_file: Option<PathBuf>,
    /// TLS certificate file.
    pub tls_cert_file: Option<PathBuf>,
    /// TLS private key file.
    pub tls_key_file: Option<PathBuf>,
}

impl Llama {
    fn explicit_option(&self) -> Option<&'static str> {
        [
            (self.engine_bin.is_some(), "--engine-bin"),
            (self.ctx_size.is_some(), "--ctx-size"),
            (self.parallel.is_some(), "--parallel"),
            (self.threads.is_some(), "--threads"),
            (self.batch_size.is_some(), "--batch-size"),
            (self.ubatch_size.is_some(), "--ubatch-size"),
            (self.gpu_layers.is_some(), "--gpu-layers"),
            (self.fit.is_some(), "--fit"),
            (self.flash_attn.is_some(), "--flash-attn"),
            (self.cache_type_k.is_some(), "--cache-type-k"),
            (self.cache_type_v.is_some(), "--cache-type-v"),
            (self.chat_template_file.is_some(), "--chat-template-file"),
            (self.lan, "--lan"),
            (self.tailscale_url.is_some(), "--tailscale-url"),
            (self.api_key_file.is_some(), "--api-key-file"),
            (self.tls_cert_file.is_some(), "--tls-cert-file"),
            (self.tls_key_file.is_some(), "--tls-key-file"),
        ]
        .into_iter()
        .find_map(|(given, option)| given.then_some(option))
    }
}

/// Explicit MLX-LM-only options.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Mlx {
    /// Tokens in each prefill step.
    pub prefill_step_size: Option<u32>,
    /// KV quantization width.
    pub kv_bits: Option<KvBits>,
}

/// Typed input for serving one path, before validating the engine's rules.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Absolute lexical model path. Symlink names are preserved.
    pub model: PathBuf,
    /// Explicit engine selection, if given.
    pub engine: Option<Engine>,
    /// Bind address.
    pub host: Ipv4Addr,
    /// Listen port.
    pub port: u16,
    /// Advertised model identifier.
    pub alias: String,
    /// Default generation length.
    pub max_tokens: Option<u32>,
    /// Explicit llama.cpp settings.
    pub llama: Llama,
    /// Explicit MLX-LM settings.
    pub mlx: Mlx,
}

/// A validated launch. No engine has been located, installed or started yet.
#[derive(Debug)]
pub struct Launch {
    engine: Engine,
    model: PathBuf,
    alias: String,
    endpoint: String,
    engine_bin: Option<PathBuf>,
    slot_budget: Option<(u32, u32)>,
    args: Vec<OsString>,
    api_keys: Option<ApiKeys>,
}

struct ApiKeys {
    source: PathBuf,
    bytes: Vec<u8>,
}

impl fmt::Debug for ApiKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiKeys")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

impl ApiKeys {
    fn capture(source: PathBuf) -> Result<Self> {
        let mut bytes = Vec::new();
        readable("--api-key-file", &source, true)?
            .read_to_end(&mut bytes)
            .map_err(|error| Error::io("Cannot read --api-key-file", error))?;
        let mut nonempty = false;
        for line in bytes.split(|&byte| byte == b'\n') {
            if line.is_empty() || line[0] == b'#' {
                continue;
            }
            if !line.iter().all(u8::is_ascii_graphic) {
                return Err(Error::message(
                    "--api-key-file requires ASCII graphic keys, empty lines or comments beginning with # (use LF line endings)",
                ));
            }
            nonempty = true;
        }
        if !nonempty {
            return Err(Error::message(
                "--api-key-file must contain at least one nonempty key",
            ));
        }
        Ok(Self { source, bytes })
    }

    fn stdin(&self) -> Result<File> {
        // Give llama.cpp only the bytes we checked, even if the source file
        // has been changed in place or atomically rotated since validation.
        let result = || -> io::Result<File> {
            let mut file = tempfile::tempfile()?;
            file.write_all(&self.bytes)?;
            file.rewind()?;
            Ok(file)
        };
        result().map_err(|error| Error::io("Cannot prepare private --api-key-file input", error))
    }
}

impl Request {
    // Inspect persisted paths even when a file has since moved or disappeared.
    pub(super) fn validate_job_fields(&self) -> Result<()> {
        check_path("MODEL", &self.model)?;
        for (flag, path) in [
            ("--engine-bin", &self.llama.engine_bin),
            ("--chat-template-file", &self.llama.chat_template_file),
            ("--api-key-file", &self.llama.api_key_file),
            ("--tls-cert-file", &self.llama.tls_cert_file),
            ("--tls-key-file", &self.llama.tls_key_file),
        ] {
            if let Some(path) = path {
                check_path(flag, path)?;
            }
        }
        if !valid_alias(&self.alias) || self.port == 0 {
            return Err(Error::message("Invalid saved job alias or port"));
        }
        if let Some(origin) = &self.llama.tailscale_url {
            super::setup::tailscale_origin(origin)?;
        }
        Ok(())
    }

    pub(super) fn endpoint(&self) -> String {
        let scheme = if self.llama.lan { "https" } else { "http" };
        format!("{scheme}://{}:{}", self.host, self.port)
    }

    /// Validates the model and the engine-specific options before any writes.
    pub fn validate(self) -> Result<Launch> {
        check_path("MODEL", &self.model)?;
        let engine = model_engine(&self.model)?;
        if let Some(explicit) = self.engine
            && explicit != engine
        {
            let shape = match explicit {
                Engine::LlamaCpp => "a single .gguf file (the first shard if split)",
                Engine::MlxLm => "a directory with config.json and model*.safetensors weights",
            };
            return Err(Error::message(format!(
                "--engine {explicit} needs {shape}; this MODEL selects {engine}"
            )));
        }
        if !valid_alias(&self.alias) {
            return Err(Error::message(
                "--alias must match [A-Za-z0-9][A-Za-z0-9._-]* and be 1–64 bytes",
            ));
        }
        if self.port == 0 {
            return Err(Error::message("--port must be nonzero"));
        }
        positive("--max-tokens", self.max_tokens)?;
        let (args, slot_budget) = match engine {
            Engine::LlamaCpp => {
                let (args, context, slots) = self.llama_args()?;
                (args, Some((context, slots)))
            }
            Engine::MlxLm => (self.mlx_args()?, None),
        };
        let endpoint = self.endpoint();
        Ok(Launch {
            engine,
            model: self.model,
            alias: self.alias,
            endpoint,
            engine_bin: self.llama.engine_bin,
            slot_budget,
            args,
            api_keys: self.llama.api_key_file.map(ApiKeys::capture).transpose()?,
        })
    }

    fn llama_args(&self) -> Result<(Vec<OsString>, u32, u32)> {
        if self.mlx.prefill_step_size.is_some() || self.mlx.kv_bits.is_some() {
            let flag = if self.mlx.prefill_step_size.is_some() {
                "--prefill-step-size"
            } else {
                "--kv-bits"
            };
            return Err(Error::message(format!(
                "{flag} needs an MLX-LM model directory, not a GGUF file"
            )));
        }
        let llama = &self.llama;
        if llama.lan {
            if !private_wifi(self.host) {
                return Err(Error::message(
                    "--lan requires a specific RFC1918 --host (10/8, 172.16/12 or 192.168/16)",
                ));
            }
            if llama.api_key_file.is_none()
                || llama.tls_cert_file.is_none()
                || llama.tls_key_file.is_none()
            {
                return Err(Error::message(
                    "--lan requires --api-key-file, --tls-cert-file and --tls-key-file",
                ));
            }
        } else {
            if self.host != Ipv4Addr::LOCALHOST {
                return Err(Error::message(
                    "--host must be 127.0.0.1 unless --lan is selected with TLS and an API key file",
                ));
            }
            if llama.tls_cert_file.is_some() || llama.tls_key_file.is_some() {
                return Err(Error::message(
                    "--tls-cert-file and --tls-key-file require each other and --lan",
                ));
            }
        }
        let tailnet = llama.tailscale_url.as_deref().map(|url| {
            if llama.lan || self.host != Ipv4Addr::LOCALHOST || llama.api_key_file.is_none() {
                return Err(Error::message("--tailscale-url requires 127.0.0.1 and --api-key-file, without --lan or TLS flags"));
            }
            let origin = super::setup::tailscale_origin(url)?;
            // llama.cpp compares the Host authority literally. The URL
            // validator removes default ports, but a proxy may retain :443.
            Ok(if origin["https://".len()..].contains(':') {
                origin
            } else {
                format!("{origin},{origin}:443")
            })
        }).transpose()?;
        if let Some(bin) = &llama.engine_bin {
            check_path("--engine-bin", bin)?;
        }
        let ctx = llama.ctx_size.unwrap_or(4096);
        let slots = llama.parallel.unwrap_or(1);
        positive("--ctx-size", Some(ctx))?;
        positive("--parallel", Some(slots))?;
        if slots > ctx {
            return Err(Error::message("--parallel must not exceed --ctx-size"));
        }
        if let (Some(u), Some(b)) = (llama.ubatch_size, llama.batch_size)
            && u > b
        {
            return Err(Error::message("--ubatch-size must not exceed --batch-size"));
        }
        let mut args = Vec::new();
        arg(&mut args, "--model", &self.model);
        arg(&mut args, "--alias", &self.alias);
        arg(&mut args, "--host", self.host.to_string());
        arg(&mut args, "--port", self.port.to_string());
        args.extend(["--offline", "--no-webui", "--no-slots"].map(OsString::from));
        arg(
            &mut args,
            "--cors-origins",
            tailnet.as_deref().unwrap_or("localhost"),
        );
        args.push("--no-cors-credentials".into());
        arg(&mut args, "--ctx-size", ctx.to_string());
        arg(&mut args, "--parallel", slots.to_string());
        for (flag, value) in [
            ("--threads", llama.threads),
            ("--batch-size", llama.batch_size),
            ("--ubatch-size", llama.ubatch_size),
        ] {
            positive(flag, value)?;
            if let Some(n) = value {
                arg(&mut args, flag, n.to_string());
            }
        }
        if let Some(n) = self.max_tokens {
            arg(&mut args, "--n-predict", n.to_string());
        }
        if let Some(layers) = llama.gpu_layers {
            match layers {
                GpuLayers::Auto => arg(&mut args, "--gpu-layers", "auto"),
                GpuLayers::All => arg(&mut args, "--gpu-layers", "all"),
                GpuLayers::Count(n) if n <= i32::MAX as u32 => {
                    arg(&mut args, "--gpu-layers", n.to_string())
                }
                GpuLayers::Count(_) => {
                    return Err(Error::message(
                        "--gpu-layers must be 0..=2147483647, auto or all",
                    ));
                }
            }
        }
        for (flag, value) in [
            ("--fit", llama.fit.map(Switch::word)),
            ("--flash-attn", llama.flash_attn.map(FlashAttention::word)),
            ("--cache-type-k", llama.cache_type_k.map(CacheType::word)),
            ("--cache-type-v", llama.cache_type_v.map(CacheType::word)),
        ] {
            if let Some(value) = value {
                arg(&mut args, flag, value);
            }
        }
        if let Some(template) = &llama.chat_template_file {
            readable("--chat-template-file", template, false)?;
            args.push("--jinja".into());
            arg(&mut args, "--chat-template-file", template);
        }
        if llama.api_key_file.is_some() {
            // The engine logs the last four key bytes at trace level.
            arg(&mut args, "--log-verbosity", "3");
        }
        if let (Some(cert), Some(key)) = (&llama.tls_cert_file, &llama.tls_key_file) {
            readable("--tls-cert-file", cert, false)?;
            readable("--tls-key-file", key, true)?;
            arg(&mut args, "--ssl-cert-file", cert);
            arg(&mut args, "--ssl-key-file", key);
        }
        Ok((args, ctx, slots))
    }

    fn mlx_args(&self) -> Result<Vec<OsString>> {
        if let Some(option) = self.llama.explicit_option() {
            return Err(Error::message(format!(
                "{option} needs llama.cpp and a GGUF file; it is not supported on MLX-LM"
            )));
        }
        if self.host != Ipv4Addr::LOCALHOST {
            return Err(Error::message("MLX-LM requires --host 127.0.0.1"));
        }
        positive("--prefill-step-size", self.mlx.prefill_step_size)?;
        if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            return Err(Error::message(
                "MLX-LM requires native Apple Silicon macOS and Python 3.12",
            ));
        }
        Ok(vec![
            self.model.as_os_str().to_owned(),
            self.alias.as_str().into(),
            self.port.to_string().into(),
            self.max_tokens.unwrap_or(512).to_string().into(),
            self.mlx.prefill_step_size.unwrap_or(512).to_string().into(),
            self.mlx.kv_bits.map_or("", KvBits::word).into(),
        ])
    }
}

impl Launch {
    /// The engine that can serve the validated model shape.
    pub fn engine(&self) -> Engine {
        self.engine
    }

    /// The supplied absolute path, with the original filename.
    pub fn model(&self) -> &Path {
        &self.model
    }

    /// The HTTP or HTTPS origin.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// The advertised model identifier.
    pub fn alias(&self) -> &str {
        &self.alias
    }

    /// Total context and slot count if the engine uses context slots.
    pub fn slot_budget(&self) -> Option<(u32, u32)> {
        self.slot_budget
    }

    /// The explicit external binary path, if one was requested.
    pub fn engine_bin(&self) -> Option<&Path> {
        self.engine_bin.as_deref()
    }

    /// Arguments for review, showing the key source path and labeling the embedded adapter.
    pub fn reviewed_args(&self) -> impl Iterator<Item = &OsStr> {
        let prefix: &[_] = if self.engine == Engine::MlxLm {
            &["-I", "-c", "<embedded MLX adapter>"]
        } else {
            &[]
        };
        prefix
            .iter()
            .map(OsStr::new)
            .chain(self.args.iter().map(OsString::as_os_str))
            .chain(
                self.api_keys
                    .iter()
                    .flat_map(|keys| [OsStr::new("--api-key-file"), keys.source.as_os_str()]),
            )
    }

    /// Checks the external engine advertises every flag this launch will use.
    pub fn check_external(&self, bin: &Path, cancel: &Cancellation) -> Result<()> {
        let mut command = llama_command(bin)?;
        command.arg("--help");
        let output = install::probe(&mut command, cancel)?;
        if !output.status.success() {
            return Err(Error::message(format!(
                "{} --help failed ({})",
                bin.display(),
                output.status
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let options = || {
            stdout.lines().chain(stderr.lines()).flat_map(|line| {
                line.split_ascii_whitespace()
                    .take_while(|word| word.starts_with('-'))
                    .map(|word| word.trim_end_matches(','))
            })
        };
        for flag in self
            .reviewed_args()
            .filter_map(OsStr::to_str)
            .filter(|arg| arg.starts_with("--"))
        {
            if !options().any(|word| word == flag) {
                return Err(Error::message(format!(
                    "{} does not advertise {flag}; use a compatible llama-server executable",
                    bin.display()
                )));
            }
        }
        Ok(())
    }

    /// Creates a shell-free foreground command from an already resolved binary.
    pub fn command(&self, bin: &Path) -> Result<Command> {
        let mut command = match self.engine {
            Engine::LlamaCpp => llama_command(bin)?,
            Engine::MlxLm => {
                let bin_dir = binary_parent(bin)?;
                let mut command = super::mlx_command(bin, &bin_dir.with_file_name("hf-cache"));
                command.current_dir(bin_dir);
                command
            }
        };
        self.set_arguments(&mut command)?;
        Ok(command)
    }

    fn set_arguments(&self, command: &mut Command) -> Result<()> {
        command.args(&self.args);
        if let Some(keys) = &self.api_keys {
            command
                .args(["--api-key-file", "/dev/stdin"])
                .stdin(keys.stdin()?);
        }
        Ok(())
    }
}

fn binary_parent(program: &Path) -> Result<&Path> {
    check_path("Engine executable", program)?;
    program
        .parent()
        .ok_or_else(|| Error::message("Engine executable must have a parent directory"))
}

pub(super) fn llama_command(program: &Path) -> Result<Command> {
    llama_command_with_config_paths(program, Path::new("/etc/llama.cpp"), Path::new("/dev/null"))
}

fn llama_command_with_config_paths(
    program: &Path,
    system_config_dir: &Path,
    blocked_user_config: &Path,
) -> Result<Command> {
    let cwd = binary_parent(program)?;
    require_no_system_config(system_config_dir)?;
    // The pinned llama.cpp uses XDG_CONFIG_HOME on both macOS and Linux.
    // An empty value falls back to HOME; this non-directory cannot have
    // llama.cpp/config.ini below it, regardless of HOME or the working dir.
    if !blocked_user_config
        .metadata()
        .is_ok_and(|meta| meta.file_type().is_char_device())
    {
        return Err(Error::message(
            "Cannot block llama.cpp user configuration: /dev/null must be a character device",
        ));
    }
    let mut command = clean_command(program);
    command
        .current_dir(cwd)
        .env("XDG_CONFIG_HOME", blocked_user_config);
    Ok(command)
}

fn require_no_system_config(dir: &Path) -> Result<()> {
    let config = dir.join("config.ini");
    let fail = |error| {
        Error::io(
            format!(
                "Cannot verify that llama.cpp system configuration is absent: {}",
                config.display()
            ),
            error,
        )
    };
    match config.symlink_metadata() {
        Ok(_) => {
            return Err(Error::message(format!(
                "Refusing to launch llama.cpp with system configuration at {}; remove it before serving",
                config.display()
            )));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(fail(error)),
    }
    // /etc is OS-owned. Ensure its llama.cpp directory (if any) is also
    // under administrator control before relying on the absence of config.ini.
    match dir.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(fail(error)),
        Ok(meta) if meta.is_dir() && meta.uid() == 0 && meta.mode() & 0o022 == 0 => Ok(()),
        Ok(_) => Err(Error::message(format!(
            "Cannot isolate llama.cpp system configuration: {} must be a root-owned directory not writable by group or others",
            dir.display()
        ))),
    }
}

fn arg(args: &mut Vec<OsString>, flag: &str, value: impl Into<OsString>) {
    args.push(flag.into());
    args.push(value.into());
}

fn check_path(option: &str, path: &Path) -> Result<()> {
    if !path.is_absolute() || !clean_path(path) {
        return Err(Error::message(format!(
            "{option} must be an absolute path without control characters"
        )));
    }
    Ok(())
}

fn positive(option: &str, value: Option<u32>) -> Result<()> {
    if value.is_some_and(|n| !(1..=i32::MAX as u32).contains(&n)) {
        return Err(Error::message(format!("{option} must be 1..=2147483647")));
    }
    Ok(())
}

fn model_engine(path: &Path) -> Result<Engine> {
    let meta = path
        .metadata()
        .map_err(|error| Error::io(format!("Cannot inspect MODEL {}", path.display()), error))?;
    if meta.is_file() && path.extension() == Some(OsStr::new("gguf")) {
        let mut signature = [0; 4];
        readable("MODEL", path, false)?
            .read_exact(&mut signature)
            .map_err(|error| Error::io("Cannot read GGUF magic from MODEL", error))?;
        if signature == *b"GGUF" {
            return Ok(Engine::LlamaCpp);
        }
        return Err(Error::message(
            "MODEL has a .gguf extension but no GGUF magic",
        ));
    }
    if meta.is_dir() {
        mlx_model(path)?;
        return Ok(Engine::MlxLm);
    }
    Err(Error::message(
        "MODEL must be a local .gguf file or an MLX-LM directory with config.json and model*.safetensors",
    ))
}

fn mlx_model(path: &Path) -> Result<()> {
    if path.to_str().is_none() {
        return Err(Error::message("MLX-LM MODEL paths must be UTF-8"));
    }
    let config = readable("MLX-LM config.json", &path.join("config.json"), false)?;
    let config: serde_json::Value = serde_json::from_reader(BufReader::new(config))
        .map_err(|_| Error::message("MLX-LM config.json must be valid JSON"))?;
    let config = config
        .as_object()
        .filter(|c| {
            c.get("model_type")
                .is_some_and(serde_json::Value::is_string)
        })
        .ok_or_else(|| {
            Error::message("MLX-LM config.json requires a JSON object with a model_type string")
        })?;
    if config.get("model_file").is_some_and(|v| !v.is_null()) {
        return Err(Error::message(
            "MLX-LM config.json has model_file; custom model code is not supported",
        ));
    }
    for entry in fs::read_dir(path)
        .map_err(|error| Error::io("Cannot inspect MLX-LM model directory", error))?
    {
        let entry = entry?;
        let name = entry.file_name();
        if name
            .to_str()
            .is_some_and(|name| name.starts_with("model") && name.ends_with(".safetensors"))
        {
            check_path("MLX-LM weights", &entry.path())?;
            if entry.path().is_file() {
                return Ok(());
            }
        }
    }
    Err(Error::message(
        "MLX-LM MODEL directory must contain a regular model*.safetensors file",
    ))
}

fn readable(option: &str, path: &Path, private: bool) -> Result<File> {
    check_path(option, path)?;
    let fail = |error| Error::io(format!("Cannot read {option} {}", path.display()), error);
    // Inspect the open file, not a prior path lookup. O_NONBLOCK also keeps a
    // FIFO substituted during rotation from blocking validation.
    let file = open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map(File::from)
    .map_err(|error| fail(error.into()))?;
    let meta = file.metadata().map_err(fail)?;
    if !meta.is_file() {
        return Err(Error::message(format!(
            "{option} must name a readable regular file"
        )));
    }
    if private && meta.mode() & 0o077 != 0 {
        return Err(Error::message(format!(
            "{option} must not be accessible to group or others; use chmod 600"
        )));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(model: PathBuf) -> Request {
        Request {
            model,
            engine: None,
            host: Ipv4Addr::LOCALHOST,
            port: 8080,
            alias: super::super::DEFAULT_ALIAS.to_owned(),
            max_tokens: None,
            llama: Llama::default(),
            mlx: Mlx::default(),
        }
    }

    #[test]
    fn a_tailnet_allowlist_keeps_the_backend_authenticated_and_on_loopback() {
        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("weights.gguf");
        fs::write(&model, b"GGUF").unwrap();
        let mut unauthenticated = request(model.clone());
        unauthenticated.llama.tailscale_url = Some("https://lab.example.ts.net".into());
        assert!(
            unauthenticated
                .validate()
                .unwrap_err()
                .to_string()
                .contains("--api-key-file")
        );

        let keys = dir.path().join("keys");
        write_private(&keys, b"synthetic-test-key\n");
        for (url, origins) in [
            (
                "https://lab.example.ts.net",
                "https://lab.example.ts.net,https://lab.example.ts.net:443",
            ),
            (
                "https://lab.example.ts.net:443/",
                "https://lab.example.ts.net,https://lab.example.ts.net:443",
            ),
            (
                "https://lab.example.ts.net:8443",
                "https://lab.example.ts.net:8443",
            ),
        ] {
            let mut request = request(model.clone());
            request.llama.tailscale_url = Some(url.into());
            request.llama.api_key_file = Some(keys.clone());
            let launch = request.validate().unwrap();
            let args: Vec<_> = launch.reviewed_args().collect();
            assert_eq!(launch.endpoint(), "http://127.0.0.1:8080");
            assert!(
                args.windows(2)
                    .any(|pair| pair == ["--cors-origins", origins])
            );
            assert!(args.contains(&OsStr::new("--no-cors-credentials")));
        }
    }

    fn write_private(path: &Path, bytes: &[u8]) {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .unwrap()
            .write_all(bytes)
            .unwrap();
    }

    #[test]
    fn rotating_an_api_key_file_after_validation_cannot_change_runtime_auth() {
        const SNAPSHOT: &[u8] = b"# two keys\nsynthetic-first\n\nsynthetic-second";
        let dir = tempfile::tempdir().unwrap();
        let model = dir.path().join("weights.gguf");
        fs::write(&model, b"GGUF").unwrap();
        let keys = dir.path().join("keys");
        write_private(&keys, SNAPSHOT);
        let mut request = request(model);
        request.llama.api_key_file = Some(keys.clone());
        let launch = request.validate().unwrap();
        assert!(launch.reviewed_args().any(|arg| arg == keys.as_os_str()));
        assert!(!format!("{launch:?}").contains("synthetic-first"));

        fs::write(&keys, b"synthetic-overwrite\n").unwrap();
        let rotated = dir.path().join("rotated");
        write_private(&rotated, b"synthetic-rotated\n");
        fs::rename(rotated, &keys).unwrap();

        let mut command = fixture_command(dir.path()).unwrap();
        command.args([
            "-c",
            r#"while [ "$#" -gt 1 ]; do
                if [ "$1" = "--api-key-file" ]; then exec cat "$2"; fi
                shift
            done
            exit 1"#,
            "read-api-key-argument",
        ]);
        launch.set_arguments(&mut command).unwrap();
        let output = command.output().unwrap();
        assert!(output.status.success(), "{:?}", output.stderr);
        assert_eq!(output.stdout, SNAPSHOT);
    }

    fn fixture_command(dir: &Path) -> Result<Command> {
        llama_command_with_config_paths(
            Path::new("/bin/sh"),
            &dir.join("etc"),
            Path::new("/dev/null"),
        )
    }

    #[test]
    fn ambient_llama_configuration_is_never_loaded_by_a_probe() {
        let dir = tempfile::tempdir().unwrap();
        let home_config = dir.path().join(".config/llama.cpp");
        fs::create_dir_all(&home_config).unwrap();
        fs::write(home_config.join("config.ini"), "fixture only").unwrap();
        let mut command = fixture_command(dir.path()).unwrap();
        // Mirror pinned llama.cpp's XDG-or-HOME lookup but use only the fixture.
        let status = command
            .env("HOME", dir.path())
            .args([
                "-c",
                r#"test ! -e "${XDG_CONFIG_HOME:-$HOME/.config}/llama.cpp/config.ini""#,
            ])
            .status()
            .unwrap();
        assert!(status.success());

        let system = dir.path().join("etc");
        fs::create_dir(&system).unwrap();
        let config = system.join("config.ini");
        fs::write(&config, "fixture only").unwrap();
        assert!(
            fixture_command(dir.path())
                .unwrap_err()
                .to_string()
                .contains("Refusing")
        );
        fs::remove_file(&config).unwrap();
        std::os::unix::fs::symlink("missing", &config).unwrap();
        assert!(fixture_command(dir.path()).is_err());

        let relative = Path::new("sh");
        assert!(
            llama_command_with_config_paths(relative, &system, Path::new("/dev/null")).is_err()
        );
    }

    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    #[test]
    fn supported_mlx_layout_does_not_imply_the_host_can_serve_it() {
        let dir = crate::fixtures::temp("mlx-on-unsupported-host");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.json"), br#"{"model_type":"llama"}"#).unwrap();
        fs::write(dir.join("model.safetensors"), b"").unwrap();
        let error = request(dir.clone()).validate().unwrap_err();
        assert!(error.to_string().contains("requires native Apple Silicon"));
        fs::remove_dir_all(dir).unwrap();
    }
}
