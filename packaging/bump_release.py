#!/usr/bin/env python3
import hashlib
import pathlib
import re
import sys
import urllib.request

BASE = "https://github.com/abhinash-pdl/rnetapplet"


def sha256_url(url):
    digest = hashlib.sha256()
    with urllib.request.urlopen(url) as response:
        while chunk := response.read(1 << 20):
            digest.update(chunk)
    return digest.hexdigest()


def sub_file(path, subs):
    p = pathlib.Path(path)
    s = p.read_text()
    for pattern, repl in subs:
        assert re.search(pattern, s, flags=re.MULTILINE), f"pattern not found in {path}: {pattern}"
        s = re.sub(pattern, repl, s, count=1, flags=re.MULTILINE)
    p.write_text(s)


def main():
    ver = sys.argv[1].removeprefix("v")
    src_sha = sha256_url(f"{BASE}/archive/refs/tags/v{ver}.tar.gz")
    x86_sha = sha256_url(f"{BASE}/releases/download/v{ver}/rnetapplet-{ver}-x86_64-linux.tar.gz")
    arm_sha = sha256_url(f"{BASE}/releases/download/v{ver}/rnetapplet-{ver}-aarch64-linux.tar.gz")
    man = pathlib.Path("packaging/rnetapplet.1").read_bytes()
    man_sha = hashlib.sha256(man).hexdigest()
    for d in ("aur/rnetapplet", "aur/rnetapplet-bin", "aur/rnetapplet-git"):
        pathlib.Path(d, "rnetapplet.1").write_bytes(man)

    readme = pathlib.Path("README.md")
    s = readme.read_text()
    s = re.sub(r"releases/download/v[0-9.]+/", f"releases/download/v{ver}/", s)
    s = re.sub(r"rnetapplet-[0-9.]+-x86_64-linux", f"rnetapplet-{ver}-x86_64-linux", s)
    s = re.sub(r"rnetapplet-[0-9.]+-aarch64-linux", f"rnetapplet-{ver}-aarch64-linux", s)
    readme.write_text(s)

    sub_file(
        "aur/rnetapplet/PKGBUILD",
        [
            (r"^pkgver=.*$", f"pkgver={ver}"),
            (r"^sha256sums=\(.*\)$", f"sha256sums=('{man_sha}' '{src_sha}')"),
        ],
    )
    sub_file(
        "aur/rnetapplet-bin/PKGBUILD",
        [
            (r"^pkgver=.*$", f"pkgver={ver}"),
            (r"^sha256sums=\(.*\)$", f"sha256sums=('{man_sha}')"),
            (r"^sha256sums_x86_64=\(.*\)$", f"sha256sums_x86_64=('{x86_sha}')"),
            (r"^sha256sums_aarch64=\(.*\)$", f"sha256sums_aarch64=('{arm_sha}')"),
        ],
    )
    sub_file(
        "aur/rnetapplet-git/PKGBUILD",
        [
            (r"^pkgver=.*$", f"pkgver={ver}"),
            (r"^sha256sums=\(.*\)$", f"sha256sums=('{man_sha}' 'SKIP')"),
        ],
    )
    print(f"bumped package files to v{ver}")
    print(f"  source archive sha256: {src_sha}")
    print(f"  x86_64 asset sha256:   {x86_sha}")
    print(f"  aarch64 asset sha256:  {arm_sha}")
    print(f"  manpage sha256:        {man_sha}")


main()
