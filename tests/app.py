"""A real umodm in a temporary folder, which the tests here give made-up games."""

import json
import os
import subprocess
import sys
import tomllib
from collections.abc import Callable, Iterable
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

INDEX = Path(__file__).resolve().parent.parent
UMODM = sys.argv[1] if len(sys.argv) > 1 else "umodm"


def toml(path: Path) -> dict:
    return tomllib.loads(path.read_text(encoding="utf-8"))


def game_file(game: str) -> dict:
    return toml(INDEX / f"packages/{game}/games/{game}.toml")


def lay(folder: Path, files: list[str]) -> Path:
    """Puts `files` in `folder`: a path that ends in `/` is an empty folder."""
    for file in files:
        path = folder / file
        if file.endswith("/"):
            path.mkdir(parents=True, exist_ok=True)
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.touch()
    return folder


def each(do: Callable, items: Iterable) -> list:
    """What `do` gives for each of `items`, as many at once as there are cores: nearly
    all the time goes to umodm's own processes."""
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        return list(pool.map(do, items))


def build(games: Iterable[str]) -> None:
    """Builds the code of the packages of `games` that have some, once."""

    def check(package: Path) -> None:
        subprocess.run([UMODM, "package", "check", package], check=True, stdout=sys.stderr)

    packages = [INDEX / "packages" / game for game in sorted(set(games))]
    each(check, [it for it in packages if (it / "wasm").is_dir() and not (it / "package.wasm").is_file()])


class App:
    """umodm with its data and the user's folder under `base`, and the
    packages of `games`, as this index has them, built (see `build`). The fewer they
    are, the sooner it starts."""

    def __init__(self, base: Path, games: list[str]) -> None:
        self.home = lay(base / "home", ["empty"])
        self.env = os.environ | {
            "UMODM_DATA_DIR": str(base / "data"),
            "HOME": str(self.home),
            "USERPROFILE": str(self.home),
            # All is gone at the end: a debug build need not wait for the drive.
            "UMODM_TEST_NO_WAIT": "1",
        }
        self.call("package", "dev", "on")
        for game in games:
            self.do("package", "local", "add", str(INDEX / "packages" / game))

    def call(self, *args: str) -> dict:
        run = subprocess.run(
            [UMODM, "--json", "--full", *args], env=self.env, capture_output=True, text=True, encoding="utf-8"
        )
        lines = run.stdout.splitlines()
        if not lines:
            sys.exit(f"umodm {' '.join(args)}: {run.stderr}")
        return json.loads(lines[-1])

    def do(self, *args: str) -> dict:
        """`call`, for what must succeed."""
        reply = self.call(*args)
        if "error" in reply:
            sys.exit(f"umodm {' '.join(args)}: {json.dumps(reply)}")
        return reply

    def roots(self, game: str, folder: Path) -> list[str]:
        """The arguments for a copy of `game` in `folder`, its other folders
        elsewhere."""
        roots = game_file(game).get("roots", {})
        # umodm knows the game's own folder when the game file does not say it.
        if "instance" not in roots:
            roots = {"game": "%GAME%"} | roots
        primary = next(root for root in ("game", "instance") if root in roots)
        places = [f"{root}={folder if root == primary else self.home}" for root in roots]
        return [arg for place in places for arg in ("--root", place)]
