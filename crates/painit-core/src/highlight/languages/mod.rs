// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The ported Prism grammars, and the names a fence's info string may use.
//!
//! Scoria's crate ports Prism's whole language set. This port now keeps every
//! grammar Scoria ships; [`LANGUAGES`] is the list. Grammars are pure data,
//! keyed in Prism's declaration order, and a name with no grammar renders
//! plain, which is what Obsidian does too.

pub mod apacheconf;
pub mod arduino;
pub mod bash;
pub mod batch;
pub mod c;
pub mod clike;
pub mod clojure;
pub mod cmake;
pub mod coffeescript;
pub mod cpp;
pub mod crystal;
pub mod csharp;
pub mod csv;
pub mod d;
pub mod dart;
pub mod data;
pub mod docker;
pub mod elixir;
pub mod elm;
pub mod erlang;
pub mod fortran;
pub mod fsharp;
pub mod git;
pub mod glsl;
pub mod graphql;
pub mod groovy;
pub mod haskell;
pub mod hcl;
pub mod java;
pub mod javascript;
pub mod json5;
pub mod jsx;
pub mod julia;
pub mod kotlin;
pub mod latex;
pub mod less;
pub mod lisp;
pub mod lua;
pub mod makefile;
pub mod markdown;
pub mod markup;
pub mod matlab;
pub mod nasm;
pub mod nginx;
pub mod nim;
pub mod nix;
pub mod objectivec;
pub mod ocaml;
pub mod pascal;
pub mod perl;
pub mod php;
pub mod powershell;
pub mod prolog;
pub mod properties;
pub mod protobuf;
pub mod r;
pub mod racket;
pub mod regex;
pub mod ruby;
pub mod sass;
pub mod scala;
pub mod scheme;
pub mod scripting;
pub mod scss;
pub mod shell_session;
pub mod solidity;
pub mod sql;
pub mod swift;
pub mod systemd;
pub mod tcl;
pub mod tsx;
pub mod typescript;
pub mod vbnet;
pub mod verilog;
pub mod vhdl;
pub mod vim;
pub mod wasm;
pub mod web;
pub mod xml;
pub mod zig;

use crate::highlight::grammar::Grammar;

/// Every language this port highlights, by the name Prism registers it under,
/// with the aliases Prism gives it.
///
/// A fence whose language is not here renders plain, which is what Obsidian
/// does for a name Prism has no grammar for.
pub static LANGUAGES: &[(&str, &[&str], &Grammar)] = &[
    ("apacheconf", &[], &apacheconf::APACHECONF),
    ("arduino", &["ino"], &arduino::ARDUINO),
    ("bash", &["sh", "shell"], &bash::BASH),
    ("batch", &[], &batch::BATCH),
    ("c", &["cilk-c", "cilkc"], &c::C),
    ("clike", &[], &clike::CLIKE),
    ("clojure", &[], &clojure::CLOJURE),
    ("cmake", &[], &cmake::CMAKE),
    ("coffeescript", &["coffee"], &coffeescript::COFFEESCRIPT),
    ("cpp", &["cilk", "cilk-cpp", "cilkcpp"], &cpp::CPP),
    ("crystal", &[], &crystal::CRYSTAL),
    ("csharp", &["cs", "dotnet"], &csharp::CSHARP),
    ("css", &[], &web::CSS),
    ("csv", &[], &csv::CSV),
    ("d", &[], &d::D),
    ("dart", &[], &dart::DART),
    ("diff", &[], &data::DIFF),
    ("docker", &["dockerfile"], &docker::DOCKER),
    ("elixir", &[], &elixir::ELIXIR),
    ("elm", &[], &elm::ELM),
    ("erlang", &[], &erlang::ERLANG),
    ("fortran", &[], &fortran::FORTRAN),
    ("fsharp", &[], &fsharp::FSHARP),
    ("git", &[], &git::GIT),
    ("glsl", &[], &glsl::GLSL),
    ("go", &[], &clike::GO),
    ("graphql", &[], &graphql::GRAPHQL),
    ("groovy", &[], &groovy::GROOVY),
    ("haskell", &["hs"], &haskell::HASKELL),
    ("hcl", &[], &hcl::HCL),
    ("ini", &[], &data::INI),
    ("java", &[], &java::JAVA),
    ("javascript", &["js"], &javascript::JAVASCRIPT),
    ("json", &["webmanifest"], &data::JSON),
    ("json5", &[], &json5::JSON5),
    ("jsx", &[], &jsx::JSX),
    ("julia", &[], &julia::JULIA),
    ("kotlin", &["kt", "kts"], &kotlin::KOTLIN),
    ("latex", &["context", "tex"], &latex::LATEX),
    ("less", &[], &less::LESS),
    ("lisp", &["elisp", "emacs", "emacs-lisp"], &lisp::LISP),
    ("lua", &[], &lua::LUA),
    ("makefile", &[], &makefile::MAKEFILE),
    ("markdown", &["md"], &markdown::MARKDOWN),
    ("markup", &["html", "mathml", "svg"], &markup::MARKUP),
    ("matlab", &[], &matlab::MATLAB),
    ("nasm", &[], &nasm::NASM),
    ("nginx", &[], &nginx::NGINX),
    ("nim", &[], &nim::NIM),
    ("nix", &[], &nix::NIX),
    ("objectivec", &["objc"], &objectivec::OBJECTIVEC),
    ("ocaml", &[], &ocaml::OCAML),
    ("pascal", &["objectpascal"], &pascal::PASCAL),
    ("perl", &[], &perl::PERL),
    ("php", &[], &php::PHP),
    ("powershell", &[], &powershell::POWERSHELL),
    ("prolog", &[], &prolog::PROLOG),
    ("properties", &[], &properties::PROPERTIES),
    ("protobuf", &[], &protobuf::PROTOBUF),
    ("python", &["py"], &scripting::PYTHON),
    ("r", &[], &r::R),
    ("racket", &["rkt"], &racket::RACKET),
    ("regex", &[], &regex::REGEX),
    ("ruby", &["rb"], &ruby::RUBY),
    ("rust", &[], &scripting::RUST),
    ("sass", &[], &sass::SASS),
    ("scala", &[], &scala::SCALA),
    ("scheme", &[], &scheme::SCHEME),
    ("scss", &[], &scss::SCSS),
    (
        "shell-session",
        &["sh-session", "shellsession"],
        &shell_session::SHELL_SESSION,
    ),
    ("solidity", &["sol"], &solidity::SOLIDITY),
    ("sql", &[], &sql::SQL),
    ("swift", &[], &swift::SWIFT),
    ("systemd", &[], &systemd::SYSTEMD),
    ("tcl", &[], &tcl::TCL),
    ("toml", &[], &data::TOML),
    ("tsx", &[], &tsx::TSX),
    ("typescript", &["ts"], &typescript::TYPESCRIPT),
    ("vbnet", &[], &vbnet::VBNET),
    ("verilog", &[], &verilog::VERILOG),
    ("vhdl", &[], &vhdl::VHDL),
    ("vim", &[], &vim::VIM),
    ("wasm", &[], &wasm::WASM),
    ("xml", &["atom", "rss", "ssml"], &xml::XML),
    ("yaml", &["yml"], &data::YAML),
    ("zig", &[], &zig::ZIG),
];

