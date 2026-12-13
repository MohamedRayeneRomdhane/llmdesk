//! MCP servers, which give assistants more tools. Claude Code and Antigravity keep their own lists,
//! and only their own commands change them.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use serde_json::{Map, Value, json};

use crate::chat::Provider;
use crate::process;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Connected,
    /// Waits for a sign-in or an approval.
    NeedsYou,
    Failed,
    /// Not checked, switched off or not set up.
    Off,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    /// Address or command, without anything that looks secret.
    pub target: String,
    pub state: State,
    /// What the program said about it.
    pub status: String,
    /// Plugins and the claude.ai account bring their own servers.
    pub removable: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    /// Only for the user, in this project.
    #[default]
    Project,
    Everywhere,
    /// In a file of the project, for everyone who works on it.
    Shared,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewServer {
    pub name: String,
    /// `https://…` or a command with its arguments.
    pub target: String,
    /// One `NAME=value` per line: environment of a command, or headers of an address.
    pub values: String,
    pub reach: Reach,
}

/// Asks the program, which also tries every server. That takes a few seconds.
pub fn list(provider: Provider, project: &Path) -> Result<Vec<Server>, String> {
    let output = run(provider, project, &["mcp", "list"], None)?;
    let parse = if provider == Provider::Antigravity { parse_table } else { parse };
    Ok(output.lines().filter_map(parse).collect())
}

/// Antigravity prints a table with name, type, status and target, and does not try the servers.
fn parse_table(line: &str) -> Option<Server> {
    let mut words = line.split_whitespace();
    let (name, kind, status) = (words.next()?, words.next()?, words.next()?);
    if !matches!(status, "enabled" | "disabled") || !matches!(kind, "stdio" | "http" | "sse") {
        return None;
    }
    let target = without_secrets(&words.collect::<Vec<_>>().join(" "));
    Some(Server { name: name.to_owned(), target, state: State::Off, status: status.to_owned(), removable: true })
}

/// Claude Code prints `name: target - mark status`. Names can contain colons, but no colon with a space.
fn parse(line: &str) -> Option<Server> {
    let line = line.trim();
    let (name, rest) = line.split_once(": ")?;
    let (target, status) = match rest.rsplit_once(" - ") {
        Some((target, status)) => (target.trim_end_matches([' ', '-']).trim(), status.trim()),
        None => (rest.trim(), ""),
    };
    let lower = status.to_lowercase();
    let state = match () {
        () if lower.contains("needs") || lower.contains("pending") => State::NeedsYou,
        () if lower.contains("fail") || lower.contains("error") || status.starts_with('✘') => State::Failed,
        () if lower.contains("connected") => State::Connected,
        () => State::Off,
    };
    let status = status.trim_start_matches(|c: char| !c.is_alphanumeric()).to_owned();
    let removable = !(name.starts_with("plugin:") || name.starts_with("claude.ai "));
    Some(Server { name: name.to_owned(), target: without_secrets(target), state, status, removable })
}

/// Hides values of options such as `--api-key` and everything after the `?` of an address.
fn without_secrets(target: &str) -> String {
    let secret = |word: &str| {
        let word = word.to_lowercase();
        ["key", "token", "secret", "password", "authorization", "bearer"].iter().any(|part| word.contains(part))
    };
    let mut hide_next = false;
    let words = target.split_whitespace().map(|word| {
        if std::mem::replace(&mut hide_next, false) {
            return "•••".to_owned();
        }
        if word.contains("://") {
            return word.split(['?', '#']).next().unwrap_or(word).to_owned();
        }
        match word.split_once('=') {
            Some((name, _)) if secret(name) => format!("{name}=•••"),
            _ => {
                hide_next = word.starts_with('-') && secret(word);
                word.to_owned()
            }
        }
    });
    words.collect::<Vec<_>>().join(" ")
}

pub fn add(provider: Provider, project: &Path, server: &NewServer) -> Result<(), String> {
    let name = server.name.trim();
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    if name.is_empty() || !name.chars().all(allowed) || name.starts_with('-') {
        return Err("The name can have letters, digits, hyphens and underscores.".into());
    }
    let values = values(&server.values)?;
    let words = words(&server.target);
    let Some((first, args)) = words.split_first() else { return Err("An address or a command is needed.".into()) };
    let remote = first.starts_with("http://") || first.starts_with("https://");
    match provider {
        Provider::Claude => {
            let scope = match server.reach {
                Reach::Project => "local",
                Reach::Everywhere => "user",
                Reach::Shared => "project",
            };
            let values: Map<String, Value> = values.into_iter().map(|(name, value)| (name, value.into())).collect();
            let config = if remote {
                json!({ "type": "http", "url": first, "headers": values })
            } else {
                json!({ "type": "stdio", "command": first, "args": args, "env": values })
            };
            // Through standard input, because other programs can read command lines.
            run(provider, project, &["mcp", "add-json", "--scope", scope, name, "-"], Some(&config.to_string()))?;
        }
        Provider::Antigravity => {
            let mut command = vec!["mcp".to_owned(), "add".to_owned()];
            for (key, value) in values {
                let pair = if remote { format!("{key}: {value}") } else { format!("{key}={value}") };
                command.extend([if remote { "--header" } else { "--env" }.to_owned(), pair]);
            }
            command.push(name.to_owned());
            if !remote {
                command.push("--".into());
            }
            command.push(first.clone());
            command.extend(args.iter().cloned());
            let command: Vec<&str> = command.iter().map(String::as_str).collect();
            run(provider, project, &command, None)?;
        }
        Provider::Local => return Err("Local models use the servers of Claude Code.".into()),
    }
    Ok(())
}

