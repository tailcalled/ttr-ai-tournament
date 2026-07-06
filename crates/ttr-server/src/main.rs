use std::path::PathBuf;
use std::sync::Arc;

use ttr_server::AppState;

const USAGE: &str = "\
ttr-server: serve live games (bots + humans), spectating, and replay viewing.

Usage:
  ttr-server [options]

Options:
  --port N          listen port [8080]
  --maps DIR        map assets directory [assets/maps]
  --replays DIR     replay directory: live games are written here, and the
                    lobby lists every .jsonl under it [replays]
  --static-dir DIR  serve this directory at / (the built web UI); without it,
                    only /ws is served
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        return;
    }
    match parse(&args) {
        Ok((port, maps, replays, static_dir)) => serve(port, maps, replays, static_dir),
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            std::process::exit(2);
        }
    }
}

type Parsed = (u16, PathBuf, PathBuf, Option<PathBuf>);

fn parse(args: &[String]) -> Result<Parsed, String> {
    let mut port: u16 = 8080;
    let mut maps = PathBuf::from("assets/maps");
    let mut replays = PathBuf::from("replays");
    let mut static_dir: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let value = it
            .next()
            .ok_or_else(|| format!("{flag} needs a value"))?
            .as_str();
        match flag.as_str() {
            "--port" => port = value.parse().map_err(|_| format!("bad --port {value:?}"))?,
            "--maps" => maps = PathBuf::from(value),
            "--replays" => replays = PathBuf::from(value),
            "--static-dir" => static_dir = Some(PathBuf::from(value)),
            _ => return Err(format!("unknown flag {flag:?}")),
        }
    }
    Ok((port, maps, replays, static_dir))
}

fn serve(port: u16, maps: PathBuf, replays: PathBuf, static_dir: Option<PathBuf>) {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let state = Arc::new(AppState::new(maps, replays));
        let app = ttr_server::app(state, static_dir);
        let addr = format!("127.0.0.1:{port}");
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .unwrap_or_else(|e| panic!("binding {addr}: {e}"));
        println!("ttr-server listening on http://{addr}/ (websocket at /ws)");
        axum::serve(listener, app).await.expect("server run");
    });
}
