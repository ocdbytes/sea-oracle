//! Run a local inference server, or configure a client to use one.

mod job;
mod setup;

use std::ffi::OsStr;
use std::io;
use std::net::Ipv4Addr;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};

use clap::builder::{PossibleValuesParser, TypedValueParser};
use oracle_core::serve::{
    self, CacheType, Cancellation, Engine, FlashAttention, GpuLayers, Install, KvBits, Llama, Mlx,
    Request, Resolution, Switch,
};

use crate::commands::{Result, shell_word};
use crate::paths;
use crate::style::{Style, paint};

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum EngineArg {
    LlamaCpp,
    MlxLm,
}

impl From<EngineArg> for Engine {
    fn from(value: EngineArg) -> Self {
        match value {
            EngineArg::LlamaCpp => Self::LlamaCpp,
            EngineArg::MlxLm => Self::MlxLm,
        }
    }
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum InstallArg {
    Pinned,
    Latest,
}

impl From<InstallArg> for Install {
    fn from(value: InstallArg) -> Self {
        match value {
            InstallArg::Pinned => Self::Pinned,
            InstallArg::Latest => Self::Latest,
        }
    }
}

fn positive(value: &str) -> std::result::Result<u32, &'static str> {
    match value.parse::<i32>() {
        Ok(n) if n > 0 => Ok(n as u32),
        _ => Err("expected an integer in 1..=2147483647"),
    }
}

#[derive(Debug, clap::Subcommand)]
enum Local {
    /// Review and configure local client harnesses to use a server
    Setup(setup::SetupArgs),
}

#[derive(Debug, clap::Subcommand)]
enum Action {
    /// Configure the client on this machine, without contacting the server
    Local {
        #[command(subcommand)]
        action: Local,
    },
    /// Manage this user's OS-supervised model servers
    Job(job::Args),
}

#[derive(Debug, clap::Args)]
#[command(
    subcommand_precedence_over_arg = true,
    subcommand_negates_reqs = true,
    arg_required_else_help = true
)]
pub(crate) struct Args {
    /// A local GGUF file (first shard if split) or an MLX-LM model directory
    #[arg(value_name = "MODEL", required = true)]
    model: Option<PathBuf>,

    #[command(subcommand)]
    action: Option<Action>,

    #[command(flatten)]
    launch: LaunchArgs,
}

#[derive(Debug, clap::Args)]
struct LaunchArgs {
    /// Require this engine rather than selecting from the model format
    #[arg(long, value_enum)]
    engine: Option<EngineArg>,

    /// Install the pinned engine (default) or the latest official release
    #[arg(long, value_enum, value_name = "CHANNEL", num_args = 0..=1, default_missing_value = "pinned", require_equals = true)]
    install: Option<InstallArg>,

    /// Validate and show the launch without installing or starting anything
    #[arg(long)]
    dry_run: bool,

    /// Numeric IPv4 bind address (default: 127.0.0.1)
    #[arg(long)]
    host: Option<Ipv4Addr>,

    /// HTTP or HTTPS listen port (default: 8080)
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..))]
    port: Option<u16>,

    /// Model identifier to advertise to clients (default: sea-oracle-local)
    #[arg(long)]
    alias: Option<String>,

    /// Default generation length (MLX-LM default: 512)
    #[arg(long, value_parser = positive)]
    max_tokens: Option<u32>,

    #[command(flatten)]
    llama: LlamaArgs,

    #[command(flatten)]
    mlx: MlxArgs,
}

#[derive(Debug, clap::Args)]
#[command(next_help_heading = "llama.cpp options")]
struct LlamaArgs {
    /// Trusted llama-server executable for a manually installed engine
    #[arg(long, value_name = "PATH", conflicts_with = "install")]
    engine_bin: Option<PathBuf>,

    /// Total context across all slots (default: 4096)
    #[arg(long, value_parser = positive)]
    ctx_size: Option<u32>,

    /// Number of concurrent slots (default: 1)
    #[arg(long, value_parser = positive)]
    parallel: Option<u32>,

    /// CPU threads for generation
    #[arg(long, value_parser = positive)]
    threads: Option<u32>,

    /// Logical batch size
    #[arg(long, value_parser = positive)]
    batch_size: Option<u32>,

    /// Physical batch size
    #[arg(long, value_parser = positive)]
    ubatch_size: Option<u32>,

    /// Layers to offload (0 to disable offload)
    #[arg(long, value_name = "N|auto|all")]
    gpu_layers: Option<GpuLayers>,

