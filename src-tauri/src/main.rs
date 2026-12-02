#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `mindcorpus --mcp`: the brain as an MCP server over stdio, for Claude Code, Codex, Cursor, Antigravity.
    if std::env::args().any(|a| a == "--mcp") {
        mindcorpus_lib::mcp::run_stdio();
        return;
    }
    // `mindcorpus --headless` runs only the indexer + local API (useful for servers and testing).
    if std::env::args().any(|a| a == "--headless") {
        let rt = tokio::runtime::Runtime::new().expect("tokio");
        rt.block_on(async {
            let b = mindcorpus_lib::start_backend(mindcorpus_lib::state::default_data_dir()).await.expect("backend");
            println!("Mindcorpus headless: http://127.0.0.1:{}  token file: {}", b.port, b.state.data_dir.join("api_token").display());
            tokio::signal::ctrl_c().await.ok();
        });
        return;
    }
    mindcorpus_lib::run();
}
