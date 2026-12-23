//! The items of the command palette.

use gpui_kit::assets::IconName;
use gpui_kit::component::command::CommandItem;
use tablero_core::{DbObject, ObjectKind, SavedQuery};

#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    Table(DbObject),
    Query(SavedQuery),
    NewQuery,
    Reload,
    Switch,
    Theme,
}

impl Choice {
    fn label(&self) -> &str {
        match self {
            Self::Table(object) => &object.table.name,
            Self::Query(query) => query.title(),
            Self::NewQuery => "New query",
            Self::Reload => "Reload tables",
            Self::Switch => "Switch connection",
            Self::Theme => "Switch light and dark",
        }
    }

    pub fn item(&self) -> CommandItem {
        let icon = match self {
            Self::Table(object) => object_icon(object),
            Self::Query(_) | Self::NewQuery => IconName::SquareTerminal,
            Self::Reload => IconName::RotateCw,
            Self::Switch => IconName::Database,
            Self::Theme => IconName::Moon,
        };
        CommandItem::new()
            .label(self.label().to_string())
            .icon(icon)
    }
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
    query: &str,
) -> Vec<(&'static str, Vec<Choice>)> {
    let query = query.trim().to_lowercase();
    let commands = [
        Choice::NewQuery,
        Choice::Reload,
        Choice::Switch,
        Choice::Theme,
    ];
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
        found.into_iter().map(|(_, choice)| choice).collect()
    };
    let tables = objects.iter().cloned().map(Choice::Table).collect();
    let saved = saved.iter().filter(|query| !query.is_empty());
    let saved = saved.cloned().map(Choice::Query).collect();
    let mut groups = vec![
        ("Tables", find(tables)),
        ("Queries", find(saved)),
        ("Commands", find(commands.into())),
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

    use super::{DbObject, ObjectKind, palette};

    fn labels(query: &str) -> Vec<String> {
        let objects = ["open_orders", "order_items", "orders", "query_log"].map(|name| DbObject {
            table: TableRef::new(None, name),
            kind: ObjectKind::Table,
        });
        let groups = palette(&objects, &[], query);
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
