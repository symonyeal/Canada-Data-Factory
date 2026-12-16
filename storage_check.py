"""Compare encodings of the same four logical columns, entirely in memory."""
import csv
import io
import json
import struct
import zlib
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq

data = json.loads(Path(__file__).with_name("flows.js").read_text().split("=", 1)[1].strip(";\n"))
rows = [(int(y), i, j, n) for y, m in data["years"].items()
        for i, row in enumerate(m) for j, n in enumerate(row) if i != j]
text = io.StringIO()
csv.writer(text, lineterminator="\n").writerows(rows)
packed = b"".join(struct.pack("<HBBI", *r) for r in rows)
table = pa.table({name: pa.array(col, type=dtype) for name, col, dtype in zip(
    ["year", "origin", "destination", "persons"], zip(*rows),
    [pa.uint16(), pa.uint8(), pa.uint8(), pa.uint32()], strict=True)})
buf = io.BytesIO()
pq.write_table(table, buf, compression="zstd")
assert pq.read_table(io.BytesIO(buf.getvalue())).equals(table)
assert list(struct.iter_unpack("<HBBI", zlib.decompress(zlib.compress(packed)))) == rows
assert [tuple(map(int, r)) for r in csv.reader(io.StringIO(text.getvalue()))] == rows
print(len(rows), "rows", len(text.getvalue()), "CSV", len(packed), "packed",
      len(zlib.compress(packed)), "packed+deflate", len(buf.getvalue()), "Parquet+Zstd")
print("PyArrow", pa.__version__)
