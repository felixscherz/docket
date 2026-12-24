//! `dk-web`: docket's GUI in the browser (docs/specs/gui.md).

use clap::Parser;
use docket_web::{Bridge, Port};

#[derive(Parser)]
#[command(
    name = "dk-web",
    version = docket::BUILD,
    about = "docket's GUI: a web UI on localhost, a client of dk serve"
)]
struct Cli {
    /// The port on 127.0.0.1 (0 picks a free one); 7766 unless this is a development build, which takes a free one.
    #[arg(long)]
    port: Option<u16>,
    /// Open the URL in the browser.
    #[arg(long)]
    open: bool,
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = docket_web::settle("dk-web") {
        eprintln!("dk-web: {e:#}");
        std::process::exit(1);
    }
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    if let Err(e) = rt.block_on(run(cli)) {
        eprintln!("dk-web: {e:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> anyhow::Result<()> {
    let own = docket::instance::current().dev.is_some();
    let bridge = Bridge::bind(Port::Exactly(cli.port.unwrap_or(if own {
        0
    } else {
        7766
    })))
    .await?;
    let url = bridge.url();
    println!("dk-web on {url}");
    if cli.open {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let _ = std::process::Command::new(opener).arg(&url).spawn();
    }
    bridge
        .serve(async {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
        })
        .await
}
