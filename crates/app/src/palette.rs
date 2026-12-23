//! The items of the command palette.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, command::CommandItem, h_flex, kbd::Kbd};
use gpui_kit::{Action, ParentElement as _, SharedString, Styled as _, div};
use rowbook_core::{DbObject, ObjectKind, SavedQuery};

use crate::actions::*;

/// The palette draws each item, and nobody reads a longer list.
const MAX_ITEMS: usize = 100;
/// The tables and the queries that the palette shows before the user types.
const FIRST_ITEMS: usize = 5;

/// The item that is open. Some commands are only for a table or only for a query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Nothing,
    Table,
    Query,
}

#[derive(Clone)]
pub enum Choice {
    Table(DbObject),
    Query(SavedQuery),
    Database { name: String, is_open: bool },
    Reload,
    Command(&'static str, IconName, fn() -> Box<dyn Action>),
}

impl Choice {
    fn label(&self) -> &str {
        match self {
            Self::Table(object) => &object.table.name,
            Self::Query(query) => query.title(),
            Self::Database { name, .. } => name,
            Self::Reload => "Reload tables",
            Self::Command(label, ..) => label,
        }
    }

    pub fn item(&self) -> CommandItem {
        let icon = match self {
            Self::Table(object) => object_icon(object),
            Self::Query(_) => IconName::SquareTerminal,
            // A mark shows the database that is open.
            Self::Database { is_open: true, .. } => IconName::Check,
            Self::Database { .. } => IconName::Database,
            Self::Reload => IconName::RotateCw,
            Self::Command(_, icon, _) => *icon,
        };
        let label = SharedString::from(self.label().to_string());
        let item = CommandItem::new().label(label.clone()).icon(icon);
        let Self::Command(_, _, action) = *self else {
            return item;
        };
        item.child(move |window, _| {
            // The palette has the focus, so look for the keys in the places where they work.
            let mut places = ["Workspace", "TableTab", "Grid", "QueryTab"].into_iter();
            let action = action();
            let keys = places
                .find_map(|place| Kbd::binding_for_action(action.as_ref(), Some(place), window));
            h_flex()
                .w_full()
                .gap_2()
                .child(Icon::new(icon).size_4())
                .child(div().flex_1().child(label.clone()))
                .children(keys)
        })
    }
}

/// The commands for the data. The commands for the window are only in the menus.
fn commands(place: Place, has_databases: bool) -> Vec<Choice> {
    use Choice::Command;
    let mut commands = vec![Command("New query", IconName::SquarePen, || {
        Box::new(NewQuery)
    })];
    match place {
        Place::Nothing => {}
        Place::Table => commands.extend([
            Command("Filter rows", IconName::ListFilter, || Box::new(Find)),
            Command("Sort by this column", IconName::ArrowUpDown, || {
                Box::new(SortColumn)
            }),
            Command("Refresh rows", IconName::RotateCw, || Box::new(Refresh)),
            Command("Show the structure", IconName::TableProperties, || {
                Box::new(ShowStructure)
            }),
            Command("Add a row", IconName::Plus, || Box::new(AddRow)),
            Command("Delete the row", IconName::Trash, || Box::new(DeleteRow)),
            Command("Save changes", IconName::Check, || Box::new(Save)),
            Command("Show the full value", IconName::PanelRight, || {
                Box::new(ShowValue)
            }),
            Command("Set to NULL", IconName::Pencil, || Box::new(SetNull)),
            Command("Set to default", IconName::Pencil, || Box::new(SetDefault)),
            Command("Go to referenced row", IconName::ArrowRight, || {
                Box::new(FollowKey)
            }),
            Command("Copy as CSV", IconName::Copy, || Box::new(CopyCsv)),
            Command("Copy as JSON", IconName::Copy, || Box::new(CopyJson)),
            Command("Copy as INSERT", IconName::Copy, || Box::new(CopyInserts)),
            Command("Export as CSV…", IconName::Download, || {
                Box::new(ExportCsv)
            }),
            Command("Export as JSON…", IconName::Download, || {
                Box::new(ExportJson)
            }),
            Command("Export as SQL…", IconName::Download, || {
                Box::new(ExportSql)
            }),
        ]),
        Place::Query => commands.extend([
            Command("Run statement", IconName::Play, || Box::new(RunQuery)),
            Command("Run all statements", IconName::Play, || Box::new(RunAll)),
            Command("Copy as CSV", IconName::Copy, || Box::new(CopyCsv)),
            Command("Copy as JSON", IconName::Copy, || Box::new(CopyJson)),
            Command("Export as CSV…", IconName::Download, || {
                Box::new(ExportCsv)
            }),
            Command("Export as JSON…", IconName::Download, || {
                Box::new(ExportJson)
            }),
            Command("Rename query", IconName::Pencil, || Box::new(RenameQuery)),
            Command("Delete query", IconName::Trash, || Box::new(DeleteQuery)),
        ]),
    }
    if has_databases {
        commands.push(Command("Switch database", IconName::Database, || {
            Box::new(SwitchDatabase)
        }));
    }
    commands.extend([
        Choice::Reload,
        Command("Switch connection", IconName::Database, || {
            Box::new(SwitchConnection)
        }),
        Command(crate::connect::TITLE, IconName::Sparkles, || {
            Box::new(ConnectAgents)
        }),
        Command("Switch light and dark", IconName::Moon, || {
            Box::new(ToggleTheme)
        }),
    ]);
    commands
}

pub fn object_icon(object: &DbObject) -> IconName {
    match object.kind {
        ObjectKind::Table => IconName::Table2,
        ObjectKind::View => IconName::Eye,
    }
}

/// The choices that contain the text of the user. The best match comes first, so Enter usually does
/// what the user wants.
fn find(choices: Vec<Choice>, query: &str) -> Vec<Choice> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<_> = choices
        .into_iter()
        .filter_map(|choice| {
            let label = choice.label().to_lowercase();
            let start = label.find(&query)?;
            Some(((start != 0, start != 0 || label != query), choice))
        })
        .collect();
    // The sort keeps the order of equal items.
    found.sort_by_key(|(rank, _)| *rank);
    found
        .into_iter()
        .map(|(_, choice)| choice)
        .take(MAX_ITEMS)
        .collect()
}

