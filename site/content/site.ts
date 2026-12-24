export const HOST = 'rowbook.amedina.me'
export const ORIGIN = `https://${HOST}`
export const REPO = 'https://github.com/amedina068/rowbook'
export const DEFINITION = 'A simple, beautiful, AI-first database GUI for Mac. It opens PostgreSQL, MySQL, MariaDB, and SQLite, and gives your agent read-only access.'

// The order of the docs. Each name is a file in docs/guide of this repository.
export const guide = ['install', 'connect', 'agents', 'tables', 'queries', 'import-export', 'safety', 'shortcuts']

// What a user can ask an agent, and what happens in Rowbook.
export const asks = [
  ['Which customers have late orders?', 'It finds the tables, writes the query, and answers with your rows.'],
  ['What breaks if I drop this column?', 'It reads the indexes and the foreign keys before it answers.'],
  ['Write the fix for order 4182.', 'The UPDATE lands in your sidebar. You read it, and you run it.'],
] as const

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
