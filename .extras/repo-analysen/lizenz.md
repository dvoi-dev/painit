# Lizenzfazit

[← Index](README.md)

## noura: MIT

- LICENSE: MIT, "Copyright (c) 2026 Noura contributors".
- **Code darf kopiert, verändert und kommerziell genutzt werden.** Pflicht: Copyright-Hinweis und MIT-Lizenztext in allen Kopien bzw. wesentlichen Teilen beilegen. Bei einer engen Übersetzung in eine andere Sprache den Hinweis sicherheitshalber ebenfalls setzen.
- **Ausnahmen im Repo**: Teile aus **openai/codex unter Apache-2.0**: Kompaktierungs-Prompt und Summary-Präfix (unverändert kopiert), Regeln für die AGENTS.md-Erkennung, Formulierung des Skills-Katalogs, Heuristik für Sandbox-Ablehnungen (docs/provenance/codex.md). Wer diese Teile übernimmt, legt den Apache-2.0-Text und die NOTICE ("OpenAI Codex, Copyright 2025 OpenAI") bei und kennzeichnet Änderungen.
- Weitere Fremdteile mit eigenen Lizenzen: gepatchtes yrs (crates/collab-sandbox-guest/vendor/yrs/LICENSE), Fonts und Icons (Public Sans, Phosphor), Speech-Teile aus Handy/anarlog, MPL-2.0-, BSL-1.0- und 0BSD-Crates. Die vollständige Liste steht in THIRD_PARTY_NOTICES.md und docs/provenance/.
- Fazit: **Kopieren erlaubt** mit MIT-Hinweis, bei Codex-Teilen zusätzlich mit den Apache-2.0-Pflichten.

## Scoria: MIT

- LICENSE: MIT, "Copyright (c) 2026 ragtux".
- **Code darf kopiert werden**, mit denselben Pflichten (Copyright und MIT-Text).
- **Assets mit eigenen Lizenzen**: Lucide-Icons ISC (crates/scoria/assets/icons/LICENSE), Inter- und Rubik-Fonts sowie KaTeX-Fonts unter SIL OFL 1.1 (crates/scoria/assets/fonts/, crates/scoria-math/LICENSE-KaTeX-fonts.txt), en_US-Hunspell-Wörterbuch mit eigener Lizenz (crates/scoria-spell/dictionaries/en_US/LICENSE), generierte Prism-Grammatiken mit Hinweis auf die MIT-Lizenz von PrismJS (crates/scoria-highlight).
- **Logo und Marken**: Laut CLAUDE.md "The marks are Anya's". Ob die MIT-Lizenz sie abdeckt, ist **unklar**, daher nicht übernehmen.
- **Obsidian**: Scoria ist ein Clean-Room-Nachbau eines proprietären Produkts und nicht mit Obsidian verbunden (README.md). Den Scoria-Code darf man nach MIT nutzen, Name, Code und Assets von Obsidian selbst dagegen nicht.
- Fazit: **Kopieren erlaubt** mit MIT-Hinweis. Fremd-Assets nur nach ihren jeweiligen Lizenzen verwenden, das Logo gar nicht.

## Allgemein

- In den Quelldateien wurden keine SPDX-Header gefunden (grep über .rs/.ts/.wit/.js). Maßgeblich sind die LICENSE-Dateien.
- Beide Repos sind in Rust geschrieben. In einem anderen Stack entsteht praktisch ein Nachbau. Ideen und Konzepte sind lizenzfrei, bei eng angelehnten Portierungen den MIT-Hinweis trotzdem beilegen.
- Diese Einschätzung ist keine Rechtsberatung.
