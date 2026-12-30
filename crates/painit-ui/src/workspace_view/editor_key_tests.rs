//! Keys and input methods reaching the note editor through the real key map.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::{Entity, EntityInputHandler as _, TestAppContext, VisualTestContext};
use painit_core::NotePath;
use painit_core::text::Mode;

use super::{EditorSyncMode, Overlay, WorkspaceView};
use crate::backend::{
    PluginCatalog, PluginSnippet, PluginSummary, PluginTier, UiBackend, VaultSettings,
};
use crate::session::test_support::{MemoryBackend, session_with};
use crate::text_area::{PASTE_DROPPED_STATUS, TextArea, TextAreaEvent, Toggle};

const NOTE: &str = "alpha.md";
const TABLE: &str = "| A | B |\n|---|---|\n| x | y |\n\ntail";

struct Opened<'a> {
    view: Entity<WorkspaceView>,
    editor: Entity<TextArea>,
    backend: Arc<MemoryBackend>,
    visual: &'a mut VisualTestContext,
}

fn open<'a>(cx: &'a mut TestAppContext, content: &str) -> Opened<'a> {
    let (memory, mut session) = session_with(&[(NOTE, content)], VaultSettings::default());
    memory.disable_watcher();
    cx.update(|cx| crate::bind_vault_hotkeys(cx, Some(session.commands())));
    let note = painit_core::NoteId::new(NOTE).expect("note id");
    let _tab = session.open_note(note).expect("open note");
    let shared: Arc<dyn UiBackend> = memory.clone();
    let (view, visual) = cx.add_window_view(|_window, cx| {
        let mut view = WorkspaceView::new(cx, shared);
        view.session = session;
        view.overlay = Overlay::None;
        view.pending_focus = None;
        view.sync_editor(EditorSyncMode::ForceReloadActive, cx);
        view
    });
    visual.run_until_parked();
    let editor = view.read_with(visual, |view, _| view.editor.clone());
    visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.set_live_preview(Toggle::On, cx);
            editor.set_selection(0, 0, cx);
            editor.focus(window, cx);
        });
    });
    visual.run_until_parked();
    Opened {
        view,
        editor,
        backend: memory,
        visual,
    }
}

impl Opened<'_> {
    fn keys(&mut self, keys: &str) {
        self.visual.simulate_keystrokes(keys);
        self.visual.run_until_parked();
    }

    fn typed(&mut self, text: &str) {
        self.visual.simulate_input(text);
        self.visual.run_until_parked();
    }

    fn update(&mut self, change: impl FnOnce(&mut TextArea, &mut gpui::Context<TextArea>)) {
        let editor = self.editor.clone();
        self.visual.update(|_window, cx| editor.update(cx, change));
        self.visual.run_until_parked();
    }

    fn content(&self) -> String {
        self.editor
            .read_with(&*self.visual, |editor, _| editor.content().to_owned())
    }

    fn position(&self) -> (u32, u32) {
        self.editor.read_with(&*self.visual, |editor, _| {
            let at = editor.cursor_position();
            (at.line, at.column)
        })
    }

    fn mode(&self) -> Option<Mode> {
        self.editor
            .read_with(&*self.visual, |editor, _| editor.vim_mode())
    }

    /// The table cell the caret is in, as row and column.
    fn cell(&self) -> Option<(usize, usize)> {
        self.editor.read_with(&*self.visual, |editor, _| {
            painit_core::text::table::table_at(editor.content(), editor.cursor_offset())
                .map(|at| (at.row, at.col))
        })
    }

    fn vim(&mut self) {
        self.update(|editor, cx| editor.set_vim_enabled(Toggle::On, cx));
    }

    fn saved(&self) -> String {
        let path = NotePath::parse(NOTE).expect("note path");
        self.backend
            .read_note(Path::new("/mock-vault"), &path)
            .expect("read note")
            .as_str()
            .to_owned()
    }

    fn set_snippets(&mut self, snippets: Vec<PluginSnippet>) {
        let id = "com.example.snippets";
        self.backend.set_plugin_snippets(id, snippets);
        let plugin = PluginSummary {
            id: painit_core::PluginId::new(id).expect("plugin id"),
            name: "Snippets".to_owned(),
            version: "1.0.0".to_owned(),
            tier: PluginTier::Declarative,
            kind: Some("snippets".to_owned()),
            description: None,
            capabilities: painit_core::CapabilitySet::default(),
            enabled: true,
            needs_permission: false,
            commands: Vec::new(),
            details: Vec::new(),
            diagnostics: Vec::new(),
        };
        let view = self.view.clone();
        self.visual.update(|_window, cx| {
            view.update(cx, |view, _| {
                view.session.apply_plugin_catalog(PluginCatalog {
                    plugins: vec![plugin],
                    diagnostics: Vec::new(),
                });
            });
        });
        self.visual.run_until_parked();
    }
}

