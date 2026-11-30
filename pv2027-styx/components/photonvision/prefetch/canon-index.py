# canon-index.py SRC DST: writes pnpm's store index canonically, after pnpm has finished (pnpm itself runs on its real clock).
# pnpm records, for every file it stores, the time it checked the file (checkedAt, a Unix time in milliseconds stored as a
# msgpack float64 in each package's metadata). Those times differ between runs, so the index bytes do too. Here:
#   1. every float64 that is a millisecond Unix time (1e12 .. 3e12) in a metadata blob is set to 0.0 (the length is
#      unchanged, so the msgpack structure stays intact; the guard's offline install proves pnpm still reads the result);
#   2. each table's rows are sorted (pnpm inserts them in the order its concurrent work finishes);
#   3. the schema is written in a fixed order (tables by name, then indexes by name);
#   4. the result is copied with VACUUM INTO, so the page layout is canonical.
import sqlite3
import struct
import sys

LO, HI = 1e12, 3e12
ZERO = struct.pack(">d", 0.0)


def zero_times(blob):
    b = bytearray(blob)
    i = 0
    while True:
        i = b.find(b"\xcb", i)
        if i < 0 or i + 9 > len(b):
            break
        v = struct.unpack(">d", bytes(b[i + 1:i + 9]))[0]
        if LO < v < HI:
            b[i + 1:i + 9] = ZERO
        i += 1
    return bytes(b)


src = sqlite3.connect("file:" + sys.argv[1] + "?mode=ro", uri=True)
mem = sqlite3.connect(":memory:")

# sqlite_* objects are SQLite's own (sqlite_stat1 is planner statistics, written by ANALYZE): not copied.
objects = [o for o in src.execute("SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY type, name").fetchall() if not o[1].startswith("sqlite_")]
tables = sorted(name for typ, name, sql in objects if typ == "table")
for typ, name, sql in objects:
    if typ == "table":
        mem.execute(sql)


def normal(v):
    if isinstance(v, bytes):
        return ("b", zero_times(v))
    return (type(v).__name__, "" if v is None else v)


for t in tables:
    rows = []
    for row in src.execute('SELECT * FROM "%s"' % t.replace('"', '""')):
        rows.append(tuple(zero_times(v) if isinstance(v, bytes) else v for v in row))
    rows.sort(key=lambda r: tuple(normal(v) for v in r))
    marks = ",".join("?" for _ in rows[0]) if rows else ""
    if rows:
        mem.executemany('INSERT INTO "%s" VALUES (%s)' % (t.replace('"', '""'), marks), rows)

for typ, name, sql in objects:
    if typ == "index":
        mem.execute(sql)
mem.commit()

mem.execute("VACUUM INTO ?", (sys.argv[2],))
src.close()
mem.close()
