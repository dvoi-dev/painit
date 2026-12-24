//! Resolves embeds in the reading view against the open vault.

use super::*;

/// Resolves reading-view embeds against the open vault.
pub(super) struct PreviewEmbedResolver<'a> {
    pub(super) index: &'a painit_core::VaultIndex,
    pub(super) root: &'a std::path::Path,
    pub(super) source: Option<&'a str>,
    /// Interactive bases views for `.base` embeds, keyed by resolved path.
    pub(super) bases: HashMap<String, Entity<crate::bases_view::BasesView>>,
    /// Audio players for audio embeds, keyed by resolved path.
    pub(super) audio: HashMap<String, Entity<crate::audio_view::AudioPlayerView>>,
}

impl EmbedResolver for PreviewEmbedResolver<'_> {
    fn resolve(&self, target: &str) -> Option<String> {
        self.source
            .and_then(|source| NotePath::parse(source).ok())
            .and_then(|source| self.index.resolve_link_from(target, &source))
            .map(|resolved| resolved.path().to_owned())
            .or_else(|| {
                crate::vault_files::resolve(self.root, std::path::Path::new(target))
                    .filter(|path| path.is_file())
                    .map(|_| target.to_owned())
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
        crate::vault_files::resolve(self.root, std::path::Path::new(path))
    }

    fn render_pdf_embed(&self, target: &str, theme: &Theme) -> Option<AnyElement> {
        Some(crate::rich::pdf_view::embed_in_vault(
            self.root.to_path_buf(),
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
