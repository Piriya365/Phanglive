//! `phanglive-backend -data <dir> -web <dir> -port <n>`: the ผังไลฟ์ engine.

use phang_server::server;

fn main() {
    let cfg = server::config_from_args();
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    rt.block_on(server::run(cfg));
}
