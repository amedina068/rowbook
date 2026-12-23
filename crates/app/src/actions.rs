use gpui_kit::component::input;
use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem, actions};

actions!(
    rowbook,
    [
        About,
        AddRow,
        CancelEdit,
        ClearFilters,
        ClearHistory,
        CloseWindow,
        ConnectAgents,
        CopyCell,
        CopyCsv,
        CopyInserts,
        CopyJson,
        DeleteQuery,
        DeleteRow,
        EditCell,
        EditNext,
        EditPrevious,
        ExportCsv,
        ExportJson,
        ExportSql,
        Find,
        FocusSearch,
        FollowKey,
        GoBack,
        Hide,
        HideOthers,
        ImportCsv,
        ImportSql,
        Minimize,
        NewQuery,
        OpenPalette,
        Quit,
        RangeDown,
        RangeUp,
        RedoChange,
        Refresh,
        RenameQuery,
        RunAll,
        RunQuery,
        Save,
        SetDefault,
        SetNull,
        ShowAll,
        ShowHistory,
        ShowStructure,
        ShowValue,
        SidebarDown,
        SidebarUp,
        SortColumn,
        SwitchConnection,
        SwitchDatabase,
        ToggleTheme,
        UndoChange,
    ]
);

pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| crate::app::quit(cx));
    cx.on_action(|_: &ToggleTheme, cx| crate::theme::toggle(cx));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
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
        #[cfg(target_os = "macos")]
        bind("cmd-y", ShowHistory, Some("Workspace")),
        // Control-Y is Redo in the editor.
        #[cfg(not(target_os = "macos"))]
        bind("ctrl-shift-y", ShowHistory, Some("Workspace")),
        bind("secondary-w", CloseWindow, None),
        #[cfg(target_os = "macos")]
        bind("cmd-h", Hide, None),
        #[cfg(target_os = "macos")]
        bind("cmd-alt-h", HideOthers, None),
        #[cfg(target_os = "macos")]
        bind("cmd-m", Minimize, None),
        bind("secondary-shift-f", FocusSearch, Some("Workspace")),
        bind("up", SidebarUp, Some("Sidebar > Input")),
        bind("down", SidebarDown, Some("Sidebar > Input")),
        bind("secondary-k", SwitchDatabase, Some("Workspace")),
        bind("secondary-shift-k", SwitchConnection, Some("Workspace")),
        bind("ctrl-tab", GoBack, Some("Workspace")),
        bind("secondary-[", GoBack, Some("Workspace")),
        bind("secondary-s", Save, Some("TableTab")),
        bind("secondary-r", Refresh, Some("TableTab")),
        bind("secondary-f", Find, Some("TableTab")),
        bind("secondary-d", ShowStructure, Some("TableTab")),
        bind("escape", CancelEdit, Some("Structure")),
        bind("secondary-i", AddRow, Some("TableTab")),
        bind("secondary-z", UndoChange, Some("Grid")),
        bind("secondary-shift-z", RedoChange, Some("Grid")),
        bind("secondary-c", CopyCell, Some("Grid")),
        bind("space", ShowValue, Some("Grid")),
        bind("secondary-enter", FollowKey, Some("Grid")),
        bind("shift-up", RangeUp, Some("Grid > DataTable")),
        bind("shift-down", RangeDown, Some("Grid > DataTable")),
        bind("escape", CancelEdit, Some("ValuePanel > Input")),
        bind("escape", ClearFilters, Some("Filters > Input")),
        bind("enter", EditCell, Some("Grid")),
        bind("backspace", DeleteRow, Some("Grid")),
        bind("delete", DeleteRow, Some("Grid")),
        bind("escape", CancelEdit, Some("CellEditor > Input")),
        bind("tab", EditNext, Some("CellEditor > Input")),
        bind("shift-tab", EditPrevious, Some("CellEditor > Input")),
        bind("escape", CancelEdit, Some("QueryName > Input")),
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
            "Rowbook",
            vec![
                MenuItem::action("About Rowbook", About),
                MenuItem::separator(),
                MenuItem::action("Switch Light / Dark", ToggleTheme),
                MenuItem::separator(),
                MenuItem::action("Hide Rowbook", Hide),
                MenuItem::action("Hide Others", HideOthers),
                MenuItem::action("Show All", ShowAll),
                MenuItem::separator(),
                MenuItem::action("Quit Rowbook", Quit),
            ],
        ),
        menu(
            "File",
            vec![
                MenuItem::action("New Query", NewQuery),
                MenuItem::action("Save Changes", Save),
                MenuItem::action("Rename Query", RenameQuery),
                MenuItem::action("Delete Query", DeleteQuery),
                MenuItem::separator(),
                MenuItem::action("Export as CSV…", ExportCsv),
                MenuItem::action("Export as JSON…", ExportJson),
                MenuItem::action("Export as SQL…", ExportSql),
                MenuItem::separator(),
                MenuItem::action("Import CSV into Table…", ImportCsv),
                MenuItem::action("Import SQL File…", ImportSql),
                MenuItem::separator(),
                MenuItem::action("Close Window", CloseWindow),
                MenuItem::action("Switch Database", SwitchDatabase),
                MenuItem::action("Switch Connection", SwitchConnection),
                MenuItem::separator(),
                MenuItem::action("Connect Claude or ChatGPT…", ConnectAgents),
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
            "Row",
            vec![
                MenuItem::action("Add Row", AddRow),
                MenuItem::action("Delete Row", DeleteRow),
                MenuItem::separator(),
                MenuItem::action("Show Value", ShowValue),
                MenuItem::action("Set to NULL", SetNull),
                MenuItem::action("Set to Default", SetDefault),
                MenuItem::separator(),
                MenuItem::action("Copy as CSV", CopyCsv),
                MenuItem::action("Copy as JSON", CopyJson),
                MenuItem::action("Copy as INSERT", CopyInserts),
            ],
        ),
        menu(
            "Go",
            vec![
                MenuItem::action("Open Anything", OpenPalette),
                MenuItem::action("Query History", ShowHistory),
                MenuItem::action("Search Tables", FocusSearch),
                MenuItem::action("Filter", Find),
                MenuItem::action("Sort by Column", SortColumn),
                MenuItem::action("Refresh", Refresh),
                MenuItem::action("Table Structure", ShowStructure),
                MenuItem::separator(),
                MenuItem::action("Go to Referenced Row", FollowKey),
                MenuItem::action("Back", GoBack),
            ],
        ),
        menu("Window", vec![MenuItem::action("Minimize", Minimize)]),
    ]);
}
