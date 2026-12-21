for name in ("ray.rs", "region3.rs", "region3int16.rs"):
    data = open(name, "rb").read()
    bad = [(i, b) for i, b in enumerate(data) if b > 127]
    print(name, "non-ascii bytes:", len(bad), bad[:5])
    print("  has CRLF:", b"\r\n" in data, "ends with newline:", data.endswith(b"\n"))
