use gpui_kit::component::input;
use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem, actions};

actions!(
    tablero,
    [
        AddRow,
        CancelEdit,
        CloseWindow,
        CopyCell,
        DeleteRow,
        EditCell,
        Find,
        GoBack,
        NewQuery,
        OpenPalette,
        Quit,
        RedoChange,
        Refresh,
        RunAll,
        RunQuery,
        Save,
        SwitchConnection,
        ToggleTheme,
        UndoChange,
    ]
);

pub fn init(cx: &mut App) {
    // `secondary` is Command on macOS and Control on other systems. The keys live as long as the
    // app, so the leak is not a problem.
    fn bind<A: Action>(keys: &str, action: A, context: Option<&str>) -> KeyBinding {
        let secondary = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        let keys = keys.replace("secondary", secondary);
        KeyBinding::new(keys.leak(), action, context)
    }
    cx.bind_keys([
        bind("secondary-q", Quit, None),
        bind("secondary-p", OpenPalette, Some("Workspace")),
        bind("secondary-t", NewQuery, Some("Workspace")),
        bind("secondary-e", NewQuery, Some("Workspace")),
        bind("secondary-w", CloseWindow, None),
        bind("secondary-shift-k", SwitchConnection, Some("Workspace")),
        bind("ctrl-tab", GoBack, Some("Workspace")),
        bind("secondary-[", GoBack, Some("Workspace")),
        bind("secondary-s", Save, Some("TableTab")),
        bind("secondary-r", Refresh, Some("TableTab")),
        bind("secondary-f", Find, Some("TableTab")),
        bind("secondary-i", AddRow, Some("TableTab")),
        bind("secondary-z", UndoChange, Some("Grid")),
        bind("secondary-shift-z", RedoChange, Some("Grid")),
        bind("secondary-c", CopyCell, Some("Grid")),
        bind("enter", EditCell, Some("Grid")),
        bind("backspace", DeleteRow, Some("Grid")),
        bind("delete", DeleteRow, Some("Grid")),
        bind("escape", CancelEdit, Some("CellEditor > Input")),
        bind("secondary-enter", RunQuery, Some("QueryTab")),
        bind("secondary-enter", RunQuery, Some("QueryTab > Input")),
        bind("secondary-shift-enter", RunAll, Some("QueryTab")),
        bind("secondary-shift-enter", RunAll, Some("QueryTab > Input")),
    ]);
    let menu = |name: &'static str, items| Menu {
        name: name.into(),
        items,
        disabled: false,
    };
    cx.set_menus(vec![
        menu(
            "Tablero",
            vec![
                MenuItem::action("Switch Light / Dark", ToggleTheme),
                MenuItem::separator(),
                MenuItem::action("Quit Tablero", Quit),
            ],
        ),
        menu(
            "File",
            vec![
                MenuItem::action("New Query", NewQuery),
                MenuItem::action("Save Changes", Save),
                MenuItem::separator(),
                MenuItem::action("Close Window", CloseWindow),
                MenuItem::action("Switch Connection", SwitchConnection),
            ],
        ),
        menu(
            "Edit",
            vec![
                MenuItem::action("Undo", input::Undo),
                MenuItem::action("Redo", input::Redo),
                MenuItem::separator(),
                MenuItem::action("Cut", input::Cut),
                MenuItem::action("Copy", input::Copy),
                MenuItem::action("Paste", input::Paste),
                MenuItem::action("Select All", input::SelectAll),
            ],
        ),
        menu(
            "Go",
            vec![
                MenuItem::action("Open Anything", OpenPalette),
                MenuItem::action("Filter", Find),
                MenuItem::action("Refresh", Refresh),
                MenuItem::separator(),
                MenuItem::action("Back", GoBack),
            ],
        ),
    ]);
}
