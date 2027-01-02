//! Resolves embeds in the reading view against the open vault.

use super::*;

/// Resolves reading-view embeds against the open vault.
pub(super) struct PreviewEmbedResolver<'a> {
    pub(super) index: &'a painit_core::VaultIndex,
    pub(super) root: &'a std::path::Path,
    pub(super) source: Option<String>,
    /// Parsed notes and canvases, loaded off the UI thread.
    pub(super) cache: &'a EmbedCache,
    /// Holds the drafts an embed shows while they are unsaved.
    pub(super) session: &'a Session,
    /// Interactive bases views for `.base` embeds, keyed by resolved path.
    pub(super) bases: HashMap<String, Entity<crate::bases_view::BasesView>>,
    /// Audio players for audio embeds, keyed by resolved path.
    pub(super) audio: HashMap<String, Entity<crate::audio_view::AudioPlayerView>>,
}

impl EmbedResolver for PreviewEmbedResolver<'_> {
    fn resolve(&self, target: &str) -> Option<String> {
        self.source
            .as_deref()
            .and_then(|source| NotePath::parse(source).ok())
            .and_then(|source| self.index.resolve_link_from(target, &source))
            .map(|resolved| resolved.path().to_owned())
            .or_else(|| {
                self.cache
                    .is_file(self.root, target)
                    .then(|| target.to_owned())
            })
    }

    fn read(&self, path: &str) -> Option<String> {
        crate::vault_files::read_text(
            self.root,
            std::path::Path::new(path),
            crate::vault_files::MAX_EMBED_BYTES,
        )
    }

    fn absolute(&self, path: &str) -> Option<PathBuf> {
        self.cache.absolute(self.root, path)
    }

    fn note(&self, path: &str, options: ReadingOptions) -> Option<Arc<ParsedMarkdown>> {
        let note = NoteId::new(path).ok();
        let draft = note
            .as_ref()
            .filter(|note| self.session.is_dirty(note))
            .and_then(|note| {
                let content = self.session.note_content(note)?;
                Some((self.session.note_revision(note), content))
            });
        self.cache.note(self.root, path, options, draft)
    }

    fn note_lines(&self, path: &str) -> Option<usize> {
        self.cache.note_lines(self.root, path)
    }

    fn canvas(&self, path: &str) -> CanvasEmbed {
        self.cache.canvas(self.root, path)
    }

    fn render_pdf_embed(&self, target: &str, theme: &Theme) -> Option<AnyElement> {
        let name = target.split('#').next().unwrap_or(target).trim();
        let resolved = self.resolve(name)?;
        Some(crate::rich::pdf_view::embed_element(
            self.root.join(resolved),
            target,
            *theme,
        ))
    }

    fn render_base_embed(&self, target: &str, _theme: &Theme) -> Option<AnyElement> {
        let path = self.resolve(target)?;
        Some(self.bases.get(&path)?.clone().into_any_element())
    }

    fn render_audio_embed(&self, target: &str, _theme: &Theme) -> Option<AnyElement> {
        let path = self.resolve(target)?;
        if !crate::audio_view::is_audio(std::path::Path::new(&path)) {
            return None;
        }
        Some(self.audio.get(&path)?.clone().into_any_element())
    }
}
