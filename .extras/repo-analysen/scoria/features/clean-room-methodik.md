# Scoria – Clean-Room-Methodik: Beobachtung, Spezifikation, Gates

[← Scoria](../README.md)

**Zweck**: Ein proprietäres Produkt kompatibel nachbauen, ohne dessen Code zu kopieren.

**Dateien**: tools/obsidian-probe/ (ca. 130 Skripte, meist `.mjs`, mit `cdp.mjs`: Obsidian wird per Chrome DevTools Protocol beobachtet), docs/scoria/Specification.md, docs/scoria/Interaction probes.md, Writer gate run.md, Parity gate run.md, tools/writer-gate, tools/probe-gen.

## Vorgehen (README.md, CLAUDE.md)

1. Verhalten am laufenden Obsidian beobachten (DOM, berechnete Werte, Dateibytes) und in der Spezifikation festhalten. Selbst Palette, Typo-Skala und Maße wurden "read over CDP from a running copy".
2. Nach Spezifikation implementieren, die Tests sind die Beobachtung.
3. Phasen-Gates mit realer Nutzung: Writer-Gate (eine Woche byte-identischer Round-Trip), Parity-Gate (eine Woche gleiche Gesten in beiden Apps, 63 Unterschiede gefunden und jeweils behoben, gelistet oder akzeptiert).

## Übernahme

- **Direkt übernehmbar**: "Beobachten → spezifizieren → implementieren" mit automatisierten Probes. Zeitlich begrenzte Gates mit echter Nutzung, bei denen jeder Unterschied begründet sein muss.
- **Rechtlich beachten**: Clean Room heißt keine Übernahme von Code, CSS oder Icons des Originals. Bei Markennamen vorsichtig sein. Im Zweifel juristisch klären lassen.