/// Returns the grammar for a language name, or `None` when nothing is ported
/// for it. The name is matched as Obsidian resolves it: lowercased, and the
/// aliases count.
#[must_use]
pub fn grammar(name: &str) -> Option<&'static Grammar> {
    resolve(name).map(|(_, grammar)| grammar)
}

/// Returns the language a name resolves to: its id as Prism registers it, and
/// its grammar.
#[must_use]
pub fn resolve(name: &str) -> Option<(&'static str, &'static Grammar)> {
    let name = name.to_ascii_lowercase();
    LANGUAGES
        .iter()
        .find(|(id, aliases, _)| *id == name || aliases.contains(&name.as_str()))
        .map(|(id, _, grammar)| (*id, *grammar))
}

#[cfg(test)]
mod tests {
    use super::{LANGUAGES, grammar, resolve};
    use crate::highlight::compiled::compile;

    /// Every ported pattern compiles.
    ///
    /// A pattern that does not is silently inert at runtime, so without this
    /// test a mistranslated regex would show up only as a language that quietly
    /// stops highlighting one kind of token.
    #[test]
    fn every_pattern_compiles() {
        let mut bad = Vec::new();
        let mut seen = 0;
        let mut stack: Vec<&'static crate::highlight::grammar::Grammar> =
            LANGUAGES.iter().map(|(_, _, grammar)| *grammar).collect();
        let mut done: Vec<usize> = Vec::new();
        while let Some(grammar) = stack.pop() {
            let key = std::ptr::from_ref(grammar).addr();
            if done.contains(&key) {
                continue;
            }
            done.push(key);
            let sources: Vec<_> = grammar.entries().collect();
            for (kind_ix, (kind, patterns)) in compile(grammar).entries.iter().enumerate() {
                for (ix, pattern) in patterns.iter().enumerate() {
                    seen += 1;
                    if pattern.re.is_none() {
                        let source = sources
                            .get(kind_ix)
                            .and_then(|(_, patterns)| patterns.get(ix))
                            .map_or_else(String::new, crate::highlight::grammar::Pattern::source);
                        bad.push(format!("{kind}[{ix}] {source}"));
                    }
                    if let Some(inside) = pattern.inside {
                        stack.push(inside);
                    }
                }
            }
        }
        assert!(seen > 0, "no patterns were reached");
        assert!(
            bad.is_empty(),
            "{} of {seen} patterns did not compile: {bad:#?}",
            bad.len()
        );
    }

    /// Every name and alias resolves, and nothing is registered twice.
    #[test]
    fn the_language_table_is_unambiguous() {
        let mut names = Vec::new();
        for (id, aliases, _) in LANGUAGES {
            names.push(*id);
            names.extend(aliases.iter().copied());
        }
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "a name is registered twice");
        for name in names {
            assert!(grammar(name).is_some(), "{name} does not resolve");
            assert_eq!(name, name.to_ascii_lowercase(), "{name} is not lowercase");
        }
    }

    #[test]
    fn aliases_resolve_to_the_canonical_id() {
        assert_eq!(resolve("html").map(|(id, _)| id), Some("markup"));
        assert_eq!(resolve("JS").map(|(id, _)| id), Some("javascript"));
        assert_eq!(resolve("ts").map(|(id, _)| id), Some("typescript"));
        assert_eq!(resolve("yml").map(|(id, _)| id), Some("yaml"));
        assert_eq!(resolve("ino").map(|(id, _)| id), Some("arduino"));
        assert_eq!(resolve("rb").map(|(id, _)| id), Some("ruby"));
        assert!(resolve("brainfuck").is_none());
    }
}