#[gpui::test]
fn vim_shift_letters_run_their_upper_case_commands(cx: &mut TestAppContext) {
    let mut note = open(cx, "one\ntwo\nthree");
    note.vim();
    note.keys("shift-g");
    assert_eq!(note.position().0, 3);
    note.keys("shift-a");
    note.typed("!");
    assert_eq!(note.content(), "one\ntwo\nthree!");
    note.keys("escape shift-o");
    note.typed("new");
    assert_eq!(note.content(), "one\ntwo\nnew\nthree!");
    note.keys("escape");
    note.update(|editor, cx| editor.set_selection(1, 1, cx));
    note.keys("shift-d");
    assert_eq!(note.content(), "o\ntwo\nnew\nthree!");
    note.keys("shift-v");
    assert_eq!(note.mode(), Some(Mode::VisualLine));
}

#[gpui::test]
fn vim_keeps_escape_enter_backspace_and_arrows_from_the_key_map(cx: &mut TestAppContext) {
    let mut note = open(cx, "abc\ndef");
    note.vim();
    note.keys("i");
    note.typed("x");
    note.keys("enter backspace");
    assert_eq!(note.content(), "xabc\ndef", "insert mode still edits");
    note.keys("escape");
    assert_eq!(note.mode(), Some(Mode::Normal));

    note.update(|editor, cx| editor.set_selection(2, 2, cx));
    note.keys("backspace");
    assert_eq!(
        (note.content().as_str(), note.position()),
        ("xabc\ndef", (1, 2))
    );
    note.keys("right down");
    assert_eq!(note.position(), (2, 3));
    note.keys("up home");
    assert_eq!(note.position(), (1, 1));
    note.keys("end");
    assert_eq!(note.position(), (1, 4));
    note.keys("enter");
    assert_eq!(
        (note.content().as_str(), note.position().0),
        ("xabc\ndef", 2)
    );
    note.keys("home delete");
    assert_eq!(note.content(), "xabc\nef", "delete acts as x");
}

#[gpui::test]
fn escape_collapses_extra_cursors_and_still_closes_overlays(cx: &mut TestAppContext) {
    let mut note = open(cx, "abc\ndef");
    note.update(TextArea::add_cursor_below);
    let count = |note: &Opened<'_>| {
        note.editor
            .read_with(&*note.visual, |editor, _| editor.cursor_count())
    };
    assert_eq!(count(&note), 2);
    note.keys("escape");
    assert_eq!(count(&note), 1);

    let view = note.view.clone();
    note.visual.update(|_window, cx| {
        view.update(cx, |view, cx| {
            view.overlay = Overlay::Settings;
            cx.notify();
        });
    });
    note.visual.run_until_parked();
    note.keys("escape");
    view.read_with(&*note.visual, |view, _| {
        assert!(matches!(view.overlay, Overlay::None));
    });
}

