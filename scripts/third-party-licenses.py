import json
import re
import shutil
import subprocess
import tomllib
from collections import defaultdict
from pathlib import Path

notices = defaultdict(set)


def collect(package, directory, extra=()):
    files = [
        path for path in directory.iterdir()
        if path.is_file() and re.fullmatch(r"(licen[cs]e|copying|notice|thirdpartynotices|unlicense)([-.].*)?", path.name, re.I)
    ]
    if not files and not extra:
        raise SystemExit(f"Missing license for {package}")
    for path in sorted([*files, *extra]):
        text = path.read_text(encoding="utf-8-sig").strip()
        if not text:
            raise SystemExit(f"Empty license in {path}")
        notices[text].add(package)


targets = tomllib.loads(Path("deny.toml").read_text(encoding="utf-8"))["graph"]["targets"]
crates = {}
for target in targets:
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--all-features", "--format-version", "1", "--filter-platform", target,
    ]))
    for crate in metadata["packages"]:
        if crate["source"]:
            crates[crate["name"], crate["version"]] = Path(crate["manifest_path"]).parent

for (name, version), directory in sorted(crates.items()):
    extra = []
    if name == "iced-x86":
        extra.append(Path(f"licenses/iced-x86-{version}.txt"))
    if name in ("rquickjs-core", "rquickjs-sys"):
        extra.append(crates["rquickjs", version] / "LICENSE")
    if name == "rquickjs-sys":
        extra.append(directory / "quickjs/LICENSE")
    if name in ("ring", "aws-lc-sys"):
        extra.extend(directory.glob("*/**/LICENSE*"))
    collect(f"{name} {version}  https://crates.io/api/v1/crates/{name}/{version}/download", directory, extra)

plugins = json.loads(subprocess.check_output([
    shutil.which("pnpm"), "--dir", "plugins", "list", "--json", "--depth", "Infinity",
]))[0]["devDependencies"]
pending = [plugins["fflate"], plugins["monaco-editor"]]
while pending:
    dep = pending.pop()
    collect(f"{dep['from']} {dep['version']}  {dep['resolved']}", Path(dep["path"]))
    pending.extend(dep.get("dependencies", {}).values())

output = Path("dist/THIRD-PARTY-LICENSES.txt")
output.parent.mkdir(exist_ok=True)
with output.open("w", encoding="utf-8", newline="\n") as out:
    print("Equicord third-party licenses and notices", file=out)
    print("Each package links to its source archive.", file=out)
    for text, packages in notices.items():
        print("\n" + "=" * 72, file=out)
        print(*sorted(packages), sep="\n", file=out)
        print("\n" + text, file=out)
