//! Prints what LLMDesk sees, to compare with `claude agents --json`.
//! `cargo run -p llmdesk-core --example live -- [seconds]`

use std::time::{Duration, Instant};

use llmdesk_core::agents::{Agent, Agents};
use llmdesk_core::watch::Watcher;

fn print(agents: &Agents, agent: &Agent, depth: usize) {
    let (info, indent) = (&agent.info, "  ".repeat(depth));
    let tokens = agent.context_tokens;
    println!("{indent}{} | {:?} | {} | {} | {tokens} tokens", info.id, agent.status, info.title, agent.activity());
    agents.children(&info.id).for_each(|child| print(agents, child, depth + 1));
}

fn main() {
    let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(2);
    let start = Instant::now();
    let watcher = Watcher::start("".into(), || {});
    let mut agents = Agents::default();
    while start.elapsed() < Duration::from_secs(seconds) {
        for event in watcher.events() {
            if let Some(change) = agents.apply(event) {
                println!("{:>6} ms  {} {:?} -> {:?}", start.elapsed().as_millis(), change.id, change.from, change.to);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    println!();
    agents.sessions().for_each(|agent| print(&agents, agent, 0));
}