#[gpui::test]
fn escape_leaves_insert_mode_in_a_secondary_window(cx: &mut TestAppContext) {
    let note = open(cx, "abc");
    let view = note.view.clone();
    note.visual
        .update(|_window, cx| view.update(cx, WorkspaceView::open_popout));
    note.visual.run_until_parked();
    let main = note.visual.update(|window, _| window.window_handle());
    let popout = note
        .visual
        .cx
        .windows()
        .into_iter()
        .find(|window| window.window_id() != main.window_id())
        .expect("the note opened in a window");
    let popout = popout
        .downcast::<crate::workspace_window::WorkspaceWindowView>()
        .expect("a workspace window");
    let editor = popout
        .update(&mut note.visual.cx, |view, window, cx| {
            let editor = view.editor.clone();
            editor.update(cx, |editor, cx| {
                editor.set_vim_enabled(Toggle::On, cx);
                editor.focus(window, cx);
            });
            editor
        })
        .expect("window");
    let cx = &mut note.visual.cx;
    cx.run_until_parked();
    cx.simulate_keystrokes(popout.into(), "i");
    let mode = |cx: &TestAppContext| editor.read_with(cx, |editor, _| editor.vim_mode());
    assert_eq!(mode(cx), Some(Mode::Insert));
    cx.simulate_keystrokes(popout.into(), "escape");
    assert_eq!(mode(cx), Some(Mode::Normal));
}

#[gpui::test]
fn tab_and_arrows_move_between_table_cells(cx: &mut TestAppContext) {
    let mut note = open(cx, TABLE);
    note.update(|editor, cx| editor.set_selection(2, 2, cx));
    note.keys("tab");
    assert_eq!(note.cell(), Some((0, 1)));
    note.keys("tab");
    assert_eq!(note.cell(), Some((1, 0)));
    note.keys("shift-tab");
    assert_eq!(note.cell(), Some((0, 1)));
    note.keys("down");
    assert_eq!(note.cell(), Some((1, 1)));
    note.keys("up");
    assert_eq!(note.cell(), Some((0, 1)));
    note.keys("left left");
    assert_eq!(note.cell(), Some((0, 0)), "left past a cell edge");
    note.keys("end right");
    assert_eq!(note.cell(), Some((0, 1)));
    assert_eq!(note.content(), TABLE, "navigation edits nothing");
    note.keys("down home shift-end");
    let selected = note.editor.read_with(&*note.visual, |editor, _| {
        editor.content()[editor.selection_range()].to_owned()
    });
    assert_eq!(selected, "y");

    note.keys("tab");
    assert_eq!(note.cell(), Some((2, 0)), "tab in the last cell adds a row");
    let indented = |line: &str| line.starts_with([' ', '\t']);
    assert!(!note.content().lines().any(indented));
}

#[gpui::test]
fn tab_indents_a_table_line_in_source_mode(cx: &mut TestAppContext) {
    let mut note = open(cx, TABLE);
    note.update(|editor, cx| {
        editor.set_live_preview(Toggle::Off, cx);
        editor.set_selection(2, 2, cx);
    });
    note.keys("tab");
    assert_ne!(note.content(), TABLE);
}

const GRID: &str = "| A | B |\n|---|---|\n| x | y |\n| p | q |\n\ntail";

#[gpui::test]
fn shift_arrows_select_table_cells_and_delete_clears_them(cx: &mut TestAppContext) {
    let mut note = open(cx, GRID);
    let x = GRID.find('x').expect("x");
    note.update(|editor, cx| editor.set_selection(x, x, cx));
    note.keys("shift-down shift-right");
    assert!(
        note.editor
            .read_with(&*note.visual, |editor, _| editor.has_table_cell_selection())
    );
    note.keys("ctrl-c");
    let copied = note
        .visual
        .update(|_window, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("x\ty\np\tq"));

    note.keys("delete");
    assert_eq!(
        note.content(),
        "| A   | B   |\n| --- | --- |\n|     |     |\n|     |     |\n\ntail"
    );
    assert_eq!(note.saved(), GRID, "the delete is not saved yet");

    note.keys("ctrl-z");
    assert_eq!(note.content(), GRID);
}

