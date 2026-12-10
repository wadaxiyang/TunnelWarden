"""Verify every vendored file against the pinned checkout and reviewed patch."""
import difflib
import hashlib
import json
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--format-version", "1"], cwd=root))
core = next(p for p in meta["packages"] if p["name"] == "oryxis-core")
source = Path(core["manifest_path"]).parent.parent / "oryxis-ssh"
pin = "16ad2af83b424780ff60b6420a6c20a3b30c7143"
actual = subprocess.check_output(["git", "-C", str(source), "rev-parse", "HEAD"], text=True).strip()
if actual != pin:
    raise SystemExit(f"Wrong upstream: {actual}")

def files(path):
    return {p.relative_to(path).as_posix(): p.read_bytes()
            for p in path.rglob("*") if p.is_file()}


def reviewed_diff(before, after):
    lines = []
    for name in sorted(before.keys() | after.keys()):
        original = before.get(name, b"")
        adapted = after.get(name, b"")
        if original == adapted and name in before and name in after:
            continue
        # The upstream vault includes binary export fixtures. A changed fixture
        # needs separate review, never newline normalization or a text patch.
        if name.endswith(".oryxis") or b"\0" in original or b"\0" in adapted:
            raise SystemExit(f"Unexpected binary change: {name}")
        left, right = (data.decode("utf-8").replace("\r\n", "\n").splitlines(keepends=True)
                       for data in (original, adapted))
        lines.extend(difflib.unified_diff(left, right, fromfile=f"a/{name}", tofile=f"b/{name}"))
    return "".join(lines)


for crate, patchname in [("oryxis-ssh", "oryxis-ssh-traffic.patch"),
                         ("oryxis-vault", "oryxis-vault-dependencies.patch")]:
    before = files(source.parent / crate)
    if crate == "oryxis-vault":
        before["LICENSE"] = (source.parent.parent / "LICENSE").read_bytes()
    after = files(root / "vendor" / crate)
    diff = reviewed_diff(before, after)
    patch = root / "upstream" / patchname
    if "--write" in sys.argv:
        patch.write_text(diff, encoding="utf-8", newline="\n")
    elif patch.read_text(encoding="utf-8") != diff:
        raise SystemExit(f"{crate} differs from its reviewed Oryxis patch")
    print(f"Verified {len(after)} {crate} files against Oryxis {pin} and reviewed patch")

# Reproduce the merged tree as documented in THIRD_PARTY_NOTICES.md. Include
# names and per-file digests, normalizing text line endings for Windows.
transport = root / "vendor" / "russh"
locked_transport = [p for p in meta["packages"] if p["name"] == "russh"]
if len(locked_transport) != 1 or Path(locked_transport[0]["manifest_path"]).parent != transport:
    raise SystemExit("The workspace must use the reviewed russh transport")
tree = hashlib.sha256()
for name, data in sorted(files(transport).items()):
    if b"\0" not in data:
        data = data.replace(b"\r\n", b"\n")
    tree.update(name.encode("utf-8") + b"\0" + hashlib.sha256(data).digest())
if tree.hexdigest() != "76a62dbdeea458be397cc108d617abb00243a51b1f29d3586b9538271afcf5a4":
    raise SystemExit("Vendored russh differs from the reviewed 0.65.4 flow-control rebase")
print("Verified russh 0.65.4 and the Oryxis per-channel flow-control rebase")
