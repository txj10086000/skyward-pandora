#!/usr/bin/env python3
"""从 Xiaomi 全量 OTA 包里只取 recovery 分区：全程 HTTP Range，不下载整包。

用法: python3 marble_stock_dump.py <zip_url> <out_img>
"""
import bz2
import hashlib
import io
import lzma
import struct
import os
import sys
import time
import urllib.request
import zipfile

URL = sys.argv[1]
OUT = sys.argv[2]
UA = {"User-Agent": "curl/8"}


def get_range(start, end, url=None):
    req = urllib.request.Request(url or URL, headers={**UA, "Range": f"bytes={start}-{end}"})
    for attempt in range(10):
        try:
            with urllib.request.urlopen(req, timeout=300) as r:
                data = r.read()
            if len(data) != end - start + 1:
                raise IOError(f"short read {len(data)} of {end - start + 1}")
            return data
        except Exception as exc:  # 503 等由 CDN 上游抖动引起，重试即过
            if attempt == 9:
                raise
            print(f"  retry {attempt + 1} at {start:,}: {exc}", flush=True)
            time.sleep(0.5 + attempt)


def size_of(url=None):
    req = urllib.request.Request(url or URL, headers={**UA, "Range": "bytes=0-0"})
    for attempt in range(10):
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                return int(r.headers["Content-Range"].split("/")[1])
        except Exception as exc:
            if attempt == 9:
                raise
            print(f"  size retry {attempt + 1}: {exc}", flush=True)
            time.sleep(0.5 + attempt)


class Remote(io.RawIOBase):
    def __init__(self, url):
        self.url = url
        self.size = size_of(url)
        self.pos = 0

    def readable(self):
        return True

    def seekable(self):
        return True

    def tell(self):
        return self.pos

    def seek(self, off, whence=0):
        self.pos = {0: off, 1: self.pos + off, 2: self.size + off}[whence]
        return self.pos

    def read(self, n=-1):
        if n is None or n < 0:
            n = self.size - self.pos
        if n == 0 or self.pos >= self.size:
            return b""
        end = min(self.pos + n, self.size) - 1
        data = get_range(self.pos, end, self.url)
        self.pos += len(data)
        return data

    def readinto(self, b):
        data = self.read(len(b))
        b[: len(data)] = data
        return len(data)


# ---------- protobuf ----------
def varint(buf, i):
    shift = val = 0
    while True:
        b = buf[i]
        i += 1
        val |= (b & 0x7F) << shift
        if not b & 0x80:
            return val, i
        shift += 7


def fields(buf):
    i = 0
    while i < len(buf):
        key, i = varint(buf, i)
        num, wire = key >> 3, key & 7
        if wire == 0:
            val, i = varint(buf, i)
            yield num, "v", val
        elif wire == 2:
            ln, i = varint(buf, i)
            yield num, "b", buf[i : i + ln]
            i += ln
        elif wire == 5:
            yield num, "v", struct.unpack("<I", buf[i : i + 4])[0]
            i += 4
        elif wire == 1:
            yield num, "v", struct.unpack("<Q", buf[i : i + 8])[0]
            i += 8
        else:
            raise ValueError(f"wire type {wire}")


OPS = {0: "REPLACE", 1: "REPLACE_BZ", 6: "ZERO", 7: "DISCARD", 8: "REPLACE_XZ", 9: "REPLACE_ZSTD"}

zip_size = size_of()
print("zip size:", f"{zip_size:,}")

# 找 EOCD，再找 zip64 的 EOCD64，读中央目录里 payload.bin 的位置
tail = get_range(max(0, zip_size - 131072), zip_size - 1)
eocd = tail.rfind(b"PK\x05\x06")
assert eocd >= 0, "no EOCD"
eocd_pos = zip_size - len(tail) + eocd
cd_size, cd_off = struct.unpack("<II", tail[eocd + 12 : eocd + 20])
cd_entry = (cd_off, cd_size)
# zip64
import re

loc = tail.rfind(b"PK\x06\x07")
if loc >= 0:
    base64 = zip_size - len(tail) + loc
    rec = get_range(base64 - 56, base64 - 1)
    assert rec[:4] == b"PK\x06\x06"
    cd_size, cd_off = struct.unpack("<QQ", rec[40:56])
    cd_entry = (cd_off, cd_size)
print("central directory at", f"{cd_entry[0]:,}", "size", f"{cd_entry[1]:,}")
cd = get_range(cd_entry[0], cd_entry[0] + cd_entry[1] - 1)

payload_name = b"payload.bin"
header_offset = None
i = 0
while True:
    i = cd.find(b"PK\x01\x02", i)
    if i < 0:
        break
    name_len = struct.unpack("<H", cd[i + 28 : i + 30])[0]
    name = cd[i + 46 : i + 46 + name_len]
    if name == payload_name:
        extra_len = struct.unpack("<H", cd[i + 30 : i + 32])[0]
        csize = struct.unpack("<I", cd[i + 20 : i + 24])[0]
        usize = struct.unpack("<I", cd[i + 24 : i + 28])[0]
        header_offset = struct.unpack("<I", cd[i + 42 : i + 46])[0]
        extra = cd[i + 46 + name_len : i + 46 + name_len + extra_len]
        # zip64 扩展字段 0x0001
        j = 0
        while j + 4 <= len(extra):
            tag, ln = struct.unpack("<HH", extra[j : j + 4])
            if tag == 0x0001:
                vals = []
                k = 0
                while k < ln:
                    vals.append(struct.unpack("<Q", extra[j + 4 + k : j + 12 + k])[0])
                    k += 8
                idx = 0
                if usize == 0xFFFFFFFF:
                    usize = vals[idx]; idx += 1
                if csize == 0xFFFFFFFF:
                    csize = vals[idx]; idx += 1
                if header_offset == 0xFFFFFFFF:
                    header_offset = vals[idx]; idx += 1
            j += 4 + ln
        print("payload.bin header at", f"{header_offset:,}", "size", f"{usize:,}")
        break
    i += 4