pub type Groups = Vec<(&'static str, Vec<Choice>)>;

pub fn databases(names: &[String], open: &str, query: &str) -> Groups {
    let choice = |name: &String| Choice::Database {
        name: name.clone(),
        is_open: name == open,
    };
    let found = find(names.iter().map(choice).collect(), query);
    if found.is_empty() {
        return Vec::new();
    }
    vec![("Databases", found)]
}

/// The groups of the palette.
pub fn palette(
    objects: &[DbObject],
    saved: &[SavedQuery],
    place: Place,
    has_databases: bool,
    query: &str,
) -> Groups {
    let tables = objects.iter().cloned().map(Choice::Table).collect();
    let saved = saved.iter().filter(|query| !query.is_empty());
    let saved = saved.cloned().map(Choice::Query).collect();
    let mut groups = vec![
        ("Tables", find(tables, query)),
        ("Queries", find(saved, query)),
        ("Commands", find(commands(place, has_databases), query)),
    ];
    if query.trim().is_empty() {
        // A long list of tables must not hide the commands. A text finds all of them.
        for (_, choices) in &mut groups[..2] {
            choices.truncate(FIRST_ITEMS);
        }
    }
    groups.retain(|(_, choices)| !choices.is_empty());
    groups
}

#[cfg(test)]
mod tests {
    use rowbook_core::TableRef;

    use super::{DbObject, ObjectKind, Place, databases, palette};

    fn labels(query: &str) -> Vec<String> {
        let objects = ["open_orders", "order_items", "orders", "query_log"].map(|name| DbObject {
            table: TableRef::new(None, name),
            kind: ObjectKind::Table,
        });
        let groups = palette(&objects, &[], Place::Nothing, false, query);
        let choices = groups.iter().flat_map(|(_, choices)| choices);
        choices.map(|choice| choice.label().to_string()).collect()
    }

    #[test]
    fn the_best_match_is_first() {
        assert_eq!(labels("ord"), ["order_items", "orders", "open_orders"]);
        assert_eq!(labels("orders"), ["orders", "open_orders"]);
        assert_eq!(labels("Query"), ["query_log", "New query"]);
        assert_eq!(labels("")[0], "open_orders");
        assert!(labels("").contains(&"New query".into()));
        assert!(labels("nothing").is_empty());
    }

    #[test]
    fn a_text_finds_a_database() {
        let names = ["old_shop", "shop"].map(String::from);
        let find = |query| {
            let groups = databases(&names, "shop", query);
            let choices = groups.iter().flat_map(|(_, choices)| choices);
            let labels = choices.map(|choice| choice.label().to_string());
            labels.collect::<Vec<_>>()
        };
        assert_eq!(find(""), names);
        assert_eq!(find("SHOP"), ["shop", "old_shop"]);
        assert!(find("x").is_empty());
    }
}
