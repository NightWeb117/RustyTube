"""For the update test: turns a folder of release files into a pretend GitHub release.
Writes SHA256SUMS.txt and latest.json (like GitHub's "latest release" answer) into the folder;
serve it with:  python3 -m http.server PORT --bind 127.0.0.1 --directory FOLDER
Run: python3 fake_release.py FOLDER PORT VERSION"""
import hashlib, json, sys
from pathlib import Path

folder, port, version = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
files = sorted(f for f in folder.iterdir() if f.is_file() and f.name not in ("SHA256SUMS.txt", "latest.json"))
sums = "".join(f"{hashlib.sha256(f.read_bytes()).hexdigest()}  {f.name}\n" for f in files)
(folder / "SHA256SUMS.txt").write_text(sums)
assets = [{"name": f.name, "browser_download_url": f"http://127.0.0.1:{port}/{f.name}", "size": f.stat().st_size}
          for f in files + [folder / "SHA256SUMS.txt"]]
(folder / "latest.json").write_text(json.dumps({
    "tag_name": f"v{version}", "draft": False, "prerelease": False,
    "html_url": "https://github.com/NightWeb117/RustyTube/releases",
    "body": "A pretend release for the update test.", "assets": assets}, indent=1))
print(sums, end="")
