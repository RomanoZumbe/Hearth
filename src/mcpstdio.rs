//! `hearth mcp-stdio`: a stdio ↔ HTTP proxy for MCP clients that only start local servers
//! (Claude Desktop's config). It reads one JSON-RPC message per line on stdin, POSTs it to
//! Hearth's MCP endpoint (the AI tools plugin) with the token, and writes each answer as one
//! line on stdout. Nothing else goes to stdout; problems go to stderr.

use std::io::{BufRead, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail};

/// Run the proxy until stdin closes.
pub fn run(url: &str, token_file: Option<&std::path::Path>) -> Result<()> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        bail!("--url: Hearth's MCP address, e.g. http://hearth.local:9330/api/plugins/mcp/r/mcp");
    }
    let token = match token_file {
        Some(p) => Some(std::fs::read_to_string(p).with_context(|| format!("reading the token file {}", p.display()))?.trim().to_string()),
        None => std::env::var("HEARTH_TOKEN").ok().map(|t| t.trim().to_string()),
    }
    .filter(|t| !t.is_empty());
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(60))).http_status_as_error(false).build().into();
    let mut session: Option<String> = None;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let id = serde_json::from_str::<serde_json::Value>(&line).ok().and_then(|v| v.get("id").cloned());
        let mut req = agent.post(url).header("Content-Type", "application/json").header("Accept", "application/json, text/event-stream");
        if let Some(t) = &token {
            req = req.header("Authorization", format!("Bearer {t}"));
        }
        if let Some(s) = &session {
            req = req.header("Mcp-Session-Id", s.as_str());
        }
        let answer = match req.send(line.as_str()) {
            Ok(mut res) => {
                if let Some(s) = res.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
                    session = Some(s.to_string());
                }
                let status = res.status().as_u16();
                let text = res.body_mut().with_config().limit(16 << 20).read_to_string().unwrap_or_default();
                if status == 202 || text.trim().is_empty() {
                    None
                } else if (200..300).contains(&status) {
                    // a server-sent event stream: its data lines are the messages
                    if text.starts_with("event:") || text.starts_with("data:") {
                        Some(text.lines().filter_map(|l| l.strip_prefix("data:")).map(str::trim).collect::<Vec<_>>().join("\n"))
                    } else {
                        Some(text.trim().to_string())
                    }
                } else {
                    eprintln!("hearth mcp-stdio: HTTP {status}: {}", text.trim());
                    id.map(|id| serde_json::json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": format!("Hearth answered HTTP {status}: {}", text.trim()) } }).to_string())
                }
            }
            Err(e) => {
                eprintln!("hearth mcp-stdio: {e}");
                id.map(|id| serde_json::json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": format!("Hearth can't be reached: {e}") } }).to_string())
            }
        };
        if let Some(a) = answer {
            for l in a.lines().filter(|l| !l.trim().is_empty()) {
                writeln!(out, "{l}")?;
            }
            out.flush()?;
        }
    }
    Ok(())
}