assert header_offset is not None, "no payload.bin in the central directory"

lfh = get_range(header_offset, header_offset + 29)
nlen, elen = struct.unpack("<HH", lfh[26:30])
base = header_offset + 30 + nlen + elen

head = get_range(base, base + 23)
assert head[:4] == b"CrAU", head[:4]
version, manifest_size, sig_size = struct.unpack(">QQI", head[4:24])
print("payload v", version, "manifest", f"{manifest_size:,}", "sig", f"{sig_size:,}")
manifest = get_range(base + 24, base + 24 + manifest_size - 1)
data_start = base + 24 + manifest_size + sig_size
print("op data at", f"{data_start:,}")

block_size = 4096
partitions = []
for num, kind, val in fields(manifest):
    if num == 3 and kind == "v":
        block_size = val
    elif num == 13 and kind == "b":
        partitions.append(val)
print("block_size", block_size, "partitions", len(partitions))

target = "recovery"
found = None
for p in partitions:
    name = None
    size = None
    ops = []
    for n, k, v in fields(p):
        if n == 1 and k == "b":
            name = v.decode()
        elif n == 7 and k == "b":  # new_partition_info
            for n2, k2, v2 in fields(v):
                if n2 == 1 and k2 == "v":
                    size = v2
        elif n == 8 and k == "b":  # operations
            op = {"type": 0, "offset": 0, "length": 0, "start": 0, "blocks": 0}
            for n2, k2, v2 in fields(v):
                if k2 == "v" and n2 == 1:
                    op["type"] = v2
                elif k2 == "v" and n2 == 2:
                    op["offset"] = v2
                elif k2 == "v" and n2 == 3:
                    op["length"] = v2
                elif k2 == "b" and n2 == 6:  # dst_extents
                    for n3, k3, v3 in fields(v2):
                        if n3 == 1:
                            op["start"] = v3
                        elif n3 == 2:
                            op["blocks"] = v3
            ops.append(op)
    if name == target:
        found = (name, size, ops)

assert found, f"no {target} partition"
name, part_size, ops = found
print(f"{target}: size {part_size:,} bytes, {len(ops)} operations")

image = bytearray(part_size)

todo = []
for i, op in enumerate(ops):
    t = op["type"]
    dst_off = op["start"] * block_size
    dst_len = op["blocks"] * block_size
    if t in (6, 7):
        continue
    todo.append((i, t, data_start + op["offset"], op["length"], dst_off, dst_len))

# 相邻操作的数据在包里是连着的，合并成大块一次取，减少请求数
todo.sort(key=lambda x: x[2])
spans = []
for item in todo:
    if spans and item[2] <= spans[-1][1]:
        spans[-1][1] = max(spans[-1][1], item[2] + item[3])
    else:
        spans.append([item[2], item[2] + item[3]])
CHUNK = 16 * 1024 * 1024
chunks = []
for a, b in spans:
    while a < b:
        e = min(a + CHUNK, b)
        chunks.append((a, e))
        a = e
if __import__("os").environ.get("PLAN"):
    for i, t, off, ln, dst_off, dst_len in sorted(todo, key=lambda x: x[2]):
        print(f"op{i:02d} {OPS.get(t)} data={off:,}+{ln:,} dst={dst_off:,}+{dst_len:,}")
    for a, b in chunks:
        print(f"chunk {a:,}-{b - 1:,} ({b - a:,})")
    raise SystemExit(0)
print(f"{len(todo)} data operations, {len(chunks)} requests, "
      f"{sum(e - a for a, e in chunks):,} bytes to download")

buf = {}
if os.environ.get("RANGE_FILE"):
    data = open(os.environ["RANGE_FILE"], "rb").read()
    need = chunks[-1][1] - chunks[0][0]
    assert len(data) == need, f"local range file {len(data):,} != {need:,}"
    buf = {chunks[0][0]: data}
    chunks = []

done = got = 0
for a, e in chunks:
    buf[a] = get_range(a, e - 1)
    got += e - a
    done += 1
    print(f"  {done}/{len(chunks)} requests, {got:,} bytes", flush=True)


def take(off, ln):
    end = off + ln
    out = []
    pos = off
    for a in sorted(buf):
        b = a + len(buf[a])
        if a <= pos < b:
            cut = min(b, end)
            out.append(buf[a][pos - a : cut - a])
            pos = cut
            if pos == end:
                break
    if pos != end:
        raise KeyError((off, ln))
    return b"".join(out)


written = 0
for i, t, off, ln, dst_off, dst_len in todo:
    raw = take(off, ln)
    if t == 0:
        data = raw
    elif t == 8:
        data = lzma.decompress(raw)
    elif t == 1:
        data = bz2.decompress(raw)
    else:
        raise SystemExit(f"op {i}: unsupported type {OPS.get(t, t)}")
    assert len(data) == dst_len, f"op {i} {OPS.get(t)}: {len(data)} != {dst_len}"
    image[dst_off : dst_off + dst_len] = data
    written += dst_len

assert written == part_size, f"assembled {written:,} of {part_size:,}"
with open(OUT, "wb") as f:
    f.write(image)
print("wrote", OUT, f"{len(image):,} bytes")
print("sha256:", hashlib.sha256(image).hexdigest())
