//! Opening, creating and deleting files, and deciding where links lead.

use std::path::{Component, Path, PathBuf};

use egui::{Context, OutputCommand};
use llmdesk_core::launch::Launch;
use llmdesk_core::store::Axis;
use llmdesk_core::{files, paths};

use super::{Action, App, Dialog, Place};
use crate::layout;
use crate::pane::{FilePane, Pane};

/// With less room, a file opens in its own tab instead of beside the conversation.
const ROOM_BESIDE: f32 = 1100.0;

impl App {
    pub(super) fn open_file(&mut self, ctx: &Context, path: &Path, own_tab: bool) {
        self.page = None;
        if let Some(pane) = self.file_pane(path) {
            return self.go_to(pane);
        }
        let launch = Launch::file(path, &self.current_folder());
        // A file that is only looked at gives its place to the next one.
        let reusable = |pane: &Pane| pane.file().is_some_and(|file| !file.is_unsaved());
        let shown = self.tab().map(|tab| layout::panes(&tab.layout)).unwrap_or_default();
        let reused = shown.iter().copied().find(|id| self.panes.get(id).is_some_and(reusable)).filter(|_| !own_tab);
        if let Some(id) = reused {
            self.panes.insert(id, Pane::new(launch, self.settings.font_size));
            let space = &mut self.spaces[self.space];
            space.tabs[space.active].focus = id;
            return self.save_workspace();
        }
        let beside = !own_tab && shown.len() == 1 && ctx.content_rect().width() > ROOM_BESIDE;
        self.open(launch, if beside { Place::Split(Axis::Row) } else { Place::Tab });
    }

    pub(super) fn edit_file(&mut self, path: &Path) {
        if let Some(pane) = self.file_pane(path) {
            return self.go_to(pane);
        }
        let cwd = self.current_folder();
        self.open(Launch::file(path, &cwd), Place::Tab);
        if let Some(Pane::File(pane)) = self.focused_pane() {
            let view = crate::file_view::FileView::new(path.to_owned()).edit();
            **pane = FilePane { cwd, view };
        }
    }

    pub(super) fn file_pane(&self, path: &Path) -> Option<u64> {
        let shows = |pane: &Pane| pane.file().is_some_and(|file| paths::same_folder(&file.path, path));
        self.panes.iter().find(|(_, pane)| shows(pane)).map(|(id, _)| *id)
    }

