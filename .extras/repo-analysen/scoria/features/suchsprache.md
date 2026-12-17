# Scoria – Suchsprache mit AST und "Explain"

[← Scoria](../README.md) · Vergleich: [../../vergleich/suche.md](../../vergleich/suche.md)

**Dateien**: crates/scoria-search/src/query.rs (`enum Query` Z. 89, `pub fn parse` Z. 214), matcher.rs, fuzzy.rs, snippet.rs, collate.rs, exclude.rs. Abhängigkeiten nur regex und serde_yaml.

## Ablauf

Suchfeld → `parse(input) -> Query` → `Search` kompiliert den Baum einschließlich Regex → Abgleich gegen eine `SearchFile` → Treffer als Byte-Bereiche fürs Highlighting → `match_lines` bildet Kontextzeilen. Dieselbe Implementierung dient der Suchansicht, den Graph-Filtern, gespeicherten Suchen und `query`-Codeblöcken (Modulkommentar in lib.rs).

**Akzeptanztest**: `Query::explain` liefert die Labels, die Obsidian unter "Explain search terms" zeigt.

~~~rust
// query.rs Z. 89 ff. (gekürzt)
pub enum Query {
    All(Vec<Query>), Any(Vec<Query>), Not(Box<Query>),
    Text(String), Exact(String), Regex { pattern: String, flags: String },
    CaseSensitive(Box<Query>), CaseInsensitive(Box<Query>),
    Field(Field, Box<Query>),
    HasProperty(String), PropertyEmpty(String), PropertyBool(String, bool), /* [name:>5] … */
}
~~~

Dazu: `fuzzy_match` und `simple_search` für den Quick Switcher, `natural_cmp` für numerische, sprachbewusste Sortierung, `ExcludeFilters` für "Excluded files".

## Übernahme in einen anderen Stack

- **Direkt übernehmbar**: Suchsyntax als eigener Parser → AST → mehrere Backends (In-Memory-Matcher, SQL, Suchmaschine). "Explain" als Klartext-Erklärung der Anfrage für die UI und als Testorakel. Treffer als Bereiche fürs Highlighting.
- **Anpassen**: Die AST-Knoten auf das Zielbackend übersetzen. Regex und Groß-/Kleinschreibung verhalten sich je nach Datenbank anders.
- **Stolperfalle**: Natürliche Sortierung (`Datei 2` vor `Datei 10`) und Umlaute sauber definieren.
