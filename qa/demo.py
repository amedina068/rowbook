#!/usr/bin/env python3
"""Makes a SQLite shop with fixed demo data. Usage: qa/demo.py <file>"""
import json
import random
import sqlite3
import sys

random.seed(7)
FIRST = "Sofia Mateo Lucia Diego Ines Omar Yuki Priya Noah Emma Zoë Björn".split()
LAST = "Prado Vega Rios Tanaka Shah Lind Okafor Costa Meyer O'Brien".split()
db = sqlite3.connect(sys.argv[1])
db.executescript("""
CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT NOT NULL UNIQUE,
  country TEXT, notes TEXT, settings TEXT);
CREATE TABLE products (id INTEGER PRIMARY KEY, name TEXT NOT NULL, price REAL NOT NULL, photo BLOB);
CREATE TABLE orders (id INTEGER PRIMARY KEY, customer_id INTEGER NOT NULL REFERENCES customers(id),
  status TEXT NOT NULL DEFAULT 'new', total REAL NOT NULL, created_at TEXT NOT NULL);
CREATE TABLE order_items (order_id INTEGER NOT NULL REFERENCES orders(id),
  product_id INTEGER NOT NULL REFERENCES products(id), quantity INTEGER NOT NULL,
  PRIMARY KEY (order_id, product_id));
CREATE INDEX orders_by_customer ON orders (customer_id);
CREATE TABLE logs (message TEXT, level TEXT);
CREATE TABLE empty_table (id INTEGER PRIMARY KEY, name TEXT);
CREATE VIEW sales AS SELECT c.country, sum(o.total) AS total FROM orders o
  JOIN customers c ON c.id = o.customer_id GROUP BY c.country;
""")
for n in range(1, 241):
    first, last = random.choice(FIRST), random.choice(LAST)
    db.execute("INSERT INTO customers VALUES (?,?,?,?,?,?)", (
        n, f"{first} {last}", f"customer{n}@example.com", random.choice(["MX", "ES", "JP", "DE", None]),
        random.choice([None, "", "Prefers email.\nDo not call before 10:00."]),
        json.dumps({"theme": "dark", "tags": ["vip", "eu"], "address": {"zip": str(10000 + n)}})))
for n in range(1, 41):
    db.execute("INSERT INTO products VALUES (?,?,?,?)", (n, f"Product {n}", n * 3.5, bytes(range(n))))
for n in range(1, 2501):
    db.execute("INSERT INTO orders VALUES (?,?,?,?,?)", (
        n, random.randint(1, 240), random.choice(["new", "paid", "sent"]),
        round(random.uniform(5, 900), 2), f"2026-{n % 12 + 1:02}-{n % 28 + 1:02} 10:{n % 60:02}:00"))
    for product in random.sample(range(1, 41), 2):
        db.execute("INSERT INTO order_items VALUES (?,?,?)", (n, product, random.randint(1, 5)))
db.executemany("INSERT INTO logs VALUES (?,?)", [(f"Line {n}", "info") for n in range(50)])
db.commit()