    pub(super) fn create_file(&mut self, folder: &Path, name: &str) {
        let relative = Path::new(name);
        let inside = relative.components().all(|part| matches!(part, Component::Normal(_)));
        // A colon would write to a hidden part of another file.
        if !inside || name.contains([':', '*', '?', '"', '<', '>', '|']) {
            return self.notify("This is not a name a file can have.".into());
        }
        let path = folder.join(relative);
        let made =
            std::fs::create_dir_all(path.parent().unwrap_or(folder)).and_then(|()| std::fs::File::create_new(&path));
        match made {
            Ok(_) => {
                self.tree.outdated();
                self.edit_file(&path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => self.edit_file(&path),
            Err(error) => self.notify(format!("The file could not be created: {error}")),
        }
    }

    pub(super) fn ask_to_delete(&mut self, name: &str, action: Action) {
        self.dialog = Some(Dialog {
            title: format!("Delete {name}?"),
            body: "It goes to the recycle bin, where you can get it back.".into(),
            confirm: "Delete",
            danger: true,
            action,
        });
    }

    pub(super) fn delete_file(&mut self, path: &Path) {
        if let Err(problem) = files::recycle(path) {
            return self.notify(problem);
        }
        self.tree.outdated();
        let gone = |pane: &Pane| pane.file().is_some_and(|file| file.path.starts_with(path) && !file.is_unsaved());
        let gone: Vec<u64> = self.panes.iter().filter(|(_, pane)| gone(pane)).map(|(id, _)| *id).collect();
        gone.into_iter().for_each(|id| self.close_pane(id));
    }

    /// Adds a file to the conversation the user is most likely to mean.
    pub(super) fn attach(&mut self, file: PathBuf) {
        self.page = None;
        let space = &self.spaces[self.space];
        let here = self.tab().map(|tab| (tab.focus, layout::panes(&tab.layout)));
        let (focus, beside) = here.unwrap_or_default();
        let others = space.tabs.iter().flat_map(|tab| layout::panes(&tab.layout));
        let is_chat = |id: &u64| matches!(self.panes.get(id), Some(Pane::Chat(_)));
        let chat = std::iter::once(focus).chain(beside).chain(others).find(is_chat);
        match chat {
            Some(id) => self.go_to(id),
            None => self.new_chat(None, None),
        }
        if let Some(chat) = self.focused_pane().and_then(Pane::chat) {
            chat.view.attach(file);
        }
    }

    pub(super) fn reveal(&mut self, path: &Path) {
        let mut explorer = std::process::Command::new("explorer");
        // Explorer has its own rules for quotes, and file names cannot contain any.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::raw_arg(&mut explorer, format!("/select,\"{}\"", path.display()));
        if explorer.spawn().is_err() {
            self.notify("Explorer could not be opened.".into());
        }
    }

    /// Assistants write the links in conversations, so they must not start programs. Addresses go to
    /// the browser, files are shown here, and everything else is ignored.
    pub(super) fn check_links(&mut self, ctx: &Context) {
        let mut links = Vec::new();
        ctx.output_mut(|output| {
            output.commands.retain(|command| match command {
                OutputCommand::OpenUrl(open) if !is_web(&open.url) => {
                    links.push(open.url.clone());
                    false
                }
                _ => true,
            });
        });
        for link in links {
            self.run(ctx, Action::OpenLink(link));
            ctx.request_repaint();
        }
    }

    pub(super) fn open_link(&mut self, ctx: &Context, link: &str) {
        let path = local_path(link, &self.current_folder());
        match path.filter(|path| path.is_file()) {
            Some(path) => self.open_file(ctx, &path, false),
            None => self.notify(format!("{link} was not found.")),
        }
    }
}

fn is_web(link: &str) -> bool {
    let link = link.trim().to_ascii_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|start| link.starts_with(start))
}

/// The file a link means, which may also name a line. Nothing on other computers, because asking for
/// such a file already tells them who the user is.
fn local_path(link: &str, folder: &Path) -> Option<PathBuf> {
    let link = link.trim();
    let (link, encoded) = match link.strip_prefix("file:///") {
        Some(rest) => (rest, true),
        None => (link, link.contains('%')),
    };
    let decoded = if encoded { decode(link) } else { link.to_owned() };
    let direct = decoded.split('#').next().unwrap_or_default();
    // `src/main.rs:12` and `src/main.rs:12:5`, but not the colon of `C:`.
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-');
    let mut path = direct;
    while let Some((rest, end)) = path.rsplit_once(':')
        && digits(end)
    {
        path = rest;
    }
    let drive = path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic();
    let rest = if drive { &path[2..] } else { path };
    if path.is_empty() || rest.contains(':') || rest.replace('\\', "/").starts_with("//") {
        return None;
    }
    let full = folder.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
    // `folder` itself can be on another computer. That was the user's choice.
    Some(full)
}

/// Undoes `%20` and similar.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut decoded, mut at) = (Vec::with_capacity(bytes.len()), 0);
    while at < bytes.len() {
        let code = bytes.get(at + 1..at + 3).and_then(|code| std::str::from_utf8(code).ok());
        match code.filter(|_| bytes[at] == b'%').and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) => {
                decoded.push(byte);
                at += 3;
            }
            None => {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(decoded).unwrap_or_else(|_| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_go_to_the_browser() {
        assert!(is_web("https://example.com") && is_web(" HTTP://example.com") && is_web("mailto:a@b.c"));
        for link in ["file:///C:/Windows/System32/calc.exe", "calc.exe", "ms-settings:", "javascript:1", ""] {
            assert!(!is_web(link), "{link}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn links_lead_to_files_on_this_computer_only() {
        let path = |link: &str| local_path(link, Path::new(r"D:\work"));
        assert_eq!(path("src/main.rs"), Some(r"D:\work\src\main.rs".into()));
        assert_eq!(path("src/main.rs:12:5"), Some(r"D:\work\src\main.rs".into()));
        assert_eq!(path("src/main.rs#L12-L20"), Some(r"D:\work\src\main.rs".into()));
        assert_eq!(path("file:///C:/my%20file.txt"), Some(r"C:\my file.txt".into()));
        assert_eq!(path(r"C:\a\b.txt:7"), Some(r"C:\a\b.txt".into()));
        for link in [r"\\server\share\x", "//server/x", "/\\server/x", "file://server/x", "ms:x", ""] {
            assert_eq!(path(link), None, "{link}");
        }
        assert_eq!(path("%5C%5Cserver%5Cshare"), None);
        assert_eq!(path("file:////server/x"), Some(r"D:\server\x".into()));
    }

    #[test]
    fn decoding_keeps_what_is_no_code() {
        assert_eq!(decode("100%25 a%20b %zz %"), "100% a b %zz %");
    }
}
