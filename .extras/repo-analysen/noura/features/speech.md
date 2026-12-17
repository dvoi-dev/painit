# noura – Speech (Diktat, Meeting-Transkription)

[← noura](../README.md)

**Dateien**: crates/speech (Cargo.toml: Feature `transcribe` = `transcribe-cpp`, Feature `download`), crates/plugins/dictation, crates/plugins/transcription. Provenienz: docs/provenance/handy.md, anarlog.md, handy-models.md.

**Aufbau**: Die Kernel-Engine (ADR 0006) nimmt Mikrofon- und System-Audio auf, führt Speech-to-Text lokal hinter einem Trait aus, lädt Modelle und fügt Text in andere Apps ein. Sie fasst keine Workspace-Datei an. Die Plugins entscheiden, was mit dem Text passiert (plugin-runtime.md "Kernel or plugin", Lane 3). Transkripte werden zu durchsuchbaren Markdown-Notizen. Eine Zusammenfassung entsteht über `complete` im `ai`-Interface (ai-runtime.md "Completions").

**Nicht im Detail analysiert**: Modellkatalog, Audio-Pipeline.

## Übernahme in einen anderen Stack

Übertragbar ist das Muster "native Engine im Kern, Produktlogik im Plugin". Audioaufnahme und lokales STT sind stark plattformabhängig, in Web-Apps meist Browser-Aufnahme plus serverseitiges STT.