    /// Whether llama.cpp may automatically fit settings to device memory
    #[arg(long, value_parser = PossibleValuesParser::new(Switch::VALUES.iter().copied()).map(|s| s.parse::<Switch>().expect("validated choice")))]
    fit: Option<Switch>,

    /// Flash Attention setting
    #[arg(long, value_parser = PossibleValuesParser::new(FlashAttention::VALUES.iter().copied()).map(|s| s.parse::<FlashAttention>().expect("validated choice")))]
    flash_attn: Option<FlashAttention>,

    /// KV cache key type
    #[arg(long, value_parser = PossibleValuesParser::new(CacheType::VALUES.iter().copied()).map(|s| s.parse::<CacheType>().expect("validated choice")))]
    cache_type_k: Option<CacheType>,

    /// KV cache value type
    #[arg(long, value_parser = PossibleValuesParser::new(CacheType::VALUES.iter().copied()).map(|s| s.parse::<CacheType>().expect("validated choice")))]
    cache_type_v: Option<CacheType>,

    /// Use this Jinja chat template
    #[arg(long, value_name = "PATH")]
    chat_template_file: Option<PathBuf>,

    /// Opt in to authenticated TLS on a specific RFC1918 bind address
    #[arg(long)]
    lan: bool,

    /// Allow this specific Tailscale HTTPS origin through the loopback Host check
    #[arg(long, value_name = "HTTPS_ORIGIN", conflicts_with = "lan")]
    tailscale_url: Option<String>,

    /// Read API keys from this private file
    #[arg(long, value_name = "PATH")]
    api_key_file: Option<PathBuf>,

    /// TLS certificate file for direct Wi-Fi
    #[arg(long, value_name = "PATH")]
    tls_cert_file: Option<PathBuf>,

    /// TLS private key file for direct Wi-Fi
    #[arg(long, value_name = "PATH")]
    tls_key_file: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
#[command(next_help_heading = "MLX-LM options")]
struct MlxArgs {
    /// Tokens in a prefill step (default: 512)
    #[arg(long, value_parser = positive)]
    prefill_step_size: Option<u32>,

    /// Quantize the KV cache to this width
    #[arg(long, value_parser = PossibleValuesParser::new(KvBits::VALUES.iter().copied()).map(|s| s.parse::<KvBits>().expect("validated choice")))]
    kv_bits: Option<KvBits>,
}

impl Args {
    pub(crate) fn is_model(&self) -> bool {
        self.action.is_none()
    }
}

impl LaunchArgs {
    fn install(&self) -> Install {
        self.install.map(Install::from).unwrap_or_default()
    }

    fn request(&self, model: Option<&Path>, inherited: Option<&Request>) -> io::Result<Request> {
        let mut request = inherited.cloned().unwrap_or_else(|| Request {
            model: PathBuf::new(),
            engine: None,
            host: Ipv4Addr::LOCALHOST,
            port: 8080,
            alias: serve::DEFAULT_ALIAS.into(),
            max_tokens: None,
            llama: Llama::default(),
            mlx: Mlx::default(),
        });
        if let Some(model) = model {
            request.model = paths::expand_os(model)?;
        }
        if request.model.as_os_str().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "A model path is required",
            ));
        }
        if let Some(engine) = self.engine.map(Engine::from) {
            request.engine = Some(engine);
        }
        request.host = self.host.unwrap_or(request.host);
        request.port = self.port.unwrap_or(request.port);
        if let Some(alias) = &self.alias {
            request.alias.clone_from(alias);
        }
        request.max_tokens = self.max_tokens.or(request.max_tokens);
        if self.install.is_some() {
            request.llama.engine_bin = None;
        }
        let llama = &self.llama;
        for (new, current) in [
            (&llama.engine_bin, &mut request.llama.engine_bin),
            (
                &llama.chat_template_file,
                &mut request.llama.chat_template_file,
            ),
            (&llama.api_key_file, &mut request.llama.api_key_file),
            (&llama.tls_cert_file, &mut request.llama.tls_cert_file),
            (&llama.tls_key_file, &mut request.llama.tls_key_file),
        ] {
            if let Some(path) = new {
                *current = Some(paths::expand_os(path)?);
            }
        }
        request.llama.ctx_size = llama.ctx_size.or(request.llama.ctx_size);
        request.llama.parallel = llama.parallel.or(request.llama.parallel);
        request.llama.threads = llama.threads.or(request.llama.threads);
        request.llama.batch_size = llama.batch_size.or(request.llama.batch_size);
        request.llama.ubatch_size = llama.ubatch_size.or(request.llama.ubatch_size);
        request.llama.gpu_layers = llama.gpu_layers.or(request.llama.gpu_layers);
        request.llama.fit = llama.fit.or(request.llama.fit);
        request.llama.flash_attn = llama.flash_attn.or(request.llama.flash_attn);
        request.llama.cache_type_k = llama.cache_type_k.or(request.llama.cache_type_k);
        request.llama.cache_type_v = llama.cache_type_v.or(request.llama.cache_type_v);
        request.llama.lan |= llama.lan;
        if let Some(url) = &llama.tailscale_url {
            request.llama.tailscale_url = Some(url.clone());
        }
        request.mlx.prefill_step_size =
            self.mlx.prefill_step_size.or(request.mlx.prefill_step_size);
        request.mlx.kv_bits = self.mlx.kv_bits.or(request.mlx.kv_bits);
        Ok(request)
    }
}

