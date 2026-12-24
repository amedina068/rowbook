export const HOST = 'rowbook.amedina.me'
export const ORIGIN = `https://${HOST}`
export const REPO = 'https://github.com/amedina068/rowbook'
export const DEFINITION = 'Rowbook is a small, open source database client for macOS. It opens PostgreSQL, MySQL, MariaDB, and SQLite.'

// The order of the docs. Each name is a file in docs/guide of this repository.
export const guide = ['install', 'connect', 'tables', 'queries', 'import-export', 'agents', 'safety', 'shortcuts']

export const tasks = [
  ['Open any table', 'Type a part of its name.', '⌘P'],
  ['Find a row', 'One word searches every column. The server does the work.', '⌘F'],
  ['Fix a value', 'Type over it. The cell turns amber and waits.', '↵'],
  ['Read the SQL, then save', 'One transaction. All of it, or none of it.', '⌘S'],
  ['Follow a foreign key', 'From the order to the customer, and back.', '⌘↵'],
  ['Check the structure', 'Columns, types, indexes, and keys.', '⌘D'],
  ['Switch database', 'Your open query comes with you.', '⌘K'],
  ['Get back that query from Tuesday', 'It opens. It does not run.', '⌘Y'],
] as const
