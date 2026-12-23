//! The items of the command palette.

use gpui_kit::Action;
use gpui_kit::assets::IconName;
use gpui_kit::component::command::CommandItem;
use tablero_core::{DbObject, ObjectKind, SavedQuery};

use crate::actions::*;

/// The palette draws each item, and nobody reads a longer list.
const MAX_ITEMS: usize = 100;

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
    Reload,
    Command(&'static str, IconName, fn() -> Box<dyn Action>),
}

impl Choice {
    fn label(&self) -> &str {
        match self {
            Self::Table(object) => &object.table.name,
            Self::Query(query) => query.title(),
            Self::Reload => "Reload tables",
            Self::Command(label, ..) => label,
        }
    }

    pub fn item(&self) -> CommandItem {
        let icon = match self {
            Self::Table(object) => object_icon(object),
            Self::Query(_) => IconName::SquareTerminal,
            Self::Reload => IconName::RotateCw,
            Self::Command(_, icon, _) => *icon,
        };
        CommandItem::new()
            .label(self.label().to_string())
            .icon(icon)
    }
}

/// The commands for the data. The commands for the window are only in the menus.
fn commands(place: Place) -> Vec<Choice> {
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
        ]),
        Place::Query => commands.extend([
            Command("Run statement", IconName::Play, || Box::new(RunQuery)),
            Command("Run all statements", IconName::Play, || Box::new(RunAll)),
            Command("Copy as CSV", IconName::Copy, || Box::new(CopyCsv)),
            Command("Copy as JSON", IconName::Copy, || Box::new(CopyJson)),
            Command("Delete query", IconName::Trash, || Box::new(DeleteQuery)),
        ]),
    }
    commands.extend([
        Command("Search tables", IconName::Search, || Box::new(FocusSearch)),
        Choice::Reload,
        Command("Switch connection", IconName::Database, || {
            Box::new(SwitchConnection)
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

/// The groups of the palette. The best match comes first, so Enter usually does what the user
/// wants.
pub fn palette(
    objects: &[DbObject],
    saved: &[SavedQuery],
    place: Place,
    query: &str,
) -> Vec<(&'static str, Vec<Choice>)> {
    let query = query.trim().to_lowercase();
    let find = |choices: Vec<Choice>| {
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
    };
    let tables = objects.iter().cloned().map(Choice::Table).collect();
    let saved = saved.iter().filter(|query| !query.is_empty());
    let saved = saved.cloned().map(Choice::Query).collect();
    let mut groups = vec![
        ("Tables", find(tables)),
        ("Queries", find(saved)),
        ("Commands", find(commands(place))),
    ];
    if query.is_empty() {
        groups.rotate_right(1);
    }
    groups.retain(|(_, choices): &(_, Vec<_>)| !choices.is_empty());
    groups
}

#[cfg(test)]
mod tests {
    use tablero_core::TableRef;

    use super::{DbObject, ObjectKind, Place, palette};

    fn labels(query: &str) -> Vec<String> {
        let objects = ["open_orders", "order_items", "orders", "query_log"].map(|name| DbObject {
            table: TableRef::new(None, name),
            kind: ObjectKind::Table,
        });
        let groups = palette(&objects, &[], Place::Nothing, query);
        let choices = groups.iter().flat_map(|(_, choices)| choices);
        choices.map(|choice| choice.label().to_string()).collect()
    }

    #[test]
    fn the_best_match_is_first() {
        assert_eq!(labels("ord"), ["order_items", "orders", "open_orders"]);
        assert_eq!(labels("orders"), ["orders", "open_orders"]);
        assert_eq!(labels("Query"), ["query_log", "New query"]);
        assert_eq!(labels("")[0], "New query");
        assert!(labels("nothing").is_empty());
    }
}
