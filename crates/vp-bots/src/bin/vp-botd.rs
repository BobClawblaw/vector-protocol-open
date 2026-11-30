//! Serves the baseline bots on an OpenAI-compatible endpoint.
//!
//! ```sh
//! vp-botd [ADDR]        # default 127.0.0.1:18890
//! ```

fn main() {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:18890".to_string());
    let listener = std::net::TcpListener::bind(&addr).unwrap_or_else(|e| {
        eprintln!("vp-botd: cannot listen on {addr}: {e}");
        std::process::exit(1);
    });
    println!(
        "vp-botd: serving {:?} on http://{addr}/v1",
        vp_bots::bots::MODELS
    );
    vp_bots::server::serve(listener);
}
