//! `painit:web-clip`: creates a Markdown note from clipboard HTML or an
//! http or https URL on the clipboard.

use super::*;

impl WorkspaceView {
    /// Clips clipboard HTML or a clipboard URL into a new Markdown note.
    pub(super) fn clip_web_note(&mut self, cx: &mut Context<Self>) {
        if self.block_for_overlay(cx) {
            return;
        }
        let clipboard = self.backend.read_native_clipboard();
        if let Some(html) = clipboard
            .html
            .as_deref()
            .filter(|html| !html.trim().is_empty())
        {
            self.create_web_clip_from_html(html, None, cx);
            return;
        }
        let Some(text) = clipboard
            .text
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
        else {
            self.status = "Copy a web page selection or an http or https URL to clip".to_owned();
            cx.notify();
            return;
        };
        if !(text.starts_with("http://") || text.starts_with("https://")) {
            self.status = "Clipboard HTML or an http or https URL is required to clip".to_owned();
            cx.notify();
            return;
        }
        let backend = Arc::clone(&self.backend);
        let fetch_url = text.clone();
        let vault_epoch = self.session.cache_key().vault_epoch;
        self.status = format!("Fetching {text}…");
        let task = cx.background_spawn(async move { backend.fetch_url_html(&fetch_url) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.cache_key().vault_epoch != vault_epoch {
                    this.status = "Vault changed while the web clip was fetching".to_owned();
                    cx.notify();
                    return;
                }
                match result {
                    Ok(html) => this.create_web_clip_from_html(&html, Some(&text), cx),
                    Err(error) => {
                        this.status = format!("Could not clip URL: {error}");
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn create_web_clip_from_html(
        &mut self,
        html: &str,
        source_url: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let mut markdown = painit_core::paste::to_markdown(html);
        let trimmed = markdown.trim().to_owned();
        if trimmed.is_empty() {
            self.status = "The clipped HTML had no readable text".to_owned();
            cx.notify();
            return;
        }
        markdown = trimmed;
        if let Some(url) = source_url {
            markdown.push_str("\n\nSource: ");
            markdown.push_str(url);
            markdown.push('\n');
        }
        let title = clip_note_title(&markdown);
        let Some(index) = self.session.index() else {
            self.status = "Open a vault first".to_owned();
            cx.notify();
            return;
        };
        let mut target = None;
        for attempt in 1..=1000 {
            let name = self.new_note_path(&if attempt == 1 {
                format!("{title}.md")
            } else {
                format!("{title} {attempt}.md")
            });
            let Ok(path) = NotePath::parse(&name) else {
                continue;
            };
            if index.contains(&NoteId::from_path(&path)) || self.vault_path_is_taken(&name) {
                continue;
            }
            target = Some(path);
            break;
        }
        let Some(path) = target else {
            self.status = "Could not find a free clipped note name".to_owned();
            cx.notify();
            return;
        };
        match self.session.create_note_with_content(path, markdown) {
            Ok(note) => {
                self.file_selection = Some(note);
                if matches!(self.overlay, Overlay::None) {
                    self.sync_editor(EditorSyncMode::PreserveIfUnchanged, cx);
                    self.pending_focus = Some(self.note_focus_target());
                }
                self.status = self.session.status().to_owned();
                self.schedule_index_cache_flush(cx);
            }
            Err(error) => self.status = error.to_string(),
        }
        cx.notify();
    }
}

/// Derives a note title from the first Markdown heading or line.
fn clip_note_title(markdown: &str) -> String {
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let candidate = trimmed.trim_start_matches('#').trim();
        if !candidate.is_empty() {
            return sanitize_clip_title(candidate);
        }
        break;
    }
    "Clipped note".to_owned()
}

fn sanitize_clip_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = collapsed.chars().take(80).collect::<String>();
    let title = title.trim();
    if title.is_empty() {
        "Clipped note".to_owned()
    } else {
        title.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{clip_note_title, sanitize_clip_title};

    #[test]
    fn clip_title_uses_the_first_heading_and_cleans_path_characters() {
        assert_eq!(clip_note_title("# Hello / World\n\nBody"), "Hello World");
        assert_eq!(clip_note_title("## Two\n\nBody"), "Two");
        assert_eq!(
            clip_note_title("plain first line\nbody"),
            "plain first line"
        );
        assert_eq!(clip_note_title("   \n\n"), "Clipped note");
        assert_eq!(sanitize_clip_title("a:b*c?"), "a b c");
    }
}