#[gpui::test]
fn table_selection_commands_delete_rows_and_columns(cx: &mut TestAppContext) {
    use painit_core::text::TableCommand;

    let mut note = open(cx, GRID);
    let x = GRID.find('x').expect("x");
    note.update(|editor, cx| editor.set_selection(x, x, cx));
    note.keys("shift-down");
    note.update(|editor, cx| {
        assert!(editor.table_command_applies(TableCommand::RowDelete));
        assert!(editor.table_command(TableCommand::RowDelete, cx));
    });
    assert_eq!(note.content(), "| A   | B   |\n| --- | --- |\n\ntail");

    note.keys("ctrl-z");
    assert_eq!(note.content(), GRID);
    note.update(|editor, cx| editor.set_selection(x, x, cx));
    note.keys("shift-down");
    note.update(|editor, cx| {
        assert!(editor.table_command_applies(TableCommand::ColDelete));
        assert!(editor.table_command(TableCommand::ColDelete, cx));
    });
    assert_eq!(note.content(), "| B   |\n| --- |\n| y   |\n| q   |\n\ntail");
}

#[gpui::test]
fn ctrl_a_selects_the_table_then_the_document(cx: &mut TestAppContext) {
    let mut note = open(cx, GRID);
    let x = GRID.find('x').expect("x");
    note.update(|editor, cx| editor.set_selection(x, x, cx));
    note.keys("ctrl-a");
    assert!(
        note.editor
            .read_with(&*note.visual, |editor, _| editor.has_table_cell_selection())
    );
    note.keys("ctrl-a");
    let (selected, has_table_selection) = note.editor.read_with(&*note.visual, |editor, _| {
        (editor.selection_range(), editor.has_table_cell_selection())
    });
    assert_eq!(selected, 0..GRID.len());
    assert!(!has_table_selection);
}

#[gpui::test]
fn right_click_on_selected_table_cells_offers_table_actions(cx: &mut TestAppContext) {
    let mut note = open(cx, GRID);
    let x = GRID.find('x').expect("x");
    note.update(|editor, cx| editor.set_selection(x, x, cx));
    note.keys("shift-down");
    let view = note.view.clone();
    note.visual.update(|_window, cx| {
        view.update(cx, |view, cx| {
            view.on_editor_event(
                &crate::text_area::TextAreaEvent::ContextMenuRequested {
                    position: gpui::point(gpui::px(100.0), gpui::px(100.0)),
                    link_target: None,
                    misspelling: None,
                },
                cx,
            );
        });
    });
    note.visual.run_until_parked();
    for id in [
        "editor-menu-clear-cells",
        "editor-menu-delete-rows",
        "editor-menu-delete-columns",
    ] {
        assert!(
            note.visual.debug_bounds(id).is_some(),
            "the context menu shows {id}"
        );
    }
    let rows = note
        .visual
        .debug_bounds("editor-menu-delete-rows")
        .expect("the delete rows item");
    note.visual
        .simulate_click(rows.center(), gpui::Modifiers::default());
    note.visual.run_until_parked();
    assert_eq!(note.content(), "| A   | B   |\n| --- | --- |\n\ntail");
}

#[gpui::test]
fn pipes_are_escaped_only_inside_live_preview_cells(cx: &mut TestAppContext) {
    let mut note = open(cx, "");
    note.typed("| a | b |");
    note.keys("enter");
    note.typed("|---|---|");
    assert_eq!(note.content(), "| a | b |\n|---|---|");

    note.update(|editor, cx| {
        editor.set_content("| a | b |\n|---|---|", cx);
        editor.set_live_preview(Toggle::Off, cx);
        editor.set_selection(9, 9, cx);
    });
    note.typed(" c |");
    assert_eq!(note.content(), "| a | b | c |\n|---|---|");

    let fenced = "```\n| a |\n|---|\n\n```";
    note.update(|editor, cx| {
        editor.set_live_preview(Toggle::On, cx);
        editor.set_content(fenced, cx);
        editor.set_selection(9, 9, cx);
    });
    note.visual.update(|_window, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("\n| b |\n| c |".to_owned()));
    });
    note.keys("ctrl-v");
    assert_eq!(note.content(), "```\n| a |\n| b |\n| c |\n|---|\n\n```");
}

