use cinnabar_bench::{CountingAllocator, batch, codec, nethernet};
use clap::{Parser, Subcommand};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

#[derive(Parser)]
#[command(about = "Isolated Cinnabar public API and protocol contract benchmarks")]
struct Args {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    NethernetMicro {
        #[arg(long, default_value_t = 5000)]
        iterations: usize,
    },
    NethernetLoopback {
        #[arg(long, default_value_t = 100)]
        count: usize,
    },
    NethernetServe {
        #[arg(long)]
        address: String,
        #[arg(long, default_value_t = 100)]
        count: usize,
    },
    NethernetClient {
        #[arg(long)]
        address: String,
        #[arg(long, default_value_t = 100)]
        count: usize,
    },
    Codec {
        #[arg(long, default_value_t = 5000)]
        iterations: usize,
    },
    Batch {
        #[arg(long, default_value_t = 5000)]
        iterations: usize,
    },
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    match Args::parse().command {
        Command::NethernetMicro { iterations } => nethernet::micro(iterations).map_err(Into::into),
        Command::Codec { iterations } => codec::run(iterations).map_err(Into::into),
        Command::Batch { iterations } => batch::run(iterations).map_err(Into::into),
        command => {
            let (mode, address, count) = match command {
                Command::NethernetLoopback { count } => {
                    ("loopback", "127.0.0.1:0".to_owned(), count)
                }
                Command::NethernetServe { address, count } => ("serve", address, count),
                Command::NethernetClient { address, count } => ("client", address, count),
                _ => unreachable!(),
            };
            let workers = std::env::var("TOKIO_WORKER_THREADS")
                .unwrap_or_else(|_| "4".into())
                .parse()?;
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(workers)
                .enable_all()
                .build()?;
            runtime
                .block_on(async move {
                    tokio::spawn(async move { nethernet::run(mode, &address, count).await }).await?
                })
                .map_err(Into::into)
        }
    }
}
