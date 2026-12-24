export const HOST = 'rowbook.amedina.me'
export const ORIGIN = `https://${HOST}`
export const REPO = 'https://github.com/amedina068/rowbook'
export const DEFINITION = 'Rowbook is a native Mac client for PostgreSQL, MySQL, MariaDB, and SQLite. Edit rows in place, and read the exact SQL before you save.'

// The order of the docs. Each name is a file in docs/guide of this repository.
export const guide = ['install', 'connect', 'tables', 'queries', 'import-export', 'agents', 'safety', 'shortcuts']

export const tasks = [
  ['Open a table', 'A few letters of its name are enough.', '⌘P'],
  ['Find a row', 'Searches every column of the full table, on the server.', '⌘F'],
  ['Fix a value', 'Type over it. It turns amber and stays on your Mac.', '↵'],
  ['Review and save', 'You see the statements. They all commit, or none do.', '⌘S'],
  ['Follow a foreign key', 'Jump from the order to its customer. ⌘[ takes you back.', '⌘↵'],
  ['See the structure', 'Columns, types, indexes, and foreign keys.', '⌘D'],
  ['Switch database', 'Same server, and your query stays open.', '⌘K'],
  ['Find the query you ran on Tuesday', 'It opens in the editor. Nothing runs until you say so.', '⌘Y'],
] as const
