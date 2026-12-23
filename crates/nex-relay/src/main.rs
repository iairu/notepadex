//! `nex-relay [--listen ADDRESS:PORT] [--address-header NAME]`: see
//! docs/COLLABORATION.md.

use nex_relay::{serve, Limits};

const USAGE: &str = "\
The relay of NotepadEX's File > Collaborate.

  --listen ADDRESS:PORT   where to listen (default: 0.0.0.0:47832, or the
                          port in the environment variable PORT)
  --address-header NAME   the header in which the proxy in front tells the
                          client's address, such as X-Forwarded-For

It speaks plain HTTP: put a proxy that does HTTPS in front of it.";

fn fail(why: &str) -> ! {
    eprintln!("nex-relay: {why}");
    std::process::exit(2)
}

#[tokio::main]
async fn main() {
    let port = std::env::var("PORT").unwrap_or_else(|_| "47832".into());
    let mut listen = format!("0.0.0.0:{port}");
    let mut limits = Limits::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .unwrap_or_else(|| fail(&format!("{arg} needs a value")))
        };
        match arg.as_str() {
            "--listen" => listen = value(),
            "--address-header" => limits.address_header = Some(value()),
            "--help" | "-h" => return println!("{USAGE}"),
            other => fail(&format!("unknown option {other}\n\n{USAGE}")),
        }
    }
    let listener = match tokio::net::TcpListener::bind(&listen).await {
        Ok(l) => l,
        Err(e) => fail(&format!("cannot listen on {listen}: {e}")),
    };
    println!("nex-relay listens on {listen}");
    tokio::select! {
        _ = serve(listener, limits) => {}
        _ = stopped() => {}
    }
}

/// Ctrl+C, or what a container is stopped with.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