pub(crate) fn run(args: &Args, cancellation: Option<&Cancellation>) -> Result<()> {
    match &args.action {
        Some(Action::Local {
            action: Local::Setup(setup),
        }) => return setup::run(setup),
        Some(Action::Job(job)) => return job::run(job),
        None => {}
    }
    let cancellation = cancellation.expect("signal handling for serve MODEL");
    cancellation.check()?;
    let launch = args
        .launch
        .request(args.model.as_deref(), None)?
        .validate()?;
    let home = paths::oracle_home();
    let resolved = serve::resolve(
        launch.engine(),
        launch.engine_bin(),
        home.as_deref(),
        args.launch.install(),
    )?;

    if !args.launch.dry_run
        && let Resolution::Missing(reason) = &resolved
    {
        return Err(reason.clone().into());
    }
    let heading = if args.launch.dry_run {
        "Serve plan (dry run)"
    } else {
        "Serve local model"
    };
    outln!("{}", paint(Style::BOLD, heading));
    line("Engine", launch.engine());
    line("Model", launch.model().display());
    line("Endpoint", launch.endpoint());
    line("Alias", launch.alias());
    match &resolved {
        Resolution::External(bin) | Resolution::Available(bin) => line("Executable", bin.display()),
        Resolution::Managed(package) => line("Installation", package.description()),
        Resolution::Latest(latest) => {
            line("Latest source", latest.description());
            if args.launch.dry_run {
                line("Version", "resolved online only on a real run");
            }
        }
        Resolution::Missing(_) => line("Installation", "missing"),
    }
    if let Some((total, slots)) = launch.slot_budget()
        && slots > 1
    {
        outln!(
            "{}",
            paint(
                Style::YELLOW,
                format!(
                    "Total context {total} across {slots} slots: about {} tokens per slot, not {total}.",
                    total / slots
                )
            )
        );
    }
    if args.launch.dry_run {
        line(
            "Arguments",
            launch
                .reviewed_args()
                .map(word)
                .collect::<Vec<_>>()
                .join(" "),
        );
        cancellation.check()?;
        if let Resolution::Missing(reason) = resolved {
            return Err(reason.into());
        }
        return Ok(());
    }

    let latest_package;
    let bin = match &resolved {
        Resolution::External(bin) => {
            launch.check_external(bin, cancellation)?;
            bin
        }
        Resolution::Available(bin) => bin,
        Resolution::Managed(package) => {
            package.install(&launch, cancellation)?;
            package.binary()
        }
        Resolution::Latest(latest) => {
            latest_package = latest.resolve(cancellation)?;
            line("Resolved release", latest_package.description());
            latest_package.install(&launch, cancellation)?;
            latest_package.binary()
        }
        Resolution::Missing(_) => unreachable!("missing engine already reported"),
    };
    let mut command = launch.command(bin)?;
    out!(
        "{}\n",
        paint(
            Style::GREEN,
            format!(
                "Starting {}. Check {}/health for readiness.",
                launch.engine(),
                launch.endpoint()
            )
        )
    );
    cancellation.check()?;
    let error = command.exec();
    Err(io::Error::new(
        error.kind(),
        format!("Cannot launch {}: {error}", bin.display()),
    )
    .into())
}

fn word(value: &OsStr) -> String {
    value
        .to_str()
        .map_or_else(|| format!("{value:?}"), shell_word)
}

fn line(label: &str, value: impl std::fmt::Display) {
    outln!("{} {}", paint(Style::DIM, label), paint(Style::BOLD, value));
}