pub fn remove(provider: Provider, project: &Path, name: &str) -> Result<(), String> {
    run(provider, project, &["mcp", "remove", name], None).map(drop)
}

fn values(text: &str) -> Result<Vec<(String, String)>, String> {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let pair = |line: &str| {
        let (name, value) = line.split_once('=').or_else(|| line.split_once(':'))?;
        Some((name.trim().to_owned(), value.trim().to_owned())).filter(|(name, _)| !name.is_empty())
    };
    lines.map(|line| pair(line).ok_or_else(|| "Write each value as NAME=value, one per line.".to_owned())).collect()
}

/// Splits a command at spaces, except inside quotes.
fn words(text: &str) -> Vec<String> {
    let (mut words, mut word, mut quote, mut open) = (Vec::new(), String::new(), None, false);
    for c in text.trim().chars() {
        match quote {
            Some(end) if c == end => quote = None,
            Some(_) => word.push(c),
            None if c == '"' || c == '\'' => (quote, open) = (Some(c), true),
            None if c.is_whitespace() => {
                if open || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                open = false;
            }
            None => word.push(c),
        }
    }
    if open || !word.is_empty() {
        words.push(word);
    }
    words
}

fn run(provider: Provider, project: &Path, args: &[&str], input: Option<&str>) -> Result<String, String> {
    let label = provider.kind().label();
    let program = provider.kind().program().ok_or_else(|| format!("{label} was not found on this computer."))?;
    let mut command = process::quiet(&program);
    command.args(args).current_dir(project).stdout(Stdio::piped()).stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let problem = |error: std::io::Error| format!("{label} could not be started: {error}");
    let mut child = command.spawn().map_err(problem)?;
    if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
        pipe.write_all(input.as_bytes()).map_err(problem)?;
    }
    let output = child.wait_with_output().map_err(problem)?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    if output.status.success() {
        return Ok(text);
    }
    let errors = String::from_utf8_lossy(&output.stderr);
    let said = errors.lines().chain(text.lines()).map(str::trim).find(|line| !line.is_empty());
    Err(said.map_or_else(|| format!("{label} could not do this."), str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_lists_are_understood() {
        let read = |line: &str| parse(line).unwrap();
        let docs = read("claude.ai Docs: https://example.com/mcp?token=abc - ✔ Connected");
        assert_eq!((docs.name.as_str(), docs.target.as_str()), ("claude.ai Docs", "https://example.com/mcp"));
        assert_eq!((docs.state, docs.status.as_str(), docs.removable), (State::Connected, "Connected", false));
        let slack = read("plugin:design:slack: https://mcp.slack.com/mcp (HTTP) - ! Needs authentication");
        assert_eq!((slack.name.as_str(), slack.state), ("plugin:design:slack", State::NeedsYou));
        let gmail = read("plugin:design:gmail:  (HTTP) - - Not configured");
        assert_eq!((gmail.target.as_str(), gmail.state), ("(HTTP)", State::Off));
        let own = read("files: npx -y server --api-key 123 TOKEN=9 D:\\x - ✘ Failed to connect");
        assert_eq!(own.target, "npx -y server --api-key ••• TOKEN=••• D:\\x");
        assert_eq!((own.state, own.removable), (State::Failed, true));
        assert!(parse("Checking MCP server health…").is_none());
    }

    #[test]
    fn tables_are_understood() {
        assert_eq!(parse_table("NAME  TYPE   STATUS   COMMAND/URL"), None);
        assert_eq!(parse_table("No MCP servers configured."), None);
        let demo = parse_table("demo  stdio  enabled  node server.js --token abc").unwrap();
        assert_eq!((demo.name.as_str(), demo.target.as_str()), ("demo", "node server.js --token •••"));
    }

    #[test]
    fn commands_and_values_are_split() {
        assert_eq!(words(r#"npx -y "my server" 'a b' """#), ["npx", "-y", "my server", "a b", ""]);
        assert_eq!(values("A=1=2\n\n B : x ").unwrap(), [("A".into(), "1=2".into()), ("B".into(), "x".into())]);
        assert!(values("nothing").is_err());
    }
}