#[gpui::test]
fn autosave_leaves_an_open_composition_alone(cx: &mut TestAppContext) {
    let mut note = open(cx, "");
    note.typed("ab");
    let compose = |note: &mut Opened<'_>, text: &str| {
        let editor = note.editor.clone();
        note.visual.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_and_mark_text_in_range(None, text, None, window, cx);
            });
        });
        note.visual.run_until_parked();
    };
    compose(&mut note, "にほ");
    note.visual.executor().advance_clock(Duration::from_secs(3));
    note.visual.run_until_parked();
    assert_eq!(note.saved(), "", "the timer waits for the composition");
    compose(&mut note, "にほん");
    assert_eq!(note.content(), "abにほん");

    let editor = note.editor.clone();
    note.visual.update(|window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_text_in_range(None, "日本", window, cx);
        });
    });
    note.visual.run_until_parked();
    note.visual.executor().advance_clock(Duration::from_secs(3));
    note.visual.run_until_parked();
    assert_eq!(note.content(), "ab日本");
    assert_eq!(note.saved(), "ab日本");
}

#[gpui::test]
fn a_dropped_paste_is_reported_in_the_status_line(cx: &mut TestAppContext) {
    let mut note = open(cx, "start");
    note.update(|_editor, cx| cx.emit(TextAreaEvent::PasteDropped));
    note.view.read_with(&*note.visual, |view, _| {
        assert_eq!(view.status, PASTE_DROPPED_STATUS);
    });
}

#[gpui::test]
fn tab_expands_a_snippet_trigger(cx: &mut TestAppContext) {
    let mut note = open(cx, "");
    note.set_snippets(vec![
        PluginSnippet {
            trigger: ";todo".to_owned(),
            body: "- [ ] ".to_owned(),
            description: Some("Open task".to_owned()),
        },
        PluginSnippet {
            trigger: ";title".to_owned(),
            body: "## {{title}}".to_owned(),
            description: None,
        },
        PluginSnippet {
            trigger: "todo".to_owned(),
            body: "PLAIN".to_owned(),
            description: None,
        },
    ]);
    note.view.read_with(&*note.visual, |view, _| {
        assert_eq!(view.session.snippets().len(), 3, "snippet pack is loaded");
    });
    note.typed(";todo");
    note.keys("tab");
    assert_eq!(note.content(), "- [ ] ");

    note.update(|editor, cx| {
        editor.set_content("", cx);
        editor.set_selection(0, 0, cx);
    });
    note.typed(";title");
    note.keys("tab");
    assert_eq!(note.content(), "## alpha");

    note.update(|editor, cx| {
        editor.set_content("mytodo", cx);
        editor.set_selection(6, 6, cx);
    });
    note.keys("tab");
    assert_eq!(
        note.content(),
        "mytodo    ",
        "a word trigger does not fire inside another word; Tab inserts the indent instead"
    );
}

#[gpui::test]
fn slash_menu_inserts_a_snippet(cx: &mut TestAppContext) {
    let mut note = open(cx, "");
    note.set_snippets(vec![PluginSnippet {
        trigger: ";todo".to_owned(),
        body: "- [ ] ".to_owned(),
        description: Some("Open task".to_owned()),
    }]);
    note.typed("/todo");
    note.keys("tab");
    assert_eq!(note.content(), "- [ ] ");

    note.update(|editor, cx| {
        editor.set_content("", cx);
        editor.set_selection(0, 0, cx);
    });
    note.typed("/open");
    note.keys("enter");
    assert_eq!(
        note.content(),
        "- [ ] ",
        "the slash menu matches a snippet description too"
    );
}
