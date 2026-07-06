cargo build -p ttr-runner
wasm-pack build crates/ttr-web --target web --out-dir www/pkg
cargo run -p ttr-server -- --static-dir crates/ttr-web/www
